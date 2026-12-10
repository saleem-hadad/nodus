//! `window.api.capture`: the floating capture panel's commands (`capture:*`
//! in `src/main/ipc.ts`), and capture's hooks into the rest of the app
//! (`registerCapture`'s handlers, `boardOpened`, `syncShortcut` on every
//! settings change, `stopCapture` on quit).
//!
//! The service itself is nodus-capture's [`Capture`]. What only the windowed
//! app has (the panel window, the screen, the permissions, the key hook and
//! the board window's size) it hands over once with
//! [`CaptureApi::register`]; until then, and in a headless Nodus, capture
//! has no panel, reads nothing from the screen and never hears a key.
//!
//! Every command runs on the core's runtime, never on the caller's thread:
//! the panel's window answers from the UI thread, which may be the caller.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use nodus_board::BoxFuture;
use nodus_board::geometry::Point;
use nodus_capture::hook::HookSink;
use nodus_capture::service::{PANEL_H, PANEL_W};
use nodus_capture::{
    Capture, CaptureDeps, CaptureHandlers, CaptureSessions, ClaudeEnv, Clipboard, FrontApp, KeyHook, PanelWindow,
    Permissions, RunningHook, Screen, Screenshot, ServerBoard,
};
use nodus_domain::{
    Attaching, BoardNote, BoardSnapshot, BubbleGuess, CaptureAttachment, CaptureContext, CaptureGuess, CaptureReceipt,
    CaptureShortcut, CaptureSubmission, CaptureTargets, CreateSessionOptions, CreateViewOptions, Event, EventSink,
    GuessProject, MenuCommand, OpenCardRequest, ProjectGuess, Rect, ServerInfo, SessionMeta, SessionStatus,
    TabAttachment,
};
use nodus_platform::runner::{Program, Runner};
use nodus_platform::{ClaudeNotFound, Env};
use nodus_remote::Request;
use nodus_store::{BoardState, ServerBoardState, ServerRecord, Store};
use serde_json::Value;
use tokio::sync::{mpsc, watch};

use crate::error::OnChannel;
use crate::nodus::{Inner, lock};
use crate::wiring::CoreLauncher;
use crate::{CommandResult, Nodus};

/// How often the panel's asks for targets read a server board again (CAP-178).
const PEEK_EVERY: Duration = Duration::from_secs(10);

/// The board window's content size while it's open (CAP-134).
pub type WindowSize = Arc<dyn Fn() -> Option<(f64, f64)> + Send + Sync>;

/// What only the windowed app gives capture.
#[derive(Clone)]
pub struct CaptureSystem {
    /// The panel's window (an NSPanel on macOS).
    pub panel: Arc<dyn PanelWindow>,
    /// The app in front, its browser tab, the clipboard and screenshots:
    /// nodus-capture's `SystemScreen`, or a stand-in under the test driver.
    pub screen: Arc<dyn Screen>,
    /// Accessibility and Screen Recording: `SystemPermissions`.
    pub permissions: Arc<dyn Permissions>,
    /// The global key hook for the double tap: `SystemHook`.
    pub hook: Arc<dyn KeyHook>,
    /// The board window's content size while it's open (CAP-134).
    pub window_size: WindowSize,
}

impl CaptureSystem {
    /// No panel, nothing read from the screen, no permission, no key hook:
    /// a headless Nodus, and capture before the app registers its own.
    pub fn headless() -> Self {
        Self {
            panel: Arc::new(NoPanel),
            screen: Arc::new(NoScreen),
            permissions: Arc::new(NoPermissions),
            hook: Arc::new(NoHook),
            window_size: Arc::new(|| None),
        }
    }
}

static HEADLESS: LazyLock<CaptureSystem> = LazyLock::new(CaptureSystem::headless);

/// No window: it never exists, so nothing is shown.
struct NoPanel;

impl PanelWindow for NoPanel {
    fn exists(&self) -> bool {
        false
    }
    fn create(&self) {}
    fn is_visible(&self) -> bool {
        false
    }
    fn is_focused(&self) -> bool {
        false
    }
    fn is_loading(&self) -> bool {
        false
    }
    fn bounds(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: PANEL_W,
            h: PANEL_H,
        }
    }
    fn set_bounds(&self, _: Rect) {}
    fn show_and_focus(&self) {}
    fn show_inactive(&self) {}
    fn hide(&self) {}
    fn work_area_under_pointer(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: 1440.0,
            h: 900.0,
        }
    }
    fn any_window_focused(&self) -> bool {
        false
    }
    fn pick_files(&self) -> BoxFuture<'_, Option<Vec<String>>> {
        Box::pin(async { None })
    }
}

/// Nothing in front, an empty clipboard, and every screenshot cancelled.
struct NoScreen;

struct EmptyClipboard;

impl Clipboard for EmptyClipboard {
    fn text(&self) -> Option<String> {
        None
    }
    fn image(&self) -> Option<Vec<u8>> {
        None
    }
}

