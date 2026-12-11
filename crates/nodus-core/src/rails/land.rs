//! Landing a ticket on main (spec 30, part A). On a rail that lands, a
//! ticket whose session reports it done is checked as on any rail with
//! checks (`checks.rs`), but its run, all of it in the project's checks
//! turn (LAND-013), first brings its branch up to date with
//! `origin/<default>` (`Up to date with main`), then runs the rail's Before
//! line, commands and agent checks on the rebased commit, then fetches
//! again, rebases and checks again when main moved, and pushes its commits
//! to the default branch, never forced (`Land on main`), up to three rounds
//! while main keeps moving. The board ends the run (`nodus-board`
//! `rails/landing.rs`): done with what landed, back to its session on a
//! conflict, or the user's. Once landed, pull requests still open from its
//! branch are closed and the branch goes from the remote (LAND-015).
//!
//! The rails' step lock is never held while git or a command runs: only
//! as the run ends.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nodus_board::rails::checks;
use nodus_board::rails::landing::{self, Landing};
use nodus_board::rails::order::{self, Tickets};
use nodus_domain::{BoardTicket, CheckRun, CheckState, CheckStep, CheckStepKind, Landed, PrRef, label};
use nodus_platform::env::EnvMap;
use serde_json::Value;

use super::agents::gh_in;
use super::ci::repo_arg;
use super::worktrees::{FETCH_TIMEOUT, GitIn, git_said, repository_base};
use crate::Nodus;
use crate::drawer::Repo;
use crate::hosting::GIT_TIMEOUT;
use crate::nodus::lock;

/// LAND-013: rounds of fetching and pushing before main has moved too often.
const ROUNDS: usize = 3;
/// LAND-011: how often a pull request a landing rail's ticket waits for is
/// asked about.
const MERGED_EVERY: Duration = Duration::from_secs(2 * 60);

/// LAND-011: pull requests asked about through `gh`, by URL: when, and
/// whether they were merged then.
#[derive(Default)]
pub(super) struct Merges {
    asked: Mutex<HashMap<String, (Instant, bool)>>,
}

impl Merges {
    /// Those found merged.
    pub(super) fn merged(&self) -> Vec<String> {
        lock(&self.asked)
            .iter()
            .filter(|(_, (_, merged))| *merged)
            .map(|(url, _)| url.clone())
            .collect()
    }

    /// Of `urls`, those not asked about in the last 2 minutes, marked as
    /// asked now.
    fn due(&self, urls: Vec<String>) -> Vec<String> {
        let mut asked = lock(&self.asked);
        urls.into_iter()
            .filter(|url| {
                let due = asked
                    .get(url)
                    .is_none_or(|(at, merged)| !merged && at.elapsed() >= MERGED_EVERY);
                if due {
                    asked.insert(url.clone(), (Instant::now(), false));
                }
                due
            })
            .collect()
    }

    fn found(&self, url: &str, merged: bool) {
        lock(&self.asked).insert(url.to_owned(), (Instant::now(), merged));
    }
}

/// LAND-013: `git fetch origin <default>`, which also moves
/// `origin/<default>`; git's last line when it fails.
pub(crate) async fn fetch(git: &GitIn<'_>, dir: &Path, default: &str) -> Result<(), String> {
    let out = git.run(dir, &["fetch", "origin", default], FETCH_TIMEOUT).await?;
    if out.succeeded() {
        return Ok(());
    }
    Err(git_said(&out).unwrap_or_else(|| "git fetch failed".to_owned()))
}

/// 30 LAND-050, LAND-052: what the board says of the repository a project
/// lands on: its default branch's name, while `origin` names one (RAIL-073),
/// and the repository's web page, while `origin` is on GitHub.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RepoOrigin {
    pub branch: Option<String>,
    /// `https://github.com/<owner>/<repo>`.
    pub web: Option<String>,
}

