//! 29 USAGE-170…USAGE-172: each tool call that succeeds tells the counter
//! what it used, once, by `McpServer::call_tool`; one that fails, or a tool
//! that only reads, tells it nothing.

use std::sync::{Arc, Mutex};

use nodus_board::notes::NotePatch;
use nodus_tools::{BoardToolHandlers, BoxFuture, Look, McpServer, ToolError, ToolUse};
use nodus_usage::{Feature, Kind, Via};
use serde_json::{Value, json};

const SESSION: &str = "session";
const RUN: &str = "run";
const GOAL: &str = "goal";
const COORDINATOR: &str = "coordinator";
const TICKET: &str = "ticket";
const BRAIN: &str = "brain";
const DOC_CLAUDE: &str = "doc-claude";

/// One use: its feature, where from, its kind.
type Used = (Feature, Via, Option<Kind>);

/// What the counter was told, in order.
#[derive(Default)]
struct Counter(Mutex<Vec<Used>>);

impl ToolUse for Counter {
    fn used(&self, feature: Feature, via: Via, kind: Option<Kind>) {
        self.0.lock().unwrap().push((feature, via, kind));
    }
}

impl Counter {
    fn take(&self) -> Vec<Used> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A board where every tool works, but `create_note` without text, and
/// `change_board` answers as a board that had nothing to change when it's
/// asked to move "still".
struct Board;

fn ok<'a>(value: Value) -> BoxFuture<'a, Result<Value, ToolError>> {
    Box::pin(async move { Ok(value) })
}

impl BoardToolHandlers for Board {
    fn project_for_session(&self, _: &str) -> Option<String> {
        Some("p1".into())
    }
    fn is_run(&self, session_id: &str) -> bool {
        session_id == RUN
    }
    fn is_goal(&self, session_id: &str) -> bool {
        session_id == GOAL
    }
    fn goal_tool(&self, _: &str, _: bool, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "ok": true }))
    }
    fn is_coordinator(&self, session_id: &str) -> bool {
        session_id == COORDINATOR
    }
    fn start_session<'a>(&'a self, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "session_id": "s2" }))
    }
    fn message_session<'a>(&'a self, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "ok": true }))
    }
    fn is_ticket_session(&self, session_id: &str) -> bool {
        session_id == TICKET
    }
    fn list_rails(&self, _: &str) -> Result<Value, ToolError> {
        Ok(json!({ "rails": [] }))
    }
    fn add_tickets(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "added": ["T-1"] }))
    }
    fn delete_ticket(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "ok": true }))
    }
    fn mark_ticket_done<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "ok": true }))
    }
    fn finish_ticket(&self, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "ok": true }))
    }
    fn is_rail_brain(&self, session_id: &str) -> bool {
        session_id == BRAIN
    }
    fn brain_tool<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "ok": true }))
    }
    fn is_doc_claude(&self, session_id: &str) -> bool {
        session_id == DOC_CLAUDE
    }
    fn reply_to_comment(&self, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "ok": true }))
    }
    fn create_doc(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "doc_id": "d1" }))
    }
    fn open_doc(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "doc_id": "d1" }))
    }
    fn list_projects(&self, _: &str) -> Result<Value, ToolError> {
        Ok(json!([]))
    }
    fn create_project(&self, _: Option<&Value>, _: Option<&Value>) -> Result<Value, ToolError> {
        Ok(json!({ "projectId": "p3" }))
    }
    fn find_project(&self, _: Option<&Value>) -> Result<String, ToolError> {
        Ok("p1".into())
    }
    fn list_sessions(&self, _: &str, _: &str, _: bool) -> Result<Value, ToolError> {
        Ok(json!([]))
    }
    fn archive_sessions(&self, _: &str, _: &str, _: &[String], _: bool) -> Result<Value, ToolError> {
        Ok(json!({ "archived": ["s2"] }))
    }
    fn archive_self(&self, _: &str, _: &str) -> Result<Value, ToolError> {
        Ok(json!({ "archiving": "later" }))
    }
    fn list_notes(&self, _: &str, _: &str) -> Result<Value, ToolError> {
        Ok(json!([]))
    }
    fn create_note(&self, _: &str, _: &str, note: &NotePatch) -> Result<Value, ToolError> {
        match note.text {
            Some(_) => Ok(json!({ "noteId": "n1" })),
            None => Err("A note needs some text".into()),
        }
    }
    fn update_note(&self, _: &str, _: &str, _: &str, _: &NotePatch) -> Result<Value, ToolError> {
        Ok(json!({ "noteId": "n1" }))
    }
    fn list_views(&self, _: &str, _: &str) -> Result<Value, ToolError> {
        Ok(json!([]))
    }
    fn get_view(&self, _: &str, _: &str, _: Option<&Value>) -> Result<Value, ToolError> {
        Ok(json!({ "id": "v1" }))
    }
    fn create_view<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "view_id": "v1" }))
    }
    fn update_view<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "view_id": "v1", "version": 2 }))
    }
    fn list_board(&self, _: &str, _: &str) -> Result<Value, ToolError> {
        Ok(json!({}))
    }
    fn look_at_board(&self, _: &str, _: &str, _: &Value) -> Result<Look, ToolError> {
        Ok(Look {
            png: b"\x89PNG".to_vec(),
            key: json!({}),
        })
    }
    fn draw_on_board(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "shapes": {}, "links": [] }))
    }
    fn update_drawing(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "updated": ["sh1"] }))
    }
    fn erase_from_board(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "erased": ["sh1"] }))
    }
    fn create_frame(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "frame_id": "f1" }))
    }
    fn change_board(&self, _: &str, _: &str, args: &Value) -> Result<Value, ToolError> {
        if args["changes"][0]["ids"] == json!(["still"]) {
            return Ok(json!({ "changed": [] }));
        }
        Ok(json!({ "changed": ["n1"] }))
    }
    fn create_rail<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "id": "r1" }))
    }
    fn create_session<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "session_id": "s2" }))
    }
    fn create_ticket(&self, _: &str, _: &str, _: &Value) -> Result<Value, ToolError> {
        Ok(json!({ "id": "t1" }))
    }
    fn create_button<'a>(&'a self, _: &'a str, _: &'a str, _: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        ok(json!({ "id": "b1" }))
    }
}

