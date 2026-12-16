//! The calls a server answers (SRV-024, SRV-025): everything about its
//! projects, which is projects, groups, board, sessions, views, git and
//! actions, plus what a connection asks of the server itself (`watch`,
//! `session:close`).
//!
//! Each is named after the core's IPC channel, the one `CommandError`
//! carries, and takes its arguments as an object named as `api.ts` names
//! them (`{ "projectId", "sessionId" }`), in the serde forms the domain types
//! already have. What stays on the app (settings, zoom, the capture panel,
//! voice, updates, menus, Report a Problem, revealing a folder) isn't here:
//! the server answers it with [`NOT_AVAILABLE`].

use nodus_domain::{
    BoardGroup, BoardLink, BoardNote, BoardSection, BoardShape, CreateSessionOptions, CreateViewOptions, FolderColor,
    GitFileChange, GroupPatch, GuessProject, InkStroke, NodePatch, ProjectPatch, QueuedPrompt, Rect, Transfer,
    ViewPatch, ViewReport, Viewport,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What a server answers a call it doesn't take (SRV-025).
pub const NOT_AVAILABLE: &str = "Not available on a server";

/// What a Mac's listener answers a call only a server takes (27 MOB-039).
pub const NOT_ON_A_MAC: &str = "Not available on a Mac";

/// A recording to text, which only a Mac's listener answers, with its own
/// key (27 MOB-038). It isn't in [`CALLS`]: a server has no key (SRV-025).
pub const VOICE_TRANSCRIBE: &str = "voice:transcribe";

/// [`VOICE_TRANSCRIBE`]'s arguments. It answers a
/// `nodus_domain::TranscribeResult`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTranscribe {
    /// The recording, in standard base64.
    pub audio: String,
    /// Its type, as `audio/mp4` (VOICE-019).
    #[serde(default)]
    pub mime_type: String,
    /// The project the words are for, when it's one of the Mac's: its
    /// names hint the words (VOICE-012). Any other gets no hints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// A spot on a board, in board units: `{ x, y }`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    pub x: f64,
    pub y: f64,
}

