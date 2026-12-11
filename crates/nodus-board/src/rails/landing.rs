//! Landing on main, the board's side (spec 30, part A): which rails may
//! land their tickets on the default branch (LAND-002), the pull requests a
//! ticket on one waits to see merged (LAND-011), and how a landing run ends
//! (LAND-013, LAND-014): done with what landed, back to its session with no
//! try spent when its commits conflict with main, or the user's when git
//! wouldn't take the push, its rail's brain hearing which (LAND-022). The
//! core fetches, rebases, runs the checks and pushes (`nodus-core`
//! `rails/land.rs`).

use std::collections::HashSet;

use nodus_domain::js::slice_utf16;
use nodus_domain::{
    BoardNode, BoardRail, BoardTicket, CheckEnd, CheckRun, CheckState, CheckStep, CheckStepKind, Landed, Lands,
    PrState, RailCheck, RailEventKind, RailProcessor, TicketStatus,
};
use nodus_store::BoardState;

use super::checks::{RunEnded, add_passes, checking, is_check};
use super::{Retry, brain, finish_heard, finish_on, text};
use crate::Effects;
use crate::board::Board;

/// LAND-002: landing on a rail with no command that runs here.
pub const NEEDS_CHECKS: &str = "A rail that lands on main needs checks first";
/// LAND-002: landing on a `session` or `none` rail.
pub const FRESH_ONLY: &str = "Only a rail with a fresh session per ticket lands on main";
/// LAND-002: landing on a server's board.
pub const NOT_ON_SERVERS: &str = "Rails on a server don’t land on main yet";
/// LAND-013: why a landing run's steps were skipped.
pub const NOTHING_TO_LAND: &str = "nothing to land";
/// LAND-014: the conflicts with main after which a ticket needs the user.
pub const CONFLICTS_MAX: u32 = 3;

/// LAND-002: why a rail as a change leaves it can't land, when it's set
/// to: it needs a command that runs here (CHECK-004), and a fresh session
/// for each ticket (RAIL-069).
pub fn refusal(rail: &BoardRail) -> Option<&'static str> {
    if rail.lands != Some(Lands::Main) {
        return None;
    }
    let commands = rail
        .checks
        .as_ref()
        .is_some_and(|c| c.list.iter().any(RailCheck::runs_here));
    if !commands {
        return Some(NEEDS_CHECKS);
    }
    (rail.processor != RailProcessor::Fresh).then_some(FRESH_ONLY)
}

