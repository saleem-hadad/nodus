//! A doc's own Claude, as the core runs it (DOC-080…DOC-083, DOC-100): a
//! session of its own, started on the first ask (or idle, when the user
//! opens it first) and resumed after, so it remembers what was asked. It's
//! asked as a session is sent a prompt (16 QUEUE-013: typed in when idle,
//! resumed when stopped, queued while it works or waits), it gets its
//! playbook every time it starts (beside `Inner::rail_note`), and it stops
//! after five idle minutes, as a view's brain does (VIEW-096).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nodus_board::docs::{claude_node, give_claude, take_back_claude};
use nodus_domain::{
    BoardDoc, BoardNode, DocAsk, DocBy, Event, SessionStatus, anchor_line, ask_message, claude_playbook,
    comment_message,
};
use nodus_sessions::launch::{PermissionMode, SpawnOptions};
use tokio::task::AbortHandle;

use super::{DocsApi, GONE};
use crate::nodus::{Inner, lock};
use crate::{CommandError, CommandResult};

/// DOC-081: how long its Claude sits at its prompt before it's stopped, as
/// a view's brain does (VIEW-096).
pub(crate) const IDLE: Duration = Duration::from_secs(5 * 60);
/// DOC-100: a change read this soon after its Claude's turn ended is still
/// its Claude's: the file's events are gathered for 100 ms first, and the
/// turn can end in between.
pub(crate) const TURN_TAIL: Duration = Duration::from_millis(1500);

/// DOC-081: why an ask failed.
const NOTHING_ASKED: &str = "Say what its Claude should do";
/// DOC-004.
const COMMENT_GONE: &str = "That comment is gone";

/// What `docs:ask` did: which session its Claude is, and whether the ask
/// waits for the turn under way to end (DOC-081).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocAsked {
    pub session_id: String,
    pub queued: bool,
}

/// Its Claudes' timers and turns, by session.
#[derive(Default)]
pub(crate) struct DocClaudes(Mutex<Claudes>);

#[derive(Default)]
struct Claudes {
    /// Stopping each idle one (DOC-081).
    idle: HashMap<String, AbortHandle>,
    /// When the user last typed into each idle one (VIEW-098).
    input: HashMap<String, Instant>,
    /// When each one's last turn ended (DOC-100).
    ended: HashMap<String, Instant>,
    /// The comments each one was asked about, waiting for its reply
    /// (DOC-113), oldest first.
    comments: HashMap<String, Vec<CommentAsk>>,
}

/// A comment that mentions `@Claude`, sent to its doc's Claude and waiting
/// for a reply in its thread (DOC-113).
#[derive(Debug, Clone)]
struct CommentAsk {
    project_id: String,
    doc_id: String,
    comment_id: String,
    /// When it was asked (the board's clock): a reply from its Claude since
    /// then answers it.
    at: f64,
    /// Its turn has begun: the next time its Claude is done, it's over.
    started: bool,
}

impl Inner {
    /// DOC-082: a doc's Claude's playbook, after `--append-system-prompt`
    /// every time its session starts; nothing for any other session.
    pub(crate) fn doc_note(&self, project_id: &str, session_id: &str) -> Option<String> {
        self.store.read(|state| {
            let board = state.board(project_id)?;
            let doc = board.docs.get(&board.nodes.get(session_id)?.doc_of()?)?;
            Some(claude_playbook(&doc.path))
        })
    }

    /// DOC-100: whether the doc whose file is at `abs` has its Claude at
    /// work, or just done.
    pub(crate) fn doc_claude_writing(&self, project_id: &str, abs: &Path) -> bool {
        let Ok(folder) = self.board.doc_folder(project_id) else {
            return false;
        };
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        let abs = real(abs);
        let claudes: Vec<String> = self
            .board
            .docs(project_id)
            .into_iter()
            .filter(|d| real(&folder.join(&d.path)) == abs)
            .filter_map(|d| d.session_id)
            .collect();
        let claudes_ = lock(&self.doc_claudes.0);
        claudes.iter().any(|id| {
            self.status.status(id) == SessionStatus::Working
                || claudes_.ended.get(id).is_some_and(|at| at.elapsed() < TURN_TAIL)
        })
    }

