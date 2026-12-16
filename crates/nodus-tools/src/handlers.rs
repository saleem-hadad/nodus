//! What the tools do, on the store and the board: ipc.ts's
//! `configureBoardTools({…})` handlers (TOOL-026 to TOOL-040).

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use nodus_board::archive::{archive_node, drop_node, is_empty};
use nodus_board::cards::session_list_items;
use nodus_board::docs::{DocCard, DocError, NOT_ON_SERVERS, PutDoc};
use nodus_board::drawing::{Button, Change};
use nodus_board::frames::{At, grow_frame, place_by_tool, tool_at};
use nodus_board::geometry::Size;
use nodus_board::notes::{self, AwayAuthor, NotePatch};
use nodus_board::{Board, BoardSessions, Clock, Effects, find_action, to_card};
use nodus_domain::{
    ActionDraft, BoardDoc, CreatedBy, DocBy, DocFace, Event, EventSink, Project, SessionCard, SessionKind,
    SessionStatus, js,
};
use nodus_store::{BoardState, Store};
use serde_json::{Value, json};

use crate::drawing::{self, Picture};
use crate::look::{self, Look};
use crate::server::{BoardToolHandlers, BoxFuture, ToolError};
use crate::{change, frames};

/// The biggest picture a session can put up, and that look_at_board reads.
const MAX_PICTURE_BYTES: u64 = 25 << 20;

/// What `create_project` answers on a server (SRV-146).
pub const SERVER_PROJECTS: &str =
    "Projects on a Nodus server come from GitHub: ask a member to add the repository with Add from GitHub";

/// Adds a project for a folder (`addProject`, 01 and 08), which nodus-core
/// has: the folder's real path must be a folder (`Folder not found: <folder>`,
/// `Not a folder: <real>`); a folder that is already a project gives that
/// project back, un-archived; a new one gets an id, its name (or the folder's)
/// and the least used colour. `true` when the project is new.
pub trait ProjectAdder: Send + Sync {
    fn add_project(&self, folder: &Path, name: Option<&str>) -> Result<(Project, bool), String>;
}

/// The view tools, which nodus-core passes on to nodus-views' `Views`
/// (`listViewsForTool`, `getViewForTool`, `createViewFromTool`,
/// `updateViewFromTool`). Errors are the messages Claude reads.
pub trait ViewTools: Send + Sync {
    fn list_views(&self, project_id: &str, self_id: &str) -> Result<Value, String>;
    fn get_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<Value, String>;
    fn create_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, String>>;
    fn update_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, String>>;
    /// TOOL-126: deletes a view as its menu's Delete does
    /// (`views:remove`, VIEW-117), putting it aside for ⌘Z (VIEW-181).
    fn remove_view(&self, _project_id: &str, _view_id: &str) -> Result<(), String> {
        Err("Views can’t be deleted here".into())
    }
}

/// The board tools' handlers on the app's store and boards.
/// What the board coordinator's tools ask of nodus-core (COORD-033,
/// COORD-034): starting a session inside it, and messaging a member.
pub trait CoordinatorTools: Send + Sync {
    fn start_session<'a>(
        &'a self,
        coordinator: &'a str,
        title: &'a str,
        prompt: &'a str,
    ) -> BoxFuture<'a, Result<Value, String>>;
    fn message_session<'a>(
        &'a self,
        coordinator: &'a str,
        session_id: &'a str,
        text: &'a str,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

/// What `create_session` asks of nodus-core (TOOL-117): a session that the
/// session `by` starts on its board, as the coordinator's sessions start
/// (COORD-033), with the core's launcher. It answers what the tool answers.
pub trait SessionStarter: Send + Sync {
    fn start_session<'a>(
        &'a self,
        project_id: &'a str,
        by: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, String>>;
}

/// TOOL-117: what `create_session` answers where nothing starts sessions.
pub const NO_SESSIONS_STARTED: &str = "Sessions can’t start other sessions here";

/// What `create_button` asks of nodus-core (31 BTN-050): Claude's draft of
/// a button from what it should do, in the project's folder, as
/// `actions:draft` drafts one; and the button saved as `actions:save` saves
/// one from the board's field, with its place asked for (`tileAt`). Errors
/// are the messages Claude reads.
pub trait ButtonMaker: Send + Sync {
    fn draft<'a>(&'a self, project_id: &'a str, description: &'a str) -> BoxFuture<'a, Result<ActionDraft, String>>;
    fn save<'a>(&'a self, project_id: &'a str, raw: &'a Value) -> BoxFuture<'a, Result<(), String>>;
}

/// BTN-050: what `create_button` answers where nothing makes buttons.
pub const NO_BUTTONS: &str = "Buttons can’t be made here";

/// BTN-050: a button's run doesn't make buttons.
pub const RUNS_MAKE_NO_BUTTONS: &str = "A button’s run can’t make buttons";

/// What the rail tools ask of nodus-core (RAIL-053): a step of the board's
/// rails once tickets were put on one or taken off, so the ready ones start
/// at once; a rail's brain's tools (RAIL-134), which step it too, and
/// deliver a retry; and `mark_ticket_done` (RAIL-171), which waits for the
/// step under way as `Mark done` does, and delivers what its arrows send.
pub trait RailTools: Send + Sync {
    fn tickets_changed(&self, project_id: &str);
    fn brain_tool<'a>(&'a self, brain: &'a str, tool: &'a str, args: &'a Value)
    -> BoxFuture<'a, Result<Value, String>>;
    /// RAIL-171: `mark_ticket_done`, under the rails' step, what its
    /// arrows send Claude cards delivered; it answers what the tool does.
    fn mark_done<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, String>>;
    /// RAIL-151: a rail `create_rail` made gets its brain, as `Give it a
    /// brain` gives one (RAIL-120); why it couldn't start, when it can't.
    fn give_brain<'a>(&'a self, project_id: &'a str, rail_id: &'a str) -> BoxFuture<'a, Result<(), String>>;
}

