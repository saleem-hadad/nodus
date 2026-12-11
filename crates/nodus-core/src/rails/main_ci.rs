//! Following CI on main after a ticket landed (spec 30, part C). On a rail
//! that lands and waits for CI, a ticket is done once it's on main, and from
//! then its CI on main is followed apart from the rails' step: the workflow
//! runs pushes start on the default branch, matched by their head across
//! the branch's runs (LAND-031), never through a `head_sha` filter, which
//! misses runs while GitHub is behind. Runs on the landed commit count, or,
//! once a later push superseded them (their run cancelled for a later one),
//! those on the next commit after it. They're read through the user's `gh`
//! in the project's folder every 30 s, for at most 60 minutes after the
//! push, as `ci.rs` reads CI on pull requests. A failed job is rerun once,
//! and a job no runner took ("not acquired by Runner") is rerun without
//! counting (LAND-032). Red after that, the board sends the ticket whose
//! commit it was back to fix it forward, or says CI on main is failing on
//! the rail (LAND-033, `nodus-board` `rails/landing.rs`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nodus_board::rails::checks;
use nodus_board::rails::landing::FixForward;
use nodus_domain::{CheckState, CiJob, CiState, MainCi};
use nodus_platform::env::EnvMap;
use nodus_platform::process::{Output, SpawnError};
use nodus_platform::runner::{RunRequest, Runner};
use serde_json::Value;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::ci::{
    ASK_EVERY, FAILING_FOR, GH_SIGNED_OUT, GH_TIMEOUT, LIMIT, NO_JOBS_AFTER, SIGNED_OUT, failed_log, gh_missing,
    gh_said, ms_at,
};
use crate::Nodus;
use crate::drawer::Repo;
use crate::nodus::{Inner, lock};

/// LAND-031: how many of the branch's latest push runs are read.
const RUNS: &str = "100";
/// LAND-031: what's read of each run.
const RUN_FIELDS: &str = "attempt,conclusion,createdAt,databaseId,headSha,status,url,workflowDatabaseId,workflowName";
/// LAND-031: when its own commit has no runs, runs that began this long
/// before it landed may still be on later commits (clocks differ a little).
const SKEW_MS: f64 = 5.0 * 60.0 * 1000.0;
/// LAND-032: what GitHub says of a job no runner took.
const NOT_ACQUIRED: &str = "not acquired by Runner";

/// A workflow run on the default branch, as `gh run list` describes it.
#[derive(Debug, Clone, PartialEq)]
struct RunSeen {
    id: u64,
    head: String,
    /// Its workflow, by id (else name).
    workflow: String,
    status: String,
    conclusion: String,
    url: String,
    /// When it began (ms).
    created: f64,
    attempt: u64,
}

impl RunSeen {
    fn read(run: &Value) -> Option<Self> {
        let text = |key: &str| run.get(key).and_then(Value::as_str).unwrap_or_default().to_owned();
        let workflow = run
            .get("workflowDatabaseId")
            .and_then(Value::as_u64)
            .map_or_else(|| text("workflowName"), |id| id.to_string());
        Some(Self {
            id: run.get("databaseId")?.as_u64()?,
            head: run.get("headSha")?.as_str()?.to_owned(),
            workflow,
            status: text("status"),
            conclusion: text("conclusion"),
            url: text("url"),
            created: ms_at(run.get("createdAt")).unwrap_or_default(),
            attempt: run.get("attempt").and_then(Value::as_u64).unwrap_or(1).max(1),
        })
    }

    fn completed(&self) -> bool {
        self.status == "completed"
    }

    fn passed(&self) -> bool {
        self.completed() && matches!(self.conclusion.as_str(), "success" | "neutral" | "skipped")
    }

    /// LAND-031: cancelled because a later push started its workflow again.
    fn superseded(&self, runs: &[RunSeen]) -> bool {
        self.completed()
            && self.conclusion == "cancelled"
            && runs
                .iter()
                .any(|r| r.workflow == self.workflow && r.head != self.head && r.created > self.created)
    }
}

/// A run's job, as `gh run view --json jobs` describes it, and whether it
/// ran any step.
#[derive(Debug, Clone, PartialEq)]
struct JobSeen {
    job: CiJob,
    conclusion: String,
    stepped: bool,
}

/// CHECK-043: a run's jobs, in GitHub's order.
fn read_jobs(run: u64, jobs: &[Value], now_ms: f64) -> Vec<JobSeen> {
    jobs.iter()
        .map(|j| {
            let text = |key: &str| j.get(key).and_then(Value::as_str).unwrap_or_default();
            let conclusion = text("conclusion").to_owned();
            let state = match (text("status"), conclusion.as_str()) {
                ("completed", "success" | "neutral" | "skipped") => CheckState::Passed,
                ("completed", _) => CheckState::Failed,
                ("in_progress", _) => CheckState::Running,
                _ => CheckState::Pending,
            };
            // A job that never started has a zero time.
            let started = ms_at(j.get("startedAt")).filter(|ms| *ms > 0.0);
            let ended = if text("status") == "completed" {
                ms_at(j.get("completedAt")).filter(|ms| *ms > 0.0)
            } else {
                Some(now_ms)
            };
            let stepped = j.get("steps").and_then(Value::as_array).is_some_and(|s| !s.is_empty());
            JobSeen {
                job: CiJob {
                    name: text("name").to_owned(),
                    state,
                    ms: started.zip(ended).map(|(s, e)| (e - s).max(0.0)),
                    url: Some(text("url").to_owned()).filter(|u| !u.is_empty()),
                    run: Some(run),
                    job: j.get("databaseId").and_then(Value::as_u64),
                    reran: false,
                    tail: None,
                },
                conclusion,
                stepped,
            }
        })
        .collect()
}

