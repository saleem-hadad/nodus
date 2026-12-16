//! Cards as the window and the board tools see them (board.ts's `toCard`,
//! `sessionList`), and as the Mac's board and the phone's draw them: which
//! are on the board, their titles and what their previews say (27 MOB-209).

use nodus_domain::{BoardNode, BoardSection, BoardTile, Rect, SessionCard, SessionKind, SessionStatus, SetupState};
use nodus_transcripts::DiscoveredSession;
use serde::Serialize;

use crate::BoardSessions;

/// A node as a card: what's known about its session, its status, whether
/// it's running and what it has cost (SESS-080). Its subagents are added
/// after, with [`BoardSessions::attach_agents`].
pub fn to_card(node: &BoardNode, found: Option<&DiscoveredSession>, sessions: &dyn BoardSessions) -> SessionCard {
    let id = &node.session_id;
    SessionCard {
        node: node.clone(),
        meta: found.filter(|f| f.has_content).map(|f| f.meta.clone()),
        status: if node.archived {
            SessionStatus::Done
        } else {
            sessions.status(id)
        },
        live: sessions.is_live(id),
        agents: None,
        agent_count: None,
        edited_files: None,
        usage: sessions.usage(id),
        servers: if node.archived {
            Vec::new()
        } else {
            sessions.servers(id)
        },
    }
}

/// A session as the board tools and views list it (SESS-159). Fields are in
/// the order the TypeScript writes them, since Claude reads them as JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListItem {
    pub id: String,
    pub title: String,
    pub kind: SessionKind,
    /// `archived`, `waiting for the user`, `working` or `done`.
    pub status: String,
    pub running: bool,
    /// The frame it's in (FRAME-040), by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub action_run: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_reply: Option<String>,
    /// ISO 8601, to the millisecond.
    pub last_active: String,
}

/// The cards other than `self_id` and views' brains, archived ones only when
/// asked for, as list items (SESS-159).
pub fn session_list_items(
    cards: &[SessionCard],
    sections: &[BoardSection],
    self_id: Option<&str>,
    include_archived: bool,
) -> Vec<SessionListItem> {
    let rect = |c: &SessionCard| {
        let size = crate::geometry::card_size(Some(&c.node));
        Rect {
            x: c.node.x,
            y: c.node.y,
            w: size.w,
            h: size.h,
        }
    };
    let frames: Vec<(&BoardSection, Rect)> = sections
        .iter()
        .map(|s| {
            let members: Vec<Rect> = cards
                .iter()
                .filter(|c| !c.node.archived && c.node.section_id.as_deref() == Some(s.id.as_str()))
                .map(rect)
                .collect();
            (s, crate::frames::frame_rect(s, &members))
        })
        .collect();
    cards
        .iter()
        .filter(|c| Some(c.node.session_id.as_str()) != self_id)
        .filter(|c| !set(c.node.view_of.as_deref()) && (include_archived || !c.node.archived))
        .map(|c| {
            let node = &c.node;
            let meta = c.meta.as_ref();
            SessionListItem {
                id: node.session_id.clone(),
                title: card_title(c),
                kind: node.kind.unwrap_or(SessionKind::Claude),
                status: if node.archived {
                    "archived".into()
                } else if c.status == SessionStatus::Waiting {
                    "waiting for the user".into()
                } else {
                    c.status.as_str().into()
                },
                running: c.live,
                section: (!node.archived)
                    .then(|| crate::frames::frame_holding(&frames, rect(c)))
                    .flatten()
                    .map(|s| {
                        if s.name.is_empty() {
                            "Untitled frame".to_owned()
                        } else {
                            s.name.clone()
                        }
                    }),
                action_run: set(node.run_of.as_deref()).then_some(true),
                branch: meta.and_then(|m| m.git_branch.clone()),
                last_reply: meta.and_then(|m| m.last_assistant_text.clone()),
                last_active: nodus_transcripts::date::to_iso_string(meta.map_or(node.created_at, |m| m.updated_at)),
            }
        })
        .collect()
}

/// `card.title || card.meta?.title || (terminal ? 'Terminal' : 'New session')`.
/// `cardTitle` (UI-083): the user's title, else the transcript's, else
/// `Terminal` or `New session`.
pub fn card_title(c: &SessionCard) -> String {
    [c.node.title.as_deref(), c.meta.as_ref().map(|m| m.title.as_str())]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty())
        .map_or_else(
            || {
                if c.node.kind == Some(SessionKind::Terminal) {
                    "Terminal"
                } else {
                    "New session"
                }
                .to_owned()
            },
            str::to_owned,
        )
}

