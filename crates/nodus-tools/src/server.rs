//! Answering the JSON-RPC requests the session host relays from a session's
//! `claude` process (boardTools.ts's `answerMcp`).

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use nodus_board::notes::NotePatch;
use nodus_domain::{FolderColor, json};
use serde_json::{Map, Value};

use crate::look::Look;
use crate::schema::{BOARD_SERVER, INSTRUCTIONS, PROTOCOL_VERSION, SESSION_TOOL_NAMES, ToolLists};
use crate::usage::ToolUse;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;

/// A boxed future, for trait methods.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// DOC-115: `reply_to_comment` from any session but a doc's Claude.
pub const ONLY_FOR_DOC_CLAUDE: &str = "reply_to_comment is only for a doc’s Claude";

/// Why a tool call failed: the message Claude reads (TOOL-024).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolError(pub String);

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ToolError {}

impl ToolError {
    /// The error's message, as `err.message` gives it.
    pub fn of(err: impl fmt::Display) -> Self {
        Self(err.to_string())
    }
}

impl From<String> for ToolError {
    fn from(message: String) -> Self {
        Self(message)
    }
}

impl From<&str> for ToolError {
    fn from(message: &str) -> Self {
        Self(message.to_owned())
    }
}

/// What the tools do on the board (boardTools.ts's `BoardToolHandlers`).
/// [`crate::StoreHandlers`] implements it on the store and the board; tests
/// give their own. A handler's values come back to Claude as pretty JSON.
pub trait BoardToolHandlers: Send + Sync {
    /// `projectIdForSession`: the project whose board the session is a node on.
    fn project_for_session(&self, session_id: &str) -> Option<String>;
    /// Whether the session is an action run, which gets the session tools too.
    fn is_run(&self, session_id: &str) -> bool;
    /// Whether the session pursues a goal, which gets the goal tools (GOAL-023).
    fn is_goal(&self, _session_id: &str) -> bool {
        false
    }
    /// GOAL-023, GOAL-025: a goal's session reporting back.
    fn goal_tool(&self, _self_id: &str, _finish: bool, _args: &Value) -> Result<Value, ToolError> {
        Err("Goals aren’t here".into())
    }
    /// Whether the session is its board's coordinator, which gets the action
    /// run's tools and its own (COORD-032).
    fn is_coordinator(&self, _session_id: &str) -> bool {
        false
    }
    /// COORD-033: `start_session`.
    fn start_session<'a>(&'a self, _self_id: &'a str, _args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err("Coordinators aren’t here".into()) })
    }
    /// COORD-034: `message_session`.
    fn message_session<'a>(&'a self, _self_id: &'a str, _args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err("Coordinators aren’t here".into()) })
    }
    /// RAIL-130: whether the session works on a ticket it was started for,
    /// which gets `finish_ticket`.
    fn is_ticket_session(&self, _session_id: &str) -> bool {
        false
    }
    /// RAIL-131: `list_rails`.
    fn list_rails(&self, _project_id: &str) -> Result<Value, ToolError> {
        Ok(serde_json::json!({ "rails": [] }))
    }
    /// RAIL-132: `add_tickets`.
    fn add_tickets(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::rails::NOT_ON_SERVERS.into())
    }
    /// RAIL-150: `delete_ticket`.
    fn delete_ticket(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::rails::NOT_ON_SERVERS.into())
    }
    /// RAIL-171: `mark_ticket_done`.
    fn mark_ticket_done<'a>(
        &'a self,
        _project_id: &'a str,
        _self_id: &'a str,
        _args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err(nodus_board::rails::NOT_ON_SERVERS.into()) })
    }
    /// RAIL-133: `finish_ticket`.
    fn finish_ticket(&self, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::rails::NOT_ON_A_TICKET.into())
    }
    /// RAIL-130: whether the session is a rail's brain, which gets its five
    /// tools.
    fn is_rail_brain(&self, _session_id: &str) -> bool {
        false
    }
    /// RAIL-134: one of a rail's brain's tools, `tool` by name.
    fn brain_tool<'a>(
        &'a self,
        _self_id: &'a str,
        tool: &'a str,
        _args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async move { Err(nodus_board::rails::brain::only_for_brain(tool).into()) })
    }
    /// DOC-115: whether the session is a doc's Claude, which gets
    /// `reply_to_comment`.
    fn is_doc_claude(&self, _session_id: &str) -> bool {
        false
    }
    /// DOC-115: `reply_to_comment`.
    fn reply_to_comment(&self, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(ONLY_FOR_DOC_CLAUDE.into())
    }
    /// DOC-130: `create_doc`.
    fn create_doc(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::docs::NOT_ON_SERVERS.into())
    }
    /// DOC-132: `open_doc`.
    fn open_doc(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::docs::NOT_ON_SERVERS.into())
    }
    /// Every project, saying which one `own` is.
    fn list_projects(&self, own: &str) -> Result<Value, ToolError>;
    /// Adds a folder as a project, making the folder if it isn't there.
    fn create_project(&self, folder: Option<&Value>, name: Option<&Value>) -> Result<Value, ToolError>;
    /// The id of the project `reference` names, by its id or its name.
    fn find_project(&self, reference: Option<&Value>) -> Result<String, ToolError>;
    /// The project's sessions, leaving out the calling run.
    fn list_sessions(&self, project_id: &str, self_id: &str, include_archived: bool) -> Result<Value, ToolError>;
    fn archive_sessions(
        &self,
        project_id: &str,
        self_id: &str,
        session_ids: &[String],
        force: bool,
    ) -> Result<Value, ToolError>;
    /// Archives the calling session once its turn ends.
    fn archive_self(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError>;
    fn list_notes(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError>;
    fn create_note(&self, project_id: &str, self_id: &str, note: &NotePatch) -> Result<Value, ToolError>;
    fn update_note(
        &self,
        project_id: &str,
        self_id: &str,
        note_id: &str,
        patch: &NotePatch,
    ) -> Result<Value, ToolError>;
    fn list_views(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError>;
    /// `view_id` as Claude gave it, None when it left it out.
    fn get_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<Value, ToolError>;
    /// Answers once the board has had a chance to load the page (VIEW-108).
    fn create_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>>;
    fn update_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>>;
    /// What's on the board and where, and the links touching the caller's card.
    fn list_board(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError>;
    /// The board, or the part of it `args` asks for, as a picture, with the
    /// key to the tags on it (TOOL-111).
    fn look_at_board(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Look, ToolError> {
        Err("The board can’t be shown as a picture here".into())
    }
    /// Draws shapes and links, `args` as Claude gave them.
    fn draw_on_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError>;
    /// Changes shapes and links, and moves cards, notes and views.
    fn update_drawing(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError>;
    /// Takes shapes and links off the board.
    fn erase_from_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError>;
    /// FRAME-041: `create_frame`, a frame round things or an empty one.
    fn create_frame(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err("Frames can’t be made on this board".into())
    }
    /// TOOL-122: `change_board`, changes to what's on the board.
    fn change_board(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err("This board can’t be changed here".into())
    }
    /// RAIL-151: `create_rail`, a rail with its arrows, and its brain when
    /// it's asked for one.
    fn create_rail<'a>(
        &'a self,
        _project_id: &'a str,
        _self_id: &'a str,
        _args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err(nodus_board::rails::NOT_ON_SERVERS.into()) })
    }
    /// TOOL-117: `create_session`, another session on the board, started by
    /// this one.
    fn create_session<'a>(
        &'a self,
        _project_id: &'a str,
        _self_id: &'a str,
        _args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err(crate::handlers::NO_SESSIONS_STARTED.into()) })
    }
    /// RAIL-152: `create_ticket`, one ticket on a rail or loose on the board.
    fn create_ticket(&self, _project_id: &str, _self_id: &str, _args: &Value) -> Result<Value, ToolError> {
        Err(nodus_board::rails::NOT_ON_SERVERS.into())
    }
    /// 31 BTN-050: `create_button`, a button Claude drafts from what it
    /// should do, on the board.
    fn create_button<'a>(
        &'a self,
        _project_id: &'a str,
        _self_id: &'a str,
        _args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        Box::pin(async { Err(crate::handlers::NO_BUTTONS.into()) })
    }
}

