//! A session's screen on the phone (27 MOB-144…MOB-149, MOB-190): its
//! terminal's output goes into a terminal with no screen of its own, at the
//! session's own size, and comes out as the dialog Claude shows there, its
//! options and the keys that pick each one.
//!
//! The phone opens the session as it is, with no size (`session:open`,
//! MOB-075): the terminal keeps the size it has, the machine says that size
//! first (`ev:pty-size`, SRV-144) and every change of it after, and the
//! phone's typing never resizes it. Claude's dialogs are read by
//! `nodus-terminal`'s [`read_dialog`], the rule the Mac's chat docks its
//! terminal by (CHAT-033).
//!
//! The machine sends the size, then the open's answer with the replay, then
//! what's new; the answer and the events reach the phone by different ways,
//! so output that comes while the open is under way is held, and goes in
//! after the replay, as the Mac's terminals do for a server's card. The
//! [`Machine`] hands a session's output to its screen, and never to Swift.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use nodus_domain::{Event, OpenSessionResult, SessionKind};
use nodus_remote::{CallError, DISCONNECTED, Remote};
use nodus_terminal::dialog::{ESC, RETURN};
use nodus_terminal::{Dialog, Platform, Terminal, read_dialog, screen_text};
use nodus_wire::Request;

use crate::machine::{Machine, MachineError};

/// The size a screen has until the machine says the session's: the size a
/// session starts at without one (`nodus-sessions`' 120 × 36).
const FIRST_SIZE: (usize, usize) = (120, 36);

/// The dialog on a session's screen, read for Swift (MOB-144).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScreenDialog {
    /// What it asks: its lines as the screen shows them, without the
    /// dialog's margin, with a blank line between paragraphs. Without
    /// options, the screen's last lines (MOB-148).
    pub question: Vec<String>,
    /// Its options, top to bottom; none when none could be read (MOB-148).
    pub options: Vec<ScreenOption>,
    /// Its foot, such as `Esc to cancel · Tab to amend`; `""` for none.
    pub foot: String,
    /// It says `Esc to cancel`, so it has `Cancel` (MOB-146); a dialog with
    /// no options read always has it, as `Esc` (MOB-148).
    pub cancels: bool,
}

/// One of a dialog's options.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScreenOption {
    /// Its words, without its number.
    pub label: String,
    /// What shows under it: the rest of a long label, or what it means.
    pub detail: String,
    /// Its number, where the dialog numbers its options.
    pub number: Option<u32>,
    /// `❯` is at it: Return picks it.
    pub picked: bool,
    /// The keys that pick it: its number, or ↓ or ↑ to it and Return
    /// (MOB-146).
    pub keys: String,
}

/// The screen as text, for `Show terminal` (MOB-147).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ScreenLines {
    /// The session's own size.
    pub cols: u32,
    pub rows: u32,
    /// A line per row, blank cells as spaces, without the spaces at the end.
    pub lines: Vec<String>,
}

/// What a [`Screen`] tells the app, from the Rust runtime's threads, in
/// the order it happened.
#[uniffi::export(foreign)]
pub trait ScreenListener: Send + Sync {
    /// The dialog on the screen changed: one came, it changed, or it went
    /// (`None`), as MOB-149 follows it.
    fn dialog(&self, dialog: Option<ScreenDialog>);
}

/// One session's screen on one machine, open until it's closed or dropped.
#[derive(uniffi::Object)]
pub struct Screen {
    shared: Arc<Shared>,
    machine: Weak<Machine>,
}

/// What a screen's machine hands its events to.
pub(crate) struct Shared {
    remote: Arc<Remote>,
    project_id: String,
    session_id: String,
    listener: Arc<dyn ScreenListener>,
    /// Held while the listener is told, so it hears each change in order.
    telling: Mutex<()>,
    state: Mutex<State>,
}

struct State {
    terminal: Terminal,
    /// The open under way, by its number; events wait in `held` meanwhile.
    opening: Option<u64>,
    opens: u64,
    held: Vec<Event>,
    /// The open's replay, until output after it goes in: a size the
    /// machine sent before its answer can still reach the screen after it,
    /// and the replay then goes in again at that size.
    replay: Option<String>,
    /// The session ran when it was last opened, and hasn't exited since.
    live: bool,
    /// What the listener was last told.
    told: Option<ScreenDialog>,
    closed: bool,
}

/// The screens open on a machine, by session.
pub(crate) type Screens = Arc<Mutex<HashMap<String, Weak<Shared>>>>;

