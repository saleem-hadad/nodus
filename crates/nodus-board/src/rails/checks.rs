//! A rail's checks, the board's side (spec 28, part A): which of a rail's
//! checks run on its tickets (CHECK-004), a rail's checks as `rails:change`
//! keeps them (CHECK-001, CHECK-002, CHECK-007), and a ticket's run of
//! them: begun when its session reports it done (CHECK-010), the steps it
//! skips or reuses (CHECK-016), each step as it changes (CHECK-015), and
//! its end: done, a failed try, or the user's when a check couldn't run
//! (CHECK-020…CHECK-023). `Check again` runs them anew (CHECK-025). The
//! core runs the commands (`nodus-core` `rails/checks.rs`).

use nodus_domain::js::{slice_utf16, trim, utf16_len};
use nodus_domain::{
    BoardRail, BoardTicket, CheckEnd, CheckKind, CheckPass, CheckRun, CheckState, CheckStep, CheckStepKind, PassKind,
    RailCheck, RailChecks, RailProcessor, TicketStatus,
};
use nodus_store::BoardState;

use super::text::{CHECKS_COULDNT_RUN, CHECKS_FAILED, TryFailure};
use super::{TICKET_GONE, finish_on, release_session};
use crate::board::Board;
use crate::{BoardError, Effects};

/// CHECK-007: a rail's checks past CHECK-001's 20.
pub const AT_MOST_20: &str = "A rail holds at most 20 checks";
/// CHECK-025: `Check again` on a ticket it isn't for.
pub const NOT_AFTER_CHECKS: &str = "Only a ticket that needs you after its checks can be checked again";
/// CHECK-016: why a step was skipped.
pub const NO_COMMITS: &str = "no commits on this rail";
/// CHECK-021: why a run couldn't run when its Before line failed.
pub const BEFORE_FAILED: &str = "the Before line failed";
/// CHECK-015: a command's output kept, at most: lines, units a line, and
/// units in all.
pub const TAIL_LINES: usize = 40;
const TAIL_LINE_MAX: usize = 300;
const TAIL_MAX: usize = 8000;

/// CHECK-004: which of a rail's checks run on its tickets: its commands
/// that aren't off or CI's only, run here, its agent checks that aren't
/// off, and CI when it waits for it. A `none` rail never checks.
///
/// Until parts B and C are built, a run leaves out agent checks and CI
/// (CHECK-035): they're kept on the rail and not run, so `agents` is empty,
/// `ci` false and `ci_only` empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CheckPlan<'a> {
    /// The Before line, when it has one.
    pub before: Option<&'a str>,
    /// The commands that run here, in order.
    pub commands: Vec<&'a RailCheck>,
    /// The commands CI runs instead, listed while it waits for CI.
    pub ci_only: Vec<&'a RailCheck>,
    /// The agent checks, in order (part C).
    pub agents: Vec<&'a RailCheck>,
    /// It waits for CI (part B).
    pub ci: bool,
}

impl<'a> CheckPlan<'a> {
    /// What runs on a rail's tickets.
    pub fn of(rail: &'a BoardRail) -> Self {
        let Some(checks) = rail.checks.as_ref().filter(|_| rail.processor != RailProcessor::None) else {
            return Self::default();
        };
        Self {
            before: checks.before.as_deref().map(trim).filter(|b| !b.is_empty()),
            commands: checks.list.iter().filter(|c| c.runs_here()).collect(),
            ..Self::default()
        }
    }

    /// CHECK-004: whether it checks anything; a rail that doesn't has its
    /// tickets done as their turns end.
    pub fn runs(&self) -> bool {
        !self.commands.is_empty() || !self.agents.is_empty() || self.ci
    }
}

/// CHECK-004: whether a ticket's rail's checks run.
pub fn checks_run(board: &BoardState, ticket: &BoardTicket) -> bool {
    board.rails.get(&ticket.rail).is_some_and(|r| CheckPlan::of(r).runs())
}

/// A text's first line with words, trimmed, cut to `max` units.
fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().map(trim).find(|l| !l.is_empty()).unwrap_or_default();
    slice_utf16(line, 0, max)
}