impl<H: BoardToolHandlers + ?Sized> BoardToolHandlers for Arc<H> {
    fn project_for_session(&self, session_id: &str) -> Option<String> {
        (**self).project_for_session(session_id)
    }
    fn is_run(&self, session_id: &str) -> bool {
        (**self).is_run(session_id)
    }
    fn is_goal(&self, session_id: &str) -> bool {
        (**self).is_goal(session_id)
    }
    fn goal_tool(&self, self_id: &str, finish: bool, args: &Value) -> Result<Value, ToolError> {
        (**self).goal_tool(self_id, finish, args)
    }
    fn is_coordinator(&self, session_id: &str) -> bool {
        (**self).is_coordinator(session_id)
    }
    fn start_session<'a>(&'a self, self_id: &'a str, args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).start_session(self_id, args)
    }
    fn message_session<'a>(&'a self, self_id: &'a str, args: &'a Value) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).message_session(self_id, args)
    }
    fn is_ticket_session(&self, session_id: &str) -> bool {
        (**self).is_ticket_session(session_id)
    }
    fn list_rails(&self, project_id: &str) -> Result<Value, ToolError> {
        (**self).list_rails(project_id)
    }
    fn add_tickets(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).add_tickets(project_id, self_id, args)
    }
    fn delete_ticket(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).delete_ticket(project_id, self_id, args)
    }
    fn mark_ticket_done<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).mark_ticket_done(project_id, self_id, args)
    }
    fn finish_ticket(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).finish_ticket(self_id, args)
    }
    fn is_rail_brain(&self, session_id: &str) -> bool {
        (**self).is_rail_brain(session_id)
    }
    fn brain_tool<'a>(
        &'a self,
        self_id: &'a str,
        tool: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).brain_tool(self_id, tool, args)
    }
    fn is_doc_claude(&self, session_id: &str) -> bool {
        (**self).is_doc_claude(session_id)
    }
    fn reply_to_comment(&self, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).reply_to_comment(self_id, args)
    }
    fn create_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).create_doc(project_id, self_id, args)
    }
    fn open_doc(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).open_doc(project_id, self_id, args)
    }
    fn list_projects(&self, own: &str) -> Result<Value, ToolError> {
        (**self).list_projects(own)
    }
    fn create_project(&self, folder: Option<&Value>, name: Option<&Value>) -> Result<Value, ToolError> {
        (**self).create_project(folder, name)
    }
    fn find_project(&self, reference: Option<&Value>) -> Result<String, ToolError> {
        (**self).find_project(reference)
    }
    fn list_sessions(&self, project_id: &str, self_id: &str, include_archived: bool) -> Result<Value, ToolError> {
        (**self).list_sessions(project_id, self_id, include_archived)
    }
    fn archive_sessions(
        &self,
        project_id: &str,
        self_id: &str,
        session_ids: &[String],
        force: bool,
    ) -> Result<Value, ToolError> {
        (**self).archive_sessions(project_id, self_id, session_ids, force)
    }
    fn archive_self(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        (**self).archive_self(project_id, self_id)
    }
    fn list_notes(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        (**self).list_notes(project_id, self_id)
    }
    fn create_note(&self, project_id: &str, self_id: &str, note: &NotePatch) -> Result<Value, ToolError> {
        (**self).create_note(project_id, self_id, note)
    }
    fn update_note(
        &self,
        project_id: &str,
        self_id: &str,
        note_id: &str,
        patch: &NotePatch,
    ) -> Result<Value, ToolError> {
        (**self).update_note(project_id, self_id, note_id, patch)
    }
    fn list_views(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        (**self).list_views(project_id, self_id)
    }
    fn get_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<Value, ToolError> {
        (**self).get_view(project_id, self_id, view_id)
    }
    fn create_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).create_view(project_id, self_id, args)
    }
    fn update_view<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).update_view(project_id, self_id, args)
    }
    fn list_board(&self, project_id: &str, self_id: &str) -> Result<Value, ToolError> {
        (**self).list_board(project_id, self_id)
    }
    fn look_at_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Look, ToolError> {
        (**self).look_at_board(project_id, self_id, args)
    }
    fn draw_on_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).draw_on_board(project_id, self_id, args)
    }
    fn update_drawing(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).update_drawing(project_id, self_id, args)
    }
    fn erase_from_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).erase_from_board(project_id, self_id, args)
    }
    fn create_frame(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).create_frame(project_id, self_id, args)
    }
    fn change_board(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).change_board(project_id, self_id, args)
    }
    fn create_rail<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).create_rail(project_id, self_id, args)
    }
    fn create_session<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).create_session(project_id, self_id, args)
    }
    fn create_ticket(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, ToolError> {
        (**self).create_ticket(project_id, self_id, args)
    }
    fn create_button<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> BoxFuture<'a, Result<Value, ToolError>> {
        (**self).create_button(project_id, self_id, args)
    }
}