/// Declares the calls once: [`Request`], its [`Request::name`]s and [`CALLS`].
macro_rules! calls {
    (
        $(
            $(#[$meta:meta])*
            $variant:ident = $name:literal {
                $( $(#[$field_meta:meta])* $field:ident : $ty:ty ),* $(,)?
            }
        ),+ $(,)?
    ) => {
        /// One call, as `{ "call": <name>, "args": { … } }`. Each says what
        /// its answer's `ok` holds.
        #[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
        #[serde(tag = "call", content = "args", rename_all_fields = "camelCase")]
        pub enum Request {
            $(
                $(#[$meta])*
                #[serde(rename = $name)]
                $variant { $( $(#[$field_meta])* $field: $ty ),* },
            )+
        }

        /// Every call a server answers, by name.
        pub const CALLS: &[&str] = &[$($name),+];

        impl Request {
            /// The call's name: its channel.
            pub fn name(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => $name,)+
                }
            }
        }
    };
}

calls! {
    // ---- projects (PLAT-067…077)

    /// `Project[]`, in the order they were added, archived ones too.
    ProjectsList = "projects:list" {},
    /// `Project`: a folder on the server added as a project, or the project
    /// it already is. There's no folder picker on a server, so the path is
    /// needed. Slice 4 adds projects from the GitHub App's repositories
    /// instead (SRV-120).
    ProjectsAdd = "projects:add" {
        repo_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// `Project`: a repository one of the App's installations reaches,
    /// cloned on the server and added (SRV-120). The name and colour
    /// default from the repository. Answered once it's cloned; a
    /// repository already added is given back as it is.
    ProjectsAddGithub = "projects:add-github" {
        full_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        color: Option<FolderColor>,
    },
    /// `Project`.
    ProjectsUpdate = "projects:update" { id: String, patch: ProjectPatch },
    /// `null`.
    ProjectsRemove = "projects:remove" { id: String },
    /// `{ [projectId]: ProjectStats }`.
    ProjectsStats = "projects:stats" {},

    // ---- groups (PLAT-079…082)

    /// `ProjectGroup[]`.
    GroupsList = "groups:list" {},
    /// `ProjectGroup`.
    GroupsCreate = "groups:create" { name: String },
    /// `ProjectGroup`.
    GroupsUpdate = "groups:update" { id: String, patch: GroupPatch },
    /// `null`.
    GroupsRemove = "groups:remove" { id: String },

    // ---- board (SESS-071…108)

    /// `BoardSnapshot`. The board's transcript folder is watched from now on.
    BoardLoad = "board:load" { project_id: String },
    /// `null`.
    BoardSaveNodes = "board:save-nodes" { project_id: String, patches: Vec<NodePatch> },
    /// `null`.
    BoardSaveArchive = "board:save-archive" { project_id: String, rect: Rect },
    /// `null`.
    BoardSaveViewport = "board:save-viewport" { project_id: String, viewport: Viewport },
    /// `null`, once the card's process has stopped.
    BoardRemoveNode = "board:remove-node" { project_id: String, session_id: String },
    /// `null`.
    BoardSaveSection = "board:save-section" { project_id: String, section: BoardSection },
    /// `null`.
    BoardRemoveSection = "board:remove-section" { project_id: String, section_id: String },
    /// `string`: the name Claude gave the frame. `session_ids` holds the
    /// notes', views' and shapes' ids in it too (FRAME-031).
    BoardNameSection = "board:name-section" { project_id: String, session_ids: Vec<String> },
    /// `null`.
    BoardSaveNote = "board:save-note" { project_id: String, note: BoardNote },
    /// `null`.
    BoardRemoveNotes = "board:remove-notes" { project_id: String, note_ids: Vec<String> },
    /// `null`. The whole list: local boards save ink this way. A server
    /// board's app sends single strokes instead (SRV-184).
    BoardSaveInk = "board:save-ink" { project_id: String, strokes: Vec<InkStroke> },
    /// `null`: strokes added, or changed by id, on top of the board's ink as
    /// it is, so two people drawing at once keep both (SRV-184).
    BoardAddInk = "board:add-ink" { project_id: String, strokes: Vec<InkStroke> },
    /// `null`: these strokes, by id, gone from the board's ink (SRV-184).
    BoardRemoveInk = "board:remove-ink" { project_id: String, ids: Vec<String> },
    /// `null`.
    BoardSaveShapes = "board:save-shapes" { project_id: String, shapes: Vec<BoardShape> },
    /// `null`.
    BoardRemoveShapes = "board:remove-shapes" { project_id: String, ids: Vec<String> },
    /// `null`.
    BoardSaveLinks = "board:save-links" { project_id: String, links: Vec<BoardLink> },
    /// `null`.
    BoardRemoveLinks = "board:remove-links" { project_id: String, ids: Vec<String> },
    /// `null` (GROUP-030).
    BoardSaveGroups = "board:save-groups" { project_id: String, groups: Vec<BoardGroup> },
    /// `null` (GROUP-031).
    BoardRemoveGroups = "board:remove-groups" { project_id: String, ids: Vec<String> },
    /// `null`: a scheduled action's tile dragged to a new spot (SCHED-033).
    BoardMoveTile = "board:move-tile" { project_id: String, id: String, x: f64, y: f64 },
    /// `null`: the user looked at a tile's last result (SCHED-036).
    BoardSeeTile = "board:see-tile" { project_id: String, id: String },

    // ---- sessions (SESS-114…175)

    /// `SessionCard`.
    SessionCreate = "session:create" { project_id: String, opts: CreateSessionOptions },
    /// `OpenSessionResult`. The session's `pty-data` comes to this
    /// connection from now on, after what `replay` holds, until
    /// `session:close` (SRV-026). Without `cols` and `rows`, the terminal
    /// keeps the size it has, this connection has no size of its own, so
    /// its typing never resizes it, and a session that isn't running isn't
    /// started (`live` is false; 27 MOB-075).
    SessionOpen = "session:open" {
        project_id: String,
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cols: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rows: Option<f64>,
    },
    /// `null`: no more of the session's `pty-data` to this connection (SRV-026).
    SessionClose = "session:close" { session_id: String },
    /// `null`: keys to the session's terminal, in the order they were sent.
    SessionWrite = "session:write" { session_id: String, data: String },
    /// `null`.
    SessionSend = "session:send" { project_id: String, session_id: String, text: String },
    /// `null`.
    SessionResize = "session:resize" { session_id: String, cols: f64, rows: f64 },
    /// `null`, once the process has exited or after 4 s.
    SessionKill = "session:kill" { session_id: String },
    /// `null`, once every one has exited or timed out (SESS-153).
    SessionStop = "session:stop" { session_ids: Vec<String> },
    /// `TranscriptMessage[]`.
    SessionTranscript = "session:transcript" { project_id: String, session_id: String },
    /// `SummaryResult[]`; progress comes as `summarize-progress` events.
    SessionSummarize = "session:summarize" {
        project_id: String,
        session_ids: Vec<String>,
        request_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        focus: Option<String>,
    },
    /// `SessionSearchHit[]`.
    SessionSearch = "session:search" { project_id: String, query: String },
    /// `AgentInfo[]`.
    SessionAgents = "session:agents" { project_id: String, session_id: String },
    /// `TranscriptMessage[]`.
    SessionAgentTranscript = "session:agent-transcript" { project_id: String, session_id: String, agent_id: String },
    /// `ChatChunk`: what the session's transcript gained since `offset` in
    /// `file` (the last answer's; `""` and 0 at first), as whole JSON lines,
    /// at most 512 KiB of them, for its chat (SRV-166). A first read of a
    /// long transcript starts at its last 16 MiB, and another file, or one
    /// that shrank, is read again from the start (CHAT-002, CHAT-003).
    SessionChat = "session:chat" {
        project_id: String,
        session_id: String,
        #[serde(default)]
        file: String,
        #[serde(default)]
        offset: u64,
    },
    /// `QueuedPrompt[]`: the prompts waiting for the session's turn to end
    /// (QUEUE-013, SRV-167). `queue` events say when they change.
    SessionQueue = "session:queue" { session_id: String },
    /// `null`: the session's queued prompts replaced (QUEUE-013).
    SessionSetQueue = "session:set-queue" { session_id: String, items: Vec<QueuedPrompt> },
    /// `QueuedPrompt`: a prompt queued after the others (QUEUE-013).
    SessionEnqueue = "session:enqueue" { session_id: String, text: String },
    /// `null`: the `Continue.` the session waits to be sent isn't sent
    /// (16 QUEUE-017).
    SessionCancelContinue = "session:cancel-continue" { session_id: String },

    // ---- views (VIEW-060…120)

    /// `BoardView`.
    ViewsCreate = "views:create" { project_id: String, opts: CreateViewOptions },
    /// `null`.
    ViewsSave = "views:save" { project_id: String, patch: ViewPatch },
    /// `null`.
    ViewsRemove = "views:remove" { project_id: String, view_id: String },
    /// `BoardView`: a removed view back (VIEW-181).
    ViewsRestore = "views:restore" { project_id: String, view_id: String },
    /// Whatever the view's method answers.
    ViewsCall = "views:call" {
        project_id: String,
        view_id: String,
        method: String,
        #[serde(default)]
        args: Value,
    },
    /// `null`.
    ViewsReport = "views:report" { project_id: String, view_id: String, report: ViewReport },
    /// `null`.
    ViewsApprove = "views:approve" { project_id: String, view_id: String, name: String, allow: bool },
    /// `CommandResult[]`.
    ViewsRefresh = "views:refresh" { project_id: String, view_id: String },
    /// `null`.
    ViewsAsk = "views:ask" { project_id: String, view_id: String, prompt: String },
    /// `string`: the brain's session id.
    ViewsBrain = "views:brain" { project_id: String, view_id: String },
    /// `ViewSchedule[]` (SCHED-061).
    ViewsSchedules = "views:schedules" { project_id: String, view_id: String },
    /// `null`: one of a view's schedules runs this often, or with `every`
    /// null is off (SCHED-063, SCHED-064).
    ViewsSetEvery = "views:set-every" {
        project_id: String,
        view_id: String,
        key: String,
        #[serde(default)]
        every: Option<f64>,
    },

    // ---- git (GIT-003…021)

    /// `GitStatus | null`. With `sessionId`, the card's worktree's, when
    /// it has one; else the main checkout's (SRV-128).
    GitStatus = "git:status" {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },
    /// `GitFileDiff`, in the card's worktree as `git:status`.
    GitDiff = "git:diff" {
        project_id: String,
        file: GitFileChange,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },
    /// `GitCommit[]`, in the card's worktree as `git:status`.
    GitLog = "git:log" {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
    },

    // ---- actions (ACT-001…027)

    /// `ActionLists`, `{ project }`. `action` is checked and trimmed as 0.9.4
    /// does. There are no global actions any more (BTN-002).
    ActionsSave = "actions:save" {
        project_id: String,
        #[serde(default)]
        action: Value,
    },
    /// `ActionLists`, `{ project }`.
    ActionsRemove = "actions:remove" { project_id: String, action_id: String },
    /// `ProjectAction`, the copy, on the server's `to_project_id` (BTN-005).
    ActionsCopy = "actions:copy" { project_id: String, action_id: String, to_project_id: String },
    /// `ActionDraft`.
    ActionsDraft = "actions:draft" { project_id: String, description: String },

    // ---- goals (spec 21)

    /// `BoardGoal`: `{ mission, every?, at?, sessionId? }` (GOAL-010).
    GoalsCreate = "goals:create" {
        project_id: String,
        #[serde(default)]
        goal: Value,
    },
    /// `BoardGoal` (GOAL-032).
    GoalsChange = "goals:change" {
        project_id: String,
        id: String,
        #[serde(default)]
        patch: Value,
    },
    /// `null` (GOAL-032).
    GoalsCheckIn = "goals:check-in" { project_id: String, id: String },
    /// `null` (GOAL-033).
    GoalsRemove = "goals:remove" { project_id: String, id: String },

    // ---- rails (spec 23, SRV-221): each as `window.api.rails` names it,
    // answered by the server's core, followed by `board-changed`.

    /// `BoardRail` (RAIL-012): its top-left `at`, or its middle `middle`.
    RailsCreate = "rails:create" {
        project_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Spot>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        middle: Option<Spot>,
    },
    /// `BoardRail`: `patch` is `{ name?, x?, y?, w?, h?, pace?, processor?,
    /// job?, mode?, paused? }`.
    RailsChange = "rails:change" {
        project_id: String,
        rail_id: String,
        #[serde(default)]
        patch: Value,
    },
    /// `null` (RAIL-032).
    RailsRemove = "rails:remove" { project_id: String, rail_id: String },
    /// `null` (RAIL-033).
    RailsClear = "rails:clear" { project_id: String, rail_id: String },
    /// `BoardTicket`: `ticket` is `{ title?, brief, doneWhen?, needs?,
    /// links? }` (TICKET-013).
    RailsAddTicket = "rails:add-ticket" {
        project_id: String,
        rail_id: String,
        #[serde(default)]
        ticket: Value,
    },
    /// `TicketDraft` (TICKET-011), drafted on the server (SRV-232).
    RailsDraftTicket = "rails:draft-ticket" { project_id: String, rail_id: String, sentence: String },
    /// `RailGuesses` (RAIL-179): `{ guesses: [{ label, sentence }] }`,
    /// guessed on the server and kept there for every member (RAIL-193).
    RailsSuggest = "rails:suggest" {
        project_id: String,
        rail_id: String,
        #[serde(default)]
        next: bool,
    },
    /// `RailSetUp` (RAIL-182): `{ rail, made, change, failed? }`, drafted
    /// and applied on the server (RAIL-193).
    RailsDraftRail = "rails:draft-rail" { project_id: String, rail_id: String, sentence: String },
    /// `BoardRail` (RAIL-186): `rail` as a step of the board's history
    /// kept it.
    RailsRestore = "rails:restore" {
        project_id: String,
        #[serde(default)]
        rail: Value,
    },
    /// `RailChecksSet` (28 CHECK-084): `{ rail, change }`, Claude's checks
    /// for the rail, chosen and applied on a server that says `checks`
    /// (CHECK-131, CHECK-134).
    RailsDraftChecks = "rails:draft-checks" { project_id: String, rail_id: String },
    /// `RailChecksSet` (CHECK-085, CHECK-086): `{ rail, change }`, the
    /// rail's checks as the user's words add to or change them.
    RailsChangeChecks = "rails:change-checks" {
        project_id: String,
        rail_id: String,
        words: String,
        #[serde(default)]
        add: bool,
    },
    /// `BoardTicket`: `patch` is `{ title?, brief?, doneWhen?, needs?,
    /// links? }` (TICKET-023).
    RailsChangeTicket = "rails:change-ticket" {
        project_id: String,
        ticket_id: String,
        #[serde(default)]
        patch: Value,
    },
    /// `null` (TICKET-025).
    RailsRemoveTicket = "rails:remove-ticket" { project_id: String, ticket_id: String },
    /// `BoardTicket[]` (TICKET-014).
    RailsNoteToTicket = "rails:note-to-ticket" { project_id: String, rail_id: String, note_ids: Vec<String> },
    /// `BoardTicket` (TICKET-015).
    RailsTakeSession = "rails:take-session" {
        project_id: String,
        rail_id: String,
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
    },
    /// `null` (RAIL-084).
    RailsRetry = "rails:retry" {
        project_id: String,
        ticket_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
    },
    /// `BoardTicket` (RAIL-084).
    RailsMarkDone = "rails:mark-done" { project_id: String, ticket_id: String },
    /// `BoardTicket` (TICKET-027).
    RailsMoveTicket = "rails:move-ticket" { project_id: String, ticket_id: String, rail_id: String },
    /// `BoardTicket` (TICKET-030).
    RailsTicketToBoard = "rails:ticket-to-board" { project_id: String, ticket_id: String, at: Spot },
    /// `BoardTicket` (TICKET-035): `ticket` as `rails:add-ticket` takes it.
    RailsAddLooseTicket = "rails:add-loose-ticket" {
        project_id: String,
        at: Spot,
        #[serde(default)]
        ticket: Value,
    },
    /// `SessionCard` (TICKET-036).
    RailsStartHere = "rails:start-here" { project_id: String, ticket_id: String },
    /// `null` (RAIL-102).
    RailsSetTransfer = "rails:set-transfer" { project_id: String, link_id: String, transfer: Transfer },

    // ---- coordinators (spec 22, SRV-241): each as `window.api.coordinator`
    // names it, answered by the server's core, followed by `board-changed`.

    /// `SessionCard` (COORD-012): the coordinator's own new session, started
    /// on the server by nobody (SRV-242).
    CoordinatorCreate = "coordinator:create" { project_id: String, opts: CreateSessionOptions },
    /// `null` (COORD-051, COORD-054): a member taken inside, or shown on the
    /// board.
    CoordinatorInside = "coordinator:inside" { project_id: String, session_id: String, inside: bool },
    /// `null` (COORD-054): a card taken out of the members, or put back.
    CoordinatorMember = "coordinator:member" { project_id: String, session_id: String, member: bool },
    /// `null` (COORD-013): `Stop coordinating`.
    CoordinatorStop = "coordinator:stop" { project_id: String },

    // ---- what needs the user (27 MOB-060…MOB-069), answered by a server
    // and by the Mac alike

    /// `Need[]`, oldest first: what needs the asker on every project the
    /// machine answers for. `needs` events carry it again whenever it changes.
    NeedsList = "needs:list" {},
    /// `ProjectGuess` (MOB-071…MOB-073): floating capture's guess, run on
    /// this machine over the projects a phone sends from all its machines.
    /// `defaultProjectId` is where the line goes unless it says otherwise.
    CaptureGuess = "capture:guess" {
        text: String,
        projects: Vec<GuessProject>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        default_project_id: Option<String>,
    },

    // ---- the connection

    /// `null`: this connection gets these projects' events from now on,
    /// and no others' (SRV-026). Each `watch` replaces the last.
    Watch = "watch" { projects: Vec<String> },

    // ---- the server itself (SRV-040…063, SRV-210). Every member may make
    // every one of these: there are no roles (SRV-040).

    /// `SetupStatus`. With a setup token too.
    SetupStatus = "setup:status" {},
    /// `SetupStatus`: names the server, which is step 1. With a setup token too.
    SetupName = "setup:name" { name: String },
    /// `SetupStatus`: a step after step 2 is finished or skipped:
    /// `members`, `accounts` or `project`.
    SetupDone = "setup:done" { step: crate::SetupStep },
    /// `Member[]`, in the order they were added.
    MembersList = "members:list" {},
    /// `Member`: the GitHub login resolved to its id and added (SRV-044).
    MembersInvite = "members:invite" { login: String },
    /// `null`: the member and every device of theirs, whose sockets close.
    /// The last member can't remove themselves. With `removeAccounts`, the
    /// Claude accounts they added go too (SRV-040).
    MembersRemove = "members:remove" {
        github_id: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove_accounts: bool,
    },
    /// `Device[]`: every member's, oldest first.
    DevicesList = "devices:list" {},
    /// `null`: its socket closes at once (SRV-042).
    DevicesRevoke = "devices:revoke" { id: String },
    /// `AuditLine[]`: the last 200 lines of the audit log, oldest first (SRV-210).
    AuditList = "audit:list" {},
    /// `ServerInfo`.
    ServerInfo = "server:info" {},
    /// `ServerUpdateStatus`, `latest` or `restarting`: the server updates
    /// itself to the newest release, never an older one, and exits once
    /// it has answered, for systemd to start the new version (SRV-200).
    /// Its progress goes to every member as `server-update` events. The one
    /// call an app makes whatever protocol the server speaks (SRV-027), on
    /// a connection of its own, so it has to stay as it is.
    ServerUpdate = "server:update" {},
    /// `Installation[]`: the App's installations, as GitHub says now. With
    /// a setup token too, since step 2 waits for one.
    GithubInstallations = "github:installations" {},
    /// `GithubApp`: a new private key for the App, checked against GitHub
    /// before it replaces the old one (SRV-063).
    GithubReplaceKey = "github:replace-key" { pem: String },
    /// `GithubRepo[]`: every repository the App's installations reach,
    /// which projects can be added from (SRV-120).
    GithubRepos = "github:repos" {},

    // ---- the pool of Claude accounts (SRV-100…105). No answer ever holds
    // a token.

    /// `ClaudeAccount[]`, in the order they were added.
    AccountsList = "accounts:list" {},
    /// `ClaudeAccount`: a token from `claude setup-token`, taken once one
    /// `claude -p` run with it has worked (SRV-100).
    AccountsAdd = "accounts:add" { label: String, token: String },
    /// `ClaudeAccount`.
    AccountsRename = "accounts:rename" { id: String, label: String },
    /// `null`: the sessions running on it move to another (SRV-105).
    AccountsRemove = "accounts:remove" { id: String },
}

/// The calls a setup token may make: wizard steps 1 and 2 (SRV-060). The
/// rest need a device token.
pub const SETUP_CALLS: &[&str] = &["setup:status", "setup:name", "github:installations"];

impl Request {
    /// Whether the server answers it itself, rather than its core.
    pub fn is_server_call(&self) -> bool {
        matches!(
            self,
            Self::SetupStatus {}
                | Self::SetupName { .. }
                | Self::SetupDone { .. }
                | Self::MembersList {}
                | Self::MembersInvite { .. }
                | Self::MembersRemove { .. }
                | Self::DevicesList {}
                | Self::DevicesRevoke { .. }
                | Self::AuditList {}
                | Self::ServerInfo {}
                | Self::ServerUpdate {}
                | Self::GithubInstallations {}
                | Self::GithubReplaceKey { .. }
                | Self::GithubRepos {}
                | Self::ProjectsAddGithub { .. }
                | Self::AccountsList {}
                | Self::AccountsAdd { .. }
                | Self::AccountsRename { .. }
                | Self::AccountsRemove { .. }
        )
    }
}

impl Request {
    /// The request a call frame makes, given a name in [`CALLS`]. Missing
    /// or `null` arguments are `{}`. Err with serde's reason when the
    /// arguments don't fit.
    pub fn from_call(call: &str, args: Value) -> Result<Self, String> {
        let args = if args.is_null() {
            Value::Object(Map::new())
        } else {
            args
        };
        let mut frame = Map::new();
        frame.insert("call".into(), Value::String(call.to_owned()));
        frame.insert("args".into(), args);
        serde_json::from_value(Value::Object(frame)).map_err(|err| err.to_string())
    }

    /// Its arguments, as a call frame carries them.
    pub fn args(&self) -> Value {
        match serde_json::to_value(self) {
            Ok(Value::Object(mut frame)) => frame.shift_remove("args").unwrap_or(Value::Null),
            _ => Value::Null,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lists_each_call_once_by_its_channel() {
        let mut names = CALLS.to_vec();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), CALLS.len());
        for name in ["board:load", "session:create", "views:call", "git:status", "watch"] {
            assert!(CALLS.contains(&name), "{name}");
        }
        // What the app keeps to itself (SRV-025).
        for name in [
            "settings:get",
            "capture:submit",
            "voice:transcribe",
            "projects:reveal",
            "updates:check",
        ] {
            assert!(!CALLS.contains(&name), "{name}");
        }
    }

    #[test]
    fn a_setup_token_makes_only_the_wizards_first_calls() {
        for name in SETUP_CALLS {
            assert!(CALLS.contains(name), "{name}");
        }
        assert!(!SETUP_CALLS.contains(&"members:invite"));
        let remove = Request::from_call("members:remove", json!({ "githubId": 583231 })).unwrap();
        assert_eq!(
            remove,
            Request::MembersRemove {
                github_id: 583231,
                remove_accounts: false
            }
        );
        assert_eq!(
            Request::from_call("members:remove", json!({ "githubId": 1, "removeAccounts": true })).unwrap(),
            Request::MembersRemove {
                github_id: 1,
                remove_accounts: true
            }
        );
        assert!(Request::AccountsList {}.is_server_call());
        assert!(remove.is_server_call());
        assert!(!Request::ProjectsList {}.is_server_call());
        assert_eq!(
            Request::from_call("setup:done", json!({ "step": "members" })).unwrap(),
            Request::SetupDone {
                step: crate::SetupStep::Members
            }
        );
    }

    #[test]
    fn takes_its_arguments_by_name() {
        let open = Request::from_call(
            "session:open",
            json!({ "projectId": "p1", "sessionId": "s1", "cols": 100, "rows": 30.5 }),
        )
        .unwrap();
        assert_eq!(
            open,
            Request::SessionOpen {
                project_id: "p1".into(),
                session_id: "s1".into(),
                cols: Some(100.0),
                rows: Some(30.5),
            }
        );
        assert_eq!(open.name(), "session:open");
        assert_eq!(
            nodus_domain::json::to_string(&open.args()).unwrap(),
            r#"{"projectId":"p1","sessionId":"s1","cols":100,"rows":30.5}"#
        );

        // 27 MOB-075: a phone opens it at the size it has.
        let as_it_is = Request::from_call("session:open", json!({ "projectId": "p1", "sessionId": "s1" })).unwrap();
        assert_eq!(
            as_it_is,
            Request::SessionOpen {
                project_id: "p1".into(),
                session_id: "s1".into(),
                cols: None,
                rows: None,
            }
        );
        assert_eq!(
            nodus_domain::json::to_string(&as_it_is.args()).unwrap(),
            r#"{"projectId":"p1","sessionId":"s1"}"#
        );
    }

    #[test]
    fn reads_no_arguments_as_none() {
        for args in [Value::Null, json!({})] {
            assert_eq!(
                Request::from_call("projects:list", args).unwrap(),
                Request::ProjectsList {}
            );
        }
        assert_eq!(
            Request::from_call("git:log", json!({ "projectId": "p1" })).unwrap(),
            Request::GitLog {
                project_id: "p1".into(),
                limit: None,
                session_id: None,
            }
        );
        assert_eq!(
            Request::from_call(
                "views:call",
                json!({ "projectId": "p", "viewId": "v", "method": "sessions" })
            )
            .unwrap(),
            Request::ViewsCall {
                project_id: "p".into(),
                view_id: "v".into(),
                method: "sessions".into(),
                args: Value::Null,
            }
        );
    }

    /// SRV-166, SRV-167: a server older than these answers `Not available
    /// on a server`, so they're new calls rather than changed ones.
    #[test]
    fn a_session_s_chat_and_queue_go_by_their_own_calls() {
        for name in ["session:chat", "session:queue", "session:set-queue", "session:enqueue"] {
            assert!(CALLS.contains(&name), "{name}");
        }
        let first = Request::from_call("session:chat", json!({ "projectId": "p1", "sessionId": "s1" })).unwrap();
        assert_eq!(
            first,
            Request::SessionChat {
                project_id: "p1".into(),
                session_id: "s1".into(),
                file: String::new(),
                offset: 0,
            }
        );
        let next = Request::SessionChat {
            project_id: "p1".into(),
            session_id: "s1".into(),
            file: "64769:1234".into(),
            offset: 18_874_368,
        };
        assert_eq!(
            nodus_domain::json::to_string(&next.args()).unwrap(),
            r#"{"projectId":"p1","sessionId":"s1","file":"64769:1234","offset":18874368}"#
        );
        assert_eq!(
            Request::from_call(
                "session:set-queue",
                json!({ "sessionId": "s1", "items": [{ "id": "q1", "text": "run the tests", "at": 1 }] })
            )
            .unwrap(),
            Request::SessionSetQueue {
                session_id: "s1".into(),
                items: vec![QueuedPrompt {
                    id: "q1".into(),
                    text: "run the tests".into(),
                    at: 1.0,
                }],
            }
        );
        assert!(
            !Request::SessionEnqueue {
                session_id: "s1".into(),
                text: "then commit".into()
            }
            .is_server_call()
        );
        // 16 QUEUE-018: the server's core cancels its own wait.
        let cancel = Request::from_call("session:cancel-continue", json!({ "sessionId": "s1" })).unwrap();
        assert_eq!(
            cancel,
            Request::SessionCancelContinue {
                session_id: "s1".into()
            }
        );
        assert!(!cancel.is_server_call());
    }

    /// SRV-221: every rail command but `rails:ticket-to-view` (SRV-233),
    /// with its arguments named as the app names them.
    #[test]
    fn rails_calls_take_the_apps_arguments() {
        for name in [
            "rails:create",
            "rails:change",
            "rails:remove",
            "rails:clear",
            "rails:add-ticket",
            "rails:draft-ticket",
            "rails:suggest",
            "rails:draft-rail",
            "rails:restore",
            "rails:draft-checks",
            "rails:change-checks",
            "rails:change-ticket",
            "rails:remove-ticket",
            "rails:note-to-ticket",
            "rails:take-session",
            "rails:retry",
            "rails:mark-done",
            "rails:move-ticket",
            "rails:ticket-to-board",
            "rails:add-loose-ticket",
            "rails:start-here",
            "rails:set-transfer",
        ] {
            assert!(CALLS.contains(&name), "{name}");
        }
        assert!(!CALLS.contains(&"rails:ticket-to-view"));
        assert_eq!(
            Request::from_call(
                "rails:create",
                json!({ "projectId": "p", "middle": { "x": 1, "y": 2 } })
            )
            .unwrap(),
            Request::RailsCreate {
                project_id: "p".into(),
                at: None,
                middle: Some(Spot { x: 1.0, y: 2.0 }),
            }
        );
        let add = Request::from_call(
            "rails:add-ticket",
            json!({ "projectId": "p", "railId": "r", "ticket": { "brief": "Add the export" } }),
        )
        .unwrap();
        assert_eq!(
            nodus_domain::json::to_string(&add.args()).unwrap(),
            r#"{"projectId":"p","railId":"r","ticket":{"brief":"Add the export"}}"#
        );
        assert_eq!(
            Request::from_call(
                "rails:set-transfer",
                json!({ "projectId": "p", "linkId": "l", "transfer": "copy" })
            )
            .unwrap(),
            Request::RailsSetTransfer {
                project_id: "p".into(),
                link_id: "l".into(),
                transfer: Transfer::Copy,
            }
        );
        assert!(!add.is_server_call());
        // RAIL-179: `next` is false when left out.
        for (args, next) in [
            (json!({ "projectId": "p", "railId": "r" }), false),
            (json!({ "projectId": "p", "railId": "r", "next": true }), true),
        ] {
            assert_eq!(
                Request::from_call("rails:suggest", args).unwrap(),
                Request::RailsSuggest {
                    project_id: "p".into(),
                    rail_id: "r".into(),
                    next,
                }
            );
        }
    }

    /// SRV-222: a server from before says no `features`, which reads as
    /// none; this one's says `rails` and `coordinators` (SRV-241),
    /// `attachments` (SRV-252) and `pairing` (27 MOB-026).
    #[test]
    fn a_hello_without_features_has_none() {
        let old: crate::Hello =
            serde_json::from_value(json!({ "name": "Box", "version": "1.0.44", "protocol": 2, "needsSetup": false }))
                .unwrap();
        assert!(old.features.is_empty());
        assert!(crate::FEATURES.contains(&crate::RAILS));
        assert!(crate::FEATURES.contains(&crate::COORDINATORS));
        assert!(crate::FEATURES.contains(&"rail-setup"));
        assert!(crate::FEATURES.contains(&"attachments"));
        assert!(crate::FEATURES.contains(&"pairing"));
    }

    /// SRV-187: a server from before says no `calls`, which reads as false;
    /// one with calls says `"calls": true`, and the protocol stays 2.
    #[test]
    fn a_hello_without_calls_has_none() {
        let old: crate::Hello =
            serde_json::from_value(json!({ "name": "Box", "version": "1.0.45", "protocol": 2, "needsSetup": false }))
                .unwrap();
        assert!(!old.calls);
        let new = crate::Hello { calls: true, ..old };
        let text = nodus_domain::json::to_string(&new).unwrap();
        assert!(text.ends_with(r#""needsSetup":false,"calls":true}"#), "{text}");
        assert_eq!(serde_json::from_str::<crate::Hello>(&text).unwrap(), new);
        assert_eq!(crate::PROTOCOL, 2);
    }

    /// 27 MOB-041: a server leaves `kind` out, which reads as a server; a
    /// Mac says `"kind": "mac"`.
    #[test]
    fn a_hello_says_when_a_mac_answers() {
        let server: crate::Hello =
            serde_json::from_value(json!({ "name": "Box", "version": "1.0.45", "protocol": 2, "needsSetup": false }))
                .unwrap();
        assert_eq!(server.kind, crate::MachineKind::Server);
        assert!(!nodus_domain::json::to_string(&server).unwrap().contains("kind"));
        let mac = crate::Hello {
            kind: crate::MachineKind::Mac,
            ..server
        };
        let text = nodus_domain::json::to_string(&mac).unwrap();
        assert!(text.contains(r#""kind":"mac""#), "{text}");
        assert_eq!(serde_json::from_str::<crate::Hello>(&text).unwrap(), mac);
        // MOB-038: the Mac's own call, which the wire's list leaves out.
        assert!(!CALLS.contains(&VOICE_TRANSCRIBE));
        let args: VoiceTranscribe =
            serde_json::from_value(json!({ "audio": "AAEC", "mimeType": "audio/mp4" })).unwrap();
        assert_eq!(args.project_id, None);
    }

    /// SRV-241: the coordinator's four commands, with their arguments named
    /// as the app names them.
    #[test]
    fn coordinator_calls_take_the_apps_arguments() {
        for name in [
            "coordinator:create",
            "coordinator:inside",
            "coordinator:member",
            "coordinator:stop",
        ] {
            assert!(CALLS.contains(&name), "{name}");
        }
        let create = Request::from_call(
            "coordinator:create",
            json!({ "projectId": "p", "opts": { "x": 10, "y": 20, "initialPrompt": "Release in batches." } }),
        )
        .unwrap();
        let Request::CoordinatorCreate { project_id, opts } = &create else {
            panic!("{create:?}");
        };
        assert_eq!(project_id, "p");
        assert_eq!(opts.initial_prompt.as_deref(), Some("Release in batches."));
        assert_eq!(
            Request::from_call(
                "coordinator:inside",
                json!({ "projectId": "p", "sessionId": "s", "inside": true })
            )
            .unwrap(),
            Request::CoordinatorInside {
                project_id: "p".into(),
                session_id: "s".into(),
                inside: true,
            }
        );
        let member = Request::CoordinatorMember {
            project_id: "p".into(),
            session_id: "s".into(),
            member: false,
        };
        assert_eq!(
            nodus_domain::json::to_string(&member.args()).unwrap(),
            r#"{"projectId":"p","sessionId":"s","member":false}"#
        );
        assert_eq!(
            Request::from_call("coordinator:stop", json!({ "projectId": "p" })).unwrap(),
            Request::CoordinatorStop { project_id: "p".into() }
        );
        assert!(!create.is_server_call());
    }

    /// MOB-060: a machine's own call, with no arguments, which a server
    /// from before doesn't know (MOB-070).
    #[test]
    fn what_needs_you_is_a_call_of_its_own() {
        assert!(CALLS.contains(&"needs:list"));
        for args in [Value::Null, json!({})] {
            assert_eq!(Request::from_call("needs:list", args).unwrap(), Request::NeedsList {});
        }
        assert_eq!(Request::NeedsList {}.name(), "needs:list");
        assert!(!Request::NeedsList {}.is_server_call());
    }

    /// MOB-071: a guess over the projects a phone sends, any machine's,
    /// with where it goes unless it says otherwise left out when there's
    /// none. The panel's `capture:submit` stays the app's (SRV-025).
    #[test]
    fn a_phone_asks_for_a_guess_over_its_own_projects() {
        let args = json!({
            "text": "fix the checkout total",
            "projects": [{ "id": "p1", "name": "Shop", "machine": "Box" }],
        });
        let request = Request::from_call("capture:guess", args.clone()).unwrap();
        assert_eq!(
            request,
            Request::CaptureGuess {
                text: "fix the checkout total".into(),
                projects: vec![GuessProject {
                    id: "p1".into(),
                    name: "Shop".into(),
                    machine: "Box".into(),
                }],
                default_project_id: None,
            }
        );
        assert_eq!(request.args(), args);
        assert!(CALLS.contains(&"capture:guess"));
        assert!(!request.is_server_call());
        let with_default = json!({ "text": "x", "projects": [], "defaultProjectId": "p1" });
        let Request::CaptureGuess { default_project_id, .. } =
            Request::from_call("capture:guess", with_default).unwrap()
        else {
            unreachable!()
        };
        assert_eq!(default_project_id.as_deref(), Some("p1"));
    }

    #[test]
    fn says_why_arguments_dont_fit() {
        let err = Request::from_call("board:load", json!({ "project": "p1" })).unwrap_err();
        assert!(err.contains("projectId"), "{err}");
        let err = Request::from_call("session:write", json!({ "sessionId": 7, "data": "x" })).unwrap_err();
        assert!(err.contains("invalid type"), "{err}");
    }

    #[test]
    fn keeps_a_patchs_null_apart_from_its_absence() {
        let ungroup =
            Request::from_call("projects:update", json!({ "id": "p1", "patch": { "groupId": null } })).unwrap();
        let Request::ProjectsUpdate { patch, .. } = &ungroup else {
            unreachable!()
        };
        assert_eq!(patch.group_id, Some(None));
        assert_eq!(
            nodus_domain::json::to_string(&ungroup.args()).unwrap(),
            r#"{"id":"p1","patch":{"groupId":null}}"#
        );
    }
}
