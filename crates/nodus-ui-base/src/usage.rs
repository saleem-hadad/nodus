//! Counting which features you use (docs/specs/29-usage.md, part B): the
//! one helper every place in the UI records through, as `by: you`, with
//! `board` worked out from the project (USAGE-051). Recording returns at
//! once, and does nothing while counting is off.

use nodus_core::Nodus;
use nodus_core::usage::{Board, By};
pub use nodus_core::usage::{Feature, Kind, Via};

use crate::state::AppState;

/// One use of `feature` by you (USAGE-051), on `project_id`'s board:
/// `server` for a project on a Nodus server (`Project::server`, which the
/// core routes there), `laptop` for one of this app's own, or for no board
/// at all (Settings, the capture panel).
pub fn used(nodus: &Nodus, project_id: Option<&str>, feature: Feature, via: Via, kind: Option<Kind>) {
    let server = project_id.is_some_and(|id| nodus.projects().on_server(id).is_some());
    used_on(nodus, server, feature, via, kind);
}

/// [`used`] where it's known whether the board is a server's: a terminal
/// knows its session, not its project.
pub fn used_on(nodus: &Nodus, server: bool, feature: Feature, via: Via, kind: Option<Kind>) {
    let board = if server { Board::Server } else { Board::Laptop };
    nodus.usage().record(feature, via, kind, By::You, board);
}

impl AppState {
    /// [`used`], on the board on show.
    pub fn used(&self, feature: Feature, via: Via, kind: Option<Kind>) {
        used(&self.nodus, self.route.project_id(), feature, via, kind);
    }
}