/// CHECK-002: whether an id is a check's: 8 lowercase hex digits.
fn is_check_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// CHECK-002: a new id no line in `taken` has.
fn new_check_id(taken: &[String]) -> String {
    loop {
        let id: String = uuid::Uuid::new_v4().simple().to_string()[..8].to_owned();
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// CHECK-001, CHECK-002, CHECK-007: a rail's checks as `rails:change`
/// keeps them, from those given and those it `had`. Each line is its first
/// line, trimmed and cut; one with no text goes, and so does a second of
/// the same kind and text. A line keeps the id it came with when that's a
/// check's id no earlier line has; else the id of the line it `had` with
/// the same kind and text; else a new one. A name is a command's, `ciOnly`
/// only a command's and `careful` only an agent check's; a `ciOnly`
/// command makes `ci` true. None when there's nothing left: no line and no
/// CI. More than 20 lines is an error.
pub fn cleaned(given: &RailChecks, had: Option<&RailChecks>) -> Result<Option<RailChecks>, String> {
    let mut list: Vec<RailCheck> = Vec::new();
    for line in &given.list {
        let max = match line.kind {
            CheckKind::Command => RailCheck::COMMAND_MAX,
            CheckKind::Agent => RailCheck::AGENT_MAX,
        };
        let text = first_line(&line.text, max);
        if text.is_empty() || list.iter().any(|l| l.kind == line.kind && l.text == text) {
            continue;
        }
        if list.len() == RailChecks::MAX {
            return Err(AT_MOST_20.into());
        }
        let taken: Vec<String> = list.iter().map(|l| l.id.clone()).collect();
        let theirs = had
            .into_iter()
            .flat_map(|h| &h.list)
            .find(|h| h.kind == line.kind && h.text == text)
            .map(|h| h.id.clone());
        let id = [Some(line.id.clone()), theirs]
            .into_iter()
            .flatten()
            .find(|id| is_check_id(id) && !taken.contains(id))
            .unwrap_or_else(|| new_check_id(&taken));
        let command = line.kind == CheckKind::Command;
        let name = line
            .name
            .as_deref()
            .filter(|_| command)
            .map(|n| first_line(n, RailCheck::NAME_MAX))
            .filter(|n| !n.is_empty());
        list.push(RailCheck {
            id,
            kind: line.kind,
            text,
            name,
            ci_only: command && line.ci_only,
            careful: !command && line.careful,
            off: line.off,
            extra: line.extra.clone(),
        });
    }
    let line = |text: Option<&str>, max: usize| {
        text.map(|t| first_line(t, max)).filter(|t| !t.is_empty())
    };
    let checks = RailChecks {
        ci: given.ci || list.iter().any(|c| c.ci_only),
        list,
        before: line(given.before.as_deref(), RailChecks::BEFORE_MAX),
        from: line(given.from.as_deref(), RailChecks::FROM_MAX),
        extra: given.extra.clone(),
    };
    Ok(checks.any().then_some(checks))
}

/// CHECK-010, CHECK-012: a ticket's new run of its rail's checks, begun
/// `now`, every step pending: the Before line when there is one and a
/// command runs, then the commands that run here, then the agent checks.
fn new_run(rail: &BoardRail, now: f64) -> CheckRun {
    let plan = CheckPlan::of(rail);
    let step = |c: &RailCheck| {
        let kind = match c.kind {
            CheckKind::Command => CheckStepKind::Command,
            CheckKind::Agent => CheckStepKind::Agent,
        };
        CheckStep::pending(&c.id, kind, &c.label(), &c.text)
    };
    CheckRun {
        rail: rail.id.clone(),
        commit: None,
        at: now,
        before: plan
            .before
            .filter(|_| !plan.commands.is_empty())
            .map(|b| CheckStep::pending(CheckStep::BEFORE, CheckStepKind::Before, "Before", b)),
        steps: plan.commands.iter().chain(&plan.agents).map(|c| step(c)).collect(),
        ci: None,
        end: None,
        ended_at: None,
    }
}

/// CHECK-016: what a step is in a ticket's passes.
fn pass_kind(kind: CheckStepKind) -> Option<PassKind> {
    match kind {
        CheckStepKind::Command => Some(PassKind::Command),
        CheckStepKind::Agent => Some(PassKind::Agent),
        CheckStepKind::Before => None,
    }
}

/// CHECK-012, CHECK-016: a run told the commit it checks (none outside a
/// git repository). On the commit its ticket's first try on the rail
/// started from, it made no commits: its steps are skipped. Otherwise a
/// step whose text already passed on this commit, on any rail, has passed,
/// from that rail (`rail_name` names it). The Before line is skipped when
/// no command is left to run.
pub fn mark_commit(
    run: &mut CheckRun,
    commit: Option<&str>,
    ticket: &BoardTicket,
    rail_name: impl Fn(&str) -> String,
) {
    run.commit = commit.map(str::to_owned);
    if let Some(commit) = commit {
        let unchanged = ticket.start_commit.as_deref() == Some(commit);
        for step in &mut run.steps {
            if unchanged {
                step.state = CheckState::Skipped;
                step.reason = Some(NO_COMMITS.to_owned());
                continue;
            }
            let reused = ticket
                .passes
                .iter()
                .rev()
                .find(|p| p.commit == commit && Some(p.kind) == pass_kind(step.kind) && p.text == step.text);
            if let Some(pass) = reused {
                step.state = CheckState::Passed;
                step.from = Some(rail_name(&pass.rail));
            }
        }
    }
    let command_left = run
        .steps
        .iter()
        .any(|s| s.kind == CheckStepKind::Command && s.state == CheckState::Pending);
    if let Some(before) = run.before.as_mut().filter(|_| !command_left) {
        before.state = CheckState::Skipped;
        if run.steps.iter().all(|s| s.state == CheckState::Skipped) {
            before.reason = Some(NO_COMMITS.to_owned());
        }
    }
}

/// CHECK-020…CHECK-023: how a run whose steps are over ends: it couldn't
/// run when its Before line failed or a step couldn't run, which outweighs
/// a step that failed; failed when one did; else it passed.
pub fn run_end(run: &CheckRun) -> CheckEnd {
    let before_failed = run
        .before
        .as_ref()
        .is_some_and(|b| matches!(b.state, CheckState::Failed | CheckState::CouldntRun));
    if before_failed || run.steps.iter().any(|s| s.state == CheckState::CouldntRun) {
        CheckEnd::CouldntRun
    } else if run.steps.iter().any(|s| s.state == CheckState::Failed) {
        CheckEnd::Failed
    } else {
        CheckEnd::Passed
    }
}

/// CHECK-021: the user's words for a run that couldn't run.
pub fn couldnt_run_reason(run: &CheckRun) -> String {
    let before_failed = run
        .before
        .as_ref()
        .is_some_and(|b| matches!(b.state, CheckState::Failed | CheckState::CouldntRun));
    let what = if before_failed {
        BEFORE_FAILED.to_owned()
    } else {
        labels(run, CheckState::CouldntRun)
    };
    slice_utf16(&format!("{CHECKS_COULDNT_RUN}{what}"), 0, BoardTicket::REASON_MAX)
}

/// The labels of a run's steps in `state`, joined by ", ".
fn labels(run: &CheckRun, state: CheckState) -> String {
    let labels: Vec<&str> = run
        .steps
        .iter()
        .filter(|s| s.state == state)
        .map(|s| s.label.as_str())
        .collect();
    labels.join(", ")
}

/// CHECK-023: the checks that ran and passed, joined to a ticket's passes
/// on the run's commit and rail, each once, the oldest going past 100.
fn add_passes(ticket: &mut BoardTicket, run: &CheckRun) {
    let Some(commit) = run.commit.as_deref() else {
        return;
    };
    for step in &run.steps {
        let Some(kind) = pass_kind(step.kind).filter(|_| step.state == CheckState::Passed && step.from.is_none())
        else {
            continue;
        };
        ticket
            .passes
            .retain(|p| !(p.commit == commit && p.kind == kind && p.text == step.text));
        ticket.passes.push(CheckPass {
            commit: commit.to_owned(),
            kind,
            text: step.text.clone(),
            rail: run.rail.clone(),
        });
    }
    let over = ticket.passes.len().saturating_sub(BoardTicket::PASSES_MAX);
    ticket.passes.drain(..over);
}

/// CHECK-015: what's kept of a command's output: its last 40 lines, escape
/// codes taken out, a line rewritten with `\r` as it ended, each cut to
/// 300 units, at most 8000 units in all (the oldest lines going first).
pub fn tail(output: &str) -> String {
    let plain = without_escapes(output);
    let mut lines: Vec<String> = plain
        .split('\n')
        .map(|line| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            let shown = line.rsplit('\r').next().unwrap_or_default();
            slice_utf16(shown.trim_end(), 0, TAIL_LINE_MAX)
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    let mut kept: Vec<String> = lines.split_off(lines.len().saturating_sub(TAIL_LINES));
    while kept.len() > 1 && utf16_len(&kept.join("\n")) > TAIL_MAX {
        kept.remove(0);
    }
    kept.join("\n")
}

/// Text without terminal escape codes: CSI (`ESC [ … final`), OSC (`ESC ]
/// … BEL` or `ESC \`) and two-character escapes.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// How a ticket's run ended, for the core to act on.
#[derive(Debug, Clone, PartialEq)]
pub enum RunEnded {
    /// CHECK-023: it's done; its rail's arrows act.
    Passed,
    /// CHECK-022: a failed try, handled as any (RAIL-081, RAIL-126).
    Failed(TryFailure),
    /// CHECK-021: the user's, with why; no try spent.
    CouldntRun(String),
}

/// What a step of the rails finds a checking ticket to need (CHECK-026).
#[derive(Debug, Clone, PartialEq)]
pub enum Restart {
    /// Its checks run anew, the run begun at this time.
    Run(f64),
    /// Its rail checks nothing now: it's done, as before Checks.
    Done,
}

/// A ticket's rail, when it's on one and checking.
fn checking<'a>(board: &'a BoardState, ticket_id: &str) -> Option<(&'a BoardTicket, &'a BoardRail)> {
    let ticket = board.tickets.get(ticket_id)?;
    if ticket.status != TicketStatus::Checking {
        return None;
    }
    Some((ticket, board.rails.get(&ticket.rail)?))
}

impl Board {
    /// CHECK-010: a ticket whose session's turn counts as done, on a rail
    /// whose checks run, is `checking` instead of done, with a new run of
    /// its rail's checks. Its report, tries and sessions stay. A fresh
    /// rail's session is stopped, and a rail's one session lets go of it;
    /// its rail's arrows don't act, and its brain hears nothing yet. When
    /// its rail checks nothing (or it's on none), nothing changes: the run
    /// begun, or None.
    pub fn start_checking(&self, project_id: &str, ticket_id: &str) -> Option<CheckRun> {
        let now = self.now();
        let mut effects = Effects::default();
        let run = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let ticket = board.tickets.get(ticket_id)?.clone();
            let rail = board.rails.get(&ticket.rail).filter(|r| CheckPlan::of(r).runs())?;
            let run = new_run(rail, now);
            release_session(board, &ticket, false, None, &mut effects);
            let t = board.tickets.get_mut(ticket_id)?;
            t.status = TicketStatus::Checking;
            t.reason = None;
            t.check_run = Some(run.clone());
            Some(run)
        });
        if run.is_some() {
            self.apply(effects);
            self.rails_changed(project_id);
        }
        run
    }

    /// CHECK-017: the commit a ticket's worktree was at as its first try
    /// on its rail starts; kept for its later tries there.
    pub fn set_start_commit(&self, project_id: &str, ticket_id: &str, commit: &str) {
        self.store.update(|state| {
            if let Some(t) = state.board_mut(project_id).tickets.get_mut(ticket_id)
                && t.start_commit.is_none()
            {
                t.start_commit = Some(commit.to_owned());
            }
        });
    }

    /// CHECK-012, CHECK-016: the commit a checking ticket's run (begun at
    /// `at`) checks, and the steps that skips or reuses. The run as it is
    /// then; None when the ticket isn't on that run any more.
    pub fn check_commit(&self, project_id: &str, ticket_id: &str, at: f64, commit: Option<&str>) -> Option<CheckRun> {
        let run = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let (ticket, _) = checking(board, ticket_id)?;
            let mut run = ticket.check_run.clone().filter(|r| r.at == at && r.end.is_none())?;
            let names = |id: &str| board.rails.get(id).map_or_else(|| id.to_owned(), |r| r.name.clone());
            mark_commit(&mut run, commit, ticket, names);
            board.tickets.get_mut(ticket_id)?.check_run = Some(run.clone());
            Some(run)
        });
        if run.is_some() {
            self.rails_changed(project_id);
        }
        run
    }

    /// CHECK-015: a step of a checking ticket's run (begun at `at`) as it
    /// changed, saved at once so the board shows the run as it goes.
    /// Whether the ticket is still on that run.
    pub fn check_step(&self, project_id: &str, ticket_id: &str, at: f64, step: &CheckStep) -> bool {
        let saved = self.store.update(|state| {
            let board = state.board_mut(project_id);
            checking(board, ticket_id)?;
            let run = board
                .tickets
                .get_mut(ticket_id)?
                .check_run
                .as_mut()
                .filter(|r| r.at == at && r.end.is_none())?;
            *run.step_mut(&step.id)? = step.clone();
            Some(())
        });
        if saved.is_some() {
            self.rails_changed(project_id);
        }
        saved.is_some()
    }

    /// CHECK-020…CHECK-023: a checking ticket's run (begun at `at`) is
    /// over. Passed, the ticket is done as RAIL-065 says, from its report,
    /// with what ran and passed joined to its passes. Otherwise the run
    /// keeps its end, and the core makes it a failed try or the user's.
    /// None when the ticket isn't on that run any more.
    pub fn end_check_run(&self, project_id: &str, ticket_id: &str, at: f64) -> Option<RunEnded> {
        let now = self.now();
        let mut effects = Effects::default();
        let ended = self.store.update(|state| {
            let board = state.board_mut(project_id);
            checking(board, ticket_id)?;
            let ticket = board.tickets.get_mut(ticket_id)?;
            let run = ticket.check_run.as_mut().filter(|r| r.at == at && r.end.is_none())?;
            let end = run_end(run);
            run.end = Some(end);
            run.ended_at = Some(now);
            let run = run.clone();
            Some(match end {
                CheckEnd::Passed => {
                    add_passes(ticket, &run);
                    finish_on(board, ticket_id, false, None, now, &mut effects).ok()?;
                    RunEnded::Passed
                }
                CheckEnd::CouldntRun => RunEnded::CouldntRun(couldnt_run_reason(&run)),
                CheckEnd::Failed | CheckEnd::CiTooLong => {
                    let labels = run
                        .steps
                        .iter()
                        .filter(|s| s.state == CheckState::Failed)
                        .map(|s| s.label.clone())
                        .collect();
                    RunEnded::Failed(TryFailure::RailChecks(labels))
                }
            })
        });
        if ended.is_some() {
            self.apply(effects);
            self.rails_changed(project_id);
        }
        ended
    }

    /// CHECK-025 `rails:check-again`: a ticket on a rail that needs the
    /// user after its checks (they couldn't run, or failed on its second
    /// try) has them run anew from the start, no try spent and its tries
    /// as they are. It's `checking`, with a new run.
    pub fn check_again(&self, project_id: &str, ticket_id: &str) -> Result<BoardTicket, BoardError> {
        let now = self.now();
        let ticket = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let Some(ticket) = board.tickets.get(ticket_id) else {
                return Err(BoardError::Invalid(TICKET_GONE.into()));
            };
            let after_checks = ticket.status == TicketStatus::NeedsYou
                && ticket
                    .check_run
                    .as_ref()
                    .is_some_and(|r| r.rail == ticket.rail && r.end.is_some_and(|e| e != CheckEnd::Passed))
                && ticket
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.starts_with(CHECKS_FAILED) || r.starts_with(CHECKS_COULDNT_RUN));
            let rail = board.rails.get(&ticket.rail).filter(|r| CheckPlan::of(r).runs());
            let (Some(rail), true) = (rail, after_checks) else {
                return Err(BoardError::Invalid(NOT_AFTER_CHECKS.into()));
            };
            let run = new_run(rail, now);
            let t = board.tickets.get_mut(ticket_id).expect("just found");
            t.status = TicketStatus::Checking;
            t.reason = None;
            t.check_run = Some(run);
            Ok(t.clone())
        })?;
        self.rails_changed(project_id);
        Ok(ticket)
    }

    /// CHECK-026: a checking ticket with no run under way (the app quit or
    /// crashed meanwhile) has its checks run anew from the start, no try
    /// spent: a new run of its rail's checks as they are now, or done at
    /// once when its rail checks nothing now. None when it isn't checking.
    pub fn restart_checks(&self, project_id: &str, ticket_id: &str) -> Option<Restart> {
        let now = self.now();
        let restart = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let (_, rail) = checking(board, ticket_id)?;
            if !CheckPlan::of(rail).runs() {
                return Some(Restart::Done);
            }
            let run = new_run(rail, now);
            board.tickets.get_mut(ticket_id)?.check_run = Some(run);
            Some(Restart::Run(now))
        });
        if restart == Some(Restart::Done) {
            return self.finish(project_id, ticket_id, false).ok().map(|_| Restart::Done);
        }
        if restart.is_some() {
            self.rails_changed(project_id);
        }
        restart
    }

    /// The board's checking tickets, by id, each with the time its run
    /// began (CHECK-026).
    pub fn checking_tickets(&self, project_id: &str) -> Vec<(String, Option<f64>)> {
        self.read_board(project_id, |_, board| {
            board
                .tickets
                .values()
                .filter(|t| t.status == TicketStatus::Checking)
                .map(|t| (t.id.clone(), t.check_run.as_ref().map(|r| r.at)))
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rails::tests::{rail, ticket};

    fn command(id: &str, text: &str) -> RailCheck {
        RailCheck::new(id, CheckKind::Command, text)
    }

    fn checked_rail(list: Vec<RailCheck>, before: Option<&str>) -> BoardRail {
        BoardRail {
            checks: Some(RailChecks {
                list,
                before: before.map(str::to_owned),
                ..RailChecks::default()
            }),
            ..rail("code")
        }
    }

    #[test]
    fn check_004_which_checks_run() {
        let mut ci_only = command("0000000c", "npm run e2e");
        ci_only.ci_only = true;
        let mut off = command("0000000d", "cargo doc");
        off.off = true;
        let agent = RailCheck::new("0000000e", CheckKind::Agent, "Its Done when");
        let r = checked_rail(
            vec![command("0000000a", "cargo fmt --check"), ci_only, off, agent, command("0000000b", "cargo test")],
            Some(" npm ci "),
        );
        let plan = CheckPlan::of(&r);
        assert_eq!(plan.before, Some("npm ci"));
        let texts: Vec<&str> = plan.commands.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["cargo fmt --check", "cargo test"]);
        // CHECK-035: agent checks and CI aren't run before parts B and C.
        assert!(plan.agents.is_empty() && plan.ci_only.is_empty() && !plan.ci);
        assert!(plan.runs());
        // A rail with no checks, or with only those that don't run here,
        // checks nothing; a `none` rail never checks.
        assert!(!CheckPlan::of(&rail("code")).runs());
        let mut only_off = checked_rail(vec![command("0000000a", "x")], None);
        only_off.checks.as_mut().unwrap().list[0].off = true;
        assert!(!CheckPlan::of(&only_off).runs());
        let none = BoardRail {
            processor: RailProcessor::None,
            ..r.clone()
        };
        assert!(!CheckPlan::of(&none).runs());
    }

    #[test]
    fn check_007_a_rails_checks_are_kept_clipped() {
        let had = RailChecks {
            list: vec![command("0000000a", "cargo test")],
            ..RailChecks::default()
        };
        let mut long = command("bad id", &format!("{}\nsecond line", "x".repeat(1200)));
        long.careful = true;
        long.name = Some("n".repeat(50));
        let mut ci_only = command("", "npm run e2e");
        ci_only.ci_only = true;
        let mut agent = RailCheck::new("0000000a", CheckKind::Agent, "  The PR shows it  ");
        agent.ci_only = true;
        agent.name = Some("dropped".into());
        agent.careful = true;
        let given = RailChecks {
            list: vec![
                command("", "  cargo test  "),
                command("0000000f", "cargo test"),
                command("", "   "),
                long,
                ci_only,
                agent,
            ],
            before: Some("\n  npm ci  \nnext".into()),
            from: Some("  ".into()),
            ..RailChecks::default()
        };
        let kept = cleaned(&given, Some(&had)).unwrap().unwrap();
        let summary: Vec<(&str, CheckKind, usize, bool, bool, Option<usize>)> = kept
            .list
            .iter()
            .map(|c| {
                (
                    c.id.as_str(),
                    c.kind,
                    c.text.encode_utf16().count(),
                    c.ci_only,
                    c.careful,
                    c.name.as_ref().map(|n| n.encode_utf16().count()),
                )
            })
            .collect();
        // The same text twice keeps the first, with the id the rail had for it.
        assert_eq!(summary[0], ("0000000a", CheckKind::Command, 10, false, false, None));
        assert_eq!((summary[1].1, summary[1].5), (CheckKind::Command, Some(40)), "a name, cut");
        assert_eq!((summary[1].2, summary[1].4), (1000, false), "first line, cut; careful only for an agent");
        assert!(is_check_id(summary[1].0) && summary[1].0 != "0000000a");
        assert_eq!((summary[2].3, kept.ci), (true, true), "a ciOnly command makes ci true");
        // The agent's id was taken by the first line, so it gets a new one.
        assert_eq!(kept.list[3].text, "The PR shows it");
        assert!(kept.list[3].careful && !kept.list[3].ci_only && kept.list[3].name.is_none());
        assert_ne!(kept.list[3].id, "0000000a");
        assert_eq!((kept.before.as_deref(), kept.from), (Some("npm ci"), None));
        // Nothing left is no checks.
        assert_eq!(cleaned(&RailChecks::default(), None), Ok(None));
        let blank = RailChecks {
            list: vec![command("", " ")],
            before: Some("npm ci".into()),
            ..RailChecks::default()
        };
        assert_eq!(cleaned(&blank, None), Ok(None));
        // CI alone is checks.
        let ci = RailChecks {
            ci: true,
            ..RailChecks::default()
        };
        assert!(cleaned(&ci, None).unwrap().is_some());
        let many = RailChecks {
            list: (0..21).map(|i| command("", &format!("echo {i}"))).collect(),
            ..RailChecks::default()
        };
        assert_eq!(cleaned(&many, None), Err(AT_MOST_20.to_owned()));
    }

    fn passed_on(commit: &str, text: &str, rail: &str) -> CheckPass {
        CheckPass {
            commit: commit.into(),
            kind: PassKind::Command,
            text: text.into(),
            rail: rail.into(),
        }
    }

    #[test]
    fn check_012_a_run_has_the_before_line_then_the_commands() {
        let r = checked_rail(
            vec![command("0000000a", "cargo fmt --check"), command("0000000b", "cargo test")],
            Some("npm ci"),
        );
        let run = new_run(&r, 5.0);
        assert_eq!((run.rail.as_str(), run.at, run.end), ("code", 5.0, None));
        let before = run.before.as_ref().unwrap();
        assert_eq!(
            (before.id.as_str(), before.kind, before.label.as_str(), before.state),
            ("before", CheckStepKind::Before, "Before", CheckState::Pending)
        );
        let steps: Vec<(&str, &str, CheckState)> = run
            .steps
            .iter()
            .map(|s| (s.id.as_str(), s.label.as_str(), s.state))
            .collect();
        assert_eq!(
            steps,
            [
                ("0000000a", "cargo fmt", CheckState::Pending),
                ("0000000b", "cargo test", CheckState::Pending)
            ]
        );
    }

    #[test]
    fn check_016_a_run_skips_with_no_commits_and_reuses_what_passed() {
        let r = checked_rail(
            vec![command("0000000a", "cargo fmt --check"), command("0000000b", "cargo test")],
            Some("npm ci"),
        );
        let mut t = ticket("t", 41, "code");
        t.start_commit = Some("c0".into());
        t.passes = vec![
            passed_on("c1", "cargo fmt --check", "building"),
            passed_on("c0", "cargo test", "building"),
        ];
        let name = |id: &str| format!("Rail {id}");
        // No commits on this rail: every step skipped, the Before line too.
        let mut run = new_run(&r, 1.0);
        mark_commit(&mut run, Some("c0"), &t, name);
        assert_eq!(run.commit.as_deref(), Some("c0"));
        assert!(run.steps.iter().all(|s| s.state == CheckState::Skipped && s.reason.as_deref() == Some(NO_COMMITS)));
        assert_eq!(run.before.as_ref().unwrap().state, CheckState::Skipped);
        assert_eq!(run_end(&run), CheckEnd::Passed);
        // A new commit: what passed on it is reused, the rest runs.
        let mut run = new_run(&r, 1.0);
        mark_commit(&mut run, Some("c1"), &t, name);
        assert_eq!(run.steps[0].state, CheckState::Passed);
        assert_eq!(run.steps[0].from.as_deref(), Some("Rail building"));
        assert_eq!(run.steps[1].state, CheckState::Pending, "it passed on another commit");
        assert_eq!(run.before.as_ref().unwrap().state, CheckState::Pending);
        // All reused: the Before line doesn't run.
        t.passes.push(passed_on("c1", "cargo test", "building"));
        let mut run = new_run(&r, 1.0);
        mark_commit(&mut run, Some("c1"), &t, name);
        assert!(run.steps.iter().all(|s| s.state == CheckState::Passed));
        let before = run.before.as_ref().unwrap();
        assert_eq!((before.state, before.reason.as_deref()), (CheckState::Skipped, None));
        // Outside a git repository nothing is skipped or reused.
        let mut run = new_run(&r, 1.0);
        mark_commit(&mut run, None, &t, name);
        assert!(run.steps.iter().all(|s| s.state == CheckState::Pending));
    }

    fn step_in(state: CheckState, label: &str) -> CheckStep {
        CheckStep {
            state,
            ..CheckStep::pending(label, CheckStepKind::Command, label, label)
        }
    }

    #[test]
    fn check_020_check_023_how_a_run_ends() {
        let mut run = new_run(&checked_rail(vec![command("0000000a", "x")], Some("npm ci")), 1.0);
        run.steps = vec![step_in(CheckState::Passed, "a"), step_in(CheckState::Skipped, "b")];
        assert_eq!(run_end(&run), CheckEnd::Passed);
        run.steps.push(step_in(CheckState::Failed, "cargo clippy"));
        run.steps.push(step_in(CheckState::Failed, "cargo test"));
        assert_eq!(run_end(&run), CheckEnd::Failed);
        assert_eq!(labels(&run, CheckState::Failed), "cargo clippy, cargo test");
        // A check that couldn't run outweighs one that failed.
        run.steps.push(step_in(CheckState::CouldntRun, "make e2e"));
        assert_eq!(run_end(&run), CheckEnd::CouldntRun);
        assert_eq!(couldnt_run_reason(&run), "Checks couldn’t run: make e2e");
        run.before.as_mut().unwrap().state = CheckState::Failed;
        assert_eq!(couldnt_run_reason(&run), "Checks couldn’t run: the Before line failed");
        run.steps.truncate(2);
        assert_eq!(run_end(&run), CheckEnd::CouldntRun, "a failed Before line");
    }

    #[test]
    fn check_023_what_passed_joins_the_tickets_passes() {
        let mut t = ticket("t", 41, "code");
        t.passes = (0..100).map(|i| passed_on(&format!("old{i}"), "x", "r0")).collect();
        t.passes[99] = passed_on("c1", "cargo test", "r0");
        let mut run = new_run(&checked_rail(vec![], None), 1.0);
        run.commit = Some("c1".into());
        let mut reused = step_in(CheckState::Passed, "cargo fmt");
        reused.from = Some("Building".into());
        run.steps = vec![
            step_in(CheckState::Passed, "cargo test"),
            reused,
            step_in(CheckState::Skipped, "cargo doc"),
            step_in(CheckState::Passed, "cargo clippy"),
        ];
        add_passes(&mut t, &run);
        let last: Vec<(&str, &str, &str)> = t.passes[98..]
            .iter()
            .map(|p| (p.commit.as_str(), p.text.as_str(), p.rail.as_str()))
            .collect();
        assert_eq!(last, [("c1", "cargo test", "code"), ("c1", "cargo clippy", "code")]);
        assert_eq!(t.passes.len(), 100, "the oldest went");
        assert_eq!(t.passes[0].commit, "old1");
        // Outside a git repository there's no commit to keep them by.
        let before = t.passes.clone();
        run.commit = None;
        add_passes(&mut t, &run);
        assert_eq!(t.passes, before);
    }

    #[test]
    fn check_015_keeps_a_commands_last_lines() {
        assert_eq!(tail("one\ntwo\n\n"), "one\ntwo");
        assert_eq!(tail("\u{1b}[1;31merror\u{1b}[0m: boom\r\n"), "error: boom");
        assert_eq!(tail("\u{1b}]0;title\u{7}ok\u{1b}]8;;x\u{1b}\\link"), "oklink");
        assert_eq!(tail("Compiling 1/3\rCompiling 2/3\rDone   \nnext"), "Done\nnext");
        let many: String = (1..=50).map(|i| format!("line {i}\n")).collect();
        let kept = tail(&many);
        assert_eq!(kept.lines().count(), TAIL_LINES);
        assert!(kept.starts_with("line 11\n") && kept.ends_with("line 50"));
        let wide: String = (0..40).map(|i| format!("{i}{}\n", "x".repeat(400))).collect();
        let kept = tail(&wide);
        assert!(kept.lines().all(|l| l.encode_utf16().count() <= TAIL_LINE_MAX));
        assert!(utf16_len(&kept) <= TAIL_MAX);
        assert!(kept.ends_with(&format!("39{}", "x".repeat(298))), "the newest lines stay");
        assert_eq!(tail(""), "");
    }
}