/// One look at the branch's runs.
enum Listed {
    Runs(Vec<RunSeen>),
    /// `gh` can't ask at all: missing, or signed out.
    Unreadable(String),
    /// This ask failed, with why.
    Failed(String),
}

/// LAND-032: the reruns asked of one workflow run.
#[derive(Debug, Default)]
struct Rerun {
    /// The attempt the last rerun was asked of: GitHub shows it a while yet.
    asked: Option<u64>,
    /// Reruns of jobs no runner took, which don't count.
    free: u64,
    /// The jobs it was asked for, by name.
    jobs: Vec<String>,
}

/// How a run stands once read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Judged {
    Pending,
    Passed,
    /// Failed after its rerun, or one gh refused.
    Red,
}

/// A landed ticket's CI on main, followed.
pub(crate) struct MainCiWatch {
    runner: Arc<dyn Runner>,
    env: EnvMap,
    /// Where `gh` and `git` run: the project's folder.
    dir: PathBuf,
    /// The default branch.
    branch: String,
    /// When it landed, by this clock.
    began: Instant,
    /// What's kept on the ticket.
    pub(crate) wait: MainCi,
    /// LAND-033: when the followed runs began (ms).
    pub(crate) run_at: f64,
    /// LAND-031: whether a commit comes after another on the branch, by
    /// (earlier, later).
    later: HashMap<(String, String), bool>,
    reruns: HashMap<u64, Rerun>,
    /// LAND-032: whether a job (by id) is one no runner took.
    unacquired: HashMap<u64, bool>,
    /// CHECK-048: since when every ask has failed.
    failing: Option<Instant>,
}

impl MainCiWatch {
    /// Following `wait` from when it landed (`wait.since`, ms) on `branch`,
    /// asking about `repo` when the folder's `origin` is on GitHub.
    pub(crate) fn new(
        runner: Arc<dyn Runner>,
        mut env: EnvMap,
        dir: PathBuf,
        branch: &str,
        repo: Option<&Repo>,
        wait: MainCi,
    ) -> Self {
        // Nothing waits for a key or a pager.
        env.insert("GH_PROMPT_DISABLED".into(), "1".into());
        env.insert("GH_PAGER".into(), "cat".into());
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        // `origin` is the repository it landed on, whatever other remotes
        // the folder has.
        if let Some(repo) = repo {
            let name = if repo.host == "github.com" {
                format!("{}/{}", repo.owner, repo.name)
            } else {
                env.insert("GH_HOST".into(), repo.host.clone());
                format!("{}/{}/{}", repo.host, repo.owner, repo.name)
            };
            env.insert("GH_REPO".into(), name);
        }
        let ago = (chrono::Utc::now().timestamp_millis() as f64 - wait.since).max(0.0);
        let now = Instant::now();
        let began = now.checked_sub(Duration::from_millis(ago as u64)).unwrap_or(now);
        Self {
            runner,
            env,
            dir,
            branch: branch.to_owned(),
            began,
            wait,
            run_at: 0.0,
            later: HashMap::new(),
            reruns: HashMap::new(),
            unacquired: HashMap::new(),
            failing: None,
        }
    }

    async fn run(&self, program: &str, args: &[&str]) -> Result<Output, SpawnError> {
        let request = RunRequest::new(program)
            .args(args.iter().copied())
            .cwd(&self.dir)
            .env(self.env.clone())
            .timeout(GH_TIMEOUT);
        self.runner.run(request).await
    }

    /// `gh` with these arguments; its output when it succeeded.
    async fn gh_ok(&self, args: &[&str]) -> Option<String> {
        match self.run("gh", args).await {
            Ok(out) if out.succeeded() => Some(out.stdout_text()),
            Ok(out) => {
                tracing::warn!("[main ci] gh {} failed: {}", args.join(" "), gh_said(&out));
                None
            }
            Err(err) => {
                tracing::warn!("[main ci] couldn't run gh: {err}");
                None
            }
        }
    }

    /// LAND-031: the branch's latest push runs, newest first.
    async fn list(&self) -> Listed {
        let args = [
            "run",
            "list",
            "--branch",
            &self.branch,
            "--event",
            "push",
            "--limit",
            RUNS,
            "--json",
            RUN_FIELDS,
        ];
        let out = match self.run("gh", &args).await {
            Ok(out) => out,
            Err(err) => return Listed::Unreadable(gh_missing(&err)),
        };
        if out.code() == Some(GH_SIGNED_OUT) {
            return Listed::Unreadable(SIGNED_OUT.to_owned());
        }
        match serde_json::from_str::<Vec<Value>>(&out.stdout_text()) {
            Ok(runs) if out.succeeded() => Listed::Runs(runs.iter().filter_map(RunSeen::read).collect()),
            _ => Listed::Failed(gh_said(&out)),
        }
    }

