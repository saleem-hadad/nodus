//! Landing on main, the board's side (spec 30, part A): which rails may
//! land their tickets on the default branch (LAND-002), the pull requests a
//! ticket on one waits to see merged (LAND-011), and how a landing run ends
//! (LAND-013, LAND-014): done with what landed, back to its session with no
//! try spent when its commits conflict with main, or the user's when git
//! wouldn't take the push, its rail's brain hearing which (LAND-022). On a
//! rail that waits for CI, CI on main is followed after a ticket landed
//! (LAND-030), and when it fails the ticket goes back to fix it forward
//! (LAND-033). The core fetches, rebases, runs the checks and pushes
//! (`nodus-core` `rails/land.rs`), and follows CI on main
//! (`rails/main_ci.rs`).

use std::collections::HashSet;

use nodus_domain::js::slice_utf16;
use nodus_domain::{
    BoardNode, BoardRail, BoardTicket, CheckEnd, CheckRun, CheckState, CheckStep, CheckStepKind, CiState, Landed,
    Lands, MainCi, MainCiFailing, PrState, RailCheck, RailEventKind, RailProcessor, TicketStatus,
};
use nodus_store::BoardState;

use super::checks::{RunEnded, add_passes, checking, is_check, short_commit};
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
            let rail_id = board.tickets.get(ticket_id)?.rail.clone();
            let follows_ci = board
                .rails
                .get(&rail_id)
                .and_then(|r| r.checks.as_ref())
                .is_some_and(|c| c.ci);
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
                    // LAND-030: CI on main is followed from now; a fix's
                    // landing keeps count of the fixes before it.
                    let fixes = ticket
                        .main_ci
                        .as_ref()
                        .filter(|c| c.state == CiState::Failed)
                        .map_or(0, |c| c.fixes);
                    if follows_ci {
                        ticket.main_ci = Some(MainCi::pending(&landed.commit, now, &rail_id, fixes));
                    }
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

    /// LAND-030, LAND-031: the tickets of a board with CI on main, followed
    /// (pending) or over, with it and the default branch they landed on.
    pub fn main_ci_of(&self, project_id: &str) -> Vec<(String, MainCi, String)> {
        self.store.read(|state| {
            let Some(board) = state.board(project_id) else {
                return Vec::new();
            };
            board
                .tickets
                .values()
                .filter_map(|t| {
                    let ci = t.main_ci.clone()?;
                    let branch = t.results.landed.as_ref()?.branch.clone();
                    Some((t.id.clone(), ci, branch))
                })
                .collect()
        })
    }

    /// LAND-030: CI on main as it stands for a ticket, followed since it
    /// landed (`wait.since`). Passed, it also clears its rail's `CI on main
    /// is failing` when the run that failed began before the ticket landed
    /// (LAND-033). False once the ticket isn't followed from then any more:
    /// gone, or landed again.
    pub fn main_ci(&self, project_id: &str, ticket_id: &str, wait: &MainCi) -> bool {
        let saved = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let ticket = board.tickets.get_mut(ticket_id)?;
            let ci = ticket
                .main_ci
                .as_mut()
                .filter(|c| c.since == wait.since && c.state == CiState::Pending)?;
            let changed = *ci != *wait;
            *ci = wait.clone();
            if wait.state == CiState::Passed
                && let Some(rail) = board.rails.get_mut(&wait.rail)
                && rail.main_ci_failing.as_ref().is_some_and(|f| f.at < wait.since)
            {
                rail.main_ci_failing = None;
            }
            Some(changed)
        });
        if saved == Some(true) {
            self.rails_changed(project_id);
        }
        saved.is_some()
    }

    /// LAND-033: CI on main failed for a ticket, after its rerun: `wait`,
    /// followed since it landed, is kept, and the failed run began at
    /// `run_at` (ms).
    /// - The run's head is its own commit: it goes back to work on its
    ///   rail, a try spent: into its session when that's on the board, with
    ///   [`text::fix_forward_prompt`], else waiting first in line for a fresh
    ///   one, in a worktree from `origin/<default>`. Its third time, it
    ///   needs the user instead.
    /// - An earlier ticket landed since main was last green is fixing it
    ///   already: nothing goes back.
    /// - The head is another ticket's commit: that ticket's own follow
    ///   sends it back.
    /// - The head is no ticket's commit (pushed from elsewhere), or its
    ///   ticket has left the rail it landed on: nothing goes back, and the
    ///   rail's footer reads `CI on main is failing`.
    ///
    /// The rail's brain hears which (LAND-022). None when the ticket isn't
    /// followed from then any more, or `wait` didn't fail.
    pub fn main_ci_failed(&self, project_id: &str, ticket_id: &str, wait: &MainCi, run_at: f64) -> Option<FixForward> {
        let now = self.now();
        let fixed = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let saved =
                board.tickets.get_mut(ticket_id)?.main_ci.as_mut().filter(|c| {
                    c.since == wait.since && c.state == CiState::Pending && wait.state == CiState::Failed
                })?;
            *saved = wait.clone();
            let ticket = board.tickets.get(ticket_id)?.clone();
            let ci = wait.clone();
            let landed = ticket.results.landed.clone()?;
            let head = short_commit(&ci.commit).to_owned();
            let owner = board
                .tickets
                .values()
                .find(|t| t.results.landed.as_ref().is_some_and(|l| l.commit == ci.commit))
                .map(|t| t.id.clone());
            let on_its_rail = ticket.is_done()
                && ticket.rail == ci.rail
                && board.rails.get(&ci.rail).is_some_and(BoardRail::lands_on_main);
            match &owner {
                Some(owner) if owner != ticket_id => return Some(FixForward::Elsewhere),
                Some(_) if on_its_rail => {}
                moved => {
                    if let Some(rail) = board.rails.get_mut(&ci.rail) {
                        rail.main_ci_failing = Some(MainCiFailing {
                            commit: ci.commit.clone(),
                            run: ci.run.clone(),
                            at: run_at,
                        });
                    }
                    let heard = brain::main_ci_failed_on(&landed.branch, &head, moved.is_some());
                    brain::heard_as(board, &ci.rail, ticket_id, RailEventKind::Failed, heard, now);
                    return Some(FixForward::Failing);
                }
            }
            let landed_since = since_green(board, &ticket);
            if let Some(fixer) = landed_since.iter().find(|t| t.id != ticket_id && t.fixing_forward()) {
                let heard = brain::main_ci_failed_while(&landed.branch, &head, &fixer.label());
                brain::heard_as(board, &ci.rail, ticket_id, RailEventKind::Failed, heard, now);
                return Some(FixForward::Elsewhere);
            }
            let fixes = ci.fixes + 1;
            let session = ticket
                .latest_session()
                .filter(|s| board.nodes.get(*s).is_some_and(|n| !n.archived))
                .map(str::to_owned);
            let mut back = ticket.clone();
            if let Some(ci) = back.main_ci.as_mut() {
                ci.fixes = fixes;
            }
            let prompt = text::fix_forward_prompt(&back, &landed_since);
            let t = board.tickets.get_mut(ticket_id)?;
            t.main_ci = back.main_ci;
            if fixes > FIXES_MAX {
                let reason = kept_failing(&landed.branch);
                t.status = TicketStatus::NeedsYou;
                t.reason = Some(reason.clone());
                brain::heard(board, &ci.rail, ticket_id, RailEventKind::NeedsYou, &reason, now);
                return Some(FixForward::NeedsYou);
            }
            // RAIL-080: it's a try; RAIL-064: judged by its own report.
            t.report = None;
            t.reason = None;
            t.step = None;
            t.conflicts = 0;
            let heard = brain::main_ci_failed_after(&landed.branch, &head);
            let fix = match (session, prompt) {
                (Some(session_id), Some(prompt)) => {
                    t.status = TicketStatus::Working;
                    t.tries = fixes;
                    FixForward::Retry(Retry {
                        ticket_id: ticket_id.to_owned(),
                        session_id,
                        prompt,
                    })
                }
                _ => {
                    // RAIL-060: claimed, it's on its try; a fresh worktree
                    // starts from origin/<default> (LAND-010).
                    t.status = TicketStatus::Waiting;
                    t.tries = fixes - 1;
                    t.worktree = None;
                    t.start_commit = None;
                    FixForward::Fresh
                }
            };
            brain::heard_as(board, &ci.rail, ticket_id, RailEventKind::Failed, heard, now);
            Some(fix)
        });
        if fixed.is_some() {
            self.rails_changed(project_id);
        }
        fixed
    }
}

