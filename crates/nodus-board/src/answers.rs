//! The session behind an answer bubble (spec 26 ASK-050…ASK-062): an ask
//! from the selection bar that Claude answers in a bubble beside what was
//! picked runs in a Claude session of its own, kept off the board as the
//! coordinator's sessions are (COORD-004). `Open as session` brings it onto
//! the board beside what was picked; closing the bubble archives it, an
//! ordinary card in the archive (`save_nodes`). An ask that changes the
//! board runs in one too (ASK-082), with its own note.

use nodus_domain::{CreateSessionOptions, SessionCard, SessionKind};

use crate::BoardError;
use crate::board::Board;
use crate::create::Launcher;
use crate::geometry::Point;

impl Board {
    /// ASK-050: an answer bubble's session on `opts.initial_prompt`, kept off
    /// the board, expanded and in auto mode, its spot `opts.x`, `opts.y` for
    /// when it's shown. A Claude session, never an action's run or a fork.
    /// ASK-082: with `change`, the session changes the board for the ask
    /// instead of answering it.
    pub async fn start_answer(
        &self,
        project_id: &str,
        opts: &CreateSessionOptions,
        change: bool,
        launcher: &dyn Launcher,
    ) -> Result<SessionCard, BoardError> {
        let opts = CreateSessionOptions {
            kind: Some(SessionKind::Claude),
            expanded: Some(true),
            auto_mode: Some(true),
            action_id: None,
            fork: None,
            ..opts.clone()
        };
        let card = self
            .create_session_with(project_id, &opts, None, launcher, &|_, node| {
                node.set_answer_bubble(true);
                node.set_ask_change(change);
            })
            .await?;
        self.changed(project_id);
        Ok(card)
    }

    /// ASK-061: `Open as session`: an answer bubble's session onto the board,
    /// its top left at `at`. Fails when it isn't one, or is archived.
    pub fn show_answer(&self, project_id: &str, session_id: &str, at: Point) -> Result<(), BoardError> {
        self.store.update(|state| {
            let node = state
                .board_mut(project_id)
                .nodes
                .get_mut(session_id)
                .filter(|n| n.answer_bubble() && !n.archived)
                .ok_or(BoardError::NotOnBoard)?;
            node.set_answer_bubble(false);
            node.set_ask_change(false);
            (node.x, node.y) = (at.x.round(), at.y.round());
            Ok::<_, BoardError>(())
        })?;
        self.store.save();
        self.changed(project_id);
        Ok(())
    }
}
