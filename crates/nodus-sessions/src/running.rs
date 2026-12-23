//! What's running: each project's running counts for `projects:stats`.
//!
//! Ports the running half of `projectStats` in `src/main/board.ts` (its
//! `total` and `active` are the board's).

use nodus_domain::{BoardNode, RunningCounts, SessionKind, SessionStatus};

/// HOST-216: each node on a project's board with a live process, counted
/// once: a view's brain or an action run as `background`, a terminal as
/// `terminals`, any other as `sessions`. Brains count: every process the
/// app runs for the project has a node.
pub fn running_counts<'a>(
    nodes: impl IntoIterator<Item = &'a BoardNode>,
    is_live: impl Fn(&str) -> bool,
) -> RunningCounts {
    let mut running = RunningCounts {
        sessions: 0,
        background: 0,
        terminals: 0,
    };
    for node in nodes {
        if !is_live(&node.session_id) {
            continue;
        }
        if is_set(node.view_of.as_deref())
            || is_set(node.run_of.as_deref())
            || node.doc_of().is_some()
            || node.answer_bubble()
        {
            running.background += 1;
        } else if node.kind == Some(SessionKind::Terminal) {
            running.terminals += 1;
        } else {
            running.sessions += 1;
        }
    }
    running
}

/// HOST-217: how many of a project's live, active cards are working and how
/// many waiting, by their combined status. A view's brain isn't on the board.
pub fn working_and_waiting<'a>(
    nodes: impl IntoIterator<Item = &'a BoardNode>,
    is_live: impl Fn(&str) -> bool,
    status: impl Fn(&str) -> SessionStatus,
) -> (u32, u32) {
    let (mut working, mut waiting) = (0, 0);
    for node in nodes {
        if is_set(node.view_of.as_deref())
            || node.doc_of().is_some()
            || node.answer_bubble()
            || node.archived
            || !is_live(&node.session_id)
        {
            continue;
        }
        match status(&node.session_id) {
            SessionStatus::Working => working += 1,
            SessionStatus::Waiting => waiting += 1,
            SessionStatus::Done => {}
        }
    }
    (working, waiting)
}

/// A field JavaScript would count as true: present and not empty.
fn is_set(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node(id: &str, extra: &serde_json::Value) -> BoardNode {
        let mut value = json!({"sessionId": id, "x": 0, "y": 0, "archived": false, "createdAt": 0});
        for (key, field) in extra.as_object().unwrap() {
            value[key] = field.clone();
        }
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn counts_each_live_process_once_by_what_it_runs() {
        // HOST-216
        let nodes = [
            node("s1", &json!({})),
            node("s2", &json!({"archived": true})),
            node("t1", &json!({"kind": "terminal"})),
            node("v1", &json!({"viewOf": "view"})),
            node("r1", &json!({"runOf": "action"})),
            node("r2", &json!({"runOf": "action", "kind": "terminal"})),
            node("e1", &json!({"runOf": ""})),
            node("gone", &json!({})),
        ];
        let running = running_counts(&nodes, |id| id != "gone");
        assert_eq!(
            running,
            RunningCounts {
                sessions: 3,
                background: 3,
                terminals: 1
            }
        );
    }

    #[test]
    fn counts_live_active_cards_by_status() {
        // HOST-217
        let nodes = [
            node("w1", &json!({})),
            node("w2", &json!({"runOf": "action"})),
            node("q1", &json!({})),
            node("d1", &json!({})),
            node("v1", &json!({"viewOf": "view"})),
            node("x1", &json!({"archived": true})),
            node("gone", &json!({})),
        ];
        let status = |id: &str| match id {
            "q1" => SessionStatus::Waiting,
            "d1" => SessionStatus::Done,
            _ => SessionStatus::Working,
        };
        assert_eq!(working_and_waiting(&nodes, |id| id != "gone", status), (2, 1));
    }
}
