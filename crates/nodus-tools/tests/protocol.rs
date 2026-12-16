//! boardTools.test.ts, ported, and the answers compared byte for byte with
//! what 0.9.4's boardTools.ts gives, with the drawing tools added since
//! spliced in (fixtures/tools.json, from generate.mjs).

use std::sync::Mutex;

use nodus_board::notes::NotePatch;
use nodus_domain::json as js_json;
use nodus_tools::{BOARD_MCP_CONFIG, BOARD_TOOL_RULES, BoardToolHandlers, BoxFuture, Look, McpServer, ToolError};
use serde_json::{Value, json};

const RUN: &str = "run-session";
const TICKET: &str = "ticket-session";
const BRAIN: &str = "brain-session";
const DOC_CLAUDE: &str = "doc-claude-session";

/// Every call the server made, as `[name, args…]`, and what to answer.
#[derive(Default)]
struct Mock {
    calls: Mutex<Vec<Value>>,
    fail_create_note: bool,
    fail_update_view: bool,
    list_projects: Option<Value>,
}

impl Mock {
    fn record(&self, call: Value) {
        self.calls.lock().unwrap().push(call);
    }

    fn calls(&self) -> Vec<Value> {
        self.calls.lock().unwrap().clone()
    }

    fn called(&self, name: &str) -> Vec<Value> {
        self.calls().into_iter().filter(|c| c[0] == name).collect()
    }
}

fn patch_json(p: &NotePatch) -> Value {
    json!({ "text": p.text, "color": p.color })
}

impl BoardToolHandlers for Mock {
    fn project_for_session(&self, session_id: &str) -> Option<String> {
        // Every session is on project p1, except "gone", which has left the board.
        (session_id != "gone").then(|| "p1".into())
    }
    fn is_run(&self, session_id: &str) -> bool {
        session_id == RUN
    }
    fn is_ticket_session(&self, session_id: &str) -> bool {
        session_id == TICKET
    }
    fn finish_ticket(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["finishTicket", self_id, args]));
        Ok(json!({ "ok": true, "ticket": "T-1" }))
    }
    fn mark_ticket_done<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["markTicketDone", project_id, self_id, args]));
        Box::pin(async { Ok(json!({ "ok": true, "ticket": "T-1" })) })
    }
    fn is_rail_brain(&self, session_id: &str) -> bool {
        session_id == BRAIN
    }
    fn is_doc_claude(&self, session_id: &str) -> bool {
        session_id == DOC_CLAUDE
    }
    fn reply_to_comment(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["replyToComment", self_id, args]));
        Ok(json!({ "ok": true }))
    }
    fn create_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["createDoc", project_id, self_id, args]));
        Ok(json!({ "doc_id": "d1", "path": "docs/spec.md", "card": "new" }))
    }
    fn open_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["openDoc", project_id, self_id, args]));
        Ok(json!({ "doc_id": "d1", "path": "docs/spec.md", "card": "existing" }))
    }
    fn brain_tool<'a>(
        &'a self,
        self_id: &'a str,
        tool: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["brainTool", self_id, tool, args]));
        Box::pin(async { Ok(json!({ "ok": true })) })
    }
    fn list_projects(&self, own: &str) -> Result<Value, ToolError> {
        self.record(json!(["listProjects", own]));
        Ok(self
            .list_projects
            .clone()
            .unwrap_or(json!([{ "id": "p1" }, { "id": "p2" }])))
    }
    fn create_project(&self, folder: Option<&Value>, name: Option<&Value>) -> Result<Value, ToolError> {
        self.record(json!(["createProject", folder, name]));
        Ok(json!({ "projectId": "p3" }))
    }
    fn find_project(&self, reference: Option<&Value>) -> Result<String, ToolError> {
        match reference.and_then(Value::as_str) {
            Some("p2" | "Docs") => Ok("p2".into()),
            _ => Err(format!(
                "There’s no project called “{}”; list_projects lists them",
                reference.and_then(Value::as_str).unwrap_or_default()
            )
            .into()),
        }
    }
    fn list_sessions(&self, project_id: &str, self_id: &str, include_archived: bool) -> Result<Value, ToolError> {
        self.record(json!(["listSessions", project_id, self_id, include_archived]));
        Ok(json!([{ "id": "s2" }]))
    }
    fn archive_sessions(
        &self,
        project_id: &str,
        self_id: &str,
        ids: &[String],
        force: bool,
    ) -> Result<Value, ToolError> {
        self.record(json!(["archiveSessions", project_id, self_id, ids, force]));
        Ok(json!({ "archived": [] }))
    }
    fn archive_self(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        self.record(json!(["archiveSelf", project_id, self_id]));
        Ok(json!({ "archiving": "later" }))
    }
    fn list_notes(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        self.record(json!(["listNotes", project_id, self_id]));
        Ok(json!([]))
    }
    fn create_note(&self, project_id: &str, self_id: &str, note: &NotePatch) -> Result<Value, ToolError> {
        self.record(json!(["createNote", project_id, self_id, patch_json(note)]));
        if self.fail_create_note {
            return Err("A note needs some text".into());
        }
        Ok(json!({ "noteId": "n1" }))
    }
    fn update_note(
        &self,
        project_id: &str,
        _self_id: &str,
        note_id: &str,
        patch: &NotePatch,
    ) -> Result<Value, ToolError> {
        self.record(json!(["updateNote", project_id, note_id, patch_json(patch)]));
        Ok(json!({ "noteId": "n1" }))
    }
    fn list_views(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        self.record(json!(["listViews", project_id, self_id]));
        Ok(json!([]))
    }
    fn get_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<Value, ToolError> {
        // An absent view_id is recorded as "undefined".
        self.record(json!([
            "getView",
            project_id,
            self_id,
            view_id.cloned().unwrap_or(json!("undefined"))
        ]));
        Ok(json!({ "id": "v1" }))
    }
    fn create_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["createView", project_id, self_id, args]));
        Box::pin(async {
            tokio::task::yield_now().await;
            Ok(json!({ "view_id": "v1" }))
        })
    }
    fn update_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["updateView", project_id, self_id, args]));
        let fail = self.fail_update_view;
        Box::pin(async move {
            tokio::task::yield_now().await;
            if fail {
                Err("There’s no view with that id on this board".into())
            } else {
                Ok(json!({ "view_id": "v1", "version": 2 }))
            }
        })
    }
    fn list_board(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        self.record(json!(["listBoard", project_id, self_id]));
        Ok(json!({ "linked_to_this_session": [] }))
    }
    fn draw_on_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["drawOnBoard", project_id, self_id, args]));
        Ok(json!({ "shapes": { "a": "sh1" }, "links": [] }))
    }
    fn update_drawing(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["updateDrawing", project_id, self_id, args]));
        Ok(json!({ "updated": ["sh1"] }))
    }
    fn erase_from_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["eraseFromBoard", project_id, self_id, args]));
        Ok(json!({ "erased": ["sh1"], "skipped": [] }))
    }
    fn create_frame(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["createFrame", project_id, self_id, args]));
        if args["around"] == json!(["nope"]) {
            return Err(
                "around[0]: there’s nothing with the id “nope” on this board; list_board lists what’s there".into(),
            );
        }
        Ok(json!({ "frame_id": "f1", "x": 0, "y": 0, "w": 768, "h": 818 }))
    }
    fn change_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["changeBoard", project_id, self_id, args]));
        Ok(json!({ "changed": ["n1"] }))
    }
    fn create_rail<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["createRail", project_id, self_id, args]));
        Box::pin(async move {
            tokio::task::yield_now().await;
            if args["after"] == json!(["Ship"]) {
                return Err("after[0]: there’s no rail called “Ship”. Its rails: Code.".into());
            }
            Ok(
                json!({ "id": "r1", "name": args["name"], "mode": "simple", "pace": 2, "processor": "fresh", "after": [] }),
            )
        })
    }
    fn create_session<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["createSession", project_id, self_id, args]));
        Box::pin(async move {
            tokio::task::yield_now().await;
            if args.get("prompt").is_none() {
                return Err("prompt is required: the new session’s first message, its whole brief".into());
            }
            Ok(json!({ "session_id": "s2", "x": 2352, "y": 0 }))
        })
    }
    fn create_ticket(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        self.record(json!(["createTicket", project_id, self_id, args]));
        if args["rail"] == "Ship" {
            return Err("There’s no rail called “Ship”. Its rails: Code.".into());
        }
        Ok(json!({ "id": "t1", "number": "T-7", "title": args["title"], "x": 2352, "y": 0, "w": 124, "h": 44 }))
    }
    fn create_button<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        self.record(json!(["createButton", project_id, self_id, args]));
        Box::pin(async move {
            if args.get("description").is_none() {
                return Err("description is required: what pressing the button does, in a sentence".into());
            }
            Ok(
                json!({ "id": "b1", "name": "Run tests", "prompt": "Run the tests.", "x": 2352, "y": 0, "w": 112, "h": 32 }),
            )
        })
    }
    fn look_at_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Look, ToolError> {
        self.record(json!(["lookAtBoard", project_id, self_id, args]));
        if args.get("around") == Some(&json!("nope")) {
            return Err("“nope” isn’t drawn on this board; list_board lists what’s there".into());
        }
        Ok(Look {
            png: b"\x89PNG fake".to_vec(),
            key: json!({ "tags": { "c1": { "id": "s1", "kind": "card" } } }),
        })
    }
}