impl Screen for NoScreen {
    fn front_app(&self) -> BoxFuture<'_, Option<FrontApp>> {
        Box::pin(async { None })
    }
    fn browser_tab<'a>(&'a self, _: &'a FrontApp) -> BoxFuture<'a, Option<TabAttachment>> {
        Box::pin(async { None })
    }
    fn clipboard(&self) -> &dyn Clipboard {
        &EmptyClipboard
    }
    fn screenshot<'a>(&'a self, _: &'a std::path::Path) -> BoxFuture<'a, Screenshot> {
        Box::pin(async { Screenshot::None })
    }
}

/// Never trusted, and asking does nothing.
struct NoPermissions;

impl Permissions for NoPermissions {
    fn accessibility_trusted(&self) -> bool {
        false
    }
    fn request_accessibility(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }
    fn open_screen_capture_settings(&self) {}
}

/// No key hook here.
struct NoHook;

impl KeyHook for NoHook {
    fn start(&self, _: HookSink) -> Result<Box<dyn RunningHook>, String> {
        Err("no key hook in a headless Nodus".into())
    }
}

/// The parts the app registers, or the headless ones until it has.
#[derive(Clone)]
struct Late(Arc<OnceLock<CaptureSystem>>);

impl Late {
    fn get(&self) -> &CaptureSystem {
        self.0.get().unwrap_or(&HEADLESS)
    }
}

impl PanelWindow for Late {
    fn exists(&self) -> bool {
        self.get().panel.exists()
    }
    fn create(&self) {
        self.get().panel.create();
    }
    fn is_visible(&self) -> bool {
        self.get().panel.is_visible()
    }
    fn is_focused(&self) -> bool {
        self.get().panel.is_focused()
    }
    fn is_loading(&self) -> bool {
        self.get().panel.is_loading()
    }
    fn bounds(&self) -> Rect {
        self.get().panel.bounds()
    }
    fn set_bounds(&self, bounds: Rect) {
        self.get().panel.set_bounds(bounds);
    }
    fn show_and_focus(&self) {
        self.get().panel.show_and_focus();
    }
    fn show_inactive(&self) {
        self.get().panel.show_inactive();
    }
    fn hide(&self) {
        self.get().panel.hide();
    }
    fn work_area_under_pointer(&self) -> Rect {
        self.get().panel.work_area_under_pointer()
    }
    fn any_window_focused(&self) -> bool {
        self.get().panel.any_window_focused()
    }
    fn pick_files(&self) -> BoxFuture<'_, Option<Vec<String>>> {
        self.get().panel.pick_files()
    }
}

impl Screen for Late {
    fn front_app(&self) -> BoxFuture<'_, Option<FrontApp>> {
        self.get().screen.front_app()
    }
    fn browser_tab<'a>(&'a self, front: &'a FrontApp) -> BoxFuture<'a, Option<TabAttachment>> {
        self.get().screen.browser_tab(front)
    }
    fn clipboard(&self) -> &dyn Clipboard {
        self.get().screen.clipboard()
    }
    fn screenshot<'a>(&'a self, user_data: &'a std::path::Path) -> BoxFuture<'a, Screenshot> {
        self.get().screen.screenshot(user_data)
    }
}

impl Permissions for Late {
    fn accessibility_trusted(&self) -> bool {
        self.get().permissions.accessibility_trusted()
    }
    fn request_accessibility(&self) -> BoxFuture<'_, bool> {
        self.get().permissions.request_accessibility()
    }
    fn open_screen_capture_settings(&self) {
        self.get().permissions.open_screen_capture_settings();
    }
}

impl KeyHook for Late {
    fn start(&self, sink: HookSink) -> Result<Box<dyn RunningHook>, String> {
        self.get().hook.start(sink)
    }
}

/// `registerCapture`'s handlers (ipc.ts), on the core's domains.
struct CoreCapture {
    core: Weak<Inner>,
    system: Late,
}

impl CoreCapture {
    /// The core as the API has it, for a server project, whose captures go
    /// through its server as its board's own calls do (07 CAP-179); none for
    /// a local project.
    fn on_server(&self, project_id: &str) -> Option<Nodus> {
        let nodus = Nodus {
            inner: self.core.upgrade()?,
        };
        nodus.route_project(project_id).is_some().then_some(nodus)
    }
}

impl CaptureHandlers for CoreCapture {
    fn window_size(&self) -> Option<(f64, f64)> {
        (self.system.get().window_size)()
    }

