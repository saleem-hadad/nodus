//! The usage limit (RAIL-090…RAIL-094). Local sessions share the user's
//! Claude account, so a rail session's turn stopped at its limit pauses
//! every rail on every local board until the limit resets, as the last
//! status lines say (`nodus_sessions::usage`). A ticket stopped there keeps
//! working: that try doesn't count. When the reset comes, or on `Go on
//! now`, the rails go on, and each ticket stopped at the limit is sent
//! `Continue.`, as CHAT-053's Continue sends it.
//!
//! On a server (SRV-230) sessions run on the pool's accounts, and the pool
//! moves one whose account stopped to another, with its own `Continue.`;
//! a ticket's turn that ended so keeps working. Only while the pool has no
//! account free do the server's rails pause, until its soonest reset; they
//! go on once one is free, and send nothing of their own.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use nodus_domain::{PauseWhy, SessionStatus, TicketStatus};
use nodus_sessions::usage::RateLimits;
use serde_json::Value;

use crate::nodus::{Inner, lock};
use crate::pool::CONTINUE;
use crate::{Nodus, PoolState};

/// RAIL-090: the `StopFailure` error of a turn stopped at the usage limit.
pub(crate) const RATE_LIMIT: &str = "rate_limit";

/// What the core keeps about the usage limit.
#[derive(Default)]
pub(crate) struct Limits {
    /// RAIL-091: the account's usage windows, from the last status lines
    /// any session sent.
    windows: Mutex<RateLimits>,
    /// RAIL-093: the tickets whose turns stopped at the limit, by id, each
    /// with the session to send `Continue.` to.
    stopped: Mutex<HashMap<String, String>>,
}

impl Inner {
    /// RAIL-091: a status line's `rate_limits`, kept app-wide; a window it
    /// doesn't give stays as the last one said.
    pub(crate) fn keep_rate_limits(&self, payload: &Value) {
        if let Some(read) = RateLimits::from_status_line(payload, self.board.now()) {
            lock(&self.rails.limits.windows).merge(read);
        }
    }

    /// RAIL-090…RAIL-092: a rail session's turn stopped at the usage limit
    /// (a ticket's, with its session, or a brain's): every rail on every
    /// local board pauses until the limit resets. `until` only moves later,
    /// and a rail the user paused stays theirs.
    pub(crate) fn limit_reached(self: &Arc<Self>, ticket: Option<(&str, &str)>) {
        if let Some((ticket_id, session_id)) = ticket {
            lock(&self.rails.limits.stopped).insert(ticket_id.to_owned(), session_id.to_owned());
        }
        let until = lock(&self.rails.limits.windows).limited_until(self.board.now());
        for project_id in self.boards_with_rails() {
            self.board.pause_at_limit(&project_id, until);
        }
    }

    /// SRV-230: on a server, how its pool of Claude accounts stands; none
    /// in an app.
    pub(crate) fn pool_state(&self) -> Option<PoolState> {
        self.hosted().map(|hosted| hosted.hosting.pool_state())
    }

    /// SRV-230: a ticket's session waits for the pool to move it to an
    /// account, or for one to be free: its ticket keeps working, and a
    /// step doesn't take its process stopping for the turn's end.
    pub(crate) fn waits_for_account(&self, ticket_id: &str, session_id: &str) {
        lock(&self.rails.limits.stopped).insert(ticket_id.to_owned(), session_id.to_owned());
    }

    /// SRV-230: the server's pool has no account free until `until`: every
    /// rail on its boards pauses at the limit till then.
    pub(crate) fn pool_limited(&self, until: f64) {
        for project_id in self.boards_with_rails() {
            self.board.pause_at_limit(&project_id, until);
        }
    }

    /// A ticket's turn ended another way: it waits for no `Continue.`.
    pub(crate) fn not_stopped_at_limit(&self, ticket_id: &str) {
        lock(&self.rails.limits.stopped).remove(ticket_id);
    }

    /// Whether a ticket's turn stopped at the limit, and it waits to go on.
    pub(crate) fn stopped_at_limit(&self, ticket_id: &str) -> bool {
        lock(&self.rails.limits.stopped).contains_key(ticket_id)
    }
}

impl Nodus {
    /// RAIL-093: at a board's step, its rails paused at the limit whose
    /// reset has come go on; SRV-230: on a server, all of them once its
    /// pool has an account free again.
    pub(crate) async fn limit_over(&self, project_id: &str) {
        let now = self.inner.board.now();
        let free = self.inner.pool_state() == Some(PoolState::Free);
        for rail_id in self.inner.board.lift_limit(project_id, (!free).then_some(now)) {
            self.go_on(project_id, &rail_id, true).await;
        }
    }

    /// RAIL-093, RAIL-094: a rail that was paused (`was`) goes on, from
    /// `rails:change { paused: false }`. `Go on now` at the limit, the
    /// account's, is every rail's: all of them go on.
    pub(crate) async fn rail_went_on(&self, project_id: &str, rail_id: &str, was: PauseWhy) {
        let limit = was == PauseWhy::Limit;
        if limit {
            for project in self.inner.boards_with_rails() {
                for rail in self.inner.board.lift_limit(&project, None) {
                    self.go_on(&project, &rail, true).await;
                }
            }
        }
        self.go_on(project_id, rail_id, limit).await;
    }

    /// RAIL-093: a rail going on: each working ticket on it whose turn
    /// stopped at the limit is sent `Continue.` (16 QUEUE-013), which
    /// resumes a session that isn't running. After a limit, so is one
    /// whose session is idle with no turn's end still to read: its stop
    /// came before the app last started.
    async fn go_on(&self, project_id: &str, rail_id: &str, after_limit: bool) {
        let inner = &self.inner;
        // SRV-230: on a server the pool resumes the sessions it held.
        if inner.hosted().is_some() {
            return;
        }
        let working: Vec<(String, String)> = inner.store.read(|state| {
            let Some(board) = state.board(project_id) else {
                return Vec::new();
            };
            board
                .tickets
                .values()
                .filter(|t| t.rail == rail_id && t.status == TicketStatus::Working)
                .filter_map(|t| Some((t.id.clone(), t.latest_session()?.to_owned())))
                .collect()
        });
        for (ticket_id, session_id) in working {
            let stopped = lock(&inner.rails.limits.stopped).get(&ticket_id) == Some(&session_id);
            let idle = after_limit
                && (!inner.host.is_live(&session_id) || inner.status.status(&session_id) == SessionStatus::Done)
                && !inner.has_signal(&session_id);
            if !stopped && !idle {
                continue;
            }
            inner.not_stopped_at_limit(&ticket_id);
            if let Err(err) = self
                .sessions()
                .deliver_from_app(project_id, &session_id, CONTINUE)
                .await
            {
                let why = format!("Couldn’t start its session: {}", err.message());
                inner.board.ticket_needs_you(project_id, &ticket_id, &why);
            }
        }
    }
}