/// The board tools' MCP server, as the app runs it behind the session host.
///
/// [`McpServer::answer`] answers one relayed request. It never fails: a tool
/// that fails answers with a tool error, and the host answers for an app
/// that isn't there (TOOL-011, nodus-host).
pub struct McpServer<H> {
    version: String,
    handlers: Option<H>,
    tools: ToolLists,
    /// Where each call that succeeded is counted (29 USAGE-170).
    usage: Option<Arc<dyn ToolUse>>,
}

impl<H: BoardToolHandlers> McpServer<H> {
    /// A server that says it's `version` (the app's, TOOL-017) and calls
    /// `handlers`; with none, every tool call fails with `The board is not
    /// available` (TOOL-025).
    pub fn new(version: impl Into<String>, handlers: Option<H>) -> Self {
        Self {
            version: version.into(),
            handlers,
            tools: ToolLists::new(),
            usage: None,
        }
    }

    /// The same server, telling `usage` what each call that succeeded used
    /// (29 USAGE-170).
    #[must_use]
    pub fn counting(mut self, usage: Arc<dyn ToolUse>) -> Self {
        self.usage = Some(usage);
        self
    }

    pub fn handlers(&self) -> Option<&H> {
        self.handlers.as_ref()
    }

    /// Answers a JSON-RPC request from a session's process, relayed by the
    /// session host. A tool call answers once it's done, which for a view's
    /// page means once the board has loaded it (TOOL-016 to TOOL-025).
    pub async fn answer(&self, session_id: &str, message: &Value) -> Value {
        let id = message.get("id");
        let method = message.get("method");
        let params = message.get("params");
        match method.and_then(Value::as_str) {
            Some("initialize") => {
                // TOOL-017
                let asked = params.and_then(|p| p.get("protocolVersion")).and_then(Value::as_str);
                reply(
                    id,
                    "result",
                    serde_json::json!({
                        "protocolVersion": asked.unwrap_or(PROTOCOL_VERSION),
                        "capabilities": { "tools": {} },
                        "serverInfo": { "name": BOARD_SERVER, "version": self.version },
                        "instructions": INSTRUCTIONS
                    }),
                )
            }
            // TOOL-018
            Some("ping") => reply(id, "result", Value::Object(Map::new())),
            Some("tools/list") => {
                // TOOL-019: no pagination cursor.
                let run = self.handlers.as_ref().is_some_and(|h| h.is_run(session_id));
                // GOAL-023: a goal's session also reports back.
                let goal = !run && self.handlers.as_ref().is_some_and(|h| h.is_goal(session_id));
                // COORD-032: the board's coordinator looks after the others.
                let coordinator = !run && !goal && self.handlers.as_ref().is_some_and(|h| h.is_coordinator(session_id));
                // RAIL-130: a rail's brain plans its tickets; a ticket's
                // session reports on its own.
                let brain = !run
                    && !goal
                    && !coordinator
                    && self.handlers.as_ref().is_some_and(|h| h.is_rail_brain(session_id));
                let ticket = !run
                    && !goal
                    && !coordinator
                    && !brain
                    && self.handlers.as_ref().is_some_and(|h| h.is_ticket_session(session_id));
                // DOC-115: a doc's Claude answers comments.
                let doc_claude = !run
                    && !goal
                    && !coordinator
                    && !brain
                    && !ticket
                    && self.handlers.as_ref().is_some_and(|h| h.is_doc_claude(session_id));
                let tools = if run {
                    &self.tools.run
                } else if goal {
                    &self.tools.goal
                } else if coordinator {
                    &self.tools.coordinator
                } else if brain {
                    &self.tools.brain
                } else if ticket {
                    &self.tools.ticket
                } else if doc_claude {
                    &self.tools.doc_claude
                } else {
                    &self.tools.session
                };
                reply(id, "result", serde_json::json!({ "tools": tools }))
            }
            Some("tools/call") => {
                // `msg.params ?? {}`: a params that isn't an object has no fields.
                let result = self.call_tool(params.unwrap_or(&Value::Null), session_id).await;
                reply(id, "result", result)
            }
            // TOOL-020
            _ => reply(
                id,
                "error",
                serde_json::json!({ "code": -32601, "message": format!("Unknown method {}", js_string(method)) }),
            ),
        }
    }

