//! Counting Claude's tool calls (29 USAGE-170…USAGE-172): which feature
//! each board tool is, recorded once per call that succeeded, as `by:
//! claude`. The server only says what was used; the core records it, and a
//! server's core counts nothing (USAGE-006).

use nodus_domain::ShapeKind;
use nodus_usage::{Feature, Kind, Via};
use serde_json::Value;

/// Where the server tells of what a call that succeeded used: the core
/// records each as `by: claude` (USAGE-170).
pub trait ToolUse: Send + Sync {
    fn used(&self, feature: Feature, via: Via, kind: Option<Kind>);
}

/// One use: its feature, where from, and its kind.
pub(crate) type Used = (Feature, Via, Option<Kind>);

/// What a board tool counts as (USAGE-171, USAGE-172).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counts {
    /// That one use.
    One(Feature, Via, Option<Kind>),
    /// `ticket_add`, from a rail's brain `via: brain`, else `tool` (USAGE-122).
    Ticket,
    /// `draw_on_board`: one use for each kind of thing it drew.
    Drawing,
    /// `change_board`: `board_change` when it changed something, and
    /// `group` when it grouped or ungrouped.
    Change,
    /// Not counted: it only reads, or the spec leaves it out (USAGE-172).
    Not,
}

/// What `tool` counts as. One match over every board tool's name, so a new
/// tool is decided here: a name it doesn't know is none, and a test fails
/// while any of schema.rs's tools is.
pub(crate) fn counts(tool: &str) -> Option<Counts> {
    use Counts::{Change, Drawing, Not, One, Ticket};
    use Feature as F;
    let tool_use = |feature| One(feature, Via::Tool, None);
    Some(match tool {
        "create_session" | "start_session" => One(F::SessionNew, Via::Tool, Some(Kind::Claude)),
        "archive_self" | "archive_sessions" => tool_use(F::SessionArchive),
        "create_note" => tool_use(F::NoteNew),
        "draw_on_board" => Drawing,
        "update_drawing" | "erase_from_board" => tool_use(F::DrawingEdit),
        "create_frame" => tool_use(F::FrameNew),
        "change_board" => Change,
        "look_at_board" => tool_use(F::BoardLook),
        "create_view" => tool_use(F::ViewNew),
        "show_page" => tool_use(F::PageShow),
        "show_visual" => tool_use(F::VisualShow),
        "ask" => tool_use(F::FormAsk),
        "create_doc" | "open_doc" => tool_use(F::DocNew),
        "reply_to_comment" => tool_use(F::DocComment),
        "create_rail" => tool_use(F::RailNew),
        // 31 BTN-070: counted once it's saved, as a call that succeeded is.
        "create_button" => tool_use(F::ButtonNew),
        "add_tickets" | "create_ticket" => Ticket,
        "split_ticket" => One(F::TicketAdd, Via::Brain, None),
        "retry_ticket" => tool_use(F::TicketRetry),
        "mark_ticket_done" => tool_use(F::TicketMarkDone),
        "message_session" => tool_use(F::CoordinatorMessage),
        "create_project" => One(F::ProjectAdd, Via::Tool, Some(Kind::Laptop)),
        "list_board" | "list_notes" | "list_projects" | "list_rails" | "list_sessions" | "list_views" | "get_view"
        | "update_note" | "update_view" | "delete_ticket" | "finish_ticket" | "goal_update" | "goal_finish"
        | "set_needs" | "let_through" | "set_pace" => Not,
        _ => return None,
    })
}

/// What a call of `tool` that succeeded used: `args` as Claude gave them,
/// `answer` what it answered (none for a picture), `brain` whether a
/// rail's brain made it.
pub(crate) fn uses(tool: &str, args: &Value, answer: Option<&Value>, brain: bool) -> Vec<Used> {
    match counts(tool) {
        None | Some(Counts::Not) => Vec::new(),
        Some(Counts::One(feature, via, kind)) => vec![(feature, via, kind)],
        Some(Counts::Ticket) => {
            let via = if brain { Via::Brain } else { Via::Tool };
            vec![(Feature::TicketAdd, via, None)]
        }
        Some(Counts::Drawing) => drawn(args),
        Some(Counts::Change) => changed(args, answer),
    }
}