    /// `createSession` (03), once the login shell's environment is in, as
    /// `session:create` waits for it.
    fn create_session(&self, project_id: &str, opts: CreateSessionOptions) -> BoxFuture<'_, Result<String, String>> {
        let project_id = project_id.to_owned();
        Box::pin(async move {
            if let Some(nodus) = self.on_server(&project_id) {
                let card = nodus
                    .sessions()
                    .create(&project_id, &opts)
                    .await
                    .map_err(|err| err.message)?;
                return Ok(card.node.session_id);
            }
            let core = self.core.upgrade().ok_or_else(gone)?;
            core.env().await;
            let launcher = CoreLauncher(self.core.clone());
            core.board
                .create_session(&project_id, &opts, None, &launcher)
                .await
                .map(|card| card.node.session_id)
                .map_err(|err| err.to_string())
        })
    }

    /// `sendToSession` (03).
    fn send_to_session(&self, project_id: &str, session_id: &str, text: &str) -> BoxFuture<'_, Result<(), String>> {
        let (project_id, session_id, text) = (project_id.to_owned(), session_id.to_owned(), text.to_owned());
        Box::pin(async move {
            if let Some(nodus) = self.on_server(&project_id) {
                return nodus
                    .sessions()
                    .send(&project_id, &session_id, &text)
                    .await
                    .map_err(|err| err.message);
            }
            let core = self.core.upgrade().ok_or_else(gone)?;
            core.env().await;
            let launcher = CoreLauncher(self.core.clone());
            core.board
                .send_to_session(&project_id, &session_id, &text, &launcher)
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// `sessionTitle` (03): the card's title, else `New session`. A server
    /// card's as its board's last snapshot has it (CAP-179).
    fn session_title(&self, project_id: &str, session_id: &str) -> String {
        let Some(core) = self.core.upgrade() else {
            return "New session".into();
        };
        if core.store.read(|state| state.project_server(project_id).is_some()) {
            let card = core
                .remotes
                .last_board(project_id)
                .and_then(|board| board.cards.into_iter().find(|c| c.node.session_id == session_id));
            return card
                .and_then(|card| {
                    [card.node.title, card.meta.map(|m| m.title)]
                        .into_iter()
                        .flatten()
                        .find(|title| !title.is_empty())
                })
                .unwrap_or_else(|| "New session".into());
        }
        core.board
            .session_title(project_id, session_id)
            .ok()
            .unwrap_or_else(|| "New session".into())
    }

    /// `views.createView` (04): titled `New view`, its brain started on it.
    fn create_view(&self, project_id: &str, description: &str, at: Point) -> BoxFuture<'_, Result<String, String>> {
        let project_id = project_id.to_owned();
        let opts = CreateViewOptions {
            description: description.to_owned(),
            x: at.x,
            y: at.y,
        };
        Box::pin(async move {
            if let Some(nodus) = self.on_server(&project_id) {
                let view = nodus
                    .views()
                    .create(&project_id, &opts)
                    .await
                    .map_err(|err| err.message)?;
                return Ok(view.id);
            }
            let core = self.core.upgrade().ok_or_else(gone)?;
            core.views
                .create(&project_id, &opts)
                .await
                .map(|view| view.id)
                .map_err(|err| err.to_string())
        })
    }

    /// `notify.openCard` (HOST-212).
    fn open_card(&self, request: OpenCardRequest) {
        if let Some(core) = self.core.upgrade() {
            core.notify.open_card(request);
        }
    }

    /// CAP-159: the board window up, re-made if it was closed, then its
    /// Settings at Capture & Voice, where the voice key goes. A window still loading hasn't subscribed to menu commands
    /// yet, so the command waits until it has (`did-finish-load`).
    fn open_settings(&self) {
        let Some(core) = self.core.upgrade() else { return };
        let reopened = !core.shell.is_open() || core.shell.is_loading();
        core.shell.show();
        if !reopened {
            let _ = core.events.send(Event::Menu(MenuCommand::VoiceSettings));
            return;
        }
        let weak = self.core.clone();
        core.runtime.spawn(async move {
            // As long as a window takes to load, and no longer.
            for _ in 0..600 {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let Some(core) = weak.upgrade() else { return };
                if core.shell.is_open() && !core.shell.is_loading() {
                    let _ = core.events.send(Event::Menu(MenuCommand::VoiceSettings));
                    return;
                }
            }
        });
    }

    /// CAP-179: as the server has it now, else its last snapshot, with this
    /// person's own viewport and expanded cards (SRV-164).
    fn server_board(&self, project_id: &str) -> BoxFuture<'_, Option<BoardState>> {
        let project_id = project_id.to_owned();
        Box::pin(async move {
            let nodus = Nodus {
                inner: self.core.upgrade()?,
            };
            let route = nodus.route_project(&project_id)?;
            let snapshot = match route.peek_board().await {
                Ok(snapshot) => snapshot,
                Err(_) => nodus.inner.remotes.last_board(&project_id)?,
            };
            let person = nodus
                .inner
                .store
                .read(|state| state.server_boards.get(&project_id).cloned())
                .unwrap_or_default();
            Some(board_of(snapshot, &person))
        })
    }

    /// SRV-253's upload, as a message's attachments go (CAP-179).
    fn upload(
        &self,
        project_id: &str,
        attachments: Vec<CaptureAttachment>,
    ) -> BoxFuture<'_, Result<Vec<CaptureAttachment>, String>> {
        let project_id = project_id.to_owned();
        Box::pin(async move {
            let nodus = Nodus {
                inner: self.core.upgrade().ok_or_else(gone)?,
            };
            nodus
                .sessions()
                .upload_attachments(&project_id, attachments)
                .await
                .map_err(|err| err.message)
        })
    }

    /// `board:save-note` through the server, its answer waited for (CAP-179).
    fn save_note(&self, project_id: &str, note: BoardNote) -> BoxFuture<'_, Result<(), String>> {
        let project_id = project_id.to_owned();
        Box::pin(async move {
            let nodus = Nodus {
                inner: self.core.upgrade().ok_or_else(gone)?,
            };
            match nodus.route_project(&project_id) {
                Some(route) => route
                    .call::<Value>(Request::BoardSaveNote { project_id, note })
                    .await
                    .map(drop)
                    .map_err(|err| err.message),
                None => {
                    nodus.board().save_note(&project_id, &note).await;
                    Ok(())
                }
            }
        })
    }
}