    /// `callTool`: runs a tool and wraps what it gives, or why it failed, as
    /// a tool result (TOOL-021 to TOOL-025).
    async fn call_tool(&self, params: &Value, session_id: &str) -> Value {
        let result = self.dispatch(params, session_id).await;
        if let Ok(reply) = &result {
            self.count(params, session_id, reply);
        }
        match result {
            // TOOL-023: JSON.stringify(value, null, 2), without `isError`.
            Ok(Reply::Json(value)) => serde_json::json!({
                "content": [{ "type": "text", "text": json::to_string_pretty(&value).unwrap_or_default() }]
            }),
            // TOOL-111: the picture, then its key.
            Ok(Reply::Look(look)) => serde_json::json!({
                "content": [
                    { "type": "image", "data": BASE64.encode(&look.png), "mimeType": "image/png" },
                    { "type": "text", "text": json::to_string_pretty(&look.key).unwrap_or_default() }
                ]
            }),
            // TOOL-024: a result, never a JSON-RPC error.
            Err(err) => serde_json::json!({
                "content": [{ "type": "text", "text": err.0 }],
                "isError": true
            }),
        }
    }

    /// USAGE-170: what a call that succeeded used, once, to the counter.
    fn count(&self, params: &Value, session_id: &str, reply: &Reply) {
        let (Some(usage), Some(handlers)) = (&self.usage, &self.handlers) else {
            return;
        };
        let tool = params.get("name").and_then(Value::as_str).unwrap_or_default();
        let answer = match reply {
            Reply::Json(value) => Some(value),
            Reply::Look(_) => None,
        };
        // USAGE-122: tickets a rail's brain adds are its.
        let brain = matches!(tool, "add_tickets" | "create_ticket") && handlers.is_rail_brain(session_id);
        let empty = Value::Object(Map::new());
        let args = arguments(params).unwrap_or(&empty);
        for (feature, via, kind) in crate::usage::uses(tool, args, answer, brain) {
            usage.used(feature, via, kind);
        }
    }