/// What the doc tools ask of nodus-core, which follows docs' files on disk
/// (DOC-050, DOC-053): to follow a new card's file, to read a file a session
/// just wrote and tell the window it was that session's change, and what
/// each doc's file says, for list_board (DOC-134).
pub trait DocTools: Send + Sync {
    /// The board's docs changed: their files are followed as it has them.
    fn follow(&self, project_id: &str);
    /// A doc's file was just written by session `by` (DOC-130).
    fn written(&self, project_id: &str, doc_id: &str, by: &str);
    /// Each doc's face as its file was last read, by doc id.
    fn faces(&self, project_id: &str) -> HashMap<String, DocFace>;
    /// TOOL-126: doc cards a session took off the board, as `docs:remove`
    /// takes them (DOC-027): their Claudes stop, and the files left are
    /// followed.
    fn removed(&self, _project_id: &str, _gone: &[BoardDoc]) {}
}

/// DOC-131: the longest markdown `create_doc` writes, in UTF-16 units.
const MAX_MARKDOWN: usize = 1_000_000;

pub struct StoreHandlers {
    store: Arc<Store>,
    board: Arc<Board>,
    sessions: Arc<dyn BoardSessions>,
    events: Arc<dyn EventSink>,
    projects: Arc<dyn ProjectAdder>,
    views: Arc<dyn ViewTools>,
    coordinators: Option<Arc<dyn CoordinatorTools>>,
    starter: Option<Arc<dyn SessionStarter>>,
    rails: Option<Arc<dyn RailTools>>,
    docs: Option<Arc<dyn DocTools>>,
    buttons: Option<Arc<dyn ButtonMaker>>,
    clock: Clock,
    home: Option<PathBuf>,
    on_server: bool,
    pictures: Vec<PathBuf>,
}

/// What the handlers work with. `board` must be on the same `store`.
pub struct StoreHandlersConfig {
    pub store: Arc<Store>,
    pub board: Arc<Board>,
    pub sessions: Arc<dyn BoardSessions>,
    pub events: Arc<dyn EventSink>,
    pub projects: Arc<dyn ProjectAdder>,
    pub views: Arc<dyn ViewTools>,
    /// The coordinator's tools' work (spec 22); none where there are no
    /// coordinators.
    pub coordinators: Option<Arc<dyn CoordinatorTools>>,
    /// What starts the sessions sessions start (TOOL-117); none where
    /// nothing does.
    pub starter: Option<Arc<dyn SessionStarter>>,
    /// What steps a board's rails (spec 23); none where nothing does.
    pub rails: Option<Arc<dyn RailTools>>,
    /// What follows docs' files (spec 24); none where nothing does.
    pub docs: Option<Arc<dyn DocTools>>,
    /// What drafts and saves the buttons sessions make (BTN-050); none
    /// where nothing does.
    pub buttons: Option<Arc<dyn ButtonMaker>>,
    /// `Date.now()`, for when a session is archived.
    pub clock: Clock,
    /// `os.homedir()`, for a project path that starts with `~`.
    pub home: Option<PathBuf>,
    /// On a Nodus server, where these handlers run as the server's own user
    /// and every request comes from a session that may be steered by what it
    /// read (SRV-146).
    pub on_server: bool,
    /// The folders a board's pictures are in, by name: the first is where
    /// new ones go (`board-images`), the rest are only read from (a
    /// server's uploads, SRV-163).
    pub pictures: Vec<PathBuf>,
}

impl StoreHandlers {
    pub fn new(config: StoreHandlersConfig) -> Self {
        Self {
            store: config.store,
            board: config.board,
            sessions: config.sessions,
            events: config.events,
            projects: config.projects,
            views: config.views,
            coordinators: config.coordinators,
            starter: config.starter,
            rails: config.rails,
            docs: config.docs,
            buttons: config.buttons,
            clock: config.clock,
            home: config.home,
            on_server: config.on_server,
            pictures: config.pictures,
        }
    }

    /// A picture's bytes, by the name a picture shape holds: a plain file
    /// in one of the pictures folders, never a link to one elsewhere.
    fn picture(&self, name: &str) -> Option<Vec<u8>> {
        if !nodus_board::shapes::image_name_ok(name) {
            return None;
        }
        self.pictures.iter().find_map(|dir| {
            let path = dir.join(name);
            let meta = std::fs::symlink_metadata(&path).ok()?;
            (meta.is_file() && meta.len() <= MAX_PICTURE_BYTES).then(|| std::fs::read(&path).ok())?
        })
    }