    /// DOC-081: a session's status changed. When a doc's Claude's turn
    /// ends it's stopped once it has sat idle for five minutes, to be
    /// resumed when it's next asked. nodus-core calls it on every change.
    pub(crate) fn doc_claude_status(self: &std::sync::Arc<Self>, session_id: &str, status: SessionStatus, live: bool) {
        let is_claude = self.store.read(|state| {
            let project_id = state.project_id_for_session(session_id)?;
            state.board(project_id)?.nodes.get(session_id)?.doc_of()
        });
        if is_claude.is_none() {
            return;
        }
        let mut claudes = lock(&self.doc_claudes.0);
        if let Some(timer) = claudes.idle.remove(session_id) {
            timer.abort();
        }
        if status != SessionStatus::Working {
            claudes.ended.insert(session_id.to_owned(), Instant::now());
        }
        // DOC-113: a comment's turn begins as its Claude works, and is over
        // when it's done (or its process is gone): its changes and its reply
        // are read a moment later, as the turn's last changes are (DOC-100).
        let comments_over = match claudes.comments.get_mut(session_id) {
            Some(asks) if status == SessionStatus::Working => {
                asks.iter_mut().for_each(|a| a.started = true);
                false
            }
            Some(asks) => status == SessionStatus::Done && asks.iter().any(|a| a.started || !live),
            None => false,
        };
        if comments_over {
            let core = std::sync::Arc::downgrade(self);
            let id = session_id.to_owned();
            self.runtime.spawn(async move {
                tokio::time::sleep(TURN_TAIL).await;
                if let Some(core) = core.upgrade() {
                    core.answer_comments(&id, !live);
                }
            });
        }
        if status != SessionStatus::Done || !live {
            return;
        }
        let core = std::sync::Arc::downgrade(self);
        let id = session_id.to_owned();
        let timer = self.runtime.spawn(async move {
            tokio::time::sleep(IDLE).await;
            let Some(core) = core.upgrade() else { return };
            let quiet = {
                let mut claudes = lock(&core.doc_claudes.0);
                claudes.idle.remove(&id);
                claudes.input.get(&id).is_none_or(|at| at.elapsed() >= IDLE)
            };
            if core.status.status(&id) != SessionStatus::Done {
                return;
            }
            if quiet {
                core.host.kill(&id).await;
            } else {
                core.doc_claude_status(&id, SessionStatus::Done, core.host.is_live(&id));
            }
        });
        claudes.idle.insert(session_id.to_owned(), timer.abort_handle());
    }

    /// DOC-113: a comment sent to the doc's Claude `session_id`, waiting
    /// for its reply. `started` when its turn is already under way (queued
    /// behind the one working, which ends only once the queue is through).
    fn await_comment(&self, session_id: &str, project_id: &str, doc_id: &str, comment_id: &str) {
        let at = self.board.now();
        let mut claudes = lock(&self.doc_claudes.0);
        let asks = claudes.comments.entry(session_id.to_owned()).or_default();
        asks.retain(|a| a.comment_id != comment_id);
        asks.push(CommentAsk {
            project_id: project_id.to_owned(),
            doc_id: doc_id.to_owned(),
            comment_id: comment_id.to_owned(),
            at,
            started: false,
        });
    }

    /// A comment's ask that's under way (queued), or that never went
    /// (`None`: it couldn't be sent).
    fn comment_sent(&self, session_id: &str, comment_id: &str, queued: Option<bool>) {
        let mut claudes = lock(&self.doc_claudes.0);
        let Some(asks) = claudes.comments.get_mut(session_id) else {
            return;
        };
        match queued {
            Some(queued) => asks
                .iter_mut()
                .filter(|a| a.comment_id == comment_id)
                .for_each(|a| a.started |= queued),
            None => asks.retain(|a| a.comment_id != comment_id),
        }
        if asks.is_empty() {
            claudes.comments.remove(session_id);
        }
    }