/// A server board's snapshot as a board here, to find room on (07 CAP-133):
/// what takes room on it, with this person's own viewport and expanded
/// cards (SRV-164).
fn board_of(snapshot: BoardSnapshot, person: &ServerBoardState) -> BoardState {
    let mut board = BoardState {
        archive: snapshot.archive,
        viewport: person.viewport,
        ..BoardState::default()
    };
    for card in snapshot.cards {
        let mut node = card.node;
        node.expanded = (!node.archived && person.expanded.contains(&node.session_id)).then_some(true);
        board.nodes.insert(node.session_id.clone(), node);
    }
    for note in snapshot.notes {
        board.notes.insert(note.id.clone(), note);
    }
    for view in snapshot.views {
        board.views.insert(view.id.clone(), view);
    }
    for shape in snapshot.shapes {
        board.shapes.insert(shape.id.clone(), shape);
    }
    for tile in snapshot.tiles {
        board.tiles.insert(tile.id.clone(), tile);
    }
    for rail in snapshot.rails {
        board.rails.insert(rail.id.clone(), rail);
    }
    for ticket in snapshot.tickets {
        board.tickets.insert(ticket.id.clone(), ticket);
    }
    for doc in snapshot.docs {
        board.docs.insert(doc.id.clone(), doc);
    }
    board
}

/// What capture needs about sessions: the session host, the status machine
/// and the transcripts. None of it touches the `Store`.
struct CoreCaptureSessions(Weak<Inner>);

impl CaptureSessions for CoreCaptureSessions {
    fn is_live(&self, session_id: &str) -> bool {
        self.0.upgrade().is_some_and(|core| core.host.is_live(session_id))
    }

    fn status(&self, session_id: &str) -> SessionStatus {
        self.0
            .upgrade()
            .map_or(SessionStatus::Done, |core| core.status.status(session_id))
    }

    fn meta(&self, repo_path: &str, session_id: &str) -> Option<SessionMeta> {
        let core = self.0.upgrade()?;
        core.board
            .transcripts()
            .session(repo_path, session_id)
            .map(|found| found.meta)
    }

    /// CAP-178, CAP-150: the board's last snapshot, each card with its
    /// status as the server's events last had it. Unlinking the project
    /// forgets it.
    fn server_board(&self, project_id: &str) -> Option<ServerBoard> {
        let core = self.0.upgrade()?;
        let board = core.remotes.last_board(project_id)?;
        let mut cards = board.cards;
        for card in &mut cards {
            if let Some((status, live)) = core.remotes.kept_status(&card.node.session_id) {
                card.status = status;
                card.live = live;
            }
        }
        Some(ServerBoard {
            cards,
            notes: board.notes,
            views: board.views,
        })
    }

    fn server(&self, record: &ServerRecord) -> Option<ServerInfo> {
        Some(self.0.upgrade()?.remotes.info(record))
    }
}

/// `requireClaude` and `spawnEnv` on the user's environment: the login
/// shell's once it's in, the app's own until then; run by the core's runner.
struct CoreClaude {
    env: watch::Receiver<Option<Arc<Env>>>,
    runner: Arc<dyn Runner>,
}

impl CoreClaude {
    fn env(&self) -> Arc<Env> {
        self.env
            .borrow()
            .clone()
            .unwrap_or_else(|| Arc::new(Env::from_process()))
    }
}

impl ClaudeEnv for CoreClaude {
    fn claude(&self) -> Result<Program, ClaudeNotFound> {
        self.runner.claude(&self.env())
    }

    fn spawn_env(&self) -> nodus_platform::env::EnvMap {
        ClaudeEnv::spawn_env(&*self.env())
    }

    fn runner(&self) -> Arc<dyn Runner> {
        Arc::clone(&self.runner)
    }
}

/// The fire-and-forget commands (`ipcRenderer.send`), kept in order.
enum Fire {
    Hide,
    Resize(f64),
    Blur,
}

/// Capture, as the core holds it.
pub(crate) struct CaptureCore {
    pub(crate) capture: Arc<Capture>,
    system: Arc<OnceLock<CaptureSystem>>,
    sends: mpsc::UnboundedSender<Fire>,
    /// When each server board was last read for the targets (CAP-178).
    peeked: Mutex<HashMap<String, Instant>>,
}