fn server(mock: Mock) -> McpServer<Mock> {
    McpServer::new("9.9.9", Some(mock))
}

fn mock(server: &McpServer<Mock>) -> &Mock {
    server.handlers().unwrap()
}

async fn call(server: &McpServer<Mock>, session_id: &str, name: &str, args: Option<Value>) -> Value {
    let mut params = json!({ "name": name });
    if let Some(args) = args {
        params["arguments"] = args;
    }
    server
        .answer(
            session_id,
            &json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": params }),
        )
        .await
}

/// The reply's text, parsed as the JSON it holds.
fn parsed(reply: &Value) -> Value {
    serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn text(reply: &Value) -> &str {
    reply["result"]["content"][0]["text"].as_str().unwrap()
}

async fn tool_names(server: &McpServer<Mock>, session_id: &str) -> Vec<String> {
    let reply = server
        .answer(session_id, &json!({ "id": 1, "method": "tools/list" }))
        .await;
    reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn protocol_answers_initialize_in_the_version_asked_for() {
    let server = server(Mock::default());
    let reply = server
        .answer(
            "s1",
            &json!({ "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }),
        )
        .await;
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply["id"], 1);
    let result = &reply["result"];
    assert_eq!(result["protocolVersion"], "2025-03-26");
    assert_eq!(result["capabilities"], json!({ "tools": {} }));
    assert_eq!(result["serverInfo"], json!({ "name": "nodus", "version": "9.9.9" }));
    assert!(result["instructions"].as_str().unwrap().contains("create_note"));
    assert!(result["instructions"].as_str().unwrap().contains("list_board"));
}

#[tokio::test]
async fn protocol_answers_ping_and_unknown_methods_with_an_error() {
    let server = server(Mock::default());
    assert_eq!(
        server.answer("s1", &json!({ "id": 2, "method": "ping" })).await,
        json!({ "jsonrpc": "2.0", "id": 2, "result": {} })
    );
    assert_eq!(
        server
            .answer("s1", &json!({ "id": 3, "method": "resources/list" }))
            .await,
        json!({ "jsonrpc": "2.0", "id": 3, "error": { "code": -32601, "message": "Unknown method resources/list" } })
    );
}

#[tokio::test]
async fn protocol_gives_every_session_the_note_and_view_tools_and_action_runs_the_session_tools_too() {
    let server = server(Mock::default());
    // The drawing tools came after 0.9.4 (TOOL-101), and the chat's after them (TOOLCHAT-001).
    let common = [
        "create_note",
        "update_note",
        "list_notes",
        "list_projects",
        "create_project",
        "archive_self",
        "list_board",
        "look_at_board",
        "draw_on_board",
        "update_drawing",
        "erase_from_board",
        // TOOL-122: changing what's there, with the drawing tools.
        "change_board",
        // TOOL-116: frames, after the drawing tools.
        "create_frame",
        // RAIL-151: making rails, after frames.
        "create_rail",
        // TOOL-117: starting sessions, after rails.
        "create_session",
        // RAIL-152: making a ticket, after sessions.
        "create_ticket",
        // 31 BTN-050: making a button, after a ticket.
        "create_button",
        // RAIL-130: rails, after the drawing tools.
        "list_rails",
        "add_tickets",
        // RAIL-150
        "delete_ticket",
        // RAIL-171
        "mark_ticket_done",
        // DOC-136: docs, after the rail tools.
        "create_doc",
        "open_doc",
        "create_view",
        "update_view",
        "get_view",
        "list_views",
        "show_visual",
        "ask",
        "show_page",
    ];
    assert_eq!(tool_names(&server, "s1").await, common);
    let mut run = common.to_vec();
    run.extend(["list_sessions", "archive_sessions"]);
    assert_eq!(tool_names(&server, RUN).await, run);
    // A ticket's session reports on it, last.
    let mut ticket = common.to_vec();
    ticket.push("finish_ticket");
    assert_eq!(tool_names(&server, TICKET).await, ticket);
    // RAIL-130: a rail's brain has its five, last.
    let mut brain = common.to_vec();
    brain.extend(["set_needs", "split_ticket", "let_through", "set_pace", "retry_ticket"]);
    assert_eq!(tool_names(&server, BRAIN).await, brain);
    // DOC-115: a doc's Claude answers comments, last.
    let mut doc_claude = common.to_vec();
    doc_claude.push("reply_to_comment");
    assert_eq!(tool_names(&server, DOC_CLAUDE).await, doc_claude);
}

#[tokio::test]
async fn tools_keep_reply_to_comment_to_a_docs_claude() {
    // DOC-115
    let server = server(Mock::default());
    let args = json!({ "comment_id": "c1", "text": "Per seat." });
    for other in ["s1", TICKET, BRAIN, RUN] {
        let reply = call(&server, other, "reply_to_comment", Some(args.clone())).await;
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(text(&reply), "reply_to_comment is only for a doc’s Claude");
    }
    assert!(mock(&server).called("replyToComment").is_empty());
    let reply = call(&server, DOC_CLAUDE, "reply_to_comment", Some(args.clone())).await;
    assert_eq!(parsed(&reply), json!({ "ok": true }));
    assert_eq!(
        mock(&server).called("replyToComment"),
        vec![json!(["replyToComment", DOC_CLAUDE, args])]
    );
    // Its description, word for word.
    let listed = server
        .answer(DOC_CLAUDE, &json!({ "id": 1, "method": "tools/list" }))
        .await;
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "reply_to_comment")
        .unwrap()
        .clone();
    assert_eq!(
        tool["description"],
        "Replies in a comment thread on the doc you look after, on the user's Nodus board. Use it to answer a comment that mentions @Claude; Nodus sends you the thread and its id. Keep it short: what you found, or what you changed in the doc."
    );
    assert_eq!(tool["inputSchema"]["required"], json!(["comment_id", "text"]));
}

#[tokio::test]
async fn tools_keep_the_brains_tools_to_a_rails_brain() {
    let server = server(Mock::default());
    for tool in ["set_needs", "split_ticket", "let_through", "set_pace", "retry_ticket"] {
        let reply = call(&server, TICKET, tool, Some(json!({ "ticket": "T-1" }))).await;
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(text(&reply), format!("{tool} is only for a rail’s brain"));
    }
    assert!(mock(&server).called("brainTool").is_empty());
    let reply = call(&server, BRAIN, "let_through", Some(json!({ "tickets": ["T-1"] }))).await;
    assert_eq!(parsed(&reply), json!({ "ok": true }));
    assert_eq!(
        mock(&server).called("brainTool"),
        vec![json!(["brainTool", BRAIN, "let_through", { "tickets": ["T-1"] }])]
    );
}

#[tokio::test]
async fn tools_keep_finish_ticket_to_a_ticket_session() {
    let server = server(Mock::default());
    let reply = call(
        &server,
        "s1",
        "finish_ticket",
        Some(json!({ "done": true, "summary": "x" })),
    )
    .await;
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(text(&reply), "finish_ticket is only for a session working on a ticket");
    assert!(mock(&server).called("finishTicket").is_empty());
    let reply = call(
        &server,
        TICKET,
        "finish_ticket",
        Some(json!({ "done": true, "summary": "x" })),
    )
    .await;
    assert_eq!(parsed(&reply), json!({ "ok": true, "ticket": "T-1" }));
    // RAIL-136: with no rails here, list_rails lists none and add_tickets says so.
    assert_eq!(
        parsed(&call(&server, "s1", "list_rails", None).await),
        json!({ "rails": [] })
    );
    let reply = call(&server, "s1", "add_tickets", Some(json!({ "tickets": [] }))).await;
    assert_eq!(text(&reply), "Rails aren’t on server boards yet");
    // RAIL-150: nor can it delete one, from any session.
    for session in ["s1", TICKET, BRAIN] {
        let reply = call(&server, session, "delete_ticket", Some(json!({ "ticket": "T-1" }))).await;
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(text(&reply), "Rails aren’t on server boards yet");
    }
}

#[tokio::test]
async fn tools_let_every_session_mark_a_ticket_done() {
    // RAIL-171: any session, a ticket's and a brain's too, on its own board.
    let server = server(Mock::default());
    let args = json!({ "rail": "Code", "ticket": "T-1", "summary": "Merged #12." });
    for session in ["s1", RUN, TICKET, BRAIN, DOC_CLAUDE] {
        let reply = call(&server, session, "mark_ticket_done", Some(args.clone())).await;
        assert_eq!(parsed(&reply), json!({ "ok": true, "ticket": "T-1" }), "{session}");
    }
    assert_eq!(
        mock(&server).called("markTicketDone"),
        ["s1", RUN, TICKET, BRAIN, DOC_CLAUDE]
            .map(|session| json!(["markTicketDone", "p1", session, args]))
            .to_vec()
    );
    // Its description and inputs, word for word.
    let listed = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "mark_ticket_done")
        .unwrap()
        .clone();
    assert_eq!(
        tool["description"],
        "Marks a ticket on a rail on this session’s Nodus board done, as its Mark done does, with your report: a two- or three-sentence summary of what was done, and the pull requests’ URLs. A session working on it is stopped first. Then its rail’s arrows send it on to the next rails; send_to picks which of them it goes to, and [] keeps it done on this rail. Use it when the user asks for a ticket to be marked done, such as one whose work was finished after its try ended. Not for the ticket you’re working on: report on that one with finish_ticket."
    );
    assert_eq!(tool["inputSchema"]["required"], json!(["ticket", "summary"]));
    let inputs: Vec<&str> = tool["inputSchema"]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(inputs, ["rail", "ticket", "summary", "pull_requests", "send_to"]);
}

#[test]
fn protocol_allows_every_tool_by_name_and_keeps_the_token_out_of_the_config() {
    assert_eq!(
        BOARD_TOOL_RULES,
        [
            "mcp__nodus__create_note",
            "mcp__nodus__update_note",
            "mcp__nodus__list_notes",
            "mcp__nodus__list_projects",
            "mcp__nodus__create_project",
            "mcp__nodus__archive_self",
            "mcp__nodus__list_board",
            "mcp__nodus__look_at_board",
            "mcp__nodus__draw_on_board",
            "mcp__nodus__update_drawing",
            "mcp__nodus__erase_from_board",
            "mcp__nodus__change_board",
            "mcp__nodus__create_frame",
            "mcp__nodus__create_rail",
            "mcp__nodus__create_session",
            "mcp__nodus__create_ticket",
            // 31 BTN-050
            "mcp__nodus__create_button",
            "mcp__nodus__list_rails",
            "mcp__nodus__add_tickets",
            "mcp__nodus__delete_ticket",
            // RAIL-171
            "mcp__nodus__mark_ticket_done",
            "mcp__nodus__create_doc",
            "mcp__nodus__open_doc",
            "mcp__nodus__create_view",
            "mcp__nodus__update_view",
            "mcp__nodus__get_view",
            "mcp__nodus__list_views",
            "mcp__nodus__show_visual",
            "mcp__nodus__ask",
            "mcp__nodus__show_page",
            "mcp__nodus__list_sessions",
            "mcp__nodus__archive_sessions",
            "mcp__nodus__goal_update",
            "mcp__nodus__goal_finish",
            "mcp__nodus__start_session",
            "mcp__nodus__message_session",
            "mcp__nodus__finish_ticket",
            "mcp__nodus__set_needs",
            "mcp__nodus__split_ticket",
            "mcp__nodus__let_through",
            "mcp__nodus__set_pace",
            "mcp__nodus__retry_ticket",
            // DOC-136: a doc's Claude's.
            "mcp__nodus__reply_to_comment",
        ]
    );
    let config: Value = serde_json::from_str(BOARD_MCP_CONFIG).unwrap();
    let nodus = &config["mcpServers"]["nodus"];
    assert_eq!(nodus["url"], "http://127.0.0.1:${NODUS_PORT}/mcp");
    assert_eq!(
        nodus["headers"],
        json!({ "Authorization": "Bearer ${NODUS_TOKEN}", "X-Nodus-Session": "${NODUS_SESSION}" })
    );
}

#[tokio::test]
async fn tools_create_a_note_dropping_a_colour_that_is_not_one_of_the_boards() {
    let server = server(Mock::default());
    let reply = call(
        &server,
        "s1",
        "create_note",
        Some(json!({ "text": "Findings", "color": "chartreuse" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("createNote"),
        [json!(["createNote", "p1", "s1", { "text": "Findings", "color": null }])]
    );
    assert_eq!(reply["id"], 7);
    assert_eq!(parsed(&reply), json!({ "noteId": "n1" }));
}

#[tokio::test]
async fn tools_update_a_note_by_id() {
    let server = server(Mock::default());
    call(
        &server,
        "s1",
        "update_note",
        Some(json!({ "note_id": "n1", "color": "green" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("updateNote"),
        [json!(["updateNote", "p1", "n1", { "text": null, "color": "green" }])]
    );
    let reply = call(&server, "s1", "update_note", Some(json!({ "text": "no id" }))).await;
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(text(&reply), "note_id is required");
}

#[tokio::test]
async fn tools_list_notes_and_archive_the_calling_session() {
    let server = server(Mock::default());
    call(&server, "s1", "list_notes", None).await;
    assert_eq!(mock(&server).called("listNotes"), [json!(["listNotes", "p1", "s1"])]);
    call(&server, "s1", "archive_self", None).await;
    assert_eq!(
        mock(&server).called("archiveSelf"),
        [json!(["archiveSelf", "p1", "s1"])]
    );
}

#[tokio::test]
async fn tools_write_change_and_read_notes_on_another_projects_board_by_its_id_or_name() {
    let server = server(Mock::default());
    call(
        &server,
        "s1",
        "create_note",
        Some(json!({ "text": "For the docs", "project": "Docs" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("createNote"),
        [json!(["createNote", "p2", "s1", { "text": "For the docs", "color": null }])]
    );
    call(
        &server,
        "s1",
        "update_note",
        Some(json!({ "note_id": "n1", "text": "Revised", "project": "p2" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("updateNote"),
        [json!(["updateNote", "p2", "n1", { "text": "Revised", "color": null }])]
    );
    call(&server, "s1", "list_notes", Some(json!({ "project": "p2" }))).await;
    assert_eq!(mock(&server).called("listNotes"), [json!(["listNotes", "p2", "s1"])]);
}

#[tokio::test]
async fn tools_say_so_when_the_project_isnt_one_and_write_nothing() {
    let server = server(Mock::default());
    let reply = call(
        &server,
        "s1",
        "create_note",
        Some(json!({ "text": "Lost", "project": "Nowhere" })),
    )
    .await;
    assert_eq!(
        reply["result"],
        json!({
            "content": [{ "type": "text", "text": "There’s no project called “Nowhere”; list_projects lists them" }],
            "isError": true
        })
    );
    assert!(mock(&server).called("createNote").is_empty());
}

#[tokio::test]
async fn tools_list_projects_and_add_one() {
    let server = server(Mock::default());
    call(&server, "s1", "list_projects", None).await;
    assert_eq!(mock(&server).called("listProjects"), [json!(["listProjects", "p1"])]);
    let reply = call(
        &server,
        "s1",
        "create_project",
        Some(json!({ "path": "~/Code/new-app", "name": "New app" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("createProject"),
        [json!(["createProject", "~/Code/new-app", "New app"])]
    );
    assert_eq!(parsed(&reply), json!({ "projectId": "p3" }));
}

#[tokio::test]
async fn tools_keep_the_session_tools_to_action_runs() {
    let server = server(Mock::default());
    let reply = call(&server, "s1", "list_sessions", None).await;
    assert_eq!(reply["result"]["isError"], true);
    assert_eq!(text(&reply), "list_sessions is only for action runs");
    let reply = call(
        &server,
        "s1",
        "archive_sessions",
        Some(json!({ "session_ids": ["s2"] })),
    )
    .await;
    assert_eq!(reply["result"]["isError"], true);
    assert!(mock(&server).called("listSessions").is_empty());
    assert!(mock(&server).called("archiveSessions").is_empty());
}

#[tokio::test]
async fn tools_let_an_action_run_list_and_archive_sessions() {
    let server = server(Mock::default());
    call(
        &server,
        RUN,
        "list_sessions",
        Some(json!({ "include_archived": "yes" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("listSessions"),
        [json!(["listSessions", "p1", RUN, false])]
    );
    call(
        &server,
        RUN,
        "archive_sessions",
        Some(json!({ "session_ids": ["s2", 3, null, "s3"], "force": true })),
    )
    .await;
    assert_eq!(
        mock(&server).called("archiveSessions"),
        [json!(["archiveSessions", "p1", RUN, ["s2", "s3"], true])]
    );
}

#[tokio::test]
async fn tools_turn_failures_into_tool_errors_claude_can_read() {
    let server = server(Mock {
        fail_create_note: true,
        ..Mock::default()
    });
    let reply = call(&server, "s1", "create_note", Some(json!({ "text": "" }))).await;
    assert_eq!(
        reply["result"],
        json!({ "content": [{ "type": "text", "text": "A note needs some text" }], "isError": true })
    );
    let reply = call(&server, "gone", "list_notes", None).await;
    assert_eq!(text(&reply), "This session is no longer on a Nodus board");
    let reply = call(&server, "s1", "delete_everything", None).await;
    assert_eq!(text(&reply), "Unknown tool delete_everything");
}

#[tokio::test]
async fn tools_create_and_update_views_answering_once_the_handler_is_done() {
    let server = server(Mock::default());
    let created = call(
        &server,
        "s1",
        "create_view",
        Some(json!({ "title": "Deploys", "html": "<p>hi</p>" })),
    )
    .await;
    assert_eq!(
        mock(&server).called("createView"),
        [json!(["createView", "p1", "s1", { "title": "Deploys", "html": "<p>hi</p>" }])]
    );
    assert_eq!(parsed(&created), json!({ "view_id": "v1" }));
    let updated = call(&server, "s1", "update_view", Some(json!({ "data": { "count": 3 } }))).await;
    assert_eq!(
        mock(&server).called("updateView"),
        [json!(["updateView", "p1", "s1", { "data": { "count": 3 } }])]
    );
    assert_eq!(parsed(&updated), json!({ "view_id": "v1", "version": 2 }));
}

#[tokio::test]
async fn tools_read_a_view_by_id_or_the_callers_own_when_it_leaves_the_id_out() {
    let server = server(Mock::default());
    call(&server, "s1", "get_view", Some(json!({ "view_id": "v1" }))).await;
    call(&server, "s1", "get_view", None).await;
    assert_eq!(
        mock(&server).called("getView"),
        [
            json!(["getView", "p1", "s1", "v1"]),
            json!(["getView", "p1", "s1", "undefined"])
        ]
    );
    call(&server, "s1", "list_views", None).await;
    assert_eq!(mock(&server).called("listViews"), [json!(["listViews", "p1", "s1"])]);
}

#[tokio::test]
async fn tools_report_a_view_tool_that_fails_as_they_do_any_other() {
    let server = server(Mock {
        fail_update_view: true,
        ..Mock::default()
    });
    let reply = call(&server, "s1", "update_view", Some(json!({ "view_id": "nope" }))).await;
    assert_eq!(
        reply["result"],
        json!({ "content": [{ "type": "text", "text": "There’s no view with that id on this board" }], "isError": true })
    );
}

#[tokio::test]
async fn tools_say_the_board_isnt_there_before_handlers_are_given() {
    // TOOL-025, and tools/list without handlers lists an ordinary session's tools.
    let server: McpServer<Mock> = McpServer::new("9.9.9", None);
    let reply = call_none(&server).await;
    assert_eq!(reply["result"]["content"][0]["text"], "The board is not available");
    let tools = server.answer(RUN, &json!({ "id": 1, "method": "tools/list" })).await;
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 30);
}

async fn call_none(server: &McpServer<Mock>) -> Value {
    server
        .answer(
            "s1",
            &json!({ "id": 1, "method": "tools/call", "params": { "name": "list_notes" } }),
        )
        .await
}

#[tokio::test]
async fn tools_take_arguments_only_when_they_are_an_object() {
    // TOOL-022: an array is an object too; anything else is {}.
    let server = server(Mock::default());
    for args in [json!("text"), json!(5), Value::Null] {
        call(&server, "s1", "create_view", Some(args)).await;
    }
    call(&server, "s1", "create_view", Some(json!([1]))).await;
    let args: Vec<Value> = mock(&server)
        .called("createView")
        .iter()
        .map(|c| c[3].clone())
        .collect();
    assert_eq!(args, [json!({}), json!({}), json!({}), json!([1])]);
}

#[tokio::test]
async fn tools_check_the_note_id_before_the_project() {
    // TOOL-031
    let server = server(Mock::default());
    let reply = call(
        &server,
        "s1",
        "update_note",
        Some(json!({ "note_id": 5, "project": "Nowhere" })),
    )
    .await;
    assert_eq!(text(&reply), "note_id is required");
}

#[tokio::test]
async fn tools_draw_on_this_sessions_own_board_passing_the_arguments_through() {
    // TOOL-101: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let shapes = json!({ "shapes": [{ "key": "a", "kind": "rect", "text": "API" }], "project": "p2" });
    let drawn = call(&server, "s1", "draw_on_board", Some(shapes.clone())).await;
    assert_eq!(parsed(&drawn), json!({ "shapes": { "a": "sh1" }, "links": [] }));
    call(
        &server,
        "s1",
        "update_drawing",
        Some(json!({ "items": [{ "id": "sh1", "x": 5 }] })),
    )
    .await;
    call(&server, "s1", "erase_from_board", Some(json!({ "ids": ["sh1"] }))).await;
    call(&server, RUN, "list_board", None).await;
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["drawOnBoard", "p1", "s1", shapes]),
            json!(["updateDrawing", "p1", "s1", { "items": [{ "id": "sh1", "x": 5 }] }]),
            json!(["eraseFromBoard", "p1", "s1", { "ids": ["sh1"] }]),
            json!(["listBoard", "p1", RUN]),
        ]
    );
    // A session that left the board can't draw on it.
    let gone = call(&server, "gone", "draw_on_board", Some(json!({}))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_change_what_is_on_the_board_and_the_instructions_name_it() {
    // TOOL-122: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "changes": [
        { "do": "line_up", "ids": ["n1", "n2", "n3"] },
        { "do": "color", "ids": ["n1"], "color": "green" },
    ] });
    let changed = call(&server, "s1", "change_board", Some(args.clone())).await;
    assert_eq!(parsed(&changed), json!({ "changed": ["n1"] }));
    assert_eq!(mock(&server).calls(), [json!(["changeBoard", "p1", "s1", args])]);
    let tools = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "change_board")
        .unwrap()
        .clone();
    let schema = &tool["inputSchema"];
    assert_eq!(schema["required"], json!(["changes"]));
    let item = &schema["properties"]["changes"]["items"];
    assert_eq!(item["required"], json!(["do"]));
    assert_eq!(
        item["properties"]["do"]["enum"],
        json!([
            "move", "resize", "line_up", "color", "restyle", "link", "unlink", "group", "ungroup", "frame", "remove"
        ])
    );
    assert_eq!(item["properties"]["as"]["enum"], json!(["row", "column", "grid"]));
    assert_eq!(item["properties"]["color"]["enum"].as_array().unwrap().len(), 8);
    let description = tool["description"].as_str().unwrap();
    assert!(description.contains("change the user’s own things only when they ask"));
    assert!(description.contains("one ⌘Z takes back all you changed in a turn"));
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains(
        "change_board moves, lines up, colours, links, groups, frames or removes anything, update_drawing and erase_from_board drawings; the user’s only when they ask."
    ));
    // The sentences tightened for it keep their meaning.
    for kept in [
        "look_at_board shows it as a picture, with sketches words can’t describe: look when the user points at something there.",
        "when a small sketch, picture or mark says it better: keep it small, near your card.",
        "For a view, dashboard, chart or other custom UI, use create_view",
        "call create_doc instead of replying with it. open_doc puts up a file.",
    ] {
        assert!(instructions.contains(kept), "{kept}");
    }
    assert_eq!(instructions.encode_utf16().count(), 2046);
}

#[tokio::test]
async fn tools_put_docs_on_this_sessions_own_board_passing_the_arguments_through() {
    // DOC-130, DOC-132: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "path": "docs/spec.md", "markdown": "# Spec", "replace": true, "project": "p2" });
    let made = call(&server, "s1", "create_doc", Some(args.clone())).await;
    assert_eq!(
        parsed(&made),
        json!({ "doc_id": "d1", "path": "docs/spec.md", "card": "new" })
    );
    let opened = call(&server, TICKET, "open_doc", Some(json!({ "path": "docs/spec.md" }))).await;
    assert_eq!(parsed(&opened)["card"], "existing");
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createDoc", "p1", "s1", args]),
            json!(["openDoc", "p1", TICKET, { "path": "docs/spec.md" }]),
        ]
    );
    let gone = call(&server, "gone", "create_doc", Some(json!({}))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_the_doc_tools_and_the_instructions_name_them() {
    // DOC-130, DOC-132, DOC-137
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap().clone();
    let create = tool("create_doc");
    assert!(
        create["description"]
            .as_str()
            .unwrap()
            .starts_with("Writes a markdown file in this project, not committed, and puts it on the user's Nodus board as a doc card beside your card.")
    );
    assert_eq!(create["inputSchema"]["required"], json!(["path", "markdown"]));
    assert_eq!(create["inputSchema"]["properties"]["replace"]["type"], "boolean");
    let open = tool("open_doc");
    assert!(
        open["description"]
            .as_str()
            .unwrap()
            .starts_with("Puts a markdown file from this project")
    );
    assert_eq!(open["inputSchema"]["required"], json!(["path"]));
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.ends_with(
        " Rails are work queues (create_rail, list_rails): add_tickets adds tickets, create_ticket one, loose or on a rail. For a spec, plan or doc, call create_doc instead of replying with it. open_doc puts up a file."
    ));
    assert!(
        instructions.contains("The board also holds shapes, frames (create_frame), buttons (create_button) and links")
    );
    assert_eq!(instructions.encode_utf16().count(), 2046);
}

#[tokio::test]
async fn tools_make_frames_on_this_sessions_own_board_passing_the_arguments_through() {
    // TOOL-116: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "name": "Ideas", "around": ["n1", "n2"], "project": "p2" });
    let made = call(&server, "s1", "create_frame", Some(args.clone())).await;
    assert_eq!(parsed(&made)["frame_id"], "f1");
    let failed = call(
        &server,
        TICKET,
        "create_frame",
        Some(json!({ "name": "X", "around": ["nope"] })),
    )
    .await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        text(&failed),
        "around[0]: there’s nothing with the id “nope” on this board; list_board lists what’s there"
    );
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createFrame", "p1", "s1", args]),
            json!(["createFrame", "p1", TICKET, { "name": "X", "around": ["nope"] }]),
        ]
    );
    let gone = call(&server, "gone", "create_frame", Some(json!({ "name": "X" }))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_create_frame_and_the_instructions_name_it() {
    // TOOL-116, FRAME-041
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let frame = tools.iter().find(|t| t["name"] == "create_frame").unwrap();
    assert!(
        frame["description"]
            .as_str()
            .unwrap()
            .starts_with("Puts a frame on the user’s Nodus board: a named, tinted box")
    );
    let schema = &frame["inputSchema"];
    assert_eq!(schema["required"], json!(["name"]));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["name", "around", "at", "w", "h", "color"]);
    assert_eq!(schema["properties"]["around"]["items"]["type"], "string");
    // at is a point, or a frame's id from list_board.
    let at = schema["properties"]["at"]["anyOf"].as_array().unwrap();
    assert_eq!(at[0]["required"], json!(["x", "y"]));
    assert_eq!(at[1]["type"], "string");
    assert_eq!(
        schema["properties"]["color"]["enum"],
        json!(["blue", "purple", "pink", "red", "orange", "yellow", "green", "graphite"])
    );
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("frames (create_frame)"));
    // The other tools' sentences keep their meaning.
    assert!(instructions.contains("call show_page to put a page beside your card"));
    assert!(instructions.contains("keep it small, near your card"));
    assert!(instructions.contains("look when the user points at something there"));
}

#[tokio::test]
async fn tools_make_rails_on_this_sessions_own_board_passing_the_arguments_through() {
    // RAIL-151: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "name": "Review", "job": "Review the pull request.", "after": [{ "rail": "Release" }] });
    let made = call(&server, "s1", "create_rail", Some(args.clone())).await;
    assert_eq!(parsed(&made)["id"], "r1");
    assert_eq!(parsed(&made)["name"], "Review");
    let failed = call(
        &server,
        BRAIN,
        "create_rail",
        Some(json!({ "name": "X", "after": ["Ship"] })),
    )
    .await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        text(&failed),
        "after[0]: there’s no rail called “Ship”. Its rails: Code."
    );
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createRail", "p1", "s1", args]),
            json!(["createRail", "p1", BRAIN, { "name": "X", "after": ["Ship"] }]),
        ]
    );
    let gone = call(&server, "gone", "create_rail", Some(json!({ "name": "X" }))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_create_rail_and_the_instructions_name_it() {
    // RAIL-151
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let rail = tools.iter().find(|t| t["name"] == "create_rail").unwrap();
    assert!(
        rail["description"]
            .as_str()
            .unwrap()
            .starts_with("Puts a new rail on the user’s Nodus board: a work queue")
    );
    let schema = &rail["inputSchema"];
    assert_eq!(schema["required"], json!(["name"]));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        ["name", "job", "processor", "pace", "brain", "checks", "after", "at"]
    );
    assert_eq!(
        schema["properties"]["processor"]["enum"],
        json!(["fresh", "session", "none"])
    );
    assert_eq!(
        (
            &schema["properties"]["pace"]["minimum"],
            &schema["properties"]["pace"]["maximum"]
        ),
        (&json!(1), &json!(8))
    );
    assert_eq!(schema["properties"]["brain"]["type"], "boolean");
    let arrow = &schema["properties"]["after"]["items"];
    assert_eq!(arrow["required"], json!(["rail"]));
    assert_eq!(arrow["properties"]["transfer"]["enum"], json!(["move", "copy"]));
    // at is a point, or a frame's id from list_board, as create_frame's is.
    let at = schema["properties"]["at"]["anyOf"].as_array().unwrap();
    assert_eq!(at[0]["required"], json!(["x", "y"]));
    assert_eq!(at[1]["type"], "string");
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("Rails are work queues (create_rail, list_rails):"));
    // The sentences tightened for it keep their meaning.
    assert!(instructions.contains("use create_view, which hands the building to its own session;"));
    assert!(instructions.contains("look_at_board shows it as a picture, with sketches"));
}

#[tokio::test]
async fn tools_start_sessions_on_this_sessions_own_board_passing_the_arguments_through() {
    // TOOL-117: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "prompt": "Write the release notes.", "title": "Notes", "model": "haiku" });
    let started = call(&server, "s1", "create_session", Some(args.clone())).await;
    assert_eq!(parsed(&started)["session_id"], "s2");
    let failed = call(&server, RUN, "create_session", Some(json!({ "title": "X" }))).await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        text(&failed),
        "prompt is required: the new session’s first message, its whole brief"
    );
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createSession", "p1", "s1", args]),
            json!(["createSession", "p1", RUN, { "title": "X" }]),
        ]
    );
    let gone = call(&server, "gone", "create_session", Some(json!({ "prompt": "x" }))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_create_session_and_the_instructions_name_it() {
    // TOOL-117
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let start = tools.iter().find(|t| t["name"] == "create_session").unwrap();
    let description = start["description"].as_str().unwrap();
    assert!(
        description.starts_with("Starts another Claude Code session on the user’s Nodus board, as a card beside yours")
    );
    // It's the user's tokens: only when asked, and no waiting on it.
    assert!(description.contains("never start one unasked"));
    assert!(description.contains("you won’t hear from it"));
    let schema = &start["inputSchema"];
    assert_eq!(schema["required"], json!(["prompt"]));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["prompt", "title", "model", "at"]);
    assert_eq!(
        schema["properties"]["model"]["enum"],
        json!(["fable", "opus", "sonnet", "haiku"])
    );
    // at is a point, or a frame's id from list_board, as create_rail's is.
    let at = schema["properties"]["at"]["anyOf"].as_array().unwrap();
    assert_eq!(at[0]["required"], json!(["x", "y"]));
    assert_eq!(at[1]["type"], "string");
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    // A session the user asks for is a card, not one of Claude Code's subagents.
    assert!(instructions.contains(
        "Add a project (create_project), archive yourself (archive_self) or start a session or helper (create_session, a card, not a subagent) when the user asks."
    ));
    assert!(description.contains("Use it, not a subagent, when the user asks for another session"));
    // The sentences tightened for it keep their meaning.
    for kept in [
        "call show_visual (or a ```visual block with the same JSON).",
        "Prefer show_visual and ask; don't repeat in words what they show.",
        "Besides session cards, the board holds sticky notes and views.",
        "When the user asks you to put something on the board or note it, use create_note;",
        "and write one unasked only to help them come back to something later.",
        "For a view, dashboard, chart or other custom UI, use create_view",
        "Pass another project (list_projects) to note tools for its board.",
    ] {
        assert!(instructions.contains(kept), "{kept}");
    }
}

#[tokio::test]
async fn tools_make_tickets_on_this_sessions_own_board_passing_the_arguments_through() {
    // RAIL-152: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "title": "Fix the footer", "brief": "The footer overlaps the dock." });
    let made = call(&server, "s1", "create_ticket", Some(args.clone())).await;
    assert_eq!(parsed(&made)["number"], "T-7");
    let failed = call(
        &server,
        TICKET,
        "create_ticket",
        Some(json!({ "title": "X", "brief": "Y", "rail": "Ship" })),
    )
    .await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(text(&failed), "There’s no rail called “Ship”. Its rails: Code.");
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createTicket", "p1", "s1", args]),
            json!(["createTicket", "p1", TICKET, { "title": "X", "brief": "Y", "rail": "Ship" }]),
        ]
    );
    let gone = call(&server, "gone", "create_ticket", Some(json!({ "title": "X" }))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_create_ticket_and_the_instructions_name_it() {
    // RAIL-152
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let ticket = tools.iter().find(|t| t["name"] == "create_ticket").unwrap();
    let description = ticket["description"].as_str().unwrap();
    assert!(description.starts_with("Puts one ticket on the user’s Nodus board"));
    // Loose unless it's given a rail, and a loose one waits for the user.
    assert!(description.contains("Leave rail out and it sits loose on the board"));
    assert!(description.contains("doesn’t run until the user starts it"));
    let schema = &ticket["inputSchema"];
    assert_eq!(schema["required"], json!(["title", "brief"]));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["title", "brief", "done_when", "needs", "links", "rail", "at"]);
    for list in ["done_when", "needs", "links"] {
        assert_eq!(schema["properties"][list]["items"]["type"], "string", "{list}");
    }
    // at is a point, or a frame's id from list_board, as create_rail's is.
    let at = schema["properties"]["at"]["anyOf"].as_array().unwrap();
    assert_eq!(at[0]["required"], json!(["x", "y"]));
    assert_eq!(at[1]["type"], "string");
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains(
        "Rails are work queues (create_rail, list_rails): add_tickets adds tickets, create_ticket one, loose or on a rail."
    ));
    // The sentences tightened for it keep their meaning.
    assert!(instructions.contains(
        "The board also holds shapes, frames (create_frame), buttons (create_button) and links; list_board shows"
    ));
    assert!(instructions.contains("update_drawing and erase_from_board drawings; the user’s only when they ask."));
}

#[tokio::test]
async fn tools_make_buttons_on_this_sessions_own_board_but_not_from_a_buttons_run() {
    // 31 BTN-050: no project argument; the handlers check what Claude sent.
    let server = server(Mock::default());
    let args = json!({ "description": "Run the tests", "at": { "x": 600, "y": 400 } });
    let made = call(&server, "s1", "create_button", Some(args.clone())).await;
    assert_eq!(parsed(&made)["id"], "b1");
    let failed = call(&server, TICKET, "create_button", Some(json!({}))).await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        text(&failed),
        "description is required: what pressing the button does, in a sentence"
    );
    // A button's run is refused before the handlers hear of it.
    let run = call(&server, RUN, "create_button", Some(args.clone())).await;
    assert_eq!(run["result"]["isError"], true);
    assert_eq!(text(&run), "A button’s run can’t make buttons");
    assert_eq!(
        mock(&server).calls(),
        [
            json!(["createButton", "p1", "s1", args]),
            json!(["createButton", "p1", TICKET, {}]),
        ]
    );
    let gone = call(&server, "gone", "create_button", Some(json!({ "description": "X" }))).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

#[tokio::test]
async fn tools_describe_create_button_and_the_instructions_name_it() {
    // 31 BTN-050
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let button = tools.iter().find(|t| t["name"] == "create_button").unwrap();
    let description = button["description"].as_str().unwrap();
    assert!(description.starts_with("Puts a button on the user’s Nodus board"));
    assert!(description.contains("runs a prompt in a new session each time the user presses it"));
    assert!(description.contains("make it run on that schedule"));
    let schema = &button["inputSchema"];
    assert_eq!(schema["required"], json!(["description"]));
    let keys: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["description", "at"]);
    // at is a point, or a frame's id from list_board, as create_ticket's is.
    let at = schema["properties"]["at"]["anyOf"].as_array().unwrap();
    assert_eq!(at[0]["required"], json!(["x", "y"]));
    assert_eq!(at[1]["type"], "string");
    let init = server.answer("s1", &json!({ "id": 2, "method": "initialize" })).await;
    let instructions = init["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("frames (create_frame), buttons (create_button) and links;"));
    // The sentences tightened for it keep their meaning.
    for kept in [
        "For a mockup, comparison or small tool needing HTML, call show_page to put a page beside your card;",
        "use create_view, which hands the building to its own session;",
        "look_at_board shows it as a picture, with sketches words can’t describe:",
        "For a spec, plan or doc, call create_doc instead of replying with it.",
    ] {
        assert!(instructions.contains(kept), "{kept}");
    }
    assert_eq!(instructions.encode_utf16().count(), 2046);
}

#[tokio::test]
async fn tools_describe_the_drawing_tools_with_the_ink_colours_and_drawable_kinds() {
    let server = server(Mock::default());
    let reply = server.answer("s1", &json!({ "id": 1, "method": "tools/list" })).await;
    let tools = reply["result"]["tools"].as_array().unwrap();
    let tool = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap().clone();
    let draw = tool("draw_on_board");
    let shape = &draw["inputSchema"]["properties"]["shapes"]["items"];
    assert_eq!(
        shape["properties"]["kind"]["enum"],
        json!([
            "rect",
            "ellipse",
            "diamond",
            "cylinder",
            "parallelogram",
            "hexagon",
            "text",
            "image"
        ])
    );
    // TOOL-115: shapes' styles, and links' routes, heads, line and labels.
    assert_eq!(shape["properties"]["fill"]["enum"], json!(["soft", "none"]));
    assert_eq!(shape["properties"]["edge"]["enum"], json!(["solid", "dashed", "none"]));
    assert_eq!(shape["properties"]["text_size"]["enum"], json!(["s", "m", "l"]));
    assert_eq!(shape["properties"]["bold"]["type"], "boolean");
    let link = &draw["inputSchema"]["properties"]["links"]["items"]["properties"];
    assert_eq!(link["route"]["enum"], json!(["curved", "elbow", "straight"]));
    assert_eq!(link["start"]["enum"], json!(["none", "arrow", "open", "dot", "bar"]));
    assert_eq!(link["end"]["enum"], link["start"]["enum"]);
    assert_eq!(link["dashed"]["type"], "boolean");
    assert_eq!(link["labels"]["items"]["required"], json!(["text"]));
    let update = tool("update_drawing");
    let item = &update["inputSchema"]["properties"]["items"]["items"]["properties"];
    assert_eq!(
        item["kind"]["enum"],
        json!(["rect", "ellipse", "diamond", "cylinder", "parallelogram", "hexagon"])
    );
    for key in ["fill", "edge", "text_size", "bold"] {
        assert_eq!(
            item[key]["type"], shape["properties"][key]["type"],
            "update_drawing's items take {key}"
        );
        assert_eq!(item[key].get("enum"), shape["properties"][key].get("enum"));
    }
    let changed = &update["inputSchema"]["properties"]["links"]["items"]["properties"];
    for key in [
        "label", "labels", "color", "from", "to", "route", "start", "end", "dashed",
    ] {
        assert!(changed.get(key).is_some(), "update_drawing's links take {key}");
    }
    let mark = &draw["inputSchema"]["properties"]["ink"]["items"];
    assert_eq!(
        mark["properties"]["kind"]["enum"],
        json!(["pen", "arrow", "rect", "text", "circle", "underline"])
    );
    assert_eq!(mark["required"], json!(["kind"]));
    assert_eq!(
        shape["properties"]["color"]["enum"],
        json!(["graphite", "red", "orange", "green", "blue", "purple"])
    );
    assert_eq!(shape["required"], json!(["kind"]));
    assert_eq!(tool("erase_from_board")["inputSchema"]["required"], json!(["ids"]));
    // TOOL-114: a session draws when asked and on its own when it helps,
    // but changes and erases the user's drawings only when they ask.
    let description = |name: &str| tool(name)["description"].as_str().unwrap().to_owned();
    assert!(description("draw_on_board").contains("when the user asks"));
    assert!(description("draw_on_board").contains("on your own when"));
    assert!(description("update_drawing").contains("change the user’s own only when they ask"));
    assert!(description("erase_from_board").contains("erase the user’s own only when they ask"));
    let look = tool("look_at_board");
    let area = &look["inputSchema"]["properties"]["area"];
    assert_eq!(area["required"], json!(["x", "y", "w", "h"]));
    assert!(look["inputSchema"].get("required").is_none());
}

#[tokio::test]
async fn look_at_board_answers_with_the_picture_then_its_key() {
    // TOOL-111: an image block, base64 PNG, then the key as JSON.
    let server = server(Mock::default());
    let reply = call(&server, "s1", "look_at_board", Some(json!({ "around": "self" }))).await;
    let content = &reply["result"]["content"];
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mimeType"], "image/png");
    assert_eq!(content[0]["data"], "iVBORyBmYWtl");
    assert_eq!(content[1]["type"], "text");
    let key: Value = serde_json::from_str(content[1]["text"].as_str().unwrap()).unwrap();
    assert_eq!(key["tags"]["c1"]["id"], "s1");
    assert!(reply["result"].get("isError").is_none());
    assert_eq!(
        mock(&server).called("lookAtBoard"),
        [json!(["lookAtBoard", "p1", "s1", { "around": "self" }])]
    );
    // Its errors are tool errors, as the others' are.
    let failed = call(&server, "s1", "look_at_board", Some(json!({ "around": "nope" }))).await;
    assert_eq!(failed["result"]["isError"], true);
    assert_eq!(
        text(&failed),
        "“nope” isn’t drawn on this board; list_board lists what’s there"
    );
    let gone = call(&server, "gone", "look_at_board", None).await;
    assert_eq!(text(&gone), "This session is no longer on a Nodus board");
}

// ---------------------------------------------------------------------------
// Byte for byte against 0.9.4, and the tools added since

fn fixtures() -> Value {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/tools.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_config_and_rules_are_0_9_4s() {
    let fixtures = fixtures();
    assert_eq!(fixtures["mcpConfig"], BOARD_MCP_CONFIG);
    assert_eq!(fixtures["toolRules"], json!(BOARD_TOOL_RULES.as_slice()));
}

#[tokio::test]
async fn answers_as_0_9_4_does_on_macos_and_windows() {
    let fixtures = fixtures();
    for platform in ["darwin", "win32"] {
        let expected = &fixtures[platform];
        let awkward = json!({
            "at": 1_700_000_000_000_i64,
            "half": 0.5,
            "tiny": 1e-7,
            "huge": 1e21,
            "negativeZero": -0.0,
            "text": "quote \" backslash \\ tab \t newline \n control \u{1} del \u{7f} é \u{2028} 😀",
            "empty": {},
            "none": [],
            "nested": [{ "a": [1, [2, {}]] }],
            "nil": null
        });
        let server = McpServer::new(
            "9.9.9",
            Some(Mock {
                list_projects: Some(awkward),
                ..Mock::default()
            }),
        );
        let cases = [
            (
                "initialize",
                "s1",
                json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
            ),
            (
                "initializeAsked",
                "s1",
                json!({ "id": "one", "method": "initialize", "params": { "protocolVersion": "2025-03-26" } }),
            ),
            ("toolsListSession", "s1", json!({ "id": 2, "method": "tools/list" })),
            ("toolsListRun", RUN, json!({ "id": 3, "method": "tools/list" })),
            ("noId", "s1", json!({ "method": "ping" })),
            ("nullId", "s1", json!({ "id": null, "method": "ping" })),
            ("unknown", "s1", json!({ "id": 4, "method": "resources/list" })),
            (
                "pretty",
                "s1",
                json!({ "id": 5, "method": "tools/call", "params": { "name": "list_projects" } }),
            ),
            (
                "unknownTool",
                "s1",
                json!({ "id": 6, "method": "tools/call", "params": {} }),
            ),
            (
                "gone",
                "gone",
                json!({ "id": 7, "method": "tools/call", "params": { "name": "list_notes", "arguments": [] } }),
            ),
        ];
        for (name, session, message) in cases {
            let answer = js_json::to_string(&server.answer(session, &message).await).unwrap();
            assert_eq!(answer, expected[name].as_str().unwrap(), "{platform} {name}");
        }
    }
}

#[test]
fn the_config_names_the_hosts_path_and_session_header() {
    let config: Value = serde_json::from_str(BOARD_MCP_CONFIG).unwrap();
    let nodus = &config["mcpServers"]["nodus"];
    assert!(nodus["url"].as_str().unwrap().ends_with(nodus_host_proto::MCP_PATH));
    assert!(nodus["headers"].get(nodus_host_proto::MCP_SESSION_HEADER).is_some());
}

#[tokio::test]
async fn relays_through_the_host_client_always_with_a_reply() {
    // TOOL-014: the client sends back whatever the server answers.
    use nodus_sessions::client::BoardTools;
    let relay = nodus_tools::McpRelay(std::sync::Arc::new(server(Mock::default())));
    let reply = relay.answer("s1", json!({ "id": 9, "method": "ping" })).await;
    assert_eq!(reply, Ok(Some(json!({ "jsonrpc": "2.0", "id": 9, "result": {} }))));
}