    /// DOC-113: a doc's Claude is done, and so are the comments whose turn
    /// has been (all of them when its process is gone). The last of them,
    /// when its Claude didn't reply in its thread, gets its last words (as
    /// COORD-020 takes them) as the reply; the window hears either way.
    fn answer_comments(&self, session_id: &str, all: bool) {
        if !all && self.status.status(session_id) == SessionStatus::Working {
            return;
        }
        let over: Vec<CommentAsk> = {
            let mut claudes = lock(&self.doc_claudes.0);
            let Some(asks) = claudes.comments.get_mut(session_id) else {
                return;
            };
            let (over, waiting) = std::mem::take(asks).into_iter().partition(|a| a.started || all);
            *asks = waiting;
            if asks.is_empty() {
                claudes.comments.remove(session_id);
            }
            over
        };
        let Some(last) = over.last() else { return };
        let unanswered = self
            .board
            .doc(&last.project_id, &last.doc_id)
            .and_then(|d| d.comment(&last.comment_id).map(|c| !c.claude_replied_since(last.at)));
        if unanswered == Some(true)
            && let Some(words) = self.board.last_words(session_id)
            && let Err(err) =
                self.board
                    .reply_to_comment(&last.project_id, &last.doc_id, &last.comment_id, DocBy::Claude, &words)
        {
            tracing::warn!(
                "[docs] couldn’t give {} its Claude’s last words: {err}",
                last.comment_id
            );
        }
        let projects: std::collections::BTreeSet<&str> = over.iter().map(|a| a.project_id.as_str()).collect();
        for project_id in projects {
            self.board_changed(project_id);
        }
    }

    /// VIEW-098: the user typed into a session; a doc's Claude they're
    /// talking to isn't idle. nodus-core calls it on every `session:write`.
    pub(crate) fn doc_claude_input(&self, session_id: &str) {
        let mut claudes = lock(&self.doc_claudes.0);
        if claudes.idle.contains_key(session_id) {
            claudes.input.insert(session_id.to_owned(), Instant::now());
        }
    }

    /// DOC-027: the docs' Claudes stopped as their docs leave the board;
    /// their transcripts stay.
    pub(crate) fn stop_doc_claudes(&self, gone: &[BoardDoc]) {
        for id in gone.iter().filter_map(|d| d.session_id.clone()) {
            {
                let mut claudes = lock(&self.doc_claudes.0);
                if let Some(timer) = claudes.idle.remove(&id) {
                    timer.abort();
                }
                claudes.input.remove(&id);
                claudes.ended.remove(&id);
                claudes.comments.remove(&id);
            }
            let (host, status) = (self.host.clone(), self.status.clone());
            self.runtime.spawn(async move {
                host.kill(&id).await;
                status.forget(&id);
            });
        }
    }

    /// DOC-081: a fresh Claude for a doc, session `session_id`, on `prompt`
    /// if there is one (idle otherwise). Its node is on the board while it
    /// starts, and taken off again if it can't.
    async fn start_doc_claude(
        &self,
        project_id: &str,
        doc_id: &str,
        prompt: Option<String>,
        session_id: String,
    ) -> Result<String, String> {
        let project = self
            .store
            .read(|state| state.project(project_id).cloned())
            .map_err(|e| e.to_string())?;
        let now = self.board.now();
        let previous = self
            .store
            .update(|state| give_claude(state.board_mut(project_id), doc_id, &session_id, now))
            .ok_or_else(|| GONE.to_owned())?;
        let spawned = self
            .spawn_session(SpawnOptions {
                session_id: session_id.clone(),
                project_id: project_id.to_owned(),
                cwd: project.repo_path,
                resume: false,
                initial_prompt: prompt,
                // DOC-080
                permission_mode: Some(PermissionMode::Auto),
                ..SpawnOptions::default()
            })
            .await;
        if let Err(err) = spawned {
            self.store
                .update(|state| take_back_claude(state.board_mut(project_id), doc_id, &session_id, previous));
            self.board_changed(project_id);
            return Err(err);
        }
        self.board_changed(project_id);
        Ok(session_id)
    }

    fn doc_claude_node(&self, project_id: &str, doc_id: &str) -> Option<BoardNode> {
        self.store
            .read(|state| claude_node(state.board(project_id)?, doc_id).cloned())
    }