/// `draw_on_board`'s uses: shapes, links, pictures and ink, each once. The
/// call draws all it's given or nothing, so what it was given was drawn.
fn drawn(args: &Value) -> Vec<Used> {
    let items = |key: &str| args.get(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
    let picture = |shape: &Value| shape.get("kind").and_then(Value::as_str) == Some(ShapeKind::Image.as_str());
    let shapes = items("shapes");
    [
        (Feature::ShapeAdd, shapes.iter().any(|s| !picture(s))),
        (Feature::LinkAdd, !items("links").is_empty()),
        (Feature::PictureAdd, shapes.iter().any(picture)),
        (Feature::InkDraw, !items("ink").is_empty()),
    ]
    .into_iter()
    .filter(|(_, drew)| *drew)
    .map(|(feature, _)| (feature, Via::Tool, None))
    .collect()
}

/// `change_board`'s uses: `board_change` when it changed, archived,
/// deleted or grouped anything, and `group` for each of grouping and
/// ungrouping it did. The call makes all its changes or none.
fn changed(args: &Value, answer: Option<&Value>) -> Vec<Used> {
    let listed = |key: &str| {
        answer
            .and_then(|a| a.get(key))
            .and_then(Value::as_array)
            .is_some_and(|ids| !ids.is_empty())
    };
    let does = |what: &str| {
        args.get("changes").and_then(Value::as_array).is_some_and(|changes| {
            changes
                .iter()
                .any(|c| c.get("do").and_then(Value::as_str) == Some(what))
        })
    };
    let (grouped, ungrouped) = (does("group"), does("ungroup"));
    if !(grouped || ungrouped || ["changed", "archived", "deleted", "groups"].into_iter().any(listed)) {
        return Vec::new();
    }
    let mut out = vec![(Feature::BoardChange, Via::Tool, None)];
    if grouped {
        out.push((Feature::Group, Via::Tool, Some(Kind::Group)));
    }
    if ungrouped {
        out.push((Feature::Group, Via::Tool, Some(Kind::Ungroup)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ToolLists;
    use serde_json::json;

    /// Every tool any session is given, by name.
    fn every_tool() -> Vec<String> {
        let lists = ToolLists::new();
        let mut names: Vec<String> = [
            &lists.session,
            &lists.run,
            &lists.goal,
            &lists.coordinator,
            &lists.ticket,
            &lists.brain,
            &lists.doc_claude,
        ]
        .into_iter()
        .flat_map(|list| list.as_array().into_iter().flatten())
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
        names.sort();
        names.dedup();
        names
    }

    #[test]
    fn usage_171_every_tool_is_counted_or_listed_as_not() {
        let tools = every_tool();
        assert_eq!(tools.len(), crate::BOARD_TOOL_RULES.len(), "{tools:?}");
        let undecided: Vec<&String> = tools.iter().filter(|t| counts(t).is_none()).collect();
        assert!(
            undecided.is_empty(),
            "decide in usage.rs's counts whether these are counted: {undecided:?}"
        );
        assert_eq!(counts("not_a_tool"), None);
    }

    #[test]
    fn usage_171_every_use_is_one_part_b_lists() {
        let fits = |(feature, via, kind): Used| feature.allows(via, kind);
        for tool in every_tool() {
            for brain in [false, true] {
                let everything = json!({
                    "shapes": [{ "kind": "rect" }, { "kind": "image" }],
                    "links": [{}],
                    "ink": [{}],
                    "changes": [{ "do": "group" }, { "do": "ungroup" }]
                });
                for used in uses(&tool, &everything, Some(&json!({ "changed": ["n1"] })), brain) {
                    assert!(fits(used), "{tool}: {used:?}");
                }
            }
        }
    }

    #[test]
    fn usage_172_reading_tools_count_nothing() {
        for tool in [
            "list_board",
            "list_notes",
            "list_projects",
            "list_rails",
            "list_sessions",
            "list_views",
            "get_view",
            "update_note",
            "update_view",
            "delete_ticket",
            "finish_ticket",
            "goal_update",
            "goal_finish",
            "set_needs",
            "let_through",
            "set_pace",
        ] {
            assert_eq!(counts(tool), Some(Counts::Not), "{tool}");
        }
    }

    #[test]
    fn usage_171_draw_on_board_counts_each_kind_it_drew_once() {
        let only_shapes = json!({ "shapes": [{ "kind": "rect" }, { "kind": "ellipse" }] });
        assert_eq!(
            uses("draw_on_board", &only_shapes, None, false),
            vec![(Feature::ShapeAdd, Via::Tool, None)]
        );
        let all = json!({
            "shapes": [{ "kind": "image", "path": "/tmp/a.png" }, { "kind": "text" }],
            "links": [{ "from": "a", "to": "b" }],
            "ink": [{ "kind": "circle" }]
        });
        let features: Vec<Feature> = uses("draw_on_board", &all, None, false)
            .into_iter()
            .map(|(f, _, _)| f)
            .collect();
        assert_eq!(
            features,
            [
                Feature::ShapeAdd,
                Feature::LinkAdd,
                Feature::PictureAdd,
                Feature::InkDraw
            ]
        );
        let picture = json!({ "shapes": [{ "kind": "image" }] });
        assert_eq!(
            uses("draw_on_board", &picture, None, false),
            vec![(Feature::PictureAdd, Via::Tool, None)]
        );
    }

    #[test]
    fn usage_171_change_board_counts_what_changed_and_grouping() {
        let moved = json!({ "changes": [{ "do": "move", "ids": ["n1"], "dx": 10 }] });
        assert_eq!(
            uses("change_board", &moved, Some(&json!({ "changed": ["n1"] })), false),
            vec![(Feature::BoardChange, Via::Tool, None)]
        );
        // Nothing changed: nothing counted.
        assert!(uses("change_board", &moved, Some(&json!({ "changed": [] })), false).is_empty());
        let grouped = json!({ "changes": [{ "do": "group", "ids": ["a", "b"] }] });
        assert_eq!(
            uses(
                "change_board",
                &grouped,
                Some(&json!({ "changed": [], "groups": [["a", "b"]] })),
                false
            ),
            vec![
                (Feature::BoardChange, Via::Tool, None),
                (Feature::Group, Via::Tool, Some(Kind::Group))
            ]
        );
        // An ungroup lists nothing it changed, and still counts.
        let ungrouped = json!({ "changes": [{ "do": "ungroup", "ids": ["a"] }] });
        assert_eq!(
            uses("change_board", &ungrouped, Some(&json!({ "changed": [] })), false),
            vec![
                (Feature::BoardChange, Via::Tool, None),
                (Feature::Group, Via::Tool, Some(Kind::Ungroup))
            ]
        );
    }

    #[test]
    fn usage_122_tickets_from_a_brain_are_via_brain() {
        let args = json!({});
        assert_eq!(
            uses("add_tickets", &args, None, false),
            vec![(Feature::TicketAdd, Via::Tool, None)]
        );
        assert_eq!(
            uses("create_ticket", &args, None, true),
            vec![(Feature::TicketAdd, Via::Brain, None)]
        );
        assert_eq!(
            uses("split_ticket", &args, None, true),
            vec![(Feature::TicketAdd, Via::Brain, None)]
        );
        assert_eq!(
            uses("retry_ticket", &args, None, true),
            vec![(Feature::TicketRetry, Via::Tool, None)]
        );
    }
}