impl Nodus {
    /// LAND-050, LAND-052: the repository in `dir` as the board shows it.
    pub(super) async fn repo_origin(&self, dir: &Path) -> RepoOrigin {
        let env = self.env().await;
        let git = GitIn::new(self.inner.runner.as_ref(), env.spawn_env());
        let branch = match repository_base(&git, dir).await {
            Ok((start, true)) => Some(start.base),
            _ => None,
        };
        let web = git
            .ok(dir, &["remote", "get-url", "origin"])
            .await
            .ok()
            .and_then(|url| Repo::from_remote(url.trim()))
            .map(|r| format!("https://{}/{}/{}", r.host, r.owner, r.name));
        RepoOrigin { branch, web }
    }
}

/// LAND-013: the default branch a ticket lands on: `origin`'s, as RAIL-073
/// finds it, else its worktree's base when `origin` has it. None without
/// an `origin` to land on.
async fn default_branch(git: &GitIn<'_>, dir: &Path, ticket: &BoardTicket) -> Option<String> {
    if let Ok((start, true)) = repository_base(git, dir).await {
        return Some(start.base);
    }
    let base = ticket.worktree.as_ref()?.base.clone();
    git.knows(dir, &format!("origin/{base}")).await.then_some(base)
}

/// The commit `origin/<default>` is at, as last fetched.
async fn origin_at(git: &GitIn<'_>, dir: &Path, default: &str) -> Option<String> {
    git.ok(
        dir,
        &["rev-parse", "--verify", "-q", &format!("origin/{default}^{{commit}}")],
    )
    .await
    .ok()
    .map(|c| c.trim().to_owned())
}

/// A file a line of `git status --porcelain` is about: the new name of
/// one renamed.
fn status_file(line: &str) -> Option<String> {
    let path = line.get(3..)?.trim();
    let path = path.rsplit_once(" -> ").map_or(path, |(_, to)| to);
    Some(path.trim_matches('"').to_owned()).filter(|p| !p.is_empty())
}

/// LAND-013: the tracked files with changes in a worktree, which would
/// never be pushed; untracked ones don't count.
async fn uncommitted(git: &GitIn<'_>, dir: &Path) -> Result<Vec<String>, String> {
    let out = git.ok(dir, &["status", "--porcelain", "--untracked-files=no"]).await?;
    Ok(out.lines().filter_map(status_file).collect())
}

/// A rebase stopped by the app quitting, or a run stopped meanwhile,
/// undone, so the worktree is its branch again.
async fn undo_stale_rebase(git: &GitIn<'_>, dir: &Path) {
    for state in ["rebase-merge", "rebase-apply"] {
        let Ok(path) = git.ok(dir, &["rev-parse", "--git-path", state]).await else {
            continue;
        };
        if dir.join(path.trim()).exists() {
            let _ = git.run(dir, &["rebase", "--abort"], GIT_TIMEOUT).await;
            return;
        }
    }
}

/// How a rebase onto `origin/<default>` went.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Rebased {
    /// The branch is on it now, at this commit.
    Onto(String),
    /// It stopped on a conflict in these files, and was undone.
    Conflict(Vec<String>),
    /// Git couldn't do it, for a reason that isn't a conflict: its words.
    Failed(String),
}