/// Whether a card is drawn on its board: not a view's brain, not the run of
/// a button that has no place (every button has one, BTN-001, so its runs
/// come out beside it, BTN-021), and not one kept off the board, inside the
/// coordinator (COORD-004), working for a rail (RAIL-140), a doc's Claude
/// or behind an answer bubble. Archived cards are on it, in the archive.
pub fn on_board(card: &SessionCard, tiles: &[BoardTile]) -> bool {
    card.node.view_of.is_none()
        && card
            .node
            .run_of
            .as_ref()
            .is_none_or(|run| tiles.iter().any(|t| &t.id == run))
        && !card.node.off_board()
}

/// `isTerminal(card)`.
pub fn is_terminal(card: &SessionCard) -> bool {
    card.node.kind == Some(SessionKind::Terminal)
}

/// What kind of text a card's preview shows (CARD-026).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewKind {
    Reply,
    Prompt,
    Empty,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub text: String,
    pub kind: PreviewKind,
}

/// CARD-026: a terminal's folder, Claude's last reply, the first prompt, or
/// `No messages yet`. On a server, while its worktree is set up, `Setting
/// up…` and the setup's last line, or why it failed (CARD-055).
pub fn preview(card: &SessionCard, repo_path: Option<&str>) -> Preview {
    if let Some(setup) = card.node.setup() {
        let line = setup.line.trim();
        let text = match setup.state {
            SetupState::Running if line.is_empty() => "Setting up…".to_owned(),
            SetupState::Running => format!("Setting up… {line}"),
            SetupState::Failed if line.is_empty() => "Setup failed".to_owned(),
            SetupState::Failed => format!("Setup failed: {line}"),
        };
        return Preview {
            text,
            kind: PreviewKind::Empty,
        };
    }
    if is_terminal(card) {
        // A server card's own folder is its worktree (CARD-057).
        let worktree = card.node.worktree().map(|w| w.path);
        let folder = worktree.as_deref().or(repo_path.filter(|p| !p.is_empty()));
        return Preview {
            text: folder.map(tilde_path).unwrap_or_default(),
            kind: PreviewKind::Path,
        };
    }
    let meta = card.meta.as_ref();
    if let Some(reply) = meta
        .and_then(|m| m.last_assistant_text.as_deref())
        .filter(|t| !t.is_empty())
    {
        return Preview {
            text: nodus_domain::markdown::strip_markdown(reply),
            kind: PreviewKind::Reply,
        };
    }
    if let Some(prompt) = meta.and_then(|m| m.first_prompt.as_deref()).filter(|t| !t.is_empty()) {
        return Preview {
            text: prompt.to_owned(),
            kind: PreviewKind::Prompt,
        };
    }
    Preview {
        text: "No messages yet".into(),
        kind: PreviewKind::Empty,
    }
}

/// A path in a home folder as `~/…`, on a Mac or on Linux.
pub fn tilde_path(path: &str) -> String {
    for root in ["/Users/", "/home/"] {
        if let Some(rest) = path.strip_prefix(root) {
            let name_end = rest.find('/').unwrap_or(rest.len());
            if name_end == 0 {
                return path.to_owned();
            }
            return format!("~{}", &rest[name_end..]);
        }
    }
    path.to_owned()
}

/// A string that's set and not empty: JavaScript's truthiness for one.
pub(crate) fn set(s: Option<&str>) -> bool {
    s.is_some_and(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card(extra: serde_json::Value) -> SessionCard {
        let mut card = json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0,
            "status": "done", "live": false });
        let serde_json::Value::Object(extra) = extra else {
            panic!("fields")
        };
        card.as_object_mut().unwrap().extend(extra);
        serde_json::from_value(card).unwrap()
    }

    /// ACT-032, SCHED-026, COORD-004, RAIL-140: which cards the Mac's board
    /// and the phone's draw (27 MOB-209).
    #[test]
    fn cards_on_the_board() {
        let tiles: Vec<BoardTile> = vec![
            serde_json::from_value(json!({
                "id": "act", "x": 0, "y": 0, "handled": 0, "createdAt": 0,
            }))
            .unwrap(),
        ];
        assert!(on_board(&card(json!({})), &tiles));
        assert!(on_board(&card(json!({ "archived": true })), &tiles));
        assert!(on_board(&card(json!({ "runOf": "act" })), &tiles));
        assert!(!on_board(&card(json!({ "runOf": "other" })), &tiles));
        assert!(!on_board(&card(json!({ "viewOf": "v" })), &tiles));
        assert!(!on_board(&card(json!({ "rail": "r" })), &tiles));
        assert!(!on_board(&card(json!({ "inside": true })), &tiles));
    }

    /// CARD-026, UI-082: a terminal's preview is its folder, from `~`.
    #[test]
    fn a_terminals_preview_is_its_folder() {
        let terminal = card(json!({ "kind": "terminal" }));
        assert_eq!(
            preview(&terminal, Some("/Users/example/Code/shop")),
            Preview {
                text: "~/Code/shop".into(),
                kind: PreviewKind::Path,
            }
        );
        assert_eq!(preview(&card(json!({})), None).text, "No messages yet");
        assert_eq!(card_title(&terminal), "Terminal");
    }
}
