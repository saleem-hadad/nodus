//! Sessions that sessions start (TOOL-117, added after 1.0.41): what
//! `create_session` does on a board. Any session can start another Claude
//! session there, an ordinary card beside its own, on the path the
//! coordinator's sessions start on (COORD-033). The card keeps who started
//! it (`startedBy`), which it shows, and which keeps sessions from starting
//! each other in a loop: one started by a session may start a few more, and
//! those none.

use nodus_domain::js::{self, slice_utf16, trim};
use nodus_domain::{BoardGoal, BoardNode, CreateSessionOptions, Rect, SessionModel};
use nodus_store::BoardState;
use serde_json::{Value, json};

use crate::BoardError;
use crate::board::Board;
use crate::coordinator::TITLE_MAX;
use crate::create::Launcher;
use crate::frames::{At, grow_frame, slot_in_frame, tool_at};
use crate::geometry::{CARD_SIZE, Point, dock_rect, find_free_spot};
use crate::notes::obstacles;
use crate::shapes::place_beside_session;

/// TOOL-117: how many sessions a session another session started may start
/// itself. One started by such a session starts none.
pub const STARTS_MAX: usize = 2;

const MODEL: &str = "model must be fable, opus, sonnet or haiku";

/// TOOL-117: how many starts stand between a session and one the user
/// started: 0 for the user's own (and the coordinator's), 1 for one a
/// session started, 2 for one that one started. A starter no longer on the
/// board ends the count.
pub fn generation(board: &BoardState, session_id: &str) -> usize {
    let mut count = 0;
    let mut at = board.nodes.get(session_id);
    while let Some(by) = at.and_then(BoardNode::started_by) {
        count += 1;
        if count > STARTS_MAX {
            break;
        }
        at = board.nodes.get(&by);
    }
    count
}

/// TOOL-117: why the session `by` can't start another session, when it
/// can't. The user's own sessions start as many as they're asked to; one a
/// session started starts at most [`STARTS_MAX`] (archived ones count); one
/// that such a session started, none.
pub fn may_start(board: &BoardState, by: &str) -> Result<(), String> {
    const ELSE: &str = "Do the work yourself, or tell the user it needs another session.";
    match generation(board, by) {
        0 => Ok(()),
        1 => {
            let started = board
                .nodes
                .values()
                .filter(|n| n.started_by().as_deref() == Some(by))
                .count();
            if started < STARTS_MAX {
                Ok(())
            } else {
                Err(format!(
                    "You were started by another session, so you can start at most {STARTS_MAX} sessions, and you have: that keeps sessions from starting each other in a loop. {ELSE}"
                ))
            }
        }
        _ => Err(format!(
            "You were started by a session that another session started, so you can’t start sessions: that keeps sessions from starting each other in a loop. {ELSE}"
        )),
    }
}

/// The prompt a call gives, trimmed: there, and a string.
fn prompt(args: &Value) -> Result<String, String> {
    let prompt = match args.get("prompt") {
        Some(Value::String(prompt)) => trim(prompt),
        None | Some(Value::Null) => "",
        Some(_) => return Err("prompt must be a string: the new session’s first message".into()),
    };
    if prompt.is_empty() {
        return Err("prompt is required: the new session’s first message, its whole brief".into());
    }
    Ok(prompt.to_owned())
}

/// The title a call gives, trimmed and cut to 60 units as COORD-033's is;
/// none when it's left out or empty, so Claude Code names the session.
fn title(args: &Value) -> Result<Option<String>, String> {
    match args.get("title") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(title)) => Ok(Some(slice_utf16(trim(title), 0, TITLE_MAX)).filter(|t| !t.is_empty())),
        Some(_) => Err("title must be a string".into()),
    }
}

fn model(args: &Value) -> Result<Option<SessionModel>, String> {
    match args.get("model") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(model)) => SessionModel::parse(&trim(model).to_lowercase())
            .map(Some)
            .ok_or_else(|| MODEL.to_owned()),
        Some(_) => Err(MODEL.into()),
    }
}

