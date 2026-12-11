//! A rail's brain, as the core runs it (RAIL-120…RAIL-129): started on
//! `Give it a brain`, with its playbook every time its session starts
//! (beside spec 22's `Inner::coordination`), told what happened to its
//! rail's tickets in reports as its rail is stepped, and its retries
//! delivered. The board keeps the rest (`nodus_board::rails::brain`).

use std::sync::Arc;

use nodus_board::BoardError;
use nodus_board::rails::brain::playbook;
use nodus_domain::RailMode;
use serde_json::Value;

use crate::Nodus;
use crate::nodus::Inner;
use crate::wiring::CoreLauncher;

/// RAIL-165: the brain's playbook's last line on a server.
pub(crate) fn server_line(default: &str) -> String {
    format!(
        "Your folder is a checkout of {default} from when you started. Before you read the code a ticket touches, run git fetch origin, then git merge --ff-only origin/{default}."
    )
}

impl Inner {
    /// RAIL-122: a rail's brain's playbook, after `--append-system-prompt`
    /// every time its session starts; nothing for any other session.
    pub(crate) fn rail_note(&self, project_id: &str, session_id: &str) -> Option<String> {
        let on_server = self.hosted().is_some();
        self.store.read(|state| {
            let rail = state
                .board(project_id)?
                .rails
                .values()
                .find(|r| r.mode == RailMode::Brain && r.brain_id.as_deref() == Some(session_id))?;
            let playbook = playbook(&rail.name);
            // RAIL-165: on a server, it reads the code in a worktree of its own.
            let github = state.project(project_id).ok().and_then(nodus_domain::Project::github);
            Some(match github.filter(|_| on_server) {
                Some(github) => format!("{playbook}\n\n{}", server_line(&github.default_branch)),
                None => playbook,
            })
        })
    }
}

impl Nodus {
    /// RAIL-120, RAIL-121: a rail's brain's session started. The caller
    /// holds the step, so no ticket starts on the rail meanwhile.
    pub(crate) async fn start_brain(&self, project_id: &str, rail_id: &str) -> Result<(), BoardError> {
        self.env().await;
        let launcher = CoreLauncher(Arc::downgrade(&self.inner));
        self.inner
            .board
            .start_brain(project_id, rail_id, &launcher)
            .await
            .map(|_| ())
    }

    /// RAIL-124: the reports due on a board's rails, delivered to their
    /// brains (16 QUEUE-013: typed in when idle, resumed when stopped,
    /// queued while it works).
    pub(crate) async fn send_brain_reports(&self, project_id: &str) {
        let now = self.inner.board.now();
        for (brain, text) in self.inner.board.due_brain_reports(project_id, now) {
            if let Err(err) = self.sessions().deliver_from_app(project_id, &brain, &text).await {
                tracing::warn!("[rails] couldn't send a report to its brain {brain}: {err}");
            }
        }
    }

    /// RAIL-126, RAIL-134 `retry_ticket`: a failed try's second go, with
    /// the brain's note, handed over to its session (RAIL-068); waits for
    /// the step under way, as `Retry` does (RAIL-084).
    async fn brain_retry(&self, brain: &str, args: &Value) -> Result<Value, String> {
        let _step = self.inner.rails.step.lock().await;
        let board = &self.inner.board;
        let project_id = board.brain_rail(brain).map(|(p, _)| p);
        let (answer, retry) = board.brain_retry_from(brain, args)?;
        if let (Some(project_id), Some(retry)) = (project_id, retry)
            && let Err(err) = self.hand_over(&project_id, &retry).await
        {
            let why = format!("Couldn’t start its session: {}", err.message());
            board.ticket_needs_you(&project_id, &retry.ticket_id, &why);
            return Err(why);
        }
        Ok(answer)
    }

    /// RAIL-134: one of a rail's brain's tools. What it changes steps its
    /// board, so a ticket let through starts at once (RAIL-053).
    pub(crate) async fn brain_tool(&self, brain: &str, tool: &str, args: &Value) -> Result<Value, String> {
        let board = &self.inner.board;
        let project_id = board.brain_rail(brain).map(|(p, _)| p);
        let answer = match tool {
            "set_needs" => board.set_needs_from(brain, args),
            "split_ticket" => board.split_ticket_from(brain, args),
            "let_through" => board.let_through_from(brain, args),
            "set_pace" => board.set_pace_from(brain, args),
            "retry_ticket" => self.brain_retry(brain, args).await,
            _ => Err(format!("Unknown tool {tool}")),
        };
        if let Some(project_id) = project_id {
            self.inner.poke_rails(&project_id);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_165_a_servers_brain_brings_its_checkout_up_to_date_first() {
        assert_eq!(
            server_line("main"),
            "Your folder is a checkout of main from when you started. Before you read the code a ticket touches, run git fetch origin, then git merge --ff-only origin/main."
        );
    }
}