impl CaptureCore {
    /// Capture on the core's domains, with the headless parts until the app
    /// registers its own.
    pub(crate) fn new(
        core: &Weak<Inner>,
        store: &Arc<Store>,
        user_data: PathBuf,
        env: watch::Receiver<Option<Arc<Env>>>,
        runner: Arc<dyn Runner>,
        events: Arc<dyn EventSink>,
        runtime: &tokio::runtime::Handle,
    ) -> Self {
        let system = Arc::new(OnceLock::new());
        let late = Late(Arc::clone(&system));
        let capture = Capture::new(CaptureDeps {
            store: Arc::clone(store),
            user_data,
            handlers: Arc::new(CoreCapture {
                core: core.clone(),
                system: late.clone(),
            }),
            sessions: Arc::new(CoreCaptureSessions(core.clone())),
            panel: Arc::new(late.clone()),
            screen: Arc::new(late.clone()),
            permissions: Arc::new(late.clone()),
            hook: Arc::new(late),
            claude: Arc::new(CoreClaude { env, runner }),
            events,
            runtime: runtime.clone(),
            clock: nodus_board::real_clock(),
        });
        let (sends, mut rx) = mpsc::unbounded_channel();
        let weak = Arc::downgrade(&capture);
        runtime.spawn(async move {
            while let Some(send) = rx.recv().await {
                let Some(capture) = weak.upgrade() else { return };
                match send {
                    Fire::Hide => capture.hide(),
                    Fire::Resize(height) => capture.resize(height),
                    // It waits 50 ms before it decides, on a task of its own.
                    Fire::Blur => drop(tokio::spawn(async move { capture.on_blur().await })),
                }
            }
        });
        Self {
            capture,
            system,
            sends,
            peeked: Mutex::default(),
        }
    }

    /// `boardOpened` (CAP-154), before `board:load` loads it (SESS-071 step 1).
    pub(crate) fn board_opened(&self, project_id: &str) {
        self.capture.board_opened(project_id);
    }

    /// `stopCapture` (CAP-039, PLAT-032 step 1).
    pub(crate) fn stop(&self) {
        self.capture.stop();
    }
}