    /// LAND-031: whether `later` comes after `commit` on the branch, as
    /// git knows once it has fetched them.
    async fn comes_after(&mut self, commit: &str, later: &str, fetched: &mut bool) -> bool {
        let key = (commit.to_owned(), later.to_owned());
        if let Some(known) = self.later.get(&key) {
            return *known;
        }
        let mut found = None;
        for _ in 0..2 {
            let out = self.run("git", &["merge-base", "--is-ancestor", commit, later]).await;
            match out.ok().and_then(|o| o.code()) {
                Some(0) => found = Some(true),
                Some(1) => found = Some(false),
                // A commit git doesn't have yet.
                _ if !*fetched => {
                    *fetched = true;
                    let _ = self.run("git", &["fetch", "origin", &self.branch]).await;
                    continue;
                }
                _ => found = Some(false),
            }
            break;
        }
        let after = found.unwrap_or(false);
        self.later.insert(key, after);
        after
    }

    /// LAND-031: the runs that count now: each workflow's latest on the
    /// followed commit, which moves on to the next commit with runs once
    /// they're superseded, or while it has none and a later one has.
    async fn followed(&mut self, runs: &[RunSeen]) -> Vec<RunSeen> {
        let mut fetched = false;
        loop {
            let commit = self.wait.commit.clone();
            let mut ours: Vec<RunSeen> = Vec::new();
            for run in runs.iter().filter(|r| r.head == commit) {
                match ours.iter_mut().find(|o| o.workflow == run.workflow) {
                    Some(o) if o.created < run.created => *o = run.clone(),
                    Some(_) => {}
                    None => ours.push(run.clone()),
                }
            }
            ours.sort_by(|a, b| a.created.total_cmp(&b.created));
            let superseded = ours.iter().any(|r| r.superseded(runs));
            if !ours.is_empty() && !superseded {
                return ours;
            }
            let from = ours.iter().map(|r| r.created).fold(self.wait.since - SKEW_MS, f64::max);
            let mut next: Vec<&RunSeen> = runs.iter().filter(|r| r.head != commit && r.created > from).collect();
            next.sort_by(|a, b| a.created.total_cmp(&b.created));
            let mut to = None;
            for run in next {
                if self.comes_after(&commit, &run.head, &mut fetched).await {
                    to = Some(run.head.clone());
                    break;
                }
            }
            match to {
                Some(to) => {
                    tracing::info!(
                        "[main ci] {} handed over to {}",
                        checks::short_commit(&commit),
                        checks::short_commit(&to)
                    );
                    self.wait.commit = to;
                }
                // Superseded by a run not shown yet: none counts for now.
                None => return Vec::new(),
            }
        }
    }

    /// LAND-032: whether a job no runner took was cancelled for that, as
    /// its annotations say.
    async fn not_acquired(&mut self, job: &JobSeen) -> bool {
        if job.stepped || job.conclusion != "cancelled" {
            return false;
        }
        let Some(id) = job.job.job else {
            return false;
        };
        if let Some(known) = self.unacquired.get(&id) {
            return *known;
        }
        let path = format!("repos/{{owner}}/{{repo}}/check-runs/{id}/annotations");
        let said = self.gh_ok(&["api", &path]).await.unwrap_or_default();
        let found = said.contains(NOT_ACQUIRED);
        self.unacquired.insert(id, found);
        found
    }

    /// CHECK-045: `gh run rerun <run> --failed`; whether gh took it.
    async fn rerun(&self, run: u64) -> bool {
        self.gh_ok(&["run", "rerun", &run.to_string(), "--failed"])
            .await
            .is_some()
    }

    /// CHECK-043: a run's jobs, as its latest attempt has them.
    async fn jobs(&self, run: &RunSeen) -> Vec<JobSeen> {
        let id = run.id.to_string();
        let view: Option<Value> = self
            .gh_ok(&["run", "view", &id, "--json", "jobs,attempt"])
            .await
            .and_then(|out| serde_json::from_str(&out).ok());
        let now_ms = chrono::Utc::now().timestamp_millis() as f64;
        view.as_ref()
            .and_then(|v| v.get("jobs"))
            .and_then(Value::as_array)
            .map(|jobs| read_jobs(run.id, jobs, now_ms))
            .unwrap_or_default()
    }

    /// LAND-032: a run once its jobs are read. While it runs, or while a
    /// rerun asked of it hasn't begun, it's pending. Failed, its jobs no
    /// runner took are rerun without counting; any other failure is rerun
    /// once, and red after that, or at once when gh refuses the rerun.
    async fn judge(&mut self, run: &RunSeen, jobs: &mut [JobSeen]) -> Judged {
        let rerun = self.reruns.entry(run.id).or_default();
        let rerunning = rerun.asked.is_some_and(|asked| run.attempt <= asked);
        for seen in jobs.iter_mut() {
            if rerun.jobs.contains(&seen.job.name) {
                seen.job.reran = true;
                if rerunning && seen.job.state == CheckState::Failed {
                    seen.job.state = CheckState::Pending;
                }
            }
        }
        if rerunning || !run.completed() {
            return Judged::Pending;
        }
        if run.passed() {
            return Judged::Passed;
        }
        let failed: Vec<JobSeen> = jobs
            .iter()
            .filter(|j| j.job.state == CheckState::Failed)
            .cloned()
            .collect();
        let mut free = !failed.is_empty();
        for job in &failed {
            if !self.not_acquired(job).await {
                free = false;
                break;
            }
        }
        let rerun = self.reruns.entry(run.id).or_default();
        // GitHub's attempts, less those no runner took, are reruns spent;
        // one from before the app restarted counts too.
        let spent = (run.attempt - 1).saturating_sub(rerun.free);
        if !free && spent >= 1 {
            return Judged::Red;
        }
        if !self.rerun(run.id).await {
            return Judged::Red;
        }
        let rerun = self.reruns.entry(run.id).or_default();
        rerun.asked = Some(run.attempt);
        if free {
            rerun.free += 1;
        }
        for job in &failed {
            if !rerun.jobs.contains(&job.job.name) {
                rerun.jobs.push(job.job.name.clone());
            }
        }
        for seen in jobs.iter_mut().filter(|j| j.job.state == CheckState::Failed) {
            seen.job.reran = true;
            seen.job.state = CheckState::Pending;
        }
        Judged::Pending
    }

