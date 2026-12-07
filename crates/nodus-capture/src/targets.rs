//! What the panel can send to: the projects, their sessions, the recent
//! captures and where a capture goes before Claude has guessed; and
//! remembering what was made. The "Projects, sessions and recents" part of
//! `src/main/capture.ts`.

use std::collections::{HashMap, HashSet};

use nodus_domain::{
    BoardNode, BoardNote, BoardView, CaptureKind, CaptureProject, CaptureReceipt, CaptureRecent, CaptureServer,
    CaptureSession, CaptureTargets, FEATURE_ATTACHMENTS, Project, ServerInfo, ServerState, SessionCard, SessionKind,
    SessionMeta, SessionStatus,
};
use nodus_store::{BoardState, CaptureRecord, ServerRecord, State};

/// How many captures are remembered for the recents (CAP-155).
pub const MAX_RECORDS: usize = 20;

/// What capture needs to know about a session that isn't in state.json: its
/// process, its status and its transcript. nodus-core implements it with the
/// session host, the status machine and nodus-transcripts.
///
/// Capture may call these while it reads the state, so they mustn't use the
/// `Store`.
pub trait CaptureSessions: Send + Sync {
    /// `pty.isLive`: whether a process is running for the session.
    fn is_live(&self, session_id: &str) -> bool;
    /// `hooks.getStatus`.
    fn status(&self, session_id: &str) -> SessionStatus;
    /// `readSession(sessionId, transcriptPath(repoPath, sessionId))?.meta`:
    /// what its transcript says, if it has one.
    fn meta(&self, repo_path: &str, session_id: &str) -> Option<SessionMeta>;
    /// A server project's board (18 SRV-160) as its last snapshot has it
    /// (SRV-028), each card with its status as the server last said: none
    /// before it was first read (CAP-178), and none once the project is
    /// unlinked, which forgets it (CAP-150).
    fn server_board(&self, project_id: &str) -> Option<ServerBoard>;
    /// A server as its connection has it now: whether it's connected, and
    /// what its hello said (18 SRV-222). None once the app is going.
    fn server(&self, record: &ServerRecord) -> Option<ServerInfo>;
}

/// What capture reads of a server project's board (CAP-178, CAP-150): its
/// last snapshot's cards, notes and views.
#[derive(Debug, Clone, Default)]
pub struct ServerBoard {
    pub cards: Vec<SessionCard>,
    pub notes: Vec<BoardNote>,
    pub views: Vec<BoardView>,
}

/// A string JavaScript reads as true.
fn set(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

/// The session check (`sessionInfo`, CAP-148): a Claude session on the
/// project's board, not archived, not a terminal, an action run or a view's
/// brain; with its title, status and when it was last active. On a server
/// project's board, a card of its last snapshot (CAP-178).
pub fn session_info(
    state: &State,
    project_id: &str,
    session_id: &str,
    sessions: &dyn CaptureSessions,
) -> Option<CaptureSession> {
    let project = state.project(project_id).ok()?;
    if project.server.is_some() {
        return server_session(state, project_id, &sessions.server_board(project_id)?, session_id);
    }
    let node = state.board(project_id)?.nodes.get(session_id)?;
    if !passes(node) {
        return None;
    }
    let meta = sessions.meta(&project.repo_path, session_id);
    Some(listed(
        state,
        project_id,
        node,
        meta,
        sessions.status(session_id),
        sessions.is_live(session_id),
    ))
}

/// CAP-148's check of the card itself.
fn passes(node: &BoardNode) -> bool {
    !(node.archived
        || node.kind == Some(SessionKind::Terminal)
        || set(node.run_of.as_deref())
        || set(node.view_of.as_deref())
        || node.off_board())
}

/// A server board's card through the session check (CAP-148, CAP-178), as
/// the server gave it.
fn card_info(state: &State, project_id: &str, card: &SessionCard) -> Option<CaptureSession> {
    passes(&card.node).then(|| listed(state, project_id, &card.node, card.meta.clone(), card.status, card.live))
}

/// The session check on a server board's last snapshot (CAP-178).
fn server_session(state: &State, project_id: &str, board: &ServerBoard, session_id: &str) -> Option<CaptureSession> {
    let card = board.cards.iter().find(|card| card.node.session_id == session_id)?;
    card_info(state, project_id, card)
}

/// A session that passed the session check, as the panel lists it.
fn listed(
    state: &State,
    project_id: &str,
    node: &BoardNode,
    meta: Option<SessionMeta>,
    status: SessionStatus,
    live: bool,
) -> CaptureSession {
    let session_id = node.session_id.as_str();
    // Until Claude names a session started here, it goes by what was captured.
    let captured = state
        .captures
        .iter()
        .flatten()
        .find(|c| c.kind == CaptureKind::Session && c.session_id.as_deref() == Some(session_id))
        .map(|c| c.title.as_str());
    let title = [node.title.as_deref(), meta.as_ref().map(|m| m.title.as_str()), captured]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty())
        .unwrap_or("Untitled session");
    CaptureSession {
        project_id: project_id.to_owned(),
        session_id: session_id.to_owned(),
        title: title.to_owned(),
        status,
        live,
        updated_at: meta.map_or(node.created_at, |m| m.updated_at),
    }
}