#[uniffi::export]
impl Screen {
    /// Opens the screen of `session_id` in `project_id` on `machine`, as
    /// it is (MOB-075), and tells `listener` each change of its dialog. It
    /// opens again whenever the machine connects again, and when a session
    /// that wasn't running starts.
    #[uniffi::constructor]
    pub fn open(
        machine: &Arc<Machine>,
        project_id: String,
        session_id: String,
        listener: Arc<dyn ScreenListener>,
    ) -> Arc<Self> {
        let shared = Arc::new(Shared {
            remote: machine.remote(),
            project_id,
            session_id: session_id.clone(),
            listener,
            telling: Mutex::new(()),
            state: Mutex::new(State {
                terminal: Terminal::new(SessionKind::Claude, Platform::Mac, FIRST_SIZE.0, FIRST_SIZE.1),
                opening: None,
                opens: 0,
                held: Vec::new(),
                replay: None,
                live: false,
                told: None,
                closed: false,
            }),
        });
        lock(&machine.screens()).insert(session_id, Arc::downgrade(&shared));
        shared.open();
        Arc::new(Self {
            shared,
            machine: Arc::downgrade(machine),
        })
    }

    /// The dialog on the screen now, if one shows.
    pub fn dialog(&self) -> Option<ScreenDialog> {
        self.shared.state().read()
    }

    /// The screen as text, at the session's own size (MOB-147).
    pub fn lines(&self) -> ScreenLines {
        let state = self.shared.state();
        let terminal = &state.terminal;
        ScreenLines {
            cols: terminal.cols() as u32,
            rows: terminal.rows() as u32,
            lines: screen_text(terminal)
                .lines()
                .map(|line| line.trim_end().to_owned())
                .collect(),
        }
    }

    /// Picks the option with this label in the dialog as it is now, with
    /// its keys (MOB-146), and gives the keys sent: `""` when no dialog
    /// shows that option any more, so nothing was sent.
    pub async fn pick(&self, label: String) -> Result<String, MachineError> {
        let keys = self
            .shared
            .state()
            .read()
            .and_then(|dialog| dialog.options.into_iter().find(|option| option.label == label))
            .map(|option| option.keys)
            .unwrap_or_default();
        self.shared.send(keys).await
    }

    /// Esc, while a dialog that takes it shows (MOB-146, MOB-148); the keys
    /// sent, or `""`.
    pub async fn cancel(&self) -> Result<String, MachineError> {
        let cancels = self.shared.state().read().is_some_and(|dialog| dialog.cancels);
        self.shared
            .send(if cancels { ESC.to_owned() } else { String::new() })
            .await
    }

    /// Return, while a dialog with no options read shows (MOB-148); the
    /// keys sent, or `""`.
    pub async fn confirm(&self) -> Result<String, MachineError> {
        let bare = self
            .shared
            .state()
            .read()
            .is_some_and(|dialog| dialog.options.is_empty());
        self.shared
            .send(if bare { RETURN.to_owned() } else { String::new() })
            .await
    }