/// LAND-013: `git rebase origin/<default>`. A conflict is undone with
/// `git rebase --abort`, its files kept.
async fn rebase(git: &GitIn<'_>, dir: &Path, default: &str) -> Rebased {
    let onto = format!("origin/{default}");
    let out = match git.run(dir, &["rebase", &onto], FETCH_TIMEOUT).await {
        Ok(out) => out,
        Err(why) => return Rebased::Failed(why),
    };
    if out.succeeded() {
        return match git.head(dir).await {
            Some(head) => Rebased::Onto(head),
            None => Rebased::Failed("git rebase left no commit".to_owned()),
        };
    }
    let files: Vec<String> = git
        .ok(dir, &["diff", "--name-only", "--diff-filter=U"])
        .await
        .map(|out| {
            out.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let _ = git.run(dir, &["rebase", "--abort"], GIT_TIMEOUT).await;
    if files.is_empty() {
        return Rebased::Failed(git_said(&out).unwrap_or_else(|| "git rebase failed".to_owned()));
    }
    Rebased::Conflict(files)
}

/// LAND-003: the commits a branch has that `origin/<default>` doesn't,
/// oldest first.
async fn ahead(git: &GitIn<'_>, dir: &Path, default: &str) -> Result<Vec<String>, String> {
    let range = format!("origin/{default}..HEAD");
    let out = git.ok(dir, &["rev-list", "--reverse", &range]).await?;
    Ok(out
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect())
}

/// How a push went.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Pushed {
    Landed,
    /// Refused as not a fast-forward: main moved.
    Behind,
    /// Refused for another reason: git's words, and its last lines.
    Refused(String, String),
}

/// LAND-014: what git said of a push it refused, in a few words: what the
/// remote said, then the reason it gave the ref.
fn refusal(stderr: &str) -> Option<String> {
    let mut words: Vec<String> = stderr
        .lines()
        .filter_map(|l| l.trim().strip_prefix("remote:"))
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect();
    let reason = stderr
        .lines()
        .find(|l| l.trim_start().starts_with('!'))
        .and_then(|l| l.rsplit_once('(')?.1.strip_suffix(')').map(str::to_owned));
    words.extend(reason);
    (!words.is_empty()).then(|| words.join(" "))
}

/// LAND-013: `git push origin HEAD:refs/heads/<default>`, never forced.
async fn push(git: &GitIn<'_>, dir: &Path, default: &str) -> Pushed {
    let to = format!("HEAD:refs/heads/{default}");
    let out = match git.run(dir, &["push", "origin", &to], FETCH_TIMEOUT).await {
        Ok(out) => out,
        Err(why) => return Pushed::Refused(why.clone(), why),
    };
    if out.succeeded() {
        return Pushed::Landed;
    }
    let stderr = out.stderr_text();
    if stderr.contains("(fetch first)") || stderr.contains("(non-fast-forward)") {
        return Pushed::Behind;
    }
    let why = refusal(&stderr)
        .or_else(|| git_said(&out))
        .unwrap_or_else(|| "git push failed".to_owned());
    Pushed::Refused(why, checks::tail(&stderr))
}

/// How bringing a branch up to date with main went (LAND-013 step 1).
enum UpToDate {
    /// Rebased (or not), from `origin/<default>` at this commit.
    Rebased(Rebased, Option<String>),
    /// Its worktree has changes to these tracked files.
    Uncommitted(Vec<String>),
    /// Fetching or reading it failed: git's words.
    Failed(String),
}

/// LAND-013 step 1's git: a rebase the app left undone, a fetch, changes
/// not committed, then the rebase onto `origin/<default>`.
async fn up_to_date(git: &GitIn<'_>, dir: &Path, default: &str) -> UpToDate {
    undo_stale_rebase(git, dir).await;
    if let Err(why) = fetch(git, dir, default).await {
        return UpToDate::Failed(why);
    }
    match uncommitted(git, dir).await {
        Err(why) => return UpToDate::Failed(why),
        Ok(files) if !files.is_empty() => return UpToDate::Uncommitted(files),
        Ok(_) => {}
    }
    let onto = origin_at(git, dir, default).await;
    UpToDate::Rebased(rebase(git, dir, default).await, onto)
}

/// How fetching before a push found main.
enum Synced {
    /// As it was when the branch was rebased.
    Same,
    /// Moved, and the branch rebased onto it: at this commit, on that.
    Moved {
        head: String,
        onto: String,
    },
    Conflict(Vec<String>),
    /// Fetching or rebasing failed: git's words.
    Failed(String),
}

/// How a landing run's work ended, for the board to end it.
enum Ended {
    /// A check failed or couldn't run, or the branch had uncommitted
    /// changes: the run ends as its steps say.
    Checks,
    Landing(Landing),
}

impl Nodus {
    /// LAND-011: the pull requests known to be merged on a board: its
    /// cards' (19 DRAWER-012) and those `gh` was asked about.
    pub(super) fn known_merged(&self, board: &nodus_store::BoardState) -> HashSet<String> {
        let mut merged = landing::merged_prs(board);
        merged.extend(self.inner.rails.merges.merged());
        merged
    }

    /// LAND-011: what a board's tickets waiting on landing rails wait to
    /// see merged and nobody knows is, asked through `gh` apart from the
    /// step, each at most every 2 minutes; the rails are stepped again when
    /// one was merged.
    pub(super) fn look_for_merges(&self, project_id: &str) {
        let found: Option<(PathBuf, Vec<String>)> = self.inner.store.read(|state| {
            let project = state.project(project_id).ok()?;
            let board = state.board(project_id)?;
            let tickets = Tickets::new(board.tickets.values()).knowing_merged(self.known_merged(board));
            let mut urls: Vec<String> = Vec::new();
            for ticket in board
                .tickets
                .values()
                .filter(|t| t.status == nodus_domain::TicketStatus::Waiting)
            {
                if board
                    .rails
                    .get(&ticket.rail)
                    .is_some_and(nodus_domain::BoardRail::lands_on_main)
                {
                    urls.extend(order::unmerged(&tickets, ticket));
                }
            }
            Some((PathBuf::from(&project.repo_path), urls))
        });
        let Some((dir, urls)) = found else {
            return;
        };
        let due = self.inner.rails.merges.due(urls);
        if due.is_empty() {
            return;
        }
        let core = Arc::clone(&self.inner);
        let project_id = project_id.to_owned();
        self.inner.runtime.spawn(async move {
            let nodus = Nodus { inner: core };
            let env = nodus.env().await.spawn_env();
            let mut any = false;
            for url in due {
                let view: Option<Value> = gh_in(
                    nodus.inner.runner.as_ref(),
                    &dir,
                    &env,
                    &["pr", "view", &url, "--json", "state"],
                )
                .await
                .and_then(|out| serde_json::from_str(&out).ok());
                let merged = view.is_some_and(|v| v["state"].as_str() == Some("MERGED"));
                nodus.inner.rails.merges.found(&url, merged);
                any |= merged;
            }
            if any {
                nodus.inner.poke_rails(&project_id);
            }
        });
    }

    /// LAND-013: a ticket's landing run, begun at `at`, in `dir`: in the
    /// project's checks turn, so two tickets of a project never land at
    /// once and each is checked on the one before; then its end, in the
    /// rails' step. Once it landed, LAND-015's tidying.
    pub(super) async fn land_checks(&self, project_id: &str, ticket_id: &str, at: f64, dir: &Path) {
        let ended = {
            let turn = self.inner.rails.checks.turn(project_id);
            let _turn = turn.lock().await;
            self.land(project_id, ticket_id, at, dir).await
        };
        let Some(ended) = ended else {
            return;
        };
        let landed = match &ended {
            Ended::Landing(Landing::Landed(landed)) => Some(landed.clone()),
            _ => None,
        };
        {
            let _step = self.inner.rails.step.lock().await;
            if self.inner.rails_closed() {
                return;
            }
            let board = &self.inner.board;
            let outcome = match ended {
                Ended::Checks => board.end_check_run(project_id, ticket_id, at),
                Ended::Landing(landing) => board.end_landing(project_id, ticket_id, at, &landing),
            };
            self.check_run_ended(project_id, ticket_id, outcome).await;
        }
        self.inner.poke_rails(project_id);
        if let Some(landed) = landed {
            self.close_landed_prs(project_id, ticket_id, dir, &landed).await;
        }
    }

    /// LAND-013 steps 1…4. None once the ticket isn't on this run any more.
    async fn land(&self, project_id: &str, ticket_id: &str, at: f64, dir: &Path) -> Option<Ended> {
        let board = &self.inner.board;
        let ticket = board.ticket(project_id, ticket_id)?;
        let run = ticket.check_run.clone().filter(|r| r.at == at && r.end.is_none())?;
        let env = self.env().await;
        let git = GitIn::new(self.inner.runner.as_ref(), env.spawn_env());
        let save = |step: &CheckStep| board.check_step(project_id, ticket_id, at, step).then_some(());
        let first = run.steps.iter().find(|s| s.kind == CheckStepKind::Rebase)?.clone();

        // 1. Up to date with main.
        let Some(default) = default_branch(&git, dir, &ticket).await else {
            save(&CheckStep {
                state: CheckState::CouldntRun,
                tail: Some("It has no origin to land on".to_owned()),
                ..first
            })?;
            return Some(Ended::Checks);
        };
        let first = landing::rebase_step(&default);
        let mut last = landing::land_step(&default);
        save(&last)?;
        let work = up_to_date(&git, dir, &default);
        let (worked, ms) = self.timed(project_id, ticket_id, at, &first, work).await?;
        let first = CheckStep { ms: Some(ms), ..first };
        let (rebased, mut onto) = match worked {
            UpToDate::Failed(why) => {
                save(&CheckStep {
                    state: CheckState::CouldntRun,
                    tail: Some(why),
                    ..first
                })?;
                return Some(Ended::Checks);
            }
            UpToDate::Uncommitted(files) => {
                save(&CheckStep {
                    state: CheckState::Failed,
                    reason: Some(landing::uncommitted(&files)),
                    ..first
                })?;
                return Some(Ended::Checks);
            }
            UpToDate::Rebased(rebased, onto) => (rebased, onto),
        };
        let mut head = match rebased {
            Rebased::Onto(head) => head,
            Rebased::Conflict(files) => {
                save(&CheckStep {
                    state: CheckState::Failed,
                    tail: Some(files.join("\n")),
                    ..first
                })?;
                return Some(Ended::Landing(Landing::Conflict { branch: default, files }));
            }
            Rebased::Failed(why) => {
                save(&CheckStep {
                    state: CheckState::CouldntRun,
                    tail: Some(why),
                    ..first
                })?;
                return Some(Ended::Checks);
            }
        };
        let rebased_ok = CheckStep {
            state: CheckState::Passed,
            ..first
        };
        if ahead(&git, dir, &default).await.is_ok_and(|a| a.is_empty()) {
            save(&rebased_ok)?;
            return Some(Ended::Landing(Landing::NothingToLand));
        }
        save(&rebased_ok)?;

        // 2 and 3: the Before line and the commands, then the agent checks,
        // on the rebased commit.
        let run = board.check_commit(project_id, ticket_id, at, Some(&head))?;
        if !self
            .landing_checks(project_id, ticket_id, at, &run, dir, &default)
            .await?
        {
            return Some(Ended::Checks);
        }

        // 4. Land on main.
        for _ in 0..ROUNDS {
            let since = onto.clone();
            let sync = async {
                if let Err(why) = fetch(&git, dir, &default).await {
                    return Synced::Failed(why);
                }
                let now = origin_at(&git, dir, &default).await;
                if now == since {
                    return Synced::Same;
                }
                match rebase(&git, dir, &default).await {
                    Rebased::Onto(head) => Synced::Moved {
                        head,
                        onto: now.unwrap_or_default(),
                    },
                    Rebased::Conflict(files) => Synced::Conflict(files),
                    Rebased::Failed(why) => Synced::Failed(why),
                }
            };
            let (synced, ms) = self.timed(project_id, ticket_id, at, &last, sync).await?;
            last.ms = Some(ms);
            match synced {
                Synced::Same => {}
                Synced::Moved { head: moved, onto: now } => {
                    onto = Some(now);
                    // What main brought in is checked with the branch.
                    if moved != head {
                        head = moved;
                        save(&last)?;
                        board.check_anew(project_id, ticket_id, at)?;
                        let run = board.check_commit(project_id, ticket_id, at, Some(&head))?;
                        if !self
                            .landing_checks(project_id, ticket_id, at, &run, dir, &default)
                            .await?
                        {
                            return Some(Ended::Checks);
                        }
                    }
                }
                Synced::Conflict(files) => {
                    save(&CheckStep {
                        state: CheckState::Failed,
                        tail: Some(files.join("\n")),
                        ..last
                    })?;
                    return Some(Ended::Landing(Landing::Conflict { branch: default, files }));
                }
                Synced::Failed(why) => {
                    save(&CheckStep {
                        state: CheckState::CouldntRun,
                        tail: Some(why),
                        ..last
                    })?;
                    return Some(Ended::Checks);
                }
            }
            let commits = ahead(&git, dir, &default).await.unwrap_or_default();
            let (pushed, ms) = self
                .timed(project_id, ticket_id, at, &last, push(&git, dir, &default))
                .await?;
            last.ms = Some(last.ms.unwrap_or_default() + ms);
            match pushed {
                Pushed::Landed => {
                    save(&CheckStep {
                        state: CheckState::Passed,
                        ..last
                    })?;
                    return Some(Ended::Landing(Landing::Landed(Landed {
                        commit: head,
                        branch: default,
                        commits: commits.into_iter().take(Landed::COMMITS_MAX).collect(),
                        at: board.now(),
                    })));
                }
                Pushed::Behind => {}
                Pushed::Refused(why, tail) => {
                    save(&CheckStep {
                        state: CheckState::Failed,
                        tail: Some(tail).filter(|t| !t.is_empty()),
                        reason: Some(why.clone()),
                        ..last
                    })?;
                    return Some(Ended::Landing(Landing::CouldntLand(landing::couldnt_push(
                        &default, &why,
                    ))));
                }
            }
        }
        let why = landing::kept_moving(&default);
        save(&CheckStep {
            state: CheckState::Failed,
            reason: Some(why.clone()),
            ..last
        })?;
        Some(Ended::Landing(Landing::CouldntLand(why)))
    }

    /// LAND-013 steps 2 and 3, in the turn the run holds: the Before line
    /// and commands still pending (and the setup's fix, CHECK-088), then,
    /// once they passed, the agent checks. Whether everything passed; None
    /// once the ticket isn't on this run any more.
    async fn landing_checks(
        &self,
        project_id: &str,
        ticket_id: &str,
        at: f64,
        run: &CheckRun,
        dir: &Path,
        default: &str,
    ) -> Option<bool> {
        let commands = run
            .steps
            .iter()
            .any(|s| s.kind == CheckStepKind::Command && s.state == CheckState::Pending);
        if commands {
            self.commands_and_setup(project_id, ticket_id, at, run, dir, true)
                .await?;
        }
        let run = self
            .inner
            .board
            .ticket(project_id, ticket_id)?
            .check_run
            .filter(|r| r.at == at && r.end.is_none())?;
        if !checks::commands_passed(&run) {
            return Some(false);
        }
        self.run_agents(project_id, ticket_id, at, &run, dir, Some(default))
            .await
    }

    /// LAND-015: once a ticket landed, the pull requests still open from
    /// its branch are closed with a word of where it went, and the branch
    /// goes from the remote unless an open pull request is based on it.
    /// Neither failing changes the ticket: a line goes in the app log.
    async fn close_landed_prs(&self, project_id: &str, ticket_id: &str, dir: &Path, landed: &Landed) {
        let Some(ticket) = self.inner.board.ticket(project_id, ticket_id) else {
            return;
        };
        let Some(branch) = ticket.worktree.as_ref().map(|w| w.branch.clone()) else {
            return;
        };
        let prs = self.inner.board.ticket_prs(project_id, ticket_id);
        if prs.is_empty() {
            return;
        }
        let env = self.env().await.spawn_env();
        let runner = self.inner.runner.as_ref();
        let comment = format!(
            "Landed on {} as {} by Nodus ({}).",
            landed.branch,
            checks::short_commit(&landed.commit),
            label(ticket.number)
        );
        let mut repo = None;
        for url in &prs {
            let Some(at) = PrRef::parse(url) else {
                continue;
            };
            let view: Option<Value> = gh_in(runner, dir, &env, &["pr", "view", url, "--json", "state,headRefName"])
                .await
                .and_then(|out| serde_json::from_str(&out).ok());
            let Some(view) = view else {
                tracing::warn!("[rails] couldn't read {url} after {} landed", label(ticket.number));
                continue;
            };
            if view["headRefName"].as_str() != Some(branch.as_str()) {
                continue;
            }
            repo = Some(at);
            if view["state"].as_str() == Some("OPEN")
                && gh_in(runner, dir, &env, &["pr", "close", url, "--comment", &comment])
                    .await
                    .is_none()
            {
                tracing::warn!("[rails] couldn't close {url} after {} landed", label(ticket.number));
            }
        }
        if let Some(at) = repo {
            self.delete_landed_branch(dir, &env, &at, &branch).await;
        }
    }

    /// LAND-015: a landed ticket's branch off the remote, unless an open
    /// pull request is based on it.
    async fn delete_landed_branch(&self, dir: &Path, env: &EnvMap, at: &PrRef, branch: &str) {
        let runner = self.inner.runner.as_ref();
        let repo = repo_arg(at);
        let based = gh_in(
            runner,
            dir,
            env,
            &[
                "pr", "list", "--repo", &repo, "--base", branch, "--state", "open", "--json", "number",
            ],
        )
        .await
        .and_then(|out| serde_json::from_str::<Vec<Value>>(&out).ok());
        match based {
            Some(based) if based.is_empty() => {}
            Some(_) => return,
            None => {
                tracing::warn!("[rails] couldn't tell whether a pull request is based on {branch}");
                return;
            }
        }
        let git = GitIn::new(runner, env.clone());
        if let Err(why) = git.ok(dir, &["push", "origin", "--delete", branch]).await {
            tracing::warn!("[rails] couldn't delete {branch} from origin: {why}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn land_013_reads_the_files_git_status_names() {
        let lines = [
            " M src/a.rs",
            "M  b.rs",
            "R  old.rs -> new.rs",
            "?? left.rs",
            "MM \"with space.rs\"",
        ];
        let files: Vec<String> = lines.iter().filter_map(|l| status_file(l)).collect();
        assert_eq!(files, ["src/a.rs", "b.rs", "new.rs", "left.rs", "with space.rs"]);
    }

    #[test]
    fn land_014_says_what_git_refused_a_push_for() {
        let hook = "remote: protected branch: needs a pull request        \n\
                    To /tmp/origin.git\n \
                    ! [remote rejected] HEAD -> main (pre-receive hook declined)\n\
                    error: failed to push some refs to '/tmp/origin.git'\n";
        assert_eq!(
            refusal(hook).as_deref(),
            Some("protected branch: needs a pull request pre-receive hook declined")
        );
        let github = "remote: error: GH006: Protected branch update failed for refs/heads/main.\n\
                      remote: error: Changes must be made through a pull request.\n\
                      To github.com:o/r.git\n \
                      ! [remote rejected] HEAD -> main (protected branch hook declined)\n";
        assert_eq!(
            refusal(github).as_deref(),
            Some(
                "error: GH006: Protected branch update failed for refs/heads/main. error: Changes must be made through a pull request. protected branch hook declined"
            )
        );
        assert_eq!(refusal("fatal: unable to access\n"), None);
    }
}
