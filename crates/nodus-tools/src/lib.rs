//! The board tools: an MCP server that lets Claude sessions work with the
//! board they run on. Sessions write sticky notes, put up views, and draw
//! shapes and links (and see the links touching their own card), action runs
//! list and archive the board's sessions, and a session can add a project
//! when the user asks for one.
//!
//! Claude Code reaches the server over the MCP streamable HTTP transport, at
//! the session host, which passes each request on to the app (nodus-host,
//! TOOL-004 to TOOL-013). The app answers it with [`McpServer::answer`]. The
//! host outlives the app, as the sessions do, so a session keeps its tools
//! when the app restarts. Every process gets the same config
//! ([`BOARD_MCP_CONFIG`]): Claude Code fills in the host's port and token, and
//! the session's id, from the environment `hookEnv` gives it, so the token
//! never shows up in a process listing.
//!
//! Ports `src/main/boardTools.ts` and its handlers in `src/main/ipc.ts`.
//!
//! # Wiring
//!
//! nodus-core builds a [`StoreHandlers`] on the store and the board, with a
//! [`ProjectAdder`] (its `projects.add`), [`ViewTools`] (nodus-views'
//! `Views`), [`DocTools`] (the docs' files it follows, spec 24) and a
//! [`ButtonMaker`] (drafting and saving a button, spec 31), and an
//! [`McpServer`] with the app's version, counting each call that succeeds
//! through a [`ToolUse`] (29 USAGE-170). How to write a
//! view's page isn't in the tools: it's nodus-views' `nodus:views` skill,
//! which every Claude process with the tools loads (VIEW-159). The session
//! host client hands the server each relayed request and sends back what it
//! answers (TOOL-014).

mod change;
mod chat;
mod drawing;
mod frames;
mod handlers;
mod look;
mod schema;
mod server;
mod usage;

pub use handlers::{
    ButtonMaker, CoordinatorTools, DocTools, NO_BUTTONS, NO_SESSIONS_STARTED, ProjectAdder, RUNS_MAKE_NO_BUTTONS,
    RailTools, SERVER_PROJECTS, SessionStarter, StoreHandlers, StoreHandlersConfig, ViewTools, expand_home,
    find_project, is_absolute,
};
pub use look::Look;
pub use schema::{
    BOARD_MCP_CONFIG, BOARD_SERVER, BOARD_TOOL_RULES, BRAIN_TOOL_NAMES, CHAT_TOOL_NAMES, COMMON_TOOL_NAMES,
    COORDINATOR_TOOL_NAMES, DOC_CLAUDE_TOOL_NAMES, DOC_TOOL_NAMES, INSTRUCTIONS, PROTOCOL_VERSION, RAIL_TOOL_NAMES,
    SESSION_TOOL_NAMES, TICKET_TOOL_NAMES, VIEW_TOOL_NAMES,
};
pub use server::{BoardToolHandlers, BoxFuture, McpRelay, McpServer, ONLY_FOR_DOC_CLAUDE, ToolError};
pub use usage::ToolUse;