    /// TOOL-112: the picture files draw_on_board's shapes name, each checked
    /// and copied into the board's pictures under a new name, by the
    /// shape's place in the list.
    fn copy_pictures(&self, args: &Value) -> Result<HashMap<usize, Picture>, ToolError> {
        let mut copied = HashMap::new();
        let Some(Value::Array(shapes)) = args.get("shapes") else {
            return Ok(copied);
        };
        let wanted: Vec<(usize, &Value)> = shapes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.get("kind").and_then(Value::as_str) == Some("image"))
            .collect();
        if wanted.is_empty() {
            return Ok(copied);
        }
        // A session on a server runs as another user, in a folder of its
        // own, so a path it names isn't one this side should read.
        if self.on_server {
            return Err("Pictures can’t be put up from a file on a Nodus server’s board yet".into());
        }
        let Some(dir) = self.pictures.first() else {
            return Err("This board has nowhere to keep pictures".into());
        };
        let mut written: Vec<PathBuf> = Vec::new();
        let result = (|| {
            for (i, shape) in wanted {
                let at = format!("shapes[{i}]");
                let Some(path) = trimmed(shape.get("path")) else {
                    return Err(format!("{at}: a picture needs path, its file’s absolute path"));
                };
                let file = expand_home(path, self.home.as_deref());
                if !is_absolute(&file) {
                    return Err(format!("{at}: path must be absolute"));
                }
                let meta = std::fs::metadata(&file).map_err(|_| format!("{at}: there’s no file at “{file}”"))?;
                if !meta.is_file() {
                    return Err(format!("{at}: “{file}” isn’t a file"));
                }
                if meta.len() > MAX_PICTURE_BYTES {
                    return Err(format!(
                        "{at}: “{file}” is {} MB; a picture can be at most {} MB",
                        meta.len().div_ceil(1 << 20),
                        MAX_PICTURE_BYTES >> 20
                    ));
                }
                let bytes = std::fs::read(&file).map_err(|err| format!("{at}: {}", fs_message(&err, "open", &file)))?;
                let Some(ext) = nodus_board::pictures::picture_kind(&bytes) else {
                    return Err(format!("{at}: “{file}” isn’t a PNG, JPEG, GIF or WebP picture"));
                };
                let size = nodus_board::pictures::picture_size(&bytes);
                let name = format!("{}.{ext}", nodus_board::shapes::new_id());
                std::fs::create_dir_all(dir)
                    .and_then(|()| std::fs::write(dir.join(&name), &bytes))
                    .map_err(|err| {
                        format!(
                            "{at}: {}",
                            fs_message(&err, "open", &dir.join(&name).display().to_string())
                        )
                    })?;
                written.push(dir.join(&name));
                copied.insert(i, Picture { name, size });
            }
            Ok(())
        })();
        if let Err(err) = result {
            self.drop_pictures(&written);
            return Err(err.into());
        }
        Ok(copied)
    }

    /// Pictures copied in for a drawing that didn't go up.
    fn drop_pictures(&self, files: &[PathBuf]) {
        for file in files {
            let _ = std::fs::remove_file(file);
        }
    }

    fn project(&self, project_id: &str) -> Result<Project, ToolError> {
        self.store
            .read(|state| state.project(project_id).cloned())
            .map_err(ToolError::of)
    }

    fn board_changed(&self, project_id: &str) {
        self.events.emit(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
    }

    /// BOARD-196: `f`, a board tool changing the board `project_id` for the
    /// session `self_id`, and what it changed there told to the window
    /// (`ev:board-tool-change`), which lights it up and takes it back with
    /// the rest of the session's turn (BOARD-197).
    fn recorded<T>(
        &self,
        project_id: &str,
        self_id: &str,
        f: impl FnOnce() -> Result<T, ToolError>,
    ) -> Result<T, ToolError> {
        let board = || {
            self.store
                .read(|state| state.board(project_id).cloned().unwrap_or_default())
        };
        let before = board();
        let out = f()?;
        let change = Change::between_states(&before, &board());
        if !change.is_empty() {
            self.events.emit(Event::BoardToolChange {
                project_id: project_id.to_owned(),
                session_id: self_id.to_owned(),
                change: serde_json::to_value(&change).unwrap_or_default(),
            });
        }
        Ok(out)
    }

    /// DOC-005 as a session's doc tools take it: the path as the board keeps
    /// it, and where the file is.
    fn session_doc_path(&self, project_id: &str, self_id: &str, given: &str) -> Result<(String, PathBuf), ToolError> {
        let path = self
            .board
            .session_doc_path(project_id, self_id, given)
            .map_err(ToolError::of)?;
        let folder = self.board.doc_folder(project_id).map_err(ToolError::of)?;
        let abs = folder.join(&path);
        Ok((path, abs))
    }

    /// DOC-130, DOC-132: tells of a session's doc. A new card's file is
    /// followed and the board drawn again; a card that was there is shown
    /// and flashed, and its file, when the session just wrote it, read as
    /// that session's change (DOC-053).
    fn doc_put(&self, project_id: &str, self_id: &str, put: &PutDoc, wrote: bool) -> Value {
        match put.card {
            DocCard::New => {
                if let Some(docs) = &self.docs {
                    docs.follow(project_id);
                }
                self.board_changed(project_id);
            }
            DocCard::Existing => {
                if let Some(docs) = self.docs.as_ref().filter(|_| wrote) {
                    docs.written(project_id, &put.doc.id, self_id);
                }
                self.events.emit(Event::DocShown {
                    project_id: project_id.to_owned(),
                    doc_id: put.doc.id.clone(),
                });
            }
        }
        json!({ "doc_id": put.doc.id, "path": put.doc.path, "card": put.card.as_str() })
    }
}

/// Why a file couldn't be written, in a few words.
fn why(err: &io::Error) -> String {
    match err.kind() {
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        io::ErrorKind::ReadOnlyFilesystem => "the disk is read-only".into(),
        io::ErrorKind::StorageFull => "the disk is full".into(),
        io::ErrorKind::IsADirectory => "it’s a folder".into(),
        io::ErrorKind::NotADirectory => "part of its path is a file, not a folder".into(),
        _ => err.to_string(),
    }
}

/// `typeof s === 'string' && s` after `trim()`.
fn trimmed(value: Option<&Value>) -> Option<&str> {
    value.and_then(Value::as_str).map(js::trim).filter(|s| !s.is_empty())
}

/// VIEW-176: a view tool given the view's `tickets`.
fn gives_tickets(args: &Value) -> bool {
    args.get("tickets").is_some_and(|t| !t.is_null())
}

/// The id of the project `reference` names: its id, or else its name, any
/// case, archived projects included, when exactly one has it (TOOL-028).
pub fn find_project(projects: &[Project], reference: Option<&Value>) -> Result<String, ToolError> {
    let Some(asked) = trimmed(reference) else {
        return Err("project must be a project’s id or name, from list_projects".into());
    };
    if let Some(project) = projects.iter().find(|p| p.id == asked) {
        return Ok(project.id.clone());
    }
    let lower = asked.to_lowercase();
    let named: Vec<&Project> = projects.iter().filter(|p| p.name.to_lowercase() == lower).collect();
    match named.as_slice() {
        [one] => Ok(one.id.clone()),
        [] => Err(format!("There’s no project called “{asked}”; list_projects lists them").into()),
        _ => Err(format!("More than one project is called “{asked}”; use its id from list_projects").into()),
    }
}