fn counted() -> (McpServer<Board>, Arc<Counter>) {
    let counter = Arc::new(Counter::default());
    let server = McpServer::new("9.9.9", Some(Board)).counting(counter.clone());
    (server, counter)
}

/// Calls `name` as `session_id`, and gives whether it failed.
async fn call(server: &McpServer<Board>, session_id: &str, name: &str, args: Value) -> bool {
    let reply = server
        .answer(
            session_id,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } }),
        )
        .await;
    reply["result"]["isError"] == json!(true)
}

const TOOL: Via = Via::Tool;

#[tokio::test]
async fn usage_171_each_tool_that_succeeds_counts_its_feature_once() {
    let (server, counter) = counted();
    let one = |feature| vec![(feature, TOOL, None)];
    let cases: Vec<(&str, &str, Value, Vec<Used>)> = vec![
        (
            SESSION,
            "create_session",
            json!({ "prompt": "go" }),
            vec![(Feature::SessionNew, TOOL, Some(Kind::Claude))],
        ),
        (
            COORDINATOR,
            "start_session",
            json!({ "prompt": "go" }),
            vec![(Feature::SessionNew, TOOL, Some(Kind::Claude))],
        ),
        (SESSION, "archive_self", json!({}), one(Feature::SessionArchive)),
        (
            RUN,
            "archive_sessions",
            json!({ "session_ids": ["s2"] }),
            one(Feature::SessionArchive),
        ),
        (SESSION, "create_note", json!({ "text": "hi" }), one(Feature::NoteNew)),
        (
            SESSION,
            "draw_on_board",
            json!({ "shapes": [{ "kind": "rect" }], "links": [{ "from": "0", "to": "self" }] }),
            vec![(Feature::ShapeAdd, TOOL, None), (Feature::LinkAdd, TOOL, None)],
        ),
        (SESSION, "update_drawing", json!({}), one(Feature::DrawingEdit)),
        (SESSION, "erase_from_board", json!({}), one(Feature::DrawingEdit)),
        (SESSION, "create_frame", json!({}), one(Feature::FrameNew)),
        (
            SESSION,
            "change_board",
            json!({ "changes": [{ "do": "group", "ids": ["a", "b"] }] }),
            vec![
                (Feature::BoardChange, TOOL, None),
                (Feature::Group, TOOL, Some(Kind::Group)),
            ],
        ),
        (SESSION, "look_at_board", json!({}), one(Feature::BoardLook)),
        (SESSION, "create_view", json!({}), one(Feature::ViewNew)),
        (
            SESSION,
            "show_page",
            json!({ "title": "t", "html": "<p>" }),
            one(Feature::PageShow),
        ),
        (
            SESSION,
            "show_visual",
            json!({ "visual": { "mark": "bar", "data": { "values": [{ "a": "x", "b": 1 }] }, "encoding": { "x": { "field": "a", "type": "nominal" }, "y": { "field": "b", "type": "quantitative" } } } }),
            one(Feature::VisualShow),
        ),
        (
            SESSION,
            "ask",
            json!({ "title": "Layout", "questions": [{ "title": "Which?", "choices": ["Tabs", "One page"] }] }),
            one(Feature::FormAsk),
        ),
        (SESSION, "create_doc", json!({}), one(Feature::DocNew)),
        (SESSION, "open_doc", json!({}), one(Feature::DocNew)),
        (DOC_CLAUDE, "reply_to_comment", json!({}), one(Feature::DocComment)),
        (SESSION, "create_rail", json!({ "name": "Code" }), one(Feature::RailNew)),
        (SESSION, "add_tickets", json!({}), one(Feature::TicketAdd)),
        (SESSION, "create_ticket", json!({}), one(Feature::TicketAdd)),
        // 31 BTN-070: once it's saved.
        (
            SESSION,
            "create_button",
            json!({ "description": "Run the tests" }),
            one(Feature::ButtonNew),
        ),
        (
            BRAIN,
            "add_tickets",
            json!({}),
            vec![(Feature::TicketAdd, Via::Brain, None)],
        ),
        (
            BRAIN,
            "create_ticket",
            json!({}),
            vec![(Feature::TicketAdd, Via::Brain, None)],
        ),
        (
            BRAIN,
            "split_ticket",
            json!({}),
            vec![(Feature::TicketAdd, Via::Brain, None)],
        ),
        (BRAIN, "retry_ticket", json!({}), one(Feature::TicketRetry)),
        (SESSION, "mark_ticket_done", json!({}), one(Feature::TicketMarkDone)),
        (
            COORDINATOR,
            "message_session",
            json!({}),
            one(Feature::CoordinatorMessage),
        ),
        (
            SESSION,
            "create_project",
            json!({ "path": "/tmp/x" }),
            vec![(Feature::ProjectAdd, TOOL, Some(Kind::Laptop))],
        ),
    ];
    for (session, tool, args, want) in cases {
        let failed = call(&server, session, tool, args).await;
        assert!(!failed, "{tool} failed");
        assert_eq!(counter.take(), want, "{tool}");
    }
}