    async fn dispatch(&self, params: &Value, session_id: &str) -> Result<Reply, ToolError> {
        let empty = Value::Object(Map::new());
        let args = arguments(params).unwrap_or(&empty);
        let name_value = params.get("name");
        let name = js_string(name_value);
        // TOOL-025, in order.
        let handlers = self
            .handlers
            .as_ref()
            .ok_or_else(|| ToolError::from("The board is not available"))?;
        let project_id = handlers
            .project_for_session(session_id)
            .ok_or_else(|| ToolError::from("This session is no longer on a Nodus board"))?;
        // A run the user took over is an ordinary session now.
        if SESSION_TOOL_NAMES.contains(&name.as_str())
            && !handlers.is_run(session_id)
            && !handlers.is_coordinator(session_id)
        {
            return Err(format!("{name} is only for action runs").into());
        }
        // TOOL-027: the note tools work on this session's board, or another project's.
        let notes_on = || match args.get("project") {
            None => Ok(project_id.clone()),
            Some(project) => handlers.find_project(Some(project)),
        };
        // TOOL-026
        let patch = || NotePatch {
            text: args.get("text").and_then(Value::as_str).map(str::to_owned),
            color: args.get("color").and_then(Value::as_str).and_then(FolderColor::parse),
        };
        // `switch (params.name)` matches only a string.
        let tool = name_value.and_then(Value::as_str).unwrap_or_default();
        if tool == "look_at_board" {
            return handlers.look_at_board(&project_id, session_id, args).map(Reply::Look);
        }
        let value = match tool {
            "create_note" => handlers.create_note(&notes_on()?, session_id, &patch()),
            "update_note" => {
                // TOOL-031: before the project is looked up.
                let Some(note_id) = args.get("note_id").and_then(Value::as_str) else {
                    return Err("note_id is required".into());
                };
                handlers.update_note(&notes_on()?, session_id, note_id, &patch())
            }
            "list_notes" => handlers.list_notes(&notes_on()?, session_id),
            "list_projects" => handlers.list_projects(&project_id),
            "create_project" => handlers.create_project(args.get("path"), args.get("name")),
            // TOOL-035: anything but `true` is false.
            "list_sessions" => handlers.list_sessions(
                &project_id,
                session_id,
                args.get("include_archived") == Some(&Value::Bool(true)),
            ),
            "archive_sessions" => {
                // TOOL-036: only the strings, and force only when it's `true`.
                let ids: Vec<String> = match args.get("session_ids") {
                    Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                let force = args.get("force") == Some(&Value::Bool(true));
                handlers.archive_sessions(&project_id, session_id, &ids, force)
            }
            "archive_self" => handlers.archive_self(&project_id, session_id),
            // TOOL-039: the views tools work on this session's own board.
            "list_views" => handlers.list_views(&project_id, session_id),
            "get_view" => handlers.get_view(&project_id, session_id, args.get("view_id")),
            "create_view" => handlers.create_view(&project_id, session_id, args).await,
            "update_view" => handlers.update_view(&project_id, session_id, args).await,
            // TOOL-101: the drawing tools work on this session's own board too.
            "list_board" => handlers.list_board(&project_id, session_id),
            "draw_on_board" => handlers.draw_on_board(&project_id, session_id, args),
            "update_drawing" => handlers.update_drawing(&project_id, session_id, args),
            "erase_from_board" => handlers.erase_from_board(&project_id, session_id, args),
            // TOOL-122: and what's on it changed.
            "change_board" => handlers.change_board(&project_id, session_id, args),
            // RAIL-131, RAIL-132, RAIL-150, RAIL-171: rails on this session's own board.
            "list_rails" => handlers.list_rails(&project_id),
            "add_tickets" => handlers.add_tickets(&project_id, session_id, args),
            "delete_ticket" => handlers.delete_ticket(&project_id, session_id, args),
            "mark_ticket_done" => handlers.mark_ticket_done(&project_id, session_id, args).await,
            // DOC-130, DOC-132: docs on this session's own board.
            "create_doc" => handlers.create_doc(&project_id, session_id, args),
            "open_doc" => handlers.open_doc(&project_id, session_id, args),
            // FRAME-041: frames on this session's own board.
            "create_frame" => handlers.create_frame(&project_id, session_id, args),
            // RAIL-151: rails too.
            "create_rail" => handlers.create_rail(&project_id, session_id, args).await,
            // TOOL-117: and sessions.
            "create_session" => handlers.create_session(&project_id, session_id, args).await,
            // RAIL-152: and tickets, on a rail or loose.
            "create_ticket" => handlers.create_ticket(&project_id, session_id, args),
            // BTN-050: and buttons, though not from a button's run.
            "create_button" => {
                if handlers.is_run(session_id) {
                    return Err(crate::handlers::RUNS_MAKE_NO_BUTTONS.into());
                }
                handlers.create_button(&project_id, session_id, args).await
            }
            // RAIL-133
            "finish_ticket" => {
                if !handlers.is_ticket_session(session_id) {
                    return Err(nodus_board::rails::NOT_ON_A_TICKET.into());
                }
                handlers.finish_ticket(session_id, args)
            }
            // RAIL-134
            name if crate::schema::BRAIN_TOOL_NAMES.contains(&name) => {
                if !handlers.is_rail_brain(session_id) {
                    return Err(nodus_board::rails::brain::only_for_brain(tool).into());
                }
                handlers.brain_tool(session_id, tool, args).await
            }
            // DOC-115
            "reply_to_comment" => {
                if !handlers.is_doc_claude(session_id) {
                    return Err(ONLY_FOR_DOC_CLAUDE.into());
                }
                handlers.reply_to_comment(session_id, args)
            }
            // TOOLCHAT-001…003: what shows in the session's chat.
            "show_visual" => crate::chat::show_visual(args),
            "ask" => crate::chat::ask(args),
            // GOAL-023, GOAL-025
            name if crate::schema::GOAL_TOOL_NAMES.contains(&name) => {
                if !handlers.is_goal(session_id) {
                    return Err(format!("{tool} is only for a goal’s session").into());
                }
                handlers.goal_tool(session_id, tool == "goal_finish", args)
            }
            // COORD-033, COORD-034
            name if crate::schema::COORDINATOR_TOOL_NAMES.contains(&name) => {
                if !handlers.is_coordinator(session_id) {
                    return Err(format!("{tool} is only for the board’s coordinator").into());
                }
                if tool == "start_session" {
                    handlers.start_session(session_id, args).await
                } else {
                    handlers.message_session(session_id, args).await
                }
            }
            "show_page" => {
                let page = crate::chat::page_args(args);
                let created = handlers.create_view(&project_id, session_id, &page).await?;
                Ok(crate::chat::page_shown(created))
            }
            _ => Err(format!("Unknown tool {name}").into()),
        };
        value.map(Reply::Json)
    }
}

/// What a tool answers with: JSON written out for Claude to read, or the
/// board as a picture with its key.
enum Reply {
    Json(Value),
    Look(Look),
}

/// TOOL-022: a call's `arguments` when it's an object (an array is one
/// too); none stands for {}.
fn arguments(params: &Value) -> Option<&Value> {
    params.get("arguments").filter(|a| a.is_object() || a.is_array())
}

/// `{jsonrpc: '2.0', id, <key>: value}`, the id left out when the request had
/// none (TOOL-016).
fn reply(id: Option<&Value>, key: &str, value: Value) -> Value {
    let mut out = Map::new();
    out.insert("jsonrpc".into(), Value::String("2.0".into()));
    if let Some(id) = id {
        out.insert("id".into(), id.clone());
    }
    out.insert(key.into(), value);
    Value::Object(out)
}

/// `String(value)` for a JSON value, with `undefined` for one that isn't there.
pub(crate) fn js_string(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.as_f64().map_or_else(|| n.to_string(), json::number_to_string),
        Some(Value::String(s)) => s.clone(),
        // An array joins its items, with nothing for null.
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_string(Some(other)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

/// The server as the session host client calls it for each relayed `mcp`
/// message (TOOL-014): it always has a reply, so the host never answers for it.
pub struct McpRelay<H>(pub Arc<McpServer<H>>);

impl<H: BoardToolHandlers + 'static> nodus_sessions::client::BoardTools for McpRelay<H> {
    fn answer(
        &self,
        session_id: &str,
        message: Value,
    ) -> nodus_sessions::client::BoxFuture<Result<Option<Value>, String>> {
        let server = Arc::clone(&self.0);
        let session_id = session_id.to_owned();
        Box::pin(async move { Ok(Some(server.answer(&session_id, &message).await)) })
    }
}