/// `folder.replace(/^~(?=$|[\\/])/, os.homedir())` (TOOL-034).
pub fn expand_home(folder: &str, home: Option<&Path>) -> String {
    let Some(rest) = folder.strip_prefix('~') else {
        return folder.to_owned();
    };
    match home {
        Some(home) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", home.display()),
        _ => folder.to_owned(),
    }
}

/// Node's `path.isAbsolute` on this platform: a leading separator, or on
/// Windows a drive letter and one.
pub fn is_absolute(path: &str) -> bool {
    if cfg!(windows) {
        let bytes = path.as_bytes();
        let sep = |b: u8| b == b'/' || b == b'\\';
        bytes.first().is_some_and(|&b| sep(b))
            || (bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && sep(bytes[2]))
    } else {
        path.starts_with('/')
    }
}

/// `EACCES: permission denied, mkdir '<path>'`, as Node words it.
fn fs_message(err: &io::Error, syscall: &str, path: &str) -> String {
    let named = match err.kind() {
        io::ErrorKind::NotFound => Some(("ENOENT", "no such file or directory")),
        io::ErrorKind::PermissionDenied => Some(("EACCES", "permission denied")),
        io::ErrorKind::AlreadyExists => Some(("EEXIST", "file already exists")),
        io::ErrorKind::NotADirectory => Some(("ENOTDIR", "not a directory")),
        io::ErrorKind::ReadOnlyFilesystem => Some(("EROFS", "read-only file system")),
        _ => None,
    };
    match named {
        Some((code, description)) => format!("{code}: {description}, {syscall} '{path}'"),
        None => err.to_string(),
    }
}

impl BoardToolHandlers for StoreHandlers {
    fn project_for_session(&self, session_id: &str) -> Option<String> {
        self.store
            .read(|state| state.project_id_for_session(session_id).map(str::to_owned))
    }

    fn is_run(&self, session_id: &str) -> bool {
        self.store.read(|state| {
            state
                .project_id_for_session(session_id)
                .and_then(|p| state.board(p)?.nodes.get(session_id))
                .is_some_and(|n| n.run_of.as_deref().is_some_and(|r| !r.is_empty()))
        })
    }

    fn is_goal(&self, session_id: &str) -> bool {
        self.board.goal_of_session(session_id).is_some()
    }

    fn goal_tool(&self, self_id: &str, finish: bool, args: &Value) -> Result<Value, ToolError> {
        self.board.goal_tool(self_id, finish, args).map_err(ToolError::from)
    }

    fn is_coordinator(&self, session_id: &str) -> bool {
        self.board.coordinator_of_session(session_id).is_some()
    }

    fn is_ticket_session(&self, session_id: &str) -> bool {
        self.board.is_ticket_session(session_id)
    }

    /// RAIL-131, RAIL-168: on a server's board as on a Mac's (SRV-226).
    fn list_rails(&self, project_id: &str) -> Result<Value, ToolError> {
        Ok(self.board.list_rails(project_id))
    }

    /// RAIL-132, TICKET-016
    fn add_tickets(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        let added = self.board.add_tickets_from(project_id, self_id, args)?;
        if let Some(rails) = &self.rails {
            rails.tickets_changed(project_id);
        }
        Ok(added)
    }

    /// RAIL-150: as `Delete ticket` does, so the rail steps on.
    fn delete_ticket(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        let deleted = self.board.delete_ticket_from(project_id, self_id, args)?;
        if let Some(rails) = &self.rails {
            rails.tickets_changed(project_id);
        }
        Ok(deleted)
    }