    fn board_changed(&self, project_id: &str) {
        let _ = self.events.send(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
    }
}

impl DocsApi<'_> {
    /// `docs:ask` (DOC-090…DOC-093): what the user asked, sent to the doc's
    /// Claude, `text` being the doc's text as the editor has it (whose
    /// pending save the window writes first). A first ask starts its
    /// Claude on it. `Couldn’t start its Claude: <why>`.
    pub async fn ask(&self, project_id: &str, doc_id: &str, ask: &DocAsk, text: &str) -> CommandResult<DocAsked> {
        const CHANNEL: &str = "docs:ask";
        self.local(project_id, CHANNEL)?;
        let inner = &self.nodus.inner;
        let doc = inner
            .board
            .doc(project_id, doc_id)
            .ok_or_else(|| CommandError::new(CHANNEL, GONE))?;
        // DOC-113: a comment sends its thread, its words' line as the text
        // has them now.
        let (message, comment) = match ask {
            DocAsk::Comment { comment_id } => {
                let comment = doc
                    .comment(comment_id)
                    .ok_or_else(|| CommandError::new(CHANNEL, COMMENT_GONE))?;
                let line = anchor_line(text, &comment.anchor).unwrap_or(comment.anchor.line);
                (comment_message(&doc.path, comment, line), Some(comment_id.as_str()))
            }
            _ => (
                ask_message(&doc.path, text, ask).ok_or_else(|| CommandError::new(CHANNEL, NOTHING_ASKED))?,
                None,
            ),
        };
        let couldnt = |why: String| CommandError::new(CHANNEL, format!("Couldn’t start its Claude: {why}"));
        self.nodus
            .on_core(async {
                let session_id = inner.doc_claude_node(project_id, doc_id).map(|node| node.session_id);
                let fresh = session_id.is_none();
                let session_id = session_id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                if let Some(comment) = comment {
                    inner.await_comment(&session_id, project_id, doc_id, comment);
                }
                let asked = if fresh {
                    inner
                        .start_doc_claude(project_id, doc_id, Some(message), session_id.clone())
                        .await
                        .map(|session_id| DocAsked {
                            session_id,
                            queued: false,
                        })
                        .map_err(couldnt)
                } else {
                    self.nodus
                        .sessions()
                        .deliver(project_id, &session_id, &message)
                        .await
                        .map(|delivery| DocAsked {
                            queued: delivery == crate::Delivery::Queued,
                            session_id: session_id.clone(),
                        })
                        .map_err(|err| couldnt(err.message))
                };
                if let Some(comment) = comment {
                    let queued = asked.as_ref().ok().map(|a| a.queued);
                    inner.comment_sent(&session_id, comment, queued);
                }
                asked
            })
            .await
    }

    /// DOC-113: the doc's comments sent to its Claude and waiting for its
    /// reply, by id, for `Reading the doc and the code…` under each.
    pub fn awaiting(&self, project_id: &str, doc_id: &str) -> Vec<String> {
        let inner = &self.nodus.inner;
        let asks: Vec<CommentAsk> = lock(&inner.doc_claudes.0)
            .comments
            .values()
            .flatten()
            .filter(|a| a.project_id == project_id && a.doc_id == doc_id)
            .cloned()
            .collect();
        if asks.is_empty() {
            return Vec::new();
        }
        let Some(doc) = inner.board.doc(project_id, doc_id) else {
            return Vec::new();
        };
        asks.into_iter()
            .filter(|a| {
                doc.comment(&a.comment_id)
                    .is_some_and(|c| !c.claude_replied_since(a.at))
            })
            .map(|a| a.comment_id)
            .collect()
    }

    /// `docs:claude` (DOC-081): the doc's Claude's session, started idle
    /// when it has none, for `Its Claude` to show.
    pub async fn claude(&self, project_id: &str, doc_id: &str) -> CommandResult<String> {
        const CHANNEL: &str = "docs:claude";
        self.local(project_id, CHANNEL)?;
        let inner = &self.nodus.inner;
        if inner.board.doc(project_id, doc_id).is_none() {
            return Err(CommandError::new(CHANNEL, GONE));
        }
        if let Some(node) = inner.doc_claude_node(project_id, doc_id) {
            return Ok(node.session_id);
        }
        self.nodus
            .on_core(async {
                inner
                    .start_doc_claude(project_id, doc_id, None, uuid::Uuid::new_v4().to_string())
                    .await
                    .map_err(|why| CommandError::new(CHANNEL, format!("Couldn’t start its Claude: {why}")))
            })
            .await
    }

    /// DOC-102: its Claude's last words, as COORD-020 takes them.
    pub fn claude_words(&self, project_id: &str, doc_id: &str) -> Option<String> {
        let node = self.nodus.inner.doc_claude_node(project_id, doc_id)?;
        self.nodus.inner.board.last_words(&node.session_id)
    }
}
