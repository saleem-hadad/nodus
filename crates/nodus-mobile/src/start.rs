//! One line to start something (27 MOB-164): a session on the project's
//! machine, made as floating capture makes one on a server project (07
//! CAP-126, CAP-179), with the wire's own calls. The board is read, the
//! card goes where capture would put it, Claude starts on the words in auto
//! mode, and the words are stuck on the card as a yellow note.

use std::time::{SystemTime, UNIX_EPOCH};

use nodus_board::geometry::{EXPANDED_W, NEW_CARD_H, Size};
use nodus_board::spot::{DEFAULT_WINDOW, board_of, spot_on_board};
use nodus_domain::js;
use nodus_domain::{BoardNote, BoardSnapshot, CreateSessionOptions, FolderColor, SessionCard};
use nodus_remote::{CallError, DISCONNECTED, Remote};
use nodus_wire::Request;

use crate::machine::{Machine, MachineError};

/// How much of the line a session takes, in UTF-16 units (CAP-125).
const MAX_TEXT_CHARS: usize = 20_000;
/// What an empty line says (CAP-125).
pub const NO_TEXT: &str = "Type something first";

#[uniffi::export]
impl Machine {
    /// Starts a session in `project_id` on this machine with `text` as its
    /// first prompt (MOB-164), and gives the new session's id. It fails
    /// with the machine's own words, or `Type something first` for an empty
    /// line, and then nothing was made (MOB-165). A note the machine
    /// doesn't keep is let go: the session stands, as capture's does.
    pub async fn start(&self, project_id: String, text: String) -> Result<String, MachineError> {
        let remote = self.remote();
        let started = crate::runtime()
            .spawn(async move { start(&remote, &project_id, &text, now()).await })
            .await;
        match started {
            Ok(started) => started.map_err(MachineError::from),
            Err(_) => Err(CallError::new("session:create", DISCONNECTED).into()),
        }
    }
}

/// [`Machine::start`] on a connection, at `now` (ms since 1970).
pub(crate) async fn start(remote: &Remote, project_id: &str, text: &str, now: f64) -> Result<String, CallError> {
    let text = js::slice_utf16(text, 0, MAX_TEXT_CHARS);
    let text = js::trim(&text).to_owned();
    if text.is_empty() {
        return Err(CallError::new("session:create", NO_TEXT));
    }
    let project_id = project_id.to_owned();
    let board: BoardSnapshot = remote
        .call_as(&Request::BoardLoad {
            project_id: project_id.clone(),
        })
        .await?;
    // CAP-126: a new expanded card's size, where capture would put it.
    let size = Size {
        w: EXPANDED_W,
        h: NEW_CARD_H,
    };
    let at = spot_on_board(&board_of(board), size, DEFAULT_WINDOW);
    let opts = CreateSessionOptions {
        x: at.x,
        y: at.y,
        kind: None,
        name: None,
        initial_prompt: Some(text.clone()),
        parents: None,
        action_id: None,
        expanded: Some(true),
        auto_mode: Some(true),
        from_view: None,
        model: None,
        effort: None,
        fork: None,
    };
    let card: SessionCard = remote
        .call_as(&Request::SessionCreate {
            project_id: project_id.clone(),
            opts,
        })
        .await?;
    let session_id = card.node.session_id;
    let note = BoardNote {
        id: uuid::Uuid::new_v4().to_string(),
        text,
        color: FolderColor::Yellow,
        x: at.x,
        y: at.y,
        w: None,
        h: None,
        session_id: Some(session_id.clone()),
        from: None,
        from_project: None,
        from_title: None,
        created_at: now,
        extra: Default::default(),
    };
    // The session is made, so a note that isn't kept doesn't undo it.
    let _ = remote.call(&Request::BoardSaveNote { project_id, note }).await;
    Ok(session_id)
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_millis() as f64)
}