#[tokio::test]
async fn usage_172_tools_that_only_read_count_nothing() {
    let (server, counter) = counted();
    let cases = [
        (SESSION, "list_board"),
        (SESSION, "list_notes"),
        (SESSION, "list_projects"),
        (SESSION, "list_rails"),
        (RUN, "list_sessions"),
        (SESSION, "list_views"),
        (SESSION, "get_view"),
        (SESSION, "update_note"),
        (SESSION, "update_view"),
        (SESSION, "delete_ticket"),
        (TICKET, "finish_ticket"),
        (GOAL, "goal_update"),
        (GOAL, "goal_finish"),
        (BRAIN, "set_needs"),
        (BRAIN, "let_through"),
        (BRAIN, "set_pace"),
    ];
    for (session, tool) in cases {
        let args = if tool == "update_note" {
            json!({ "note_id": "n1", "text": "x" })
        } else {
            json!({})
        };
        assert!(!call(&server, session, tool, args).await, "{tool} failed");
        assert_eq!(counter.take(), [], "{tool}");
    }
}

#[tokio::test]
async fn usage_170_a_call_that_fails_counts_nothing() {
    let (server, counter) = counted();
    // The handler says no.
    assert!(call(&server, SESSION, "create_note", json!({})).await);
    // The tool isn't this session's.
    assert!(call(&server, SESSION, "split_ticket", json!({})).await);
    assert!(call(&server, SESSION, "message_session", json!({})).await);
    // BTN-050: a button's run makes no buttons.
    assert!(call(&server, RUN, "create_button", json!({ "description": "Run the tests" })).await);
    // No such tool.
    assert!(call(&server, SESSION, "make_coffee", json!({})).await);
    assert_eq!(counter.take(), []);
    // A change that changed nothing isn't one either.
    let still = json!({ "changes": [{ "do": "move", "ids": ["still"], "dx": 0 }] });
    assert!(!call(&server, SESSION, "change_board", still).await);
    assert_eq!(counter.take(), []);
}

#[tokio::test]
async fn usage_170_a_server_with_no_counter_counts_nothing_and_still_answers() {
    let server = McpServer::new("9.9.9", Some(Board));
    assert!(!call(&server, SESSION, "create_note", json!({ "text": "hi" })).await);
}