    /// CHECK-047: a failed job's last lines, when it has a log.
    async fn log(&self, run: u64, job: u64) -> Option<String> {
        let (run, job) = (run.to_string(), job.to_string());
        let out = self
            .gh_ok(&["run", "view", &run, "--job", &job, "--log-failed"])
            .await?;
        Some(failed_log(&out)).filter(|t| !t.is_empty())
    }

    /// Over, as `state`, with a note.
    fn over(&mut self, state: CiState, note: Option<String>) -> bool {
        self.wait.state = state;
        self.wait.note = note;
        true
    }

    /// LAND-031: over 60 minutes after it landed.
    fn too_long(&mut self) -> bool {
        self.began.elapsed() >= LIMIT && self.over(CiState::TooLong, None)
    }

    /// LAND-031, LAND-032: one look: whether it's over, and how.
    async fn look(&mut self) -> bool {
        let runs = match self.list().await {
            Listed::Runs(runs) => {
                self.failing = None;
                runs
            }
            Listed::Unreadable(why) => return self.over(CiState::CouldntRun, Some(why)),
            Listed::Failed(why) => {
                tracing::warn!("[main ci] couldn't ask GitHub about CI on {}: {why}", self.branch);
                let since = *self.failing.get_or_insert_with(Instant::now);
                if since.elapsed() >= FAILING_FOR {
                    return self.over(CiState::CouldntRun, Some(why));
                }
                return self.too_long();
            }
        };
        let ours = self.followed(&runs).await;
        if ours.is_empty() {
            self.wait.jobs.clear();
            self.wait.run = None;
            // CHECK-044: no CI ran on it.
            if self.began.elapsed() >= NO_JOBS_AFTER {
                let note = checks::no_ci_ran(&self.wait.commit);
                return self.over(CiState::Skipped, Some(note));
            }
            return self.too_long();
        }
        self.run_at = ours[0].created;
        let mut jobs: Vec<CiJob> = Vec::new();
        let mut red: Option<&RunSeen> = None;
        let mut passed = true;
        for run in &ours {
            let mut seen = self.jobs(run).await;
            match self.judge(run, &mut seen).await {
                Judged::Passed => {}
                Judged::Pending => passed = false,
                Judged::Red => {
                    passed = false;
                    red = red.or(Some(run));
                }
            }
            jobs.extend(seen.into_iter().map(|s| s.job));
        }
        self.wait.run = Some(red.unwrap_or(&ours[0]).url.clone()).filter(|u| !u.is_empty());
        self.wait.jobs = jobs;
        if let Some(red) = red {
            self.run_at = red.created;
            for j in 0..self.wait.jobs.len() {
                let job = &self.wait.jobs[j];
                if let (CheckState::Failed, Some(run), Some(id)) = (job.state, job.run, job.job) {
                    self.wait.jobs[j].tail = self.log(run, id).await;
                }
            }
            return self.over(CiState::Failed, None);
        }
        if passed {
            return self.over(CiState::Passed, None);
        }
        self.too_long()
    }

    /// LAND-031: GitHub is asked at once and every 30 s until CI on main is
    /// over: passed, failed, skipped, too long or not readable, in
    /// `wait.state`, which is left for the caller to keep. While it isn't,
    /// each look is saved; false once the ticket isn't followed any more.
    pub(crate) async fn follow(&mut self, mut save: impl FnMut(&MainCi) -> bool) -> bool {
        loop {
            if self.look().await {
                return true;
            }
            if !save(&self.wait) {
                return false;
            }
            tokio::time::sleep_until((Instant::now() + ASK_EVERY).min(self.began + LIMIT)).await;
        }
    }
}

/// A ticket's CI on main followed, by the ticket's id.
struct Followed {
    project_id: String,
    /// When it landed: its `mainCi.since`.
    since: f64,
    abort: AbortHandle,
}

/// What the core keeps in memory for CI on main.
#[derive(Default)]
pub(super) struct Following {
    running: std::sync::Mutex<HashMap<String, Followed>>,
}

impl Following {
    /// The app is quitting: each is followed again next time.
    pub(super) fn stop_all(&self) {
        for (_, followed) in lock(&self.running).drain() {
            followed.abort.abort();
        }
    }
}