    /// RAIL-171: as `Mark done` does, with the call's report. Where nothing
    /// steps the rails, the board does it alone, and its arrows' messages
    /// to Claude cards go nowhere.
    fn mark_ticket_done<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            match &self.rails {
                Some(rails) => rails
                    .mark_done(project_id, self_id, args)
                    .await
                    .map_err(ToolError::from),
                None => Ok(self.board.mark_ticket_done_from(project_id, self_id, args)?.answer),
            }
        })
    }

    /// RAIL-133
    fn finish_ticket(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        Ok(self.board.finish_ticket_from(self_id, args)?)
    }

    /// DOC-130, DOC-131: writes the file, not committed, then puts its card
    /// up beside the caller's, or shows the card it has.
    fn create_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        if self.on_server {
            return Err(NOT_ON_SERVERS.into());
        }
        let Some(given) = trimmed(args.get("path")) else {
            return Err("path is required: a markdown file in this project, such as docs/work/billing/spec.md".into());
        };
        let (path, abs) = self.session_doc_path(project_id, self_id, given)?;
        let Some(markdown) = args.get("markdown").and_then(Value::as_str) else {
            return Err("markdown is required".into());
        };
        if js::utf16_len(markdown) > MAX_MARKDOWN {
            return Err("markdown is too long: at most 1,000,000 characters".into());
        }
        if abs.exists() && args.get("replace") != Some(&Value::Bool(true)) {
            return Err(format!(
                "{path} already exists. Pass replace: true to write it anew, or use open_doc to put it on the board as it is"
            )
            .into());
        }
        // Nothing is written for a card that couldn't go up.
        let docs = self.board.docs(project_id);
        if docs.len() >= BoardDoc::MAX && !docs.iter().any(|d| d.path == path) {
            return Err(DocError::TooMany.to_string().into());
        }
        let text = if markdown.ends_with('\n') {
            markdown.to_owned()
        } else {
            format!("{markdown}\n")
        };
        abs.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&abs, text))
            .map_err(|err| ToolError(format!("Couldn’t write {path}: {}", why(&err))))?;
        let put = self
            .board
            .put_session_doc(project_id, &path, self_id)
            .map_err(ToolError::of)?;
        Ok(self.doc_put(project_id, self_id, &put, true))
    }

    /// DOC-132: an existing file's card, beside the caller's, or the card
    /// it has.
    fn open_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        if self.on_server {
            return Err(NOT_ON_SERVERS.into());
        }
        let Some(given) = trimmed(args.get("path")) else {
            return Err("path is required".into());
        };
        let (path, abs) = self.session_doc_path(project_id, self_id, given)?;
        if !abs.is_file() {
            return Err(format!("There’s no file {path} in this project").into());
        }
        let put = self
            .board
            .put_session_doc(project_id, &path, self_id)
            .map_err(ToolError::of)?;
        Ok(self.doc_put(project_id, self_id, &put, false))
    }

    fn is_rail_brain(&self, session_id: &str) -> bool {
        self.board.is_rail_brain(session_id)
    }

    /// RAIL-134
    fn brain_tool<'a>(
        &'a self,
        self_id: &'a str,
        tool: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            match &self.rails {
                Some(rails) => rails.brain_tool(self_id, tool, args).await.map_err(ToolError::from),
                _ => Err(nodus_board::rails::brain::only_for_brain(tool).into()),
            }
        })
    }

    /// DOC-115: docs aren't on a server's board (DOC-006).
    fn is_doc_claude(&self, session_id: &str) -> bool {
        !self.on_server && self.board.doc_of_claude(session_id).is_some()
    }

    /// DOC-115: a reply from the doc's Claude in one of its threads, as
    /// `docs:reply` adds the user's.
    fn reply_to_comment(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        let Some((project_id, doc)) = self.board.doc_of_claude(self_id).filter(|_| !self.on_server) else {
            return Err(crate::server::ONLY_FOR_DOC_CLAUDE.into());
        };
        let comment_id = args
            .get("comment_id")
            .and_then(Value::as_str)
            .map(js::trim)
            .unwrap_or_default();
        let no_comment = || ToolError(format!("There’s no comment {comment_id} on this doc"));
        if doc.comment(comment_id).is_none() {
            return Err(no_comment());
        }
        let text = args.get("text").and_then(Value::as_str).unwrap_or_default();
        match self
            .board
            .reply_to_comment(&project_id, &doc.id, comment_id, DocBy::Claude, text)
        {
            Ok(_) => {
                self.board_changed(&project_id);
                Ok(serde_json::json!({ "ok": true }))
            }
            Err(nodus_board::BoardError::Doc(DocError::CommentGone)) => Err(no_comment()),
            Err(err) => Err(ToolError::of(err)),
        }
    }

    /// COORD-033
    fn start_session<'a>(&'a self, self_id: &'a str, args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let Some(coordinators) = &self.coordinators else {
                return Err("Coordinators aren’t here".into());
            };
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
            coordinators
                .start_session(self_id, text("title"), text("prompt"))
                .await
                .map_err(ToolError::from)
        })
    }

    /// COORD-034
    fn message_session<'a>(&'a self, self_id: &'a str, args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let Some(coordinators) = &self.coordinators else {
                return Err("Coordinators aren’t here".into());
            };
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
            coordinators
                .message_session(self_id, text("session_id"), text("text"))
                .await
                .map_err(ToolError::from)
        })
    }

    /// TOOL-033. Server projects aren't this app's to write on: their
    /// boards are on their servers (SRV-160).
    fn list_projects(&self, own: &str) -> Result<Value, ToolError> {
        Ok(self.store.read(|state| {
            Value::Array(
                state
                    .projects
                    .iter()
                    .filter(|p| p.server.is_none())
                    .map(|p| {
                        let mut item = json!({ "id": p.id, "name": p.name, "folder": p.repo_path });
                        if p.archived == Some(true) {
                            item["archived"] = Value::Bool(true);
                        }
                        if p.id == own {
                            item["thisSessionsBoard"] = Value::Bool(true);
                        }
                        item
                    })
                    .collect(),
            )
        }))
    }

    /// TOOL-034
    fn create_project(&self, folder: Option<&Value>, name: Option<&Value>) -> Result<Value, ToolError> {
        // SRV-146: on a server this runs as `nodus`, which mustn't make
        // folders where a session says. Its projects come from GitHub.
        if self.on_server {
            return Err(SERVER_PROJECTS.into());
        }
        let Some(folder) = trimmed(folder) else {
            return Err("path is required".into());
        };
        let target = expand_home(folder, self.home.as_deref());
        if !is_absolute(&target) {
            return Err("path must be absolute".into());
        }
        let made_folder = !Path::new(&target).exists();
        if made_folder {
            std::fs::create_dir_all(&target).map_err(|err| ToolError(fs_message(&err, "mkdir", &target)))?;
        }
        let (project, added) = self
            .projects
            .add_project(Path::new(&target), name.and_then(Value::as_str))
            .map_err(ToolError)?;
        self.events.emit(Event::ProjectsChanged);
        let mut out = json!({ "projectId": project.id, "name": project.name, "folder": project.repo_path });
        if made_folder {
            out["madeFolder"] = Value::Bool(true);
        }
        if !added {
            out["alreadyAProject"] = Value::Bool(true);
        }
        Ok(out)
    }

    fn find_project(&self, reference: Option<&Value>) -> Result<String, ToolError> {
        self.store.read(|state| {
            let local: Vec<Project> = state.projects.iter().filter(|p| p.server.is_none()).cloned().collect();
            find_project(&local, reference)
        })
    }

    /// TOOL-035; COORD-032 for the board's coordinator. Sessions working
    /// for a rail aren't listed (RAIL-140).
    fn list_sessions(&self, project_id: &str, self_id: &str, include_archived: bool) -> Result<Value, ToolError> {
        let items = self
            .board
            .session_list(project_id, Some(self_id), include_archived)
            .map_err(ToolError::of)?;
        let nodes = self
            .store
            .read(|state| state.board(project_id).map(|b| b.nodes.clone()))
            .unwrap_or_default();
        let items: Vec<_> = items
            .into_iter()
            .filter(|i| {
                nodes
                    .get(&i.id)
                    .is_none_or(|n| n.rail().is_none() && n.doc_of().is_none() && !n.answer_bubble())
            })
            .collect();
        let mut value = serde_json::to_value(items).map_err(ToolError::of)?;
        if self.board.coordinator_of_session(self_id).is_some() {
            for item in value.as_array_mut().into_iter().flatten() {
                let Some(node) = item.get("id").and_then(Value::as_str).and_then(|id| nodes.get(id)) else {
                    continue;
                };
                item["member"] = json!(nodus_board::coordinator::is_member(node, self_id));
                if node.inside() {
                    item["inside"] = json!(true);
                }
                let prs = node.prs();
                if !prs.is_empty() {
                    item["pullRequests"] = json!(prs);
                }
            }
        }
        Ok(value)
    }

    /// TOOL-036
    fn archive_sessions(
        &self,
        project_id: &str,
        self_id: &str,
        session_ids: &[String],
        force: bool,
    ) -> Result<Value, ToolError> {
        let project = self.project(project_id)?;
        let transcripts = self.board.transcripts();
        let now = (self.clock)();
        let mut effects = Effects::default();
        let (archived, removed, skipped) = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let mut archived = Vec::new();
            let mut removed = Vec::new();
            let mut skipped = Vec::new();
            for id in session_ids {
                // Ids come from Claude: only the board's own nodes count.
                let node = board.nodes.get(id).cloned();
                let status = self.sessions.status(id);
                let reason = match &node {
                    None => Some("not on the board"),
                    Some(_) if id == self_id => Some("it is the session running this action"),
                    Some(n) if n.view_of.as_deref().is_some_and(|v| !v.is_empty()) => {
                        Some("it is a view’s brain, which goes with its view")
                    }
                    // DOC-083
                    Some(n) if n.doc_of().is_some() => Some("it is a doc’s Claude, which goes with its doc"),
                    Some(n) if n.kind == Some(SessionKind::Terminal) => Some("terminals can’t be archived"),
                    Some(n) if n.archived => Some("already archived"),
                    Some(_) if status != SessionStatus::Done && !force => Some(if status == SessionStatus::Waiting {
                        "it is waiting for the user"
                    } else {
                        "it is working"
                    }),
                    Some(_) => None,
                };
                if let Some(reason) = reason {
                    skipped.push(json!({ "id": id, "reason": reason }));
                    continue;
                }
                let node = node.expect("a node that wasn't skipped");
                // Nothing was said in it, so there is nothing to keep. Its
                // transcript is in its own folder (SESS-211), and one that
                // couldn't be read isn't taken for empty (SESS-091).
                let folder = node.worktree().map_or_else(|| project.repo_path.clone(), |w| w.path);
                if let Ok(found) = transcripts.try_session(&folder, id)
                    && is_empty(&node, found.map(|f| f.meta).as_ref())
                {
                    drop_node(board, id, &mut effects);
                    removed.push(id.clone());
                    continue;
                }
                archive_node(board, id, now, &mut effects);
                archived.push(id.clone());
            }
            (archived, removed, skipped)
        });
        for id in &effects.stop {
            self.sessions.stop(id);
        }
        for id in &effects.stop_and_forget {
            self.sessions.stop_and_forget(id);
        }
        if !archived.is_empty() || !removed.is_empty() {
            self.board_changed(project_id);
        }
        Ok(json!({ "archived": archived, "removed": removed, "skipped": skipped }))
    }

    /// TOOL-037; the session is archived at its next `done` by the board
    /// (`Board::archive_if_asked`, TOOL-038).
    fn archive_self(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        let node = self
            .store
            .read(|state| state.board(project_id).and_then(|b| b.nodes.get(self_id).cloned()));
        let Some(node) = node else {
            return Err("This session is no longer on the board".into());
        };
        if node.kind == Some(SessionKind::Terminal) {
            return Err("Terminals can’t be archived".into());
        }
        if node.archived {
            return Err("This session is already archived".into());
        }
        if node.view_of.as_deref().is_some_and(|v| !v.is_empty()) {
            return Err("A view’s brain stays with its view; deleting the view stops it".into());
        }
        // DOC-083
        if node.doc_of().is_some() {
            return Err("A doc’s Claude stays with its doc; removing the doc stops it".into());
        }
        // A run leaves the board when it finishes, with nothing to archive.
        if node.run_of.as_deref().is_some_and(|r| !r.is_empty()) {
            return Err("An action run leaves the board by itself when its turn ends".into());
        }
        self.board.archive_when_done(self_id);
        Ok(json!({ "archiving": "This session moves to the archive when this turn ends." }))
    }

    /// TOOL-032
    fn list_notes(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        Ok(self.store.read(|state| match state.board(project_id) {
            Some(board) => notes::list_notes(board, self_id),
            None => Value::Array(Vec::new()),
        }))
    }

    /// TOOL-029
    fn create_note(&self, project_id: &str, self_id: &str, note: &NotePatch) -> Result<Value, ToolError> {
        self.recorded(project_id, self_id, || {
            // Written from another project's board, where its card isn't, it says where it came from.
            let own = self.project_for_session(self_id);
            let away = match own {
                Some(own) if own != project_id => Some(AwayAuthor {
                    title: self.board.session_title(&own, self_id).map_err(ToolError::of)?,
                    project: own,
                }),
                _ => None,
            };
            let now = (self.clock)();
            let created = self
                .store
                .update(|state| {
                    // SRV-183: on a server, the note is the session's starter's.
                    let starter = state.session_starter(self_id).map(str::to_owned);
                    let board = state.board_mut(project_id);
                    let created = notes::create_note(board, self_id, note, away.as_ref(), now)?;
                    if let Some(note) = board.notes.get_mut(&created.id).filter(|_| starter.is_some()) {
                        note.set_created_by(starter.as_deref());
                    }
                    Ok::<_, notes::NoteError>(created)
                })
                .map_err(ToolError::of)?;
            self.board_changed(project_id);
            Ok(json!({ "noteId": created.id }))
        })
    }

    /// TOOL-031
    fn update_note(
        &self,
        project_id: &str,
        self_id: &str,
        note_id: &str,
        patch: &NotePatch,
    ) -> Result<Value, ToolError> {
        self.recorded(project_id, self_id, || {
            self.store
                .update(|state| notes::update_note(state.board_mut(project_id), note_id, patch))
                .map_err(ToolError::of)?;
            self.board_changed(project_id);
            Ok(json!({ "noteId": note_id }))
        })
    }

    fn list_views(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        self.views.list_views(project_id, self_id).map_err(ToolError)
    }

    fn get_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<Value, ToolError> {
        self.views.get_view(project_id, self_id, view_id).map_err(ToolError)
    }

    fn create_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            // VIEW-176, SRV-233: a server board's views hold no tickets yet.
            if self.on_server && gives_tickets(args) {
                return Err(nodus_board::rails::NOT_ON_SERVERS.into());
            }
            self.views
                .create_view(project_id, self_id, args)
                .await
                .map_err(ToolError)
        })
    }

    fn update_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            if self.on_server && gives_tickets(args) {
                return Err(nodus_board::rails::NOT_ON_SERVERS.into());
            }
            self.views
                .update_view(project_id, self_id, args)
                .await
                .map_err(ToolError)
        })
    }

    /// TOOL-102
    fn list_board(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        let project = self.project(project_id)?;
        // Read before the state is held: titles come from the transcripts,
        // and docs' from their files (DOC-134).
        let disk = self.board.scan_board(&project);
        let docs = match &self.docs {
            Some(docs) if !self.on_server => docs.faces(project_id),
            _ => HashMap::new(),
        };
        Ok(self.store.read(|state| {
            let empty = BoardState::default();
            let board = state.board(project_id).unwrap_or(&empty);
            let cards: Vec<SessionCard> = notes::active_cards(board)
                .map(|n| to_card(n, disk.get(&n.session_id), self.sessions.as_ref()))
                .collect();
            let items = session_list_items(&cards, &[], None, false);
            let actions = project.actions.as_deref().unwrap_or_default();
            drawing::list_board(board, self_id, &items, &docs, actions)
        }))
    }

    /// TOOL-111
    fn look_at_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Look, ToolError> {
        let project = self.project(project_id)?;
        let disk = self.board.scan_board(&project);
        // A copy of the board, so it's drawn without holding the store.
        let (board, items) = self.store.read(|state| {
            let board = state.board(project_id).cloned().unwrap_or_default();
            let cards: Vec<SessionCard> = notes::active_cards(&board)
                .map(|n| to_card(n, disk.get(&n.session_id), self.sessions.as_ref()))
                .collect();
            let items = session_list_items(&cards, &[], None, false);
            (board, items)
        });
        look::look(&board, self_id, &items, args, &|name| self.picture(name)).map_err(ToolError)
    }

    /// TOOL-103 to TOOL-106, TOOL-112, TOOL-113
    fn draw_on_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.project(project_id)?;
        let pictures = self.copy_pictures(args)?;
        self.recorded(project_id, self_id, || {
            let now = (self.clock)();
            let drawn = self.store.update(|state| {
                // SRV-183: on a server, what it draws is the session's starter's.
                let starter = state.session_starter(self_id).map(str::to_owned);
                drawing::draw(
                    state.board_mut(project_id),
                    self_id,
                    starter.as_deref(),
                    args,
                    now,
                    &pictures,
                )
            });
            let drawn = match drawn {
                Ok(drawn) => drawn,
                Err(err) => {
                    let files: Vec<PathBuf> = match self.pictures.first() {
                        Some(dir) => pictures.values().map(|p| dir.join(&p.name)).collect(),
                        None => Vec::new(),
                    };
                    self.drop_pictures(&files);
                    return Err(err.into());
                }
            };
            self.board_changed(project_id);
            Ok(drawn)
        })
    }

    /// TOOL-107, TOOL-108
    fn update_drawing(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.project(project_id)?;
        let now = (self.clock)();
        self.recorded(project_id, self_id, || {
            let updated = self
                .store
                .update(|state| drawing::update(state.board_mut(project_id), self_id, args, now))?;
            self.board_changed(project_id);
            Ok(updated)
        })
    }

    /// TOOL-109
    fn erase_from_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.project(project_id)?;
        self.recorded(project_id, self_id, || {
            let erased = self
                .store
                .update(|state| drawing::erase(state.board_mut(project_id), args))?;
            if erased["erased"].as_array().is_some_and(|e| !e.is_empty()) {
                self.board_changed(project_id);
            }
            Ok(erased)
        })
    }

    /// FRAME-041
    fn create_frame(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.project(project_id)?;
        let now = (self.clock)();
        self.recorded(project_id, self_id, || {
            let made = self
                .store
                .update(|state| frames::create(state.board_mut(project_id), self_id, args, now))?;
            self.board_changed(project_id);
            Ok(made)
        })
    }

    /// TOOL-122 to TOOL-126: what's on the board changed as the call says,
    /// all of it or none. Archived cards' sessions stop, removed docs'
    /// Claudes stop, and deleted views go as their menu's Delete takes them.
    fn change_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.project(project_id)?;
        let now = (self.clock)();
        self.recorded(project_id, self_id, || {
            let status = |id: &str| self.sessions.status(id);
            let changed = self.store.update(|state| {
                // SRV-183: on a server, what it adds is the session's starter's.
                let starter = state.session_starter(self_id).map(str::to_owned);
                change::change(
                    state.board_mut(project_id),
                    self_id,
                    starter.as_deref(),
                    args,
                    &status,
                    now,
                )
            })?;
            for id in &changed.stop {
                self.sessions.stop(id);
            }
            if let Some(docs) = self.docs.as_ref().filter(|_| !changed.docs.is_empty()) {
                docs.removed(project_id, &changed.docs);
            }
            let mut answer = changed.answer;
            let mut kept = Vec::new();
            for id in &changed.views {
                if let Err(why) = self.views.remove_view(project_id, id) {
                    kept.push(json!({ "id": id, "reason": why }));
                }
            }
            if !kept.is_empty() {
                if let Some(deleted) = answer.get_mut("deleted").and_then(Value::as_array_mut) {
                    deleted.retain(|id| !kept.iter().any(|k| k["id"] == *id));
                }
                answer["not_deleted"] = json!(kept);
            }
            self.board_changed(project_id);
            Ok(answer)
        })
    }

    /// RAIL-151: a rail made as New › Rail makes one, with its arrows.
    /// Asked for a brain, it gets one as `Give it a brain` gives it
    /// (RAIL-120); one that can't start leaves it simple, and says why.
    fn create_rail<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let made = self.board.create_rail_from(project_id, self_id, args)?;
            let mut answer = made.answer;
            if made.brain {
                let started = match &self.rails {
                    Some(rails) => rails.give_brain(project_id, &made.rail_id).await,
                    None => Err("Couldn’t start its brain: rails don’t run here".into()),
                };
                match started {
                    Ok(()) => answer["mode"] = json!("brain"),
                    Err(why) => {
                        let why = why.trim_end_matches('.');
                        answer["brain"] = json!(format!(
                            "{why}. It’s a simple rail; the user can give it a brain from its menu."
                        ));
                    }
                }
            }
            Ok(answer)
        })
    }

    /// TOOL-117: another Claude session, started by this one, beside its
    /// card. On a Nodus server, whose sessions its members start, only the
    /// board's coordinator may (SRV-243, COORD-064).
    fn create_session<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            let may = !self.on_server
                || self
                    .board
                    .coordinator_of_session(self_id)
                    .is_some_and(|(board, _)| board == project_id);
            match &self.starter {
                Some(starter) if may => starter
                    .start_session(project_id, self_id, args)
                    .await
                    .map_err(ToolError::from),
                _ => Err(NO_SESSIONS_STARTED.into()),
            }
        })
    }

    /// RAIL-152: one ticket, on the rail the call names, which then steps
    /// so it starts at once when it can (RAIL-053); or loose on the board,
    /// where it waits for its ▶ (TICKET-032).
    fn create_ticket(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        let made = self.board.create_ticket_from(project_id, self_id, args)?;
        if let Some(rails) = &self.rails {
            rails.tickets_changed(project_id);
        }
        Ok(made)
    }

    /// BTN-050: a button drafted from what the call says it does, and saved
    /// as one made on the spot is (BTN-032): near `at`'s point, in its
    /// frame's first free slot, or beside the caller's card. What's given
    /// is checked before Claude drafts it. Making it goes to the window as
    /// the session's change, which ⌘Z takes back with its turn (BOARD-196).
    fn create_button<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move {
            if self.is_run(self_id) {
                return Err(RUNS_MAKE_NO_BUTTONS.into());
            }
            let Some(buttons) = &self.buttons else {
                return Err(NO_BUTTONS.into());
            };
            let description = match args.get("description") {
                None | Some(Value::Null) => "",
                Some(Value::String(text)) => js::trim(text),
                Some(_) => return Err("description must be a string".into()),
            };
            if description.is_empty() {
                return Err("description is required: what pressing the button does, in a sentence".into());
            }
            self.project(project_id)?;
            let board = || {
                self.store
                    .read(|state| state.board(project_id).cloned().unwrap_or_default())
            };
            let at = tool_at(&board(), args)?;
            let drafted = buttons
                .draft(project_id, description)
                .await
                .map_err(|why| ToolError(format!("Claude couldn’t draft it: {why}")))?;
            let id = nodus_board::shapes::new_id();
            let now = (self.clock)();
            let no_prompt = || ToolError::from("Claude couldn’t draft it: it has no prompt");
            let mut raw = nodus_actions::dialog::spot_button(&id, description, drafted, now).ok_or_else(no_prompt)?;
            // Sized by its name as it's saved (BTN-006).
            let name = nodus_actions::normalize_action(&raw, None, now)
                .map_err(|_| no_prompt())?
                .name;
            let (w, h) = nodus_domain::pill_size(&name, None);
            // Placed on the board as it is once the draft is back.
            let before = board();
            let (spot, grows) = place_by_tool(&before, self_id, at.as_ref(), Size { w, h }, "a button")?;
            raw["tileAt"] = json!({ "x": spot.x, "y": spot.y });
            buttons.save(project_id, &raw).await.map_err(ToolError)?;
            // Where it was placed, even where the save's own search for a
            // free spot (SCHED-048) would have moved it.
            self.board.move_tile(project_id, &id, spot.x, spot.y);
            if let Some((frame, grown)) = &grows {
                self.store
                    .update(|state| grow_frame(state.board_mut(project_id), frame, *grown));
            }
            let after = board();
            let project = self.project(project_id)?;
            let (Some(action), Some(tile)) = (find_action(&project, &id), after.tiles.get(&id)) else {
                return Err("The button was saved, but it isn’t on the board".into());
            };
            let mut change = Change::between_states(&before, &after);
            change.button(
                None,
                Some(Button {
                    action: action.clone(),
                    tile: tile.clone(),
                }),
            );
            self.events.emit(Event::BoardToolChange {
                project_id: project_id.to_owned(),
                session_id: self_id.to_owned(),
                change: serde_json::to_value(&change).unwrap_or_default(),
            });
            self.board_changed(project_id);
            let mut answer = json!({ "id": action.id, "name": action.name, "prompt": action.prompt });
            if let Some(schedule) = &action.schedule {
                answer["schedule"] = json!(nodus_actions::schedule::describe(schedule));
            }
            drawing::put_box(&mut answer, tile.rect());
            if let Some(At::Frame(frame)) = at {
                answer["frame"] = json!(frame);
            }
            Ok(answer)
        })
    }
}