/// `window.api.capture`.
pub struct CaptureApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl CaptureApi<'_> {
    fn core(&self) -> &CaptureCore {
        &self.nodus.inner.capture
    }

    fn service(&self) -> Arc<Capture> {
        Arc::clone(&self.core().capture)
    }

    /// Runs `work` on the core's runtime and waits for it there.
    async fn run<T: Send + 'static>(&self, fallback: T, work: impl Future<Output = T> + Send + 'static) -> T {
        self.nodus.inner.runtime.spawn(work).await.unwrap_or(fallback)
    }

    /// `registerCapture` (CAP-038, CAP-063): the windowed app's panel,
    /// screen, permissions, key hook and window size, given once. Clears
    /// away captures older than 30 days, matches the double tap to the
    /// setting and the permission, and again on every settings change.
    pub fn register(&self, system: CaptureSystem) {
        if self.core().system.set(system).is_err() {
            return;
        }
        let capture = self.service();
        let weak = Arc::downgrade(&capture);
        // `applySettings` → `syncShortcut`, whatever changed.
        self.nodus.on_settings_applied(Arc::new(move |_| {
            if let Some(capture) = weak.upgrade() {
                capture.sync_shortcut();
            }
        }));
        let _runtime = self.nodus.inner.runtime.enter();
        capture.register();
    }

    /// `capture:ready` (CAP-014): what the panel is up over, while it's up.
    pub async fn ready(&self) -> Option<CaptureContext> {
        let capture = self.service();
        self.run(None, async move { capture.ready() }).await
    }

    /// `capture:targets` (CAP-149). Server boards not read in the last 10 s
    /// are read again meanwhile, so the next ask lists their sessions as
    /// they are (CAP-178).
    pub async fn targets(&self) -> CaptureTargets {
        self.peek_server_boards();
        let capture = self.service();
        let empty = CaptureTargets {
            projects: Vec::new(),
            sessions: Vec::new(),
            recents: Vec::new(),
            default_project_id: None,
        };
        self.run(empty, async move { capture.targets() }).await
    }

    /// CAP-178: each server project's board read from its server, in the
    /// background, at most every 10 s.
    fn peek_server_boards(&self) {
        let inner = &self.nodus.inner;
        let projects: Vec<String> = inner.store.read(|state| {
            state
                .projects
                .iter()
                .filter(|p| p.server.is_some() && p.archived != Some(true))
                .map(|p| p.id.clone())
                .collect()
        });
        let now = Instant::now();
        let due: Vec<String> = {
            let peeked = lock(&self.core().peeked);
            projects
                .into_iter()
                .filter(|id| peeked.get(id).is_none_or(|at| now.duration_since(*at) >= PEEK_EVERY))
                .collect()
        };
        for project_id in due {
            self.peek(project_id);
        }
    }

    /// A server project's board read from its server in the background,
    /// and not again for 10 s; nothing for a local project (CAP-178).
    fn peek(&self, project_id: String) {
        let Some(route) = self.nodus.route_project(&project_id) else {
            return;
        };
        lock(&self.core().peeked).insert(project_id.clone(), Instant::now());
        self.nodus.inner.runtime.spawn(async move {
            if let Err(err) = route.peek_board().await {
                tracing::debug!("[capture] board {project_id} not read: {}", err.message);
            }
        });
    }

    /// `capture:guess` (CAP-067): None when Claude can't say, or a newer
    /// guess replaced it; fails when Claude Code isn't installed.
    pub async fn guess(&self, text: &str, attachments: &[CaptureAttachment]) -> CommandResult<Option<CaptureGuess>> {
        let capture = self.service();
        let text = text.to_owned();
        let attachments = serde_json::to_value(attachments).unwrap_or(Value::Null);
        self.run(Ok(None), async move {
            capture.guess(&text, &attachments).await.map_err(|err| err.to_string())
        })
        .await
        .on("capture:guess")
    }

    /// `capture:guess` from a phone (27 MOB-071…MOB-073): floating
    /// capture's guess on this machine, over the projects the phone sends
    /// from all its machines, with this machine's Claude (on a server,
    /// through its host with an account from the pool, MOB-072). No
    /// project when Claude can't say, and why. Asks run side by side.
    pub async fn guess_for_phone(
        &self,
        text: &str,
        projects: &[GuessProject],
        default_project_id: Option<&str>,
    ) -> ProjectGuess {
        let capture = self.service();
        let (text, projects) = (text.to_owned(), projects.to_vec());
        let default_project_id = default_project_id.map(str::to_owned);
        let failed = ProjectGuess {
            project_id: None,
            why: nodus_capture::guess::NO_GUESS.to_owned(),
        };
        self.run(failed, async move {
            capture
                .guess_for_phone(&text, &projects, default_project_id.as_deref())
                .await
        })
        .await
    }

    /// Where the board bubble's text goes (BUBBLE-023): None when Claude
    /// can't say; fails when Claude Code isn't installed. Asks run side by
    /// side.
    pub async fn route_bubble(&self, text: &str, project: &str) -> CommandResult<Option<BubbleGuess>> {
        let capture = self.service();
        let (text, project) = (text.to_owned(), project.to_owned());
        self.run(Ok(None), async move {
            capture
                .route_bubble(&text, &project)
                .await
                .map_err(|err| err.to_string())
        })
        .await
        .on("bubble:route")
    }

    /// What an ask from the selection bar becomes (ASK-041): None when
    /// Claude can't say; fails when Claude Code isn't installed. `picked`
    /// says what's picked in a few words. Asks run side by side.
    pub async fn pick_ask(
        &self,
        text: &str,
        project: &str,
        picked: &str,
    ) -> CommandResult<Option<nodus_domain::AskPick>> {
        let capture = self.service();
        let (text, project, picked) = (text.to_owned(), project.to_owned(), picked.to_owned());
        self.run(Ok(None), async move {
            capture
                .pick_ask(&text, &project, &picked)
                .await
                .map_err(|err| err.to_string())
        })
        .await
        .on("ask:pick")
    }

    /// `capture:submit` (CAP-125…CAP-131): makes it on the board; the panel
    /// rests with its receipt. Fails with the message the panel shows. A
    /// server board is read again at once, so what was made there resolves
    /// as a recent by the panel's next ask (CAP-150).
    pub async fn submit(&self, submission: &CaptureSubmission) -> CommandResult<CaptureReceipt> {
        let capture = self.service();
        let raw = serde_json::to_value(submission).unwrap_or(Value::Null);
        let made = self
            .run(Err("Nodus is quitting".to_owned()), async move {
                capture.submit(&raw).await.map_err(|err| err.to_string())
            })
            .await
            .on("capture:submit");
        if let Ok(receipt) = &made {
            self.peek(receipt.project_id.clone());
        }
        made
    }

    /// `capture:screenshot` (CAP-058): the panel set aside for a screenshot.
    pub async fn screenshot(&self) -> Screenshot {
        let capture = self.service();
        self.run(Screenshot::None, async move { capture.screenshot().await })
            .await
    }

    /// `capture:allow-screen` (CAP-059).
    pub async fn allow_screen(&self) {
        let capture = self.service();
        self.run((), async move { capture.allow_screen() }).await;
    }

    /// `capture:files(paths)` (CAP-060): dropped files, or with none, the
    /// open dialog.
    pub async fn files(&self, paths: Option<&[String]>) -> Vec<CaptureAttachment> {
        let capture = self.service();
        let paths = paths.map_or(Value::Null, |p| serde_json::to_value(p).unwrap_or(Value::Null));
        self.run(Vec::new(), async move { capture.files(&paths).await }).await
    }

    /// `capture:clipboard` (CAP-054).
    pub async fn clipboard(&self) -> Option<CaptureAttachment> {
        let capture = self.service();
        self.run(None, async move { capture.clipboard() }).await
    }

    /// Spec 16 CHAT-064: files dropped on a session's chat, attached. Its
    /// pictures are read, copied and made small off the core's threads.
    /// For a server's session (`to_server`), what can't be uploaded is left
    /// out: folders, and files over 50 MB (18 SRV-253).
    pub async fn attach_dropped(&self, paths: Vec<String>, to_server: bool) -> Attaching {
        let capture = self.service();
        self.run(Attaching::default(), async move {
            tokio::task::spawn_blocking(move || {
                let came = capture.attach_dropped(&paths);
                if to_server {
                    nodus_capture::screen::for_server(came, nodus_remote::MAX_UPLOAD)
                } else {
                    came
                }
            })
            .await
            .unwrap_or_default()
        })
        .await
    }

    /// Spec 16 CHAT-065: a picture pasted into a session's chat, attached.
    pub async fn attach_pasted(&self, bytes: Vec<u8>) -> Attaching {
        let capture = self.service();
        self.run(Attaching::default(), async move {
            tokio::task::spawn_blocking(move || capture.attach_pasted(&bytes))
                .await
                .unwrap_or_default()
        })
        .await
    }

    /// `capture:hide` (CAP-160), fire and forget.
    pub fn hide(&self) {
        let _ = self.core().sends.send(Fire::Hide);
    }

    /// `capture:resize(height)` (CAP-009), fire and forget.
    pub fn resize(&self, height: f64) {
        let _ = self.core().sends.send(Fire::Resize(height));
    }

    /// The panel lost the keyboard (CAP-012): clicking away puts it away.
    pub fn blurred(&self) {
        let _ = self.core().sends.send(Fire::Blur);
    }

    /// `capture:open(request)` (CAP-145).
    pub async fn open(&self, request: &OpenCardRequest) {
        let capture = self.service();
        let request = serde_json::to_value(request).unwrap_or(Value::Null);
        self.run((), async move { capture.open(&request) }).await;
    }

    /// `capture:settings` (CAP-159).
    pub async fn open_settings(&self) {
        let capture = self.service();
        self.run((), async move { capture.settings() }).await;
    }

    /// `capture:shortcut` (CAP-044).
    pub async fn shortcut(&self) -> CaptureShortcut {
        let capture = self.service();
        self.run(CaptureShortcut::Unavailable, async move { capture.shortcut_state() })
            .await
    }

    /// `capture:allow` (CAP-040).
    pub async fn allow(&self) -> CaptureShortcut {
        let capture = self.service();
        self.run(CaptureShortcut::Unavailable, async move { capture.allow().await })
            .await
    }

    /// `capture:show` (CAP-043) and File › Capture… (CAP-042, PLAT-048):
    /// opens the panel, never toggles.
    pub async fn show(&self) {
        let capture = self.service();
        self.run((), async move { capture.show().await }).await;
    }
}