    /// Stops: no more of the session's output comes (`session:close`), and
    /// the listener hears nothing more.
    pub fn close(&self) {
        let shared = &self.shared;
        {
            let mut state = shared.state();
            if state.closed {
                return;
            }
            state.closed = true;
        }
        shared.remote.send(&Request::SessionClose {
            session_id: shared.session_id.clone(),
        });
        if let Some(machine) = self.machine.upgrade() {
            let screens = machine.screens();
            let mut screens = lock(&screens);
            if screens
                .get(&shared.session_id)
                .is_some_and(|kept| std::ptr::eq(kept.as_ptr(), Arc::as_ptr(shared)))
            {
                screens.remove(&shared.session_id);
            }
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// `session:open` as it is: the answer, and what came meanwhile, go
    /// into a fresh terminal.
    pub(crate) fn open(self: &Arc<Self>) {
        let number = {
            let mut state = self.state();
            if state.closed {
                return;
            }
            state.opens += 1;
            state.opening = Some(state.opens);
            state.held.clear();
            state.opens
        };
        let request = Request::SessionOpen {
            project_id: self.project_id.clone(),
            session_id: self.session_id.clone(),
            cols: None,
            rows: None,
        };
        let shared = Arc::clone(self);
        crate::runtime().spawn(async move {
            let answer = shared.remote.call_as::<OpenSessionResult>(&request).await;
            shared.opened(number, answer);
        });
    }

    fn opened(&self, number: u64, answer: Result<OpenSessionResult, CallError>) {
        let _telling = lock(&self.telling);
        let told = {
            let mut state = self.state();
            if state.closed || state.opening != Some(number) {
                return;
            }
            state.opening = None;
            let held = std::mem::take(&mut state.held);
            // It failed: the machine isn't connected, and it's opened again
            // when it is.
            let Ok(opened) = answer else {
                return;
            };
            // The size comes before the answer, and what's new after it.
            state.replay = None;
            let (cols, rows) = (state.terminal.cols(), state.terminal.rows());
            state.terminal = Terminal::new(SessionKind::Claude, Platform::Mac, cols, rows);
            let first_output = held
                .iter()
                .position(|event| matches!(event, Event::PtyData { .. }))
                .unwrap_or(held.len());
            let (sizes, after) = held.split_at(first_output);
            for event in sizes {
                state.apply(event);
            }
            state.terminal.feed(&opened.replay);
            state.replay = Some(opened.replay);
            state.live = opened.live;
            for event in after {
                state.apply(event);
            }
            state.tell()
        };
        self.tell(told);
    }

    /// One of the machine's events about this session.
    pub(crate) fn event(self: &Arc<Self>, event: Event) {
        let _telling = lock(&self.telling);
        let mut open_again = false;
        let told = {
            let mut state = self.state();
            if state.closed {
                return;
            }
            if state.opening.is_some() {
                if matches!(event, Event::PtyData { .. } | Event::PtySize { .. }) {
                    state.held.push(event);
                }
                return;
            }
            match &event {
                // A session that wasn't running started: open it again, for
                // its size and all it has said.
                Event::Status { live: true, .. } if !state.live => {
                    open_again = true;
                    None
                }
                Event::Status { .. } => None,
                Event::PtyExit { .. } => {
                    state.live = false;
                    state.tell()
                }
                event => {
                    state.apply(event);
                    state.tell()
                }
            }
        };
        if open_again {
            self.open();
        }
        self.tell(told);
    }

    /// Writes keys to the session, which it has open (MOB-077): `""` sends
    /// nothing.
    async fn send(&self, keys: String) -> Result<String, MachineError> {
        if keys.is_empty() {
            return Ok(keys);
        }
        let request = Request::SessionWrite {
            session_id: self.session_id.clone(),
            data: keys.clone(),
        };
        let remote = Arc::clone(&self.remote);
        match crate::runtime().spawn(async move { remote.call(&request).await }).await {
            Ok(Ok(_)) => Ok(keys),
            Ok(Err(err)) => Err(err.into()),
            Err(_) => Err(MachineError::Call {
                channel: "session:write".to_owned(),
                message: DISCONNECTED.to_owned(),
            }),
        }
    }

    /// Tells the listener a change, outside the state's lock.
    fn tell(&self, told: Option<Option<ScreenDialog>>) {
        if let Some(dialog) = told {
            self.listener.dialog(dialog);
        }
    }
}

impl State {
    fn apply(&mut self, event: &Event) {
        match event {
            Event::PtyData { data, .. } => {
                // What the terminal answers goes nowhere: the session's own
                // terminal, on its machine, answers.
                self.terminal.feed(data);
                self.replay = None;
            }
            Event::PtySize { cols, rows, .. } => {
                let (cols, rows) = (*cols as usize, *rows as usize);
                match &self.replay {
                    // The replay was made at this size: it goes in again.
                    Some(replay) => {
                        self.terminal = Terminal::new(SessionKind::Claude, Platform::Mac, cols, rows);
                        self.terminal.feed(replay);
                    }
                    None => {
                        self.terminal.resize(cols, rows);
                    }
                }
            }
            _ => {}
        }
    }

    /// The dialog on the screen: none while the session isn't running.
    fn read(&self) -> Option<ScreenDialog> {
        if !self.live {
            return None;
        }
        let dialog = read_dialog(&screen_text(&self.terminal))?;
        Some(ScreenDialog::of(&dialog, self.terminal.modes().application_cursor))
    }

    /// What to tell the listener, when the dialog changed. A frame the
    /// session is still drawing (mode 2026, TERM-082) is read once it ends.
    fn tell(&mut self) -> Option<Option<ScreenDialog>> {
        if self.live && self.terminal.modes().synchronized_output {
            return None;
        }
        let dialog = self.read();
        if dialog == self.told {
            return None;
        }
        self.told = dialog.clone();
        Some(dialog)
    }
}

impl ScreenDialog {
    fn of(dialog: &Dialog, application_cursor: bool) -> Self {
        Self {
            question: dialog.question.clone(),
            options: dialog
                .options
                .iter()
                .enumerate()
                .map(|(index, option)| ScreenOption {
                    label: option.label.clone(),
                    detail: option.detail.clone(),
                    number: option.number,
                    picked: option.picked,
                    keys: dialog.keys(index, application_cursor),
                })
                .collect(),
            foot: dialog.foot.clone().unwrap_or_default(),
            cancels: dialog.cancels || dialog.options.is_empty(),
        }
    }
}

/// Hands a machine's event to the screen it's for, if one is open, and
/// says whether it was a screen's alone: a session's output and size never
/// go to Swift.
pub(crate) fn hand(screens: &Screens, event: &Event) -> bool {
    let (session_id, screens_only) = match event {
        Event::PtyData { session_id, .. } | Event::PtySize { session_id, .. } => (session_id, true),
        Event::PtyExit { session_id, .. } | Event::Status { session_id, .. } => (session_id, false),
        _ => return false,
    };
    let screen = lock(screens).get(session_id).and_then(Weak::upgrade);
    if let Some(screen) = screen {
        screen.event(event.clone());
    }
    screens_only
}

/// Opens every screen on a machine again, once it has connected again: the
/// machine forgot what the last connection had open.
pub(crate) fn reconnected(screens: &Screens) {
    let open: Vec<_> = lock(screens).values().filter_map(Weak::upgrade).collect();
    for screen in open {
        screen.open();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