/// A server project's server as the panel marks it (CAP-178): connected or
/// not, and whether it takes attachments. One no longer in the list is
/// neither. None for a local project.
pub fn capture_server(state: &State, project: &Project, sessions: &dyn CaptureSessions) -> Option<CaptureServer> {
    let server_id = project.server.as_deref()?;
    let info = state.server(server_id).and_then(|record| sessions.server(record));
    Some(match info {
        Some(info) => CaptureServer {
            online: info.state == ServerState::Connected,
            attachments: info.has(FEATURE_ATTACHMENTS),
            name: info.name,
        },
        None => CaptureServer {
            name: String::new(),
            online: false,
            attachments: false,
        },
    })
}

/// A project's board as capture reads it: the one here, or a server
/// project's last snapshot (CAP-178).
#[derive(Clone, Copy)]
enum Board<'a> {
    Here(&'a BoardState),
    Server(&'a ServerBoard),
}

impl<'a> Board<'a> {
    fn has_note(self, id: &str) -> bool {
        match self {
            Board::Here(board) => board.notes.contains_key(id),
            Board::Server(board) => board.notes.iter().any(|note| note.id == id),
        }
    }

    fn view(self, id: &str) -> Option<&'a BoardView> {
        match self {
            Board::Here(board) => board.views.get(id),
            Board::Server(board) => board.views.iter().find(|view| view.id == id),
        }
    }
}

/// Each server project's board, read once for the targets (CAP-178), the
/// archived ones' too for their recents (CAP-150).
fn server_boards<'a>(state: &'a State, sessions: &dyn CaptureSessions) -> HashMap<&'a str, ServerBoard> {
    state
        .projects
        .iter()
        .filter(|p| p.server.is_some())
        .filter_map(|p| Some((p.id.as_str(), sessions.server_board(&p.id)?)))
        .collect()
}

/// A capture record as a recent, while what it made is still there
/// (CAP-150): a session that passes the session check, with its title and
/// status now; a note or a view still on the board. A server project's
/// board is its last snapshot: there once it has been read, while the
/// project is linked.
fn recent_of(
    state: &State,
    record: &CaptureRecord,
    sessions: &dyn CaptureSessions,
    servers: &HashMap<&str, ServerBoard>,
) -> Option<CaptureRecent> {
    // Archived projects too.
    let project = state.project(&record.project_id).ok()?;
    let board = if project.server.is_some() {
        Board::Server(servers.get(project.id.as_str())?)
    } else {
        Board::Here(state.board(&record.project_id)?)
    };
    let base = CaptureRecent {
        id: record.id.clone(),
        kind: record.kind,
        project_id: record.project_id.clone(),
        title: record.title.clone(),
        created_at: record.created_at,
        session_id: None,
        note_id: None,
        view_id: None,
        status: None,
    };
    match record.kind {
        CaptureKind::Session | CaptureKind::Into => {
            let session_id = record.session_id.as_deref().filter(|id| !id.is_empty())?;
            let session = match board {
                Board::Server(board) => server_session(state, &record.project_id, board, session_id),
                Board::Here(_) => session_info(state, &record.project_id, session_id, sessions),
            }?;
            // A session goes by Claude's title for it once it has one.
            Some(CaptureRecent {
                title: session.title,
                session_id: Some(session.session_id),
                status: Some(session.status),
                ..base
            })
        }
        CaptureKind::Note => {
            let note_id = record.note_id.as_deref().filter(|id| !id.is_empty())?;
            board.has_note(note_id).then(|| CaptureRecent {
                note_id: Some(note_id.to_owned()),
                ..base
            })
        }
        CaptureKind::View => {
            let view = board.view(record.view_id.as_deref().filter(|id| !id.is_empty())?)?;
            let title = if view.title == "New view" {
                record.title.clone()
            } else {
                view.title.clone()
            };
            Some(CaptureRecent {
                title,
                view_id: Some(view.id.clone()),
                ..base
            })
        }
    }
}

