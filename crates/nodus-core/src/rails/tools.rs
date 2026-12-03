//! The board tools' rail tools, as the core backs them (RAIL-130…RAIL-134,
//! RAIL-150, RAIL-171): the board does their work, and tickets put on a rail
//! or taken off step it, so the ready ones start at once (RAIL-053); a
//! rail's brain's tools step it too, and its retries are delivered
//! (`brain.rs`); a ticket marked done waits for the step under way, as
//! `Mark done` does, and its arrows' messages are delivered.

use std::sync::Weak;

use nodus_board::rails::RailPatch;
use nodus_domain::RailMode;
use serde_json::Value;

use crate::Nodus;
use crate::nodus::Inner;

/// What steps a board's rails for the board tools.
pub(crate) struct CoreRailTools(pub(crate) Weak<Inner>);

impl nodus_tools::RailTools for CoreRailTools {
    fn tickets_changed(&self, project_id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.poke_rails(project_id);
        }
    }

    fn brain_tool<'a>(
        &'a self,
        brain: &'a str,
        tool: &'a str,
        args: &'a Value,
    ) -> nodus_tools::BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let inner = self.0.upgrade().ok_or_else(|| "Nodus is closing".to_owned())?;
            let nodus = Nodus { inner };
            nodus.on_core(nodus.brain_tool(brain, tool, args)).await
        })
    }

    /// RAIL-171: as `Mark done` does (`rails:mark-done`, RAIL-084), with the
    /// call's report.
    fn mark_done<'a>(
        &'a self,
        project_id: &'a str,
        self_id: &'a str,
        args: &'a Value,
    ) -> nodus_tools::BoxFuture<'a, Result<Value, String>> {
        Box::pin(async move {
            let inner = self.0.upgrade().ok_or_else(|| "Nodus is closing".to_owned())?;
            let nodus = Nodus { inner };
            nodus
                .on_core(nodus.mark_ticket_done_by(project_id, self_id, args))
                .await
        })
    }

    /// RAIL-151: as `Give it a brain` does (`rails:change` with `mode:
    /// brain`, RAIL-120).
    fn give_brain<'a>(
        &'a self,
        project_id: &'a str,
        rail_id: &'a str,
    ) -> nodus_tools::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let inner = self.0.upgrade().ok_or_else(|| "Nodus is closing".to_owned())?;
            let nodus = Nodus { inner };
            let patch = RailPatch {
                mode: Some(RailMode::Brain),
                ..RailPatch::default()
            };
            nodus
                .rails()
                .change(project_id, rail_id, &patch)
                .await
                .map(|_| ())
                .map_err(|err| err.message().to_owned())
        })
    }
}