/// A follow's entry, taken out as it ends, unless a newer one took its
/// place.
struct Leaving {
    core: Arc<Inner>,
    ticket_id: String,
    since: f64,
}

impl Drop for Leaving {
    fn drop(&mut self) {
        let mut running = lock(&self.core.rails.main_ci.running);
        if running.get(&self.ticket_id).is_some_and(|f| f.since == self.since) {
            running.remove(&self.ticket_id);
        }
    }
}

/// The GitHub repository a folder's `origin` is, if it is one.
async fn origin(runner: &dyn Runner, env: &EnvMap, dir: &Path) -> Option<Repo> {
    let request = RunRequest::new("git")
        .args(["remote", "get-url", "origin"])
        .cwd(dir)
        .env(env.clone())
        .timeout(GH_TIMEOUT);
    let out = runner.run(request).await.ok().filter(Output::succeeded)?;
    Repo::from_remote(out.stdout_text().trim())
}

impl Nodus {
    /// LAND-030, at each step of a board's rails: CI on main is followed
    /// for each ticket that landed and isn't over yet, one follow each; a
    /// follow whose ticket is gone, or landed again since, stops.
    pub(super) fn follow_main_ci(&self, project_id: &str) {
        let tickets = self.inner.board.main_ci_of(project_id);
        let mut running = lock(&self.inner.rails.main_ci.running);
        running.retain(|ticket_id, followed| {
            if followed.project_id != project_id {
                return true;
            }
            let keep = tickets
                .iter()
                .any(|(id, ci, _)| id == ticket_id && ci.since == followed.since);
            if !keep {
                followed.abort.abort();
            }
            keep
        });
        for (ticket_id, ci, branch) in tickets {
            if ci.state != CiState::Pending || running.contains_key(&ticket_id) {
                continue;
            }
            let core = Arc::clone(&self.inner);
            let (project, ticket, since) = (project_id.to_owned(), ticket_id.clone(), ci.since);
            let task = self.inner.runtime.spawn(async move {
                let _leaving = Leaving {
                    core: Arc::clone(&core),
                    ticket_id: ticket.clone(),
                    since,
                };
                let nodus = Nodus { inner: core };
                nodus.watch_main_ci(&project, &ticket, ci, &branch).await;
            });
            running.insert(
                ticket_id,
                Followed {
                    project_id: project_id.to_owned(),
                    since,
                    abort: task.abort_handle(),
                },
            );
        }
    }