/// The default branch's name as a sentence starts with it: `Main`.
fn capital(branch: &str) -> String {
    let mut chars = branch.chars();
    chars
        .next()
        .map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// LAND-013: what a landing run's first and last steps say, with the
/// default branch's real name.
pub fn rebase_step(branch: &str) -> CheckStep {
    CheckStep::pending(
        CheckStep::REBASE,
        CheckStepKind::Rebase,
        &format!("Up to date with {branch}"),
        &format!("git rebase origin/{branch}"),
    )
}

pub fn land_step(branch: &str) -> CheckStep {
    CheckStep::pending(
        CheckStep::LAND,
        CheckStepKind::Land,
        &format!("Land on {branch}"),
        &format!("git push origin HEAD:refs/heads/{branch}"),
    )
}

/// LAND-013: the first step's words when the worktree has changes to
/// tracked files.
pub fn uncommitted(files: &[String]) -> String {
    format!(
        "Uncommitted changes in: {}. Commit them or undo them.",
        files.join(", ")
    )
}

/// LAND-014: the user's words when git refused the push.
pub fn couldnt_push(branch: &str, git_said: &str) -> String {
    slice_utf16(
        &format!("Couldn’t push to {branch}: {git_said}"),
        0,
        BoardTicket::REASON_MAX,
    )
}

/// LAND-013: the user's words after three rounds without a push.
pub fn kept_moving(branch: &str) -> String {
    format!("{} kept moving", capital(branch))
}

/// LAND-014: the user's words after a ticket's third conflict.
pub fn kept_conflicting(branch: &str) -> String {
    format!("Kept conflicting with {branch}")
}

/// LAND-014: the user's words for a conflict whose session isn't on the
/// board to resolve it.
pub fn conflicts_in(branch: &str, files: &[String]) -> String {
    slice_utf16(
        &format!("Conflicts with {branch} in: {}", files.join(", ")),
        0,
        BoardTicket::REASON_MAX,
    )
}

/// LAND-011: the pull requests the board's cards know are merged
/// (19 DRAWER-012).
pub fn merged_prs(board: &BoardState) -> HashSet<String> {
    board
        .nodes
        .values()
        .flat_map(BoardNode::prs)
        .filter(|pr| pr.state == Some(PrState::Merged))
        .map(|pr| pr.url)
        .collect()
}

/// How a landing run ended besides a check failing or not running
/// (LAND-013, LAND-014).
#[derive(Debug, Clone, PartialEq)]
pub enum Landing {
    /// The push went through.
    Landed(Landed),
    /// Nothing was ahead of main after the rebase.
    NothingToLand,
    /// Its commits conflict with `branch` in these files.
    Conflict { branch: String, files: Vec<String> },
    /// Git refused the push for a reason that isn't main moving, or main
    /// kept moving: the user's words.
    CouldntLand(String),
}

impl Board {
    /// LAND-013: main moved while a landing run (begun at `at`) was being
    /// checked, and the rebase brought its commits in: the Before line,
    /// the commands and the agent checks are pending again, to run on the
    /// new commit. The run as it is then; None when the ticket isn't on it
    /// any more.
    pub fn check_anew(&self, project_id: &str, ticket_id: &str, at: f64) -> Option<CheckRun> {
        let run = self.store.update(|state| {
            let board = state.board_mut(project_id);
            checking(board, ticket_id)?;
            let run = board
                .tickets
                .get_mut(ticket_id)?
                .check_run
                .as_mut()
                .filter(|r| r.at == at && r.end.is_none())?;
            let again = run.before.iter_mut().chain(&mut run.steps);
            for step in again.filter(|s| s.kind == CheckStepKind::Before || is_check(s)) {
                *step = CheckStep::pending(&step.id, step.kind, &step.label, &step.text);
            }
            Some(run.clone())
        });
        if run.is_some() {
            self.rails_changed(project_id);
        }
        run
    }

    /// LAND-013, LAND-014: a checking ticket's landing run (begun at `at`)
    /// ended as `landing` says.
    /// - Landed, it's done (`finish_on`) with `results.landed`, what ran
    ///   and passed joined to its passes, its conflicts forgotten.
    /// - With nothing to land, the steps after the first are skipped, and
    ///   it's done as a ticket with no commits is (CHECK-016).
    /// - A conflict sends it back to its latest session with no try spent,
    ///   or, the third time, or with its session gone, it needs the user.
    /// - Couldn't land, it needs the user.
    ///
    /// Its rail's brain hears that it landed, or that it conflicts and is
    /// back with its session; the core says it couldn't land (LAND-022).
    /// None when the ticket isn't on that run any more.
    pub fn end_landing(&self, project_id: &str, ticket_id: &str, at: f64, landing: &Landing) -> Option<RunEnded> {
        let now = self.now();
        let mut effects = Effects::default();
        let ended = self.store.update(|state| {
            let board = state.board_mut(project_id);
            checking(board, ticket_id)?;
            let session = board
                .tickets
                .get(ticket_id)?
                .latest_session()
                .filter(|s| board.nodes.get(*s).is_some_and(|n| !n.archived))
                .map(str::to_owned);
            let ticket = board.tickets.get_mut(ticket_id)?;
            let run = ticket.check_run.as_mut().filter(|r| r.at == at && r.end.is_none())?;
            run.ended_at = Some(now);
            match landing {
                Landing::Landed(landed) => {
                    run.end = Some(CheckEnd::Passed);
                    let run = run.clone();
                    add_passes(ticket, &run);
                    ticket.results.landed = Some(landed.clone());
                    ticket.conflicts = 0;
                    let heard = brain::landed_text(&landed.branch, &landed.commit);
                    finish_heard(board, ticket_id, false, None, Some(heard), now, &mut effects).ok()?;
                    Some(RunEnded::Passed)
                }
                Landing::NothingToLand => {
                    run.end = Some(CheckEnd::Passed);
                    let skipped = run.before.iter_mut().chain(&mut run.steps);
                    for step in skipped.filter(|s| s.kind != CheckStepKind::Rebase) {
                        step.state = CheckState::Skipped;
                        step.reason = Some(NOTHING_TO_LAND.to_owned());
                    }
                    finish_on(board, ticket_id, false, None, now, &mut effects).ok()?;
                    Some(RunEnded::Passed)
                }
                Landing::CouldntLand(why) => {
                    run.end = Some(CheckEnd::CouldntLand);
                    Some(RunEnded::CouldntLand(why.clone()))
                }
                Landing::Conflict { branch, files } => {
                    run.end = Some(CheckEnd::Conflict);
                    ticket.conflicts += 1;
                    if ticket.conflicts >= CONFLICTS_MAX {
                        return Some(RunEnded::NeedsYou(kept_conflicting(branch)));
                    }
                    let Some(session_id) = session else {
                        return Some(RunEnded::NeedsYou(conflicts_in(branch, files)));
                    };
                    // RAIL-064: its next try is judged by its own report.
                    let prompt = text::conflict_prompt(ticket, branch, files);
                    ticket.status = TicketStatus::Working;
                    ticket.report = None;
                    ticket.reason = None;
                    let rail = ticket.rail.clone();
                    let heard = brain::conflict_text(branch);
                    brain::heard_as(board, &rail, ticket_id, RailEventKind::Failed, heard, now);
                    Some(RunEnded::Conflict(Retry {
                        ticket_id: ticket_id.to_owned(),
                        session_id,
                        prompt,
                    }))
                }
            }
        });
        if ended.is_some() {
            self.apply(effects);
            self.rails_changed(project_id);
        }
        ended
    }
}

#[cfg(test)]
mod tests {
    use nodus_domain::{CheckKind, RailChecks};

    use super::*;
    use crate::rails::tests::rail;

    fn checked(lines: &[(&str, CheckKind)]) -> RailChecks {
        RailChecks {
            list: lines
                .iter()
                .enumerate()
                .map(|(i, (text, kind))| RailCheck::new(&format!("{i:08x}"), *kind, text))
                .collect(),
            ..RailChecks::default()
        }
    }

    #[test]
    fn land_002_a_rail_lands_with_a_command_that_runs_here_and_a_fresh_session() {
        let mut r = rail("r");
        assert_eq!(refusal(&r), None, "it doesn't land");
        r.lands = Some(Lands::Main);
        assert_eq!(refusal(&r), Some(NEEDS_CHECKS));
        // An agent check, a command CI runs and one ticked off don't run here.
        let mut checks = checked(&[
            ("The PR shows it", CheckKind::Agent),
            ("npm run e2e", CheckKind::Command),
            ("cargo test", CheckKind::Command),
        ]);
        checks.list[1].ci_only = true;
        checks.list[2].off = true;
        checks.ci = true;
        r.checks = Some(checks.clone());
        assert_eq!(refusal(&r), Some(NEEDS_CHECKS));
        checks.list[2].off = false;
        r.checks = Some(checks);
        assert_eq!(refusal(&r), None);
        for processor in [RailProcessor::Session, RailProcessor::None] {
            r.processor = processor;
            assert_eq!(refusal(&r), Some(FRESH_ONLY), "{processor:?}");
        }
    }

    #[test]
    fn land_013_land_014_its_steps_and_words_name_the_default_branch() {
        let (rebase, land) = (rebase_step("trunk"), land_step("trunk"));
        assert_eq!(
            (rebase.id.as_str(), rebase.label.as_str(), rebase.text.as_str()),
            ("rebase", "Up to date with trunk", "git rebase origin/trunk")
        );
        assert_eq!(
            (land.id.as_str(), land.label.as_str(), land.text.as_str()),
            ("land", "Land on trunk", "git push origin HEAD:refs/heads/trunk")
        );
        assert_eq!(kept_moving("main"), "Main kept moving");
        assert_eq!(kept_conflicting("main"), "Kept conflicting with main");
        assert_eq!(
            uncommitted(&["a.rs".into(), "b.rs".into()]),
            "Uncommitted changes in: a.rs, b.rs. Commit them or undo them."
        );
        assert_eq!(
            couldnt_push("main", "protected branch hook declined"),
            "Couldn’t push to main: protected branch hook declined"
        );
        assert_eq!(couldnt_push("main", &"x".repeat(400)).encode_utf16().count(), 300);
    }
}