fn gone() -> String {
    "Nodus is quitting".into()
}

#[cfg(test)]
mod tests {
    use nodus_domain::CaptureKind;

    use super::*;
    use crate::tests::nodus;

    /// A project on a real folder.
    async fn project(nodus: &Nodus, dir: &std::path::Path) -> String {
        let repo = dir.join("repos").join("storefront");
        std::fs::create_dir_all(&repo).unwrap();
        let project = nodus
            .projects()
            .add(Some(repo.to_string_lossy().into_owned()))
            .await
            .unwrap()
            .unwrap();
        project.id
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lists_targets_and_puts_a_note_up() {
        let (dir, nodus) = nodus();
        let id = project(&nodus, dir.path()).await;
        let targets = nodus.capture().targets().await;
        assert_eq!(targets.projects.len(), 1);
        assert_eq!(targets.default_project_id.as_deref(), Some(id.as_str()));
        let mut events = nodus.subscribe();
        let receipt = nodus
            .capture()
            .submit(&CaptureSubmission {
                text: "  Remember to ask Sam about the coupon limits  ".into(),
                kind: CaptureKind::Note,
                project_id: id.clone(),
                session_id: None,
                attachments: Vec::new(),
            })
            .await
            .unwrap();
        assert_eq!(receipt.kind, CaptureKind::Note);
        assert_eq!(receipt.title, "Remember to ask Sam about the coupon limits");
        assert!(receipt.note_id.is_some());
        // CAP-130: an open board reloads.
        assert_eq!(
            events.recv().await.unwrap(),
            Event::BoardChanged { project_id: id.clone() }
        );
        // CAP-155: remembered for the recents.
        let targets = nodus.capture().targets().await;
        assert_eq!(targets.recents.len(), 1);
        assert_eq!(targets.recents[0].kind, CaptureKind::Note);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fails_with_the_words_the_panel_shows() {
        let (_dir, nodus) = nodus();
        let err = nodus
            .capture()
            .submit(&CaptureSubmission {
                text: "Fix it".into(),
                kind: CaptureKind::Session,
                project_id: "gone".into(),
                session_id: None,
                attachments: Vec::new(),
            })
            .await
            .unwrap_err();
        assert_eq!(err.message(), "Unknown project gone");
        assert_eq!(err.channel, "capture:submit");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn has_no_panel_and_no_guess_without_projects_when_headless() {
        let (_dir, nodus) = nodus();
        // CAP-068: no projects, no claude run.
        assert_eq!(nodus.capture().guess("Fix the coupon field", &[]).await, Ok(None));
        nodus.capture().show().await;
        // CAP-014: nothing is up.
        assert_eq!(nodus.capture().ready().await, None);
        // CAP-032: a headless Nodus isn't trusted with Accessibility.
        assert_eq!(nodus.capture().shortcut().await, CaptureShortcut::NeedsPermission);
        nodus
            .settings()
            .update_json(serde_json::json!({ "capture": false }))
            .await;
        assert_eq!(nodus.capture().shortcut().await, CaptureShortcut::Off);
        // Nothing to take, nothing picked.
        assert_eq!(nodus.capture().clipboard().await, None);
        assert_eq!(nodus.capture().files(None).await, Vec::new());
        assert!(matches!(nodus.capture().screenshot().await, Screenshot::None));
        nodus.capture().hide();
        nodus.capture().resize(400.0);
    }

    /// A key hook that counts how often it starts and stops.
    #[derive(Clone, Default)]
    struct CountingHook(Arc<Mutex<(u32, u32)>>);

    impl CountingHook {
        fn counts(&self) -> (u32, u32) {
            *self.0.lock().unwrap()
        }
    }

    struct Running(Arc<Mutex<(u32, u32)>>);

    impl KeyHook for CountingHook {
        fn start(&self, _sink: HookSink) -> Result<Box<dyn RunningHook>, String> {
            self.0.lock().unwrap().0 += 1;
            Ok(Box::new(Running(Arc::clone(&self.0))))
        }
    }

    impl RunningHook for Running {
        fn stop(self: Box<Self>) -> Result<(), String> {
            self.0.lock().unwrap().1 += 1;
            Ok(())
        }
    }

    /// Accessibility granted.
    struct Trusted;

    impl Permissions for Trusted {
        fn accessibility_trusted(&self) -> bool {
            true
        }

        fn request_accessibility(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { false })
        }

        fn open_screen_capture_settings(&self) {}
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn follows_the_setting_with_the_key_hook_and_stops_it_on_quit() {
        let (_dir, nodus) = nodus();
        let hook = CountingHook::default();
        // CAP-038: registering matches the hook to the setting (on by default).
        nodus.capture().register(CaptureSystem {
            hook: Arc::new(hook.clone()),
            permissions: Arc::new(Trusted),
            ..CaptureSystem::headless()
        });
        assert_eq!(hook.counts(), (1, 0));
        assert_eq!(nodus.capture().shortcut().await, CaptureShortcut::Ready);
        // CAP-037, CAP-038: every settings change syncs it.
        nodus
            .settings()
            .update_json(serde_json::json!({ "capture": false }))
            .await;
        assert_eq!(hook.counts(), (1, 1));
        assert_eq!(nodus.capture().shortcut().await, CaptureShortcut::Off);
        nodus
            .settings()
            .update_json(serde_json::json!({ "capture": true }))
            .await;
        assert_eq!(hook.counts(), (2, 1));
        // A change elsewhere leaves a running hook alone.
        nodus
            .settings()
            .update_json(serde_json::json!({ "notify": false }))
            .await;
        assert_eq!(hook.counts(), (2, 1));
        // CAP-039, PLAT-032 step 1: quitting stops it.
        nodus.shutdown();
        assert_eq!(hook.counts(), (2, 2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn hears_which_board_opened_before_it_loads() {
        let (dir, nodus) = nodus();
        let first = project(&nodus, dir.path()).await;
        let other = dir.path().join("repos").join("docs-site");
        std::fs::create_dir_all(&other).unwrap();
        let second = nodus
            .projects()
            .add(Some(other.to_string_lossy().into_owned()))
            .await
            .unwrap()
            .unwrap()
            .id;
        // CAP-151, CAP-154: with nothing captured yet, the board opened last
        // is where a capture goes.
        nodus.board().load(&first).await.unwrap();
        assert_eq!(
            nodus.capture().targets().await.default_project_id.as_deref(),
            Some(first.as_str())
        );
        nodus.board().load(&second).await.unwrap();
        assert_eq!(
            nodus.capture().targets().await.default_project_id.as_deref(),
            Some(second.as_str())
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn describes_dropped_files() {
        let (dir, nodus) = nodus();
        let file = dir.path().join("coupon-spec.pdf");
        std::fs::write(&file, vec![0u8; 2048]).unwrap();
        let path = file.to_string_lossy().into_owned();
        let files = nodus
            .capture()
            .files(Some(&[path.clone(), "relative.txt".into()]))
            .await;
        assert_eq!(
            files,
            vec![CaptureAttachment::File(nodus_domain::FileAttachment {
                path,
                name: "coupon-spec.pdf".into(),
                size: 2048,
            })]
        );
    }
}