    /// LAND-030…LAND-033: a ticket's CI on main, followed in the project's
    /// folder until it's over. Red, under the rails' step, the board sends
    /// the ticket whose commit it was back, and a retry goes into its
    /// session.
    async fn watch_main_ci(&self, project_id: &str, ticket_id: &str, wait: MainCi, branch: &str) {
        let Some(dir) = self
            .inner
            .store
            .read(|state| state.project(project_id).ok().map(|p| PathBuf::from(&p.repo_path)))
        else {
            return;
        };
        let env = self.env().await.spawn_env();
        let runner = Arc::clone(&self.inner.runner);
        let repo = origin(runner.as_ref(), &env, &dir).await;
        let mut watch = MainCiWatch::new(runner, env, dir, branch, repo.as_ref(), wait);
        let board = &self.inner.board;
        if !watch.follow(|w| board.main_ci(project_id, ticket_id, w)).await {
            return;
        }
        if watch.wait.state != CiState::Failed {
            board.main_ci(project_id, ticket_id, &watch.wait);
            return;
        }
        {
            let _step = self.inner.rails.step.lock().await;
            if self.inner.rails_closed() {
                return;
            }
            let fixed = board.main_ci_failed(project_id, ticket_id, &watch.wait, watch.run_at);
            if let Some(FixForward::Retry(retry)) = fixed
                && let Err(err) = self.hand_over(project_id, &retry).await
            {
                let why = format!("Couldn’t start its session: {}", err.message());
                board.ticket_needs_you(project_id, ticket_id, &why);
            }
        }
        self.inner.poke_rails(project_id);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use nodus_platform::process::Exit;
    use nodus_platform::runner::{BoxFuture, Program};
    use nodus_platform::{ClaudeNotFound, Env};
    use serde_json::json;

    use super::*;

    const LANDED: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";
    const LATER: &str = "ffeeddccbbaa99887766554433221100ffeeddcc";

    fn output(code: i32, stdout: &str) -> Output {
        Output {
            stdout: stdout.as_bytes().to_vec(),
            stderr: Vec::new(),
            exit: Exit::Code(code),
            timed_out: false,
            overflow: None,
            command: String::new(),
        }
    }

    /// A stand-in for `gh` and `git`: each command line is answered by the
    /// first answer list whose start it has, each answer in turn, the last
    /// again and again. It keeps each line asked, with when (since the
    /// stand-in was made).
    /// What the stand-in answers a command line that starts so: its
    /// output, or the code it couldn't start with.
    type Answers = Vec<(String, VecDeque<Result<Output, &'static str>>)>;

    struct StandIn {
        answers: Mutex<Answers>,
        began: Instant,
        asked: Mutex<Vec<(Duration, String)>>,
    }

    impl StandIn {
        fn new(answers: Vec<(&str, Vec<Result<Output, &'static str>>)>) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(
                    answers
                        .into_iter()
                        .map(|(start, list)| (start.to_owned(), list.into()))
                        .collect(),
                ),
                began: Instant::now(),
                asked: Mutex::new(Vec::new()),
            })
        }

        /// The lines asked that start with `start`, with when (in seconds).
        fn asked(&self, start: &str) -> Vec<(u64, String)> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, line)| line.starts_with(start))
                .map(|(at, line)| (at.as_secs(), line.clone()))
                .collect()
        }
    }

    impl Runner for StandIn {
        fn run(&self, request: RunRequest) -> BoxFuture<Result<Output, SpawnError>> {
            let line = format!("{} {}", request.program, request.args.join(" "));
            self.asked.lock().unwrap().push((self.began.elapsed(), line.clone()));
            let mut answers = self.answers.lock().unwrap();
            let list = answers
                .iter_mut()
                .find_map(|(start, list)| line.starts_with(start.as_str()).then_some(list))
                .unwrap_or_else(|| panic!("the stand-in wasn't asked {line}"));
            let next = if list.len() > 1 {
                list.pop_front()
            } else {
                list.front().cloned()
            };
            let answer = match next.expect("an answer") {
                Ok(out) => Ok(out),
                Err(code) => Err(SpawnError {
                    program: request.program.to_string(),
                    code,
                    source: std::io::Error::from(std::io::ErrorKind::NotFound),
                    reason: None,
                }),
            };
            Box::pin(async move { answer })
        }

        fn claude(&self, _env: &Env) -> Result<Program, ClaudeNotFound> {
            Ok(Program::Claude)
        }
    }

    /// A push run of the workflow `CI` on `head`, begun `minute` minutes
    /// after 10:00.
    fn run(id: u64, head: &str, status: &str, conclusion: &str, attempt: u64, minute: u32) -> Value {
        json!({
            "databaseId": id, "headSha": head, "status": status, "conclusion": conclusion, "attempt": attempt,
            "url": format!("https://github.com/o/r/actions/runs/{id}"), "workflowDatabaseId": 7,
            "workflowName": "CI", "createdAt": format!("2026-12-11T10:{minute:02}:00Z")
        })
    }

    fn runs(list: &[Value]) -> Result<Output, &'static str> {
        Ok(output(0, &Value::Array(list.to_vec()).to_string()))
    }

    /// A job of a run; `stepped` when it ran any step.
    fn job(id: u64, name: &str, status: &str, conclusion: &str, stepped: bool) -> Value {
        let steps = if stepped {
            json!([{ "name": "Run tests", "status": status, "conclusion": conclusion }])
        } else {
            json!([])
        };
        json!({
            "databaseId": id, "name": name, "status": status, "conclusion": conclusion,
            "startedAt": "2026-12-11T10:00:10Z", "completedAt": "2026-12-11T10:01:22Z",
            "url": format!("https://github.com/o/r/actions/runs/11/job/{id}"), "steps": steps
        })
    }

    fn jobs(attempt: u64, list: &[Value]) -> Result<Output, &'static str> {
        Ok(output(0, &json!({ "attempt": attempt, "jobs": list }).to_string()))
    }

    fn ok() -> Result<Output, &'static str> {
        Ok(output(0, ""))
    }

    fn watch(gh: &Arc<StandIn>) -> MainCiWatch {
        let since = ms_at(Some(&json!("2026-12-11T10:00:00Z"))).unwrap();
        let mut watch = MainCiWatch::new(
            Arc::clone(gh) as Arc<dyn Runner>,
            EnvMap::new(),
            PathBuf::from("/work/shop"),
            "main",
            Some(&Repo {
                host: "github.com".into(),
                owner: "o".into(),
                name: "r".into(),
            }),
            MainCi::pending(LANDED, since, "rail", 0),
        );
        watch.began = Instant::now();
        watch
    }

    /// Follows as the core does, keeping each save and the last state.
    async fn follow(watch: &mut MainCiWatch) -> Vec<MainCi> {
        let mut saves = Vec::new();
        assert!(
            watch
                .follow(|w| {
                    saves.push(w.clone());
                    true
                })
                .await
        );
        saves.push(watch.wait.clone());
        saves
    }

    fn states(ci: &MainCi) -> Vec<(&str, CheckState, bool)> {
        ci.jobs.iter().map(|j| (j.name.as_str(), j.state, j.reran)).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn land_031_ci_on_main_passes_once_the_landed_commits_runs_pass() {
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![
                    runs(&[
                        run(11, LANDED, "in_progress", "", 1, 1),
                        run(9, "0ld", "completed", "failure", 1, 0),
                    ]),
                    runs(&[run(11, LANDED, "completed", "success", 1, 1)]),
                ],
            ),
            (
                "gh run view 11 --json",
                vec![
                    jobs(1, &[job(101, "test", "in_progress", "", true)]),
                    jobs(1, &[job(101, "test", "completed", "success", true)]),
                ],
            ),
        ]);
        let mut w = watch(&gh);
        let saves = follow(&mut w).await;
        // The branch's push runs, at once and 30 s later, never by head_sha.
        let lists = gh.asked("gh run list");
        assert_eq!(lists.iter().map(|(at, _)| *at).collect::<Vec<_>>(), [0, 30]);
        assert_eq!(
            lists[0].1,
            format!("gh run list --branch main --event push --limit 100 --json {RUN_FIELDS}")
        );
        assert_eq!(saves[0].state, CiState::Pending);
        assert_eq!(states(&saves[0]), [("test", CheckState::Running, false)]);
        let last = saves.last().unwrap();
        assert_eq!(
            (last.state, last.commit.as_str(), last.run.as_deref()),
            (CiState::Passed, LANDED, Some("https://github.com/o/r/actions/runs/11"))
        );
        let test = &last.jobs[0];
        assert_eq!(
            (test.ms, test.run, test.job, test.url.as_deref()),
            (
                Some(72_000.0),
                Some(11),
                Some(101),
                Some("https://github.com/o/r/actions/runs/11/job/101")
            )
        );
        assert!(gh.asked("gh run rerun").is_empty());
        assert!(gh.asked("git").is_empty(), "its own runs, so no git");
        // gh asks about origin's repository.
        assert_eq!(w.env.get("GH_REPO").map(String::as_str), Some("o/r"));
    }

    #[tokio::test(start_paused = true)]
    async fn land_031_a_run_superseded_by_a_later_push_hands_over_to_its_run() {
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![
                    runs(&[run(11, LANDED, "in_progress", "", 1, 1)]),
                    runs(&[
                        run(12, LATER, "in_progress", "", 1, 3),
                        run(11, LANDED, "completed", "cancelled", 1, 1),
                    ]),
                    runs(&[
                        run(12, LATER, "completed", "success", 1, 3),
                        run(11, LANDED, "completed", "cancelled", 1, 1),
                    ]),
                ],
            ),
            (
                "gh run view 11 --json",
                vec![jobs(1, &[job(101, "test", "in_progress", "", true)])],
            ),
            (
                "gh run view 12 --json",
                vec![
                    jobs(1, &[job(201, "test", "in_progress", "", true)]),
                    jobs(1, &[job(201, "test", "completed", "success", true)]),
                ],
            ),
            ("git merge-base", vec![ok()]),
        ]);
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(saves[0].commit, LANDED);
        // Its run cancelled for a later push's: that one counts, not rerun.
        assert_eq!(saves[1].state, CiState::Pending);
        assert_eq!(saves[1].commit, LATER);
        assert_eq!(saves[1].jobs[0].run, Some(12));
        let last = saves.last().unwrap();
        assert_eq!((last.state, last.commit.as_str()), (CiState::Passed, LATER));
        assert_eq!(
            gh.asked("git"),
            [(30, format!("git merge-base --is-ancestor {LANDED} {LATER}"))],
            "asked once"
        );
        assert!(gh.asked("gh run rerun").is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn land_031_a_later_run_on_a_commit_not_after_it_doesnt_count() {
        // git doesn't know the commit at first: it fetches, then knows.
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![runs(&[
                    run(12, LATER, "completed", "failure", 1, 3),
                    run(11, LANDED, "completed", "cancelled", 1, 1),
                ])],
            ),
            ("git merge-base", vec![Ok(output(128, "")), Ok(output(1, ""))]),
            ("git fetch origin main", vec![ok()]),
        ]);
        let mut w = watch(&gh);
        assert!(!w.look().await, "none counts yet");
        assert_eq!((w.wait.commit.as_str(), w.wait.jobs.len()), (LANDED, 0));
        assert_eq!(gh.asked("git fetch").len(), 1);
        // Known now: not asked again.
        w.look().await;
        assert_eq!(gh.asked("git merge-base").len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn land_032_a_failed_job_is_rerun_once_and_then_passes() {
        let failed = run(11, LANDED, "completed", "failure", 1, 1);
        let lint = job(100, "lint", "completed", "success", true);
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![
                    runs(std::slice::from_ref(&failed)),
                    // GitHub still shows the attempt that failed a moment.
                    runs(&[failed]),
                    runs(&[run(11, LANDED, "queued", "", 2, 1)]),
                    runs(&[run(11, LANDED, "completed", "success", 2, 1)]),
                ],
            ),
            (
                "gh run view 11 --json",
                vec![
                    jobs(1, &[job(101, "test", "completed", "failure", true), lint.clone()]),
                    jobs(1, &[job(101, "test", "completed", "failure", true), lint.clone()]),
                    jobs(2, &[job(102, "test", "queued", "", false), lint.clone()]),
                    jobs(2, &[job(102, "test", "completed", "success", true), lint]),
                ],
            ),
            ("gh run rerun", vec![ok()]),
        ]);
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(
            gh.asked("gh run rerun"),
            [(0, "gh run rerun 11 --failed".to_owned())],
            "once"
        );
        for save in &saves[..3] {
            assert_eq!(save.state, CiState::Pending);
            assert_eq!(states(save)[0], ("test", CheckState::Pending, true));
            assert_eq!(states(save)[1], ("lint", CheckState::Passed, false));
        }
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::Passed);
        assert_eq!(states(last)[0], ("test", CheckState::Passed, true));
        assert!(gh.asked("gh api").is_empty(), "a job that ran steps had a runner");
    }

    #[tokio::test(start_paused = true)]
    async fn land_032_land_033_a_job_that_fails_again_is_red_with_its_last_lines() {
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![
                    runs(&[run(11, LANDED, "completed", "failure", 1, 1)]),
                    runs(&[run(11, LANDED, "in_progress", "", 2, 1)]),
                    runs(&[run(11, LANDED, "completed", "failure", 2, 1)]),
                ],
            ),
            (
                "gh run view 11 --json",
                vec![
                    jobs(1, &[job(101, "test", "completed", "failure", true)]),
                    jobs(2, &[job(102, "test", "in_progress", "", true)]),
                    jobs(2, &[job(102, "test", "completed", "failure", true)]),
                ],
            ),
            ("gh run rerun", vec![ok()]),
            (
                "gh run view 11 --job 102 --log-failed",
                vec![Ok(output(
                    0,
                    "test\tRun cargo test\t2026-12-11T10:00:02.1Z test export ... FAILED\n\
                     test\tRun cargo test\t2026-12-11T10:00:03.1Z ##[error]Process completed with exit code 101.\n",
                ))],
            ),
        ]);
        let mut w = watch(&gh);
        let saves = follow(&mut w).await;
        assert_eq!(gh.asked("gh run rerun").len(), 1, "rerun once, not twice");
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::Failed);
        assert_eq!(last.run.as_deref(), Some("https://github.com/o/r/actions/runs/11"));
        assert_eq!(states(last), [("test", CheckState::Failed, true)]);
        assert_eq!(
            last.jobs[0].tail.as_deref(),
            Some("test export ... FAILED\n##[error]Process completed with exit code 101.")
        );
        assert_eq!(w.run_at, ms_at(Some(&json!("2026-12-11T10:01:00Z"))).unwrap());
        // A run already rerun before (the app restarted) is red at once.
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![runs(&[run(11, LANDED, "completed", "failure", 2, 1)])],
            ),
            (
                "gh run view 11 --json",
                vec![jobs(2, &[job(102, "test", "completed", "failure", true)])],
            ),
            ("gh run view 11 --job", vec![ok()]),
        ]);
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(saves.last().unwrap().state, CiState::Failed);
        assert!(gh.asked("gh run rerun").is_empty());
        // A rerun gh refuses is red at once.
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![runs(&[run(11, LANDED, "completed", "failure", 1, 1)])],
            ),
            (
                "gh run view 11 --json",
                vec![jobs(1, &[job(101, "test", "completed", "failure", true)])],
            ),
            ("gh run rerun", vec![Ok(output(1, ""))]),
            ("gh run view 11 --job", vec![ok()]),
        ]);
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!((saves.len(), saves[0].state), (1, CiState::Failed));
    }

    #[tokio::test(start_paused = true)]
    async fn land_032_a_job_no_runner_took_is_rerun_without_counting() {
        let gh = StandIn::new(vec![
            (
                "gh run list",
                vec![
                    runs(&[run(11, LANDED, "completed", "cancelled", 1, 1)]),
                    runs(&[run(11, LANDED, "completed", "failure", 2, 1)]),
                    runs(&[run(11, LANDED, "completed", "success", 3, 1)]),
                ],
            ),
            (
                "gh run view 11 --json",
                vec![
                    jobs(1, &[job(101, "mac", "completed", "cancelled", false)]),
                    jobs(2, &[job(102, "mac", "completed", "failure", true)]),
                    jobs(3, &[job(103, "mac", "completed", "success", true)]),
                ],
            ),
            (
                "gh api repos/{owner}/{repo}/check-runs/101/annotations",
                vec![Ok(output(
                    0,
                    r#"[{"message":"The job was not acquired by Runner of type hosted even after multiple attempts","annotation_level":"failure"}]"#,
                ))],
            ),
            ("gh run rerun", vec![ok()]),
        ]);
        let saves = follow(&mut watch(&gh)).await;
        // Once for the runner, once for the failure: both rerun.
        assert_eq!(
            gh.asked("gh run rerun").iter().map(|(at, _)| *at).collect::<Vec<_>>(),
            [0, 30]
        );
        assert_eq!(gh.asked("gh api").len(), 1);
        assert_eq!(saves.last().unwrap().state, CiState::Passed);
    }

    #[tokio::test(start_paused = true)]
    async fn land_031_no_runs_skip_after_5_minutes_and_runs_stop_after_an_hour() {
        let gh = StandIn::new(vec![("gh run list", vec![runs(&[])])]);
        let started = Instant::now();
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(started.elapsed(), NO_JOBS_AFTER);
        let last = saves.last().unwrap();
        assert_eq!(
            (last.state, last.note.as_deref()),
            (CiState::Skipped, Some("no CI ran on a1b2c3d"))
        );
        let gh = StandIn::new(vec![
            ("gh run list", vec![runs(&[run(11, LANDED, "in_progress", "", 1, 1)])]),
            (
                "gh run view 11 --json",
                vec![jobs(1, &[job(101, "e2e", "in_progress", "", true)])],
            ),
        ]);
        let started = Instant::now();
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(started.elapsed(), LIMIT);
        assert_eq!(saves.last().unwrap().state, CiState::TooLong);
        assert_eq!(gh.asked("gh run list").len(), 121);
        // gh isn't there: at once.
        let gh = StandIn::new(vec![("gh run list", vec![Err("ENOENT")])]);
        let saves = follow(&mut watch(&gh)).await;
        assert_eq!(
            (saves[0].state, saves[0].note.as_deref()),
            (CiState::CouldntRun, Some("gh isn’t installed"))
        );
    }
}