/// LAND-033: how CI on main failing ended for the ticket followed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixForward {
    /// Back in its session, with what to deliver into it (RAIL-068).
    Retry(Retry),
    /// Waiting first on its rail for a fresh session.
    Fresh,
    /// CI on main kept failing after it: it needs the user.
    NeedsYou,
    /// Nothing goes back: the rail's footer says CI on main is failing.
    Failing,
    /// Another ticket's to fix: its own follow sends it back, or it's
    /// fixing it already.
    Elsewhere,
}

/// LAND-033: the fixes forward a ticket gets; the next time CI on main
/// fails after it, it needs the user.
pub const FIXES_MAX: u32 = 2;

/// LAND-033: the user's words for a ticket CI on main kept failing after.
pub fn kept_failing(branch: &str) -> String {
    format!("CI on {branch} kept failing after it landed")
}

/// LAND-033: the tickets landed on the default branch `ticket` landed on
/// since CI on it last passed, up to and with `ticket`, oldest first, at
/// most [`SINCE_GREEN_MAX`]: those that landed after the last one whose CI
/// on main passed.
pub fn since_green<'a>(board: &'a BoardState, ticket: &BoardTicket) -> Vec<&'a BoardTicket> {
    let Some(mine) = ticket.results.landed.as_ref() else {
        return Vec::new();
    };
    let mut landed: Vec<(&BoardTicket, f64)> = board
        .tickets
        .values()
        .filter_map(|t| {
            let l = t.results.landed.as_ref()?;
            (l.branch == mine.branch && l.at <= mine.at).then_some((t, l.at))
        })
        .collect();
    landed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let green = landed
        .iter()
        .filter(|(t, _)| t.id != ticket.id && t.main_ci.as_ref().is_some_and(|c| c.state == CiState::Passed))
        .map(|(_, at)| *at)
        .fold(f64::NEG_INFINITY, f64::max);
    let since: Vec<&BoardTicket> = landed
        .into_iter()
        .filter(|(_, at)| *at > green)
        .map(|(t, _)| t)
        .collect();
    let over = since.len().saturating_sub(SINCE_GREEN_MAX);
    since[over..].to_vec()
}

/// LAND-033: the most tickets a retry names as landed since green.
pub const SINCE_GREEN_MAX: usize = 20;

/// LAND-033: what a ticket fixing CI on main forward in a fresh session is
/// told after its brief; None for one that isn't fixing.
pub fn fixing(board: &BoardState, ticket: &BoardTicket) -> Option<String> {
    if !ticket.fixing_forward() {
        return None;
    }
    text::fix_forward(ticket, &since_green(board, ticket))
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