/// Where a capture goes before Claude has guessed (CAP-151): the project
/// captured into last, unless a board was opened since; else the board
/// opened last in the window this run; else the project opened most recently.
pub fn default_project(state: &State, ids: &HashSet<&str>, last_board: Option<&str>) -> Option<String> {
    let last_capture = state
        .captures
        .iter()
        .flatten()
        .find(|c| ids.contains(c.project_id.as_str()));
    // A stable sort, newest first, with no openedAt as 0.
    let mut projects: Vec<_> = state.projects.iter().filter(|p| ids.contains(p.id.as_str())).collect();
    projects.sort_by(|a, b| {
        let at = |p: &&Project| p.opened_at.unwrap_or(0.0);
        at(b).partial_cmp(&at(a)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let opened = projects.first();
    let opened_at = opened.and_then(|p| p.opened_at).filter(|at| *at != 0.0 && !at.is_nan());
    if let Some(capture) = last_capture
        && opened_at.is_none_or(|at| capture.created_at > at)
    {
        return Some(capture.project_id.clone());
    }
    if let Some(board) = last_board.filter(|b| ids.contains(b)) {
        return Some(board.to_owned());
    }
    opened.map(|p| p.id.clone())
}

/// Projects without a board yet, which `targets` reads as empty and the
/// TypeScript's `getBoard` makes in memory, to be saved with the next save.
pub fn missing_boards(state: &State) -> Vec<String> {
    state
        .projects
        .iter()
        .filter(|p| p.archived != Some(true) && p.server.is_none() && state.board(&p.id).is_none())
        .map(|p| p.id.clone())
        .collect()
}

/// `capture:targets` (CAP-149): the projects that aren't archived, in
/// state.json's order; their sessions, most recently active first; the
/// recents that still resolve; and the default project. A server project's
/// sessions are its board's last snapshot's, its server is marked
/// (CAP-178), and its captures resolve there (CAP-150).
pub fn targets(state: &State, last_board: Option<&str>, sessions: &dyn CaptureSessions) -> CaptureTargets {
    let projects: Vec<_> = state.projects.iter().filter(|p| p.archived != Some(true)).collect();
    let servers = server_boards(state, sessions);
    let mut found = Vec::new();
    for project in &projects {
        if project.server.is_some() {
            if let Some(board) = servers.get(project.id.as_str()) {
                let listed = board
                    .cards
                    .iter()
                    .filter_map(|card| card_info(state, &project.id, card));
                found.extend(listed);
            }
            continue;
        }
        let Some(board) = state.board(&project.id) else {
            continue;
        };
        for node in board.nodes.values() {
            if let Some(info) = session_info(state, &project.id, &node.session_id, sessions) {
                found.push(info);
            }
        }
    }
    // Stable, newest first.
    found.sort_by(|a, b| {
        b.updated_at
            .partial_cmp(&a.updated_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let recents = state
        .captures
        .iter()
        .flatten()
        .filter_map(|record| recent_of(state, record, sessions, &servers))
        .collect();
    let ids: HashSet<&str> = projects.iter().map(|p| p.id.as_str()).collect();
    CaptureTargets {
        projects: projects
            .iter()
            .map(|p| CaptureProject {
                id: p.id.clone(),
                name: p.name.clone(),
                color: p.color,
                server: capture_server(state, p, sessions),
            })
            .collect(),
        sessions: found,
        recents,
        default_project_id: default_project(state, &ids, last_board),
    }
}

/// Remembers a capture for the recents, newest first, keeping 20 (CAP-155).
/// The caller saves the state.
pub fn remember(state: &mut State, receipt: &CaptureReceipt, id: String, now: f64) {
    let record = CaptureRecord {
        id,
        kind: receipt.kind,
        project_id: receipt.project_id.clone(),
        title: receipt.title.clone(),
        created_at: now,
        session_id: receipt.session_id.clone(),
        note_id: receipt.note_id.clone(),
        view_id: receipt.view_id.clone(),
        extra: Default::default(),
    };
    let records = state.captures.get_or_insert_with(Vec::new);
    records.insert(0, record);
    records.truncate(MAX_RECORDS);
}

#[cfg(test)]
pub(crate) mod tests;