/// Where the new card goes: beside the caller's, near a point, or in a
/// frame's first free slot, clear of what a coordinator's session keeps
/// clear of (COORD-051) and of goals; and the frame grown to hold it.
fn place(board: &BoardState, by: &str, at: Option<&At>) -> Result<(Point, Option<(String, Rect)>), String> {
    let mut around = obstacles(board, None);
    around.extend(board.goals.values().map(BoardGoal::rect));
    match at {
        None => Ok((place_beside_session(board, by, CARD_SIZE, &around), None)),
        Some(At::Point(p)) => {
            let near = Point {
                x: js::round(p.x),
                y: js::round(p.y),
            };
            Ok((
                find_free_spot(near, &around, Some(dock_rect(board.archive)), CARD_SIZE),
                None,
            ))
        }
        Some(At::Frame(id)) => {
            let (spot, grown) = slot_in_frame(board, id, CARD_SIZE, "a session’s card")?;
            Ok((spot, grown.map(|grown| (id.clone(), grown))))
        }
    }
}

impl Board {
    /// TOOL-117 `create_session`: a Claude session that the session `by`
    /// starts on its board, on `prompt`, as the coordinator starts its own
    /// (COORD-033) but as an ordinary card, compact, beside the caller's
    /// unless `at` says otherwise. It runs in the caller's permission mode
    /// (an auto mode card or an action run starts one in auto mode, as
    /// VIEW-155 has it), on `model` or the caller's model and effort. It
    /// answers the new session's id and where its card went.
    pub async fn start_from_session(
        &self,
        project_id: &str,
        by: &str,
        args: &Value,
        launcher: &dyn Launcher,
    ) -> Result<Value, String> {
        let (caller, at) = self.read_board(project_id, |_, board| {
            may_start(board, by)?;
            Ok::<_, String>((board.nodes.get(by).cloned(), tool_at(board, args)?))
        })?;
        let (prompt, title, model) = (prompt(args)?, title(args)?, model(args)?);
        let auto = caller
            .as_ref()
            .is_some_and(|n| n.auto_mode == Some(true) || n.run_of.is_some());
        let opts = CreateSessionOptions {
            name: title.clone(),
            initial_prompt: Some(prompt),
            auto_mode: auto.then_some(true),
            model: model
                .map(|m| m.as_str().to_owned())
                .or_else(|| caller.as_ref().and_then(|n| n.model()).map(str::to_owned)),
            effort: caller
                .as_ref()
                .and_then(|n| n.effort())
                .filter(|_| model.is_none())
                .map(str::to_owned),
            ..CreateSessionOptions::default()
        };
        let card = self
            .start_by_session(project_id, by, &opts, false, launcher, &|board, node| {
                // Checked again as the card joins the board, so two calls at
                // once can't both take the last start.
                may_start(board, by).map_err(BoardError::Invalid)?;
                let at = tool_at(board, args).map_err(BoardError::Invalid)?;
                let (spot, grown) = place(board, by, at.as_ref()).map_err(BoardError::Invalid)?;
                (node.x, node.y) = (js::round(spot.x), js::round(spot.y));
                if let Some((id, grown)) = grown {
                    grow_frame(board, &id, grown);
                }
                Ok(())
            })
            .await
            .map_err(|err| match err {
                BoardError::Invalid(why) => why,
                err => format!("Couldn’t start it: {err}"),
            })?;
        let node = &card.node;
        let mut answer = json!({ "session_id": node.session_id });
        if let Some(title) = &node.title {
            answer["title"] = json!(title);
        }
        if let Some(model) = node.model() {
            answer["model"] = json!(model);
        }
        answer["x"] = json!(node.x);
        answer["y"] = json!(node.y);
        if let Some(At::Frame(id)) = at {
            answer["frame"] = json!(id);
        }
        Ok(answer)
    }
}
