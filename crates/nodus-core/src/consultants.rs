//! `window.api.consultants` (spec 25, part 3): consultants' cards on the
//! board. Making one in the data folder with its brain to write (CONS-051,
//! CONS-052), its brain's doc card (CONS-056), moving and deleting cards,
//! and a chat with a fresh copy of one (CONS-070). Consultants aren't on a
//! server's board (CONS-017).

use std::path::Path;
use std::sync::Arc;

use nodus_board::consult_review::ReviewDone;
use nodus_board::consultants::ConsultantError;
use nodus_board::docs::{DocCard, PutDoc};
use nodus_board::geometry::Point;
use nodus_domain::{BoardDoc, ConsultantCard, Review, SessionCard};

use crate::error::OnChannel;
use crate::nodus::Inner;
use crate::wiring::CoreLauncher;
use crate::{CommandError, CommandResult, Nodus};

/// What New › Consultant… made: the card, and its brain's doc card to open.
#[derive(Debug, Clone, PartialEq)]
pub struct NewConsultant {
    pub card: ConsultantCard,
    pub brain: BoardDoc,
}

/// CONS-071: what a chat with a consultant is told, after its agent's
/// prompt: it talks with the user, so it answers them and leaves the
/// closing block out.
pub const CHAT_NOTE: &str = "The user asks you here directly, in a chat of their own on the Nodus board, not a session at work: answer them as the consultant, in plain words, and leave out the closing <consultation> block. The rest of your rules hold.";

/// `window.api.consultants`.
pub struct ConsultantsApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl ConsultantsApi<'_> {
    /// CONS-017: every `consultants:*` command fails on a server's board.
    fn local(&self, project_id: &str, channel: &'static str) -> CommandResult<()> {
        match self.nodus.route_project(project_id) {
            Some(_) => Err(CommandError::new(channel, ConsultantError::NotHere.to_string())),
            None => Ok(()),
        }
    }

    /// `consultants:create` (CONS-051, CONS-052): New › Consultant…. Makes
    /// the consultant in the data folder, never in the project, its card's
    /// top left at `x`, `y` (moved to the nearest free spot), and its
    /// brain's doc card beside it, to open and write in.
    pub async fn create(
        &self,
        project_id: &str,
        name: &str,
        owner: &str,
        topics: &str,
        x: f64,
        y: f64,
    ) -> CommandResult<NewConsultant> {
        const CHANNEL: &str = "consultants:create";
        self.local(project_id, CHANNEL)?;
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let card = inner
                    .board
                    .create_consultant(project_id, name, owner, topics, Some(Point { x, y }))
                    .on(CHANNEL)?;
                let brain = inner.brain_doc(project_id, &card.id).on(CHANNEL)?;
                Ok(NewConsultant { card, brain: brain.doc })
            })
            .await
    }

    /// `consultants:brain` (CONS-056): Edit brain. The brain's doc card,
    /// put beside the consultant's when the board hasn't one for it.
    pub async fn brain(&self, project_id: &str, id: &str) -> CommandResult<PutDoc> {
        const CHANNEL: &str = "consultants:brain";
        self.local(project_id, CHANNEL)?;
        self.nodus
            .on_core(async { self.nodus.inner.brain_doc(project_id, id).on(CHANNEL) })
            .await
    }

    /// `consultants:move` (CONS-054): cards dragged to new spots.
    pub async fn move_cards(&self, project_id: &str, moved: &[(String, f64, f64)]) -> CommandResult<()> {
        self.local(project_id, "consultants:move")?;
        self.nodus.inner.board.move_consultants(project_id, moved);
        Ok(())
    }

    /// `consultants:delete` (CONS-058): the consultant's folder put away,
    /// its card and its brain's doc cards gone, their Claudes stopped.
    pub async fn delete(&self, project_id: &str, id: &str) -> CommandResult<()> {
        const CHANNEL: &str = "consultants:delete";
        self.local(project_id, CHANNEL)?;
        let inner = &self.nodus.inner;
        let docs = inner.board.delete_consultant(project_id, id).on(CHANNEL)?;
        if !docs.is_empty() {
            let gone = inner.board.remove_docs(project_id, &docs);
            inner.stop_doc_claudes(&gone);
            inner.follow_docs(project_id);
        }
        Ok(())
    }

    /// `consultants:review { id, line, review }` (CONS-086…CONS-089): the
    /// owner's review of one of a consultant's lines to review. Accept and
    /// Correct write into its `lessons.md`, and its agent is written again
    /// with the lesson, so the sessions started from now on have it too;
    /// Correct can make a loose ticket to fix what followed. Skip writes
    /// nothing.
    pub async fn review(
        &self,
        project_id: &str,
        id: &str,
        line_id: &str,
        review: &Review,
    ) -> CommandResult<ReviewDone> {
        const CHANNEL: &str = "consultants:review";
        self.local(project_id, CHANNEL)?;
        let inner = &self.nodus.inner;
        let done = inner.board.review_consultant_line(project_id, id, line_id, review);
        // Written whenever the lessons may have changed, a failed ticket
        // after a written correction too; an agent that says the same is
        // left alone (CONS-015).
        if !matches!(review, Review::Skip) {
            inner.write_project_plugin(project_id);
        }
        done.on(CHANNEL)
    }

    /// `consultants:ask` (CONS-070): a chat for the user with a fresh copy
    /// of the consultant, a session beside its card.
    pub async fn ask(&self, project_id: &str, id: &str) -> CommandResult<SessionCard> {
        const CHANNEL: &str = "consultants:ask";
        self.local(project_id, CHANNEL)?;
        self.nodus
            .on_core(async {
                self.nodus.env().await;
                let launcher = CoreLauncher(Arc::downgrade(&self.nodus.inner));
                self.nodus
                    .inner
                    .board
                    .ask_consultant(project_id, id, &launcher)
                    .await
                    .on(CHANNEL)
            })
            .await
    }
}

impl Inner {
    /// CONS-089: the project's plugin written again, as a session starting
    /// in it would write it.
    fn write_project_plugin(&self, project_id: &str) {
        if let Err(err) = nodus_views::write_project_plugin(&self.user_data, project_id, crate::VERSION) {
            tracing::warn!("[consultants] couldn’t write the plugin of project {project_id}: {err}");
        }
    }

    /// CONS-056: a consultant's brain's doc card, followed on disk as any
    /// doc's file is (DOC-050).
    fn brain_doc(&self, project_id: &str, id: &str) -> Result<PutDoc, ConsultantError> {
        let put = self.board.put_brain_doc(project_id, id)?;
        if put.card == DocCard::New {
            self.follow_docs(project_id);
        }
        Ok(put)
    }

    /// CONS-070: a chat with a consultant runs as a fresh copy of its
    /// agent: `--agent nodus:consult-<name>`, and the note for a chat,
    /// while the project's plugin has that agent. One whose consultant has
    /// gone starts as a plain session.
    pub(crate) fn consultant_chat(&self, project_id: &str, session_id: &str, plugin: Option<&Path>) -> Option<String> {
        let name = self
            .store
            .read(|state| state.board(project_id)?.nodes.get(session_id)?.consultant_of())?;
        let agent = format!("consult-{name}");
        plugin?
            .join("agents")
            .join(format!("{agent}.md"))
            .is_file()
            .then(|| format!("nodus:{agent}"))
    }
}
