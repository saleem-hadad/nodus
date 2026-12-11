//! Waiting for CI on a checking ticket's pull requests (spec 28, part B).
//! From when its run begins, GitHub is asked through the user's `gh` every
//! 30 s about the checks on the head commit of each of its pull requests,
//! as the card drawer reads them (19 DRAWER-010, DRAWER-015), and each
//! job's name, state and time are kept on the ticket's run (CHECK-042,
//! CHECK-043). While the commands run nothing is decided. Once they passed
//! the wait decides: a failed GitHub Actions job is rerun once
//! (CHECK-045), one that fails again fails CI with its log's last lines
//! (CHECK-047), every job passed passes it, and it ends after 60 minutes
//! (CHECK-046) or once GitHub can't be read (CHECK-048). It needs no
//! session: the core's runner runs `gh` and `git` in the ticket's folder.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use nodus_board::rails::checks::{self, NO_PR_NO_CHANGES};
use nodus_domain::{CheckState, CiJob, CiPr, CiState, CiWait, PrRef};
use nodus_platform::env::EnvMap;
use nodus_platform::process::{Output, SpawnError};
use nodus_platform::runner::{RunRequest, Runner};
use serde_json::Value;
use tokio::time::Instant;

/// CHECK-042: how often GitHub is asked.
pub(crate) const ASK_EVERY: Duration = Duration::from_secs(30);
/// CHECK-040, CHECK-041: how long after the run began a pull request has
/// to show up, and to have the checked commit as its head.
pub(crate) const PUSH_WITHIN: Duration = Duration::from_secs(60);
/// CHECK-044: a commit with no jobs this long after the run began has no
/// CI that runs on it.
pub(crate) const NO_JOBS_AFTER: Duration = Duration::from_secs(5 * 60);
/// CHECK-048: GitHub failing every ask this long means CI can't be read.
pub(crate) const FAILING_FOR: Duration = Duration::from_secs(10 * 60);
/// CHECK-046: the longest Nodus waits, from when the run began.
pub(crate) const LIMIT: Duration = Duration::from_secs(60 * 60);
/// How long one `gh` or `git` call may take.
pub(super) const GH_TIMEOUT: Duration = Duration::from_secs(30);
/// gh's exit code when it isn't signed in.
pub(super) const GH_SIGNED_OUT: i32 = 4;
/// CHECK-048: why CI can't be read.
pub(super) const GH_MISSING: &str = "gh isn’t installed";
pub(super) const SIGNED_OUT: &str = "gh isn’t signed in (gh auth login)";

/// CHECK-042: what GitHub is asked about each pull request: its state, its
/// head, and the checks on its last commit, check runs and statuses
/// together.
const PR_FIELDS: &str = "number url state headRefOid \
    commits(last: 1) { nodes { commit { oid statusCheckRollup { state contexts(first: 100) { nodes { __typename \
    ... on CheckRun { databaseId name status conclusion startedAt completedAt detailsUrl \
    checkSuite { workflowRun { databaseId } } } \
    ... on StatusContext { context state targetUrl createdAt } } } } } } }";

/// The GraphQL query for some of a repository's pull requests, by number.
fn query(numbers: &[u64]) -> String {
    let mut q = String::from("query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ");
    for n in numbers {
        q.push_str(&format!("p{n}: pullRequest(number: {n}) {{ ...pr }} "));
    }
    q.push_str("} } fragment pr on PullRequest { ");
    q.push_str(PR_FIELDS);
    q.push_str(" }");
    q
}

/// A pull request's state on GitHub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrState {
    Open,
    Merged,
    Closed,
}

/// A pull request as GitHub described it.
#[derive(Debug, Clone, PartialEq)]
struct Described {
    pr: CiPr,
    state: PrState,
}

impl Described {
    fn read(pr: &Value, now_ms: f64) -> Option<Self> {
        let state = match pr.get("state")?.as_str()? {
            "OPEN" => PrState::Open,
            "MERGED" => PrState::Merged,
            "CLOSED" => PrState::Closed,
            _ => return None,
        };
        let at = PrRef::parse(pr.get("url")?.as_str()?)?;
        let last = pr.pointer("/commits/nodes/0/commit");
        let head = pr
            .get("headRefOid")
            .and_then(Value::as_str)
            .or_else(|| last.and_then(|c| c.get("oid")).and_then(Value::as_str))
            .map(str::to_owned);
        let contexts = last
            .and_then(|c| c.pointer("/statusCheckRollup/contexts/nodes"))
            .and_then(Value::as_array);
        Some(Self {
            pr: CiPr {
                url: at.url(),
                number: u32::try_from(at.number).ok()?,
                commit: head,
                jobs: read_jobs(contexts.map_or(&[][..], Vec::as_slice), now_ms),
            },
            state,
        })
    }
}

/// Milliseconds since the epoch of one of GitHub's times.
pub(super) fn ms_at(value: Option<&Value>) -> Option<f64> {
    let text = value?.as_str()?;
    let at = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    Some(at.timestamp_millis() as f64)
}

/// CHECK-043: the jobs on a commit, from its rollup's contexts: each check
/// run and each status, in GitHub's order. A check run seen twice under
/// the same name and workflow run is its latest.
fn read_jobs(contexts: &[Value], now_ms: f64) -> Vec<CiJob> {
    let mut jobs: Vec<(CiJob, u64)> = Vec::new();
    for node in contexts {
        let text = |key: &str| node.get(key).and_then(Value::as_str);
        let (job, id) = match text("__typename") {
            Some("CheckRun") => {
                let done = text("status") == Some("COMPLETED");
                let state = match (done, text("status"), text("conclusion")) {
                    (false, Some("IN_PROGRESS"), _) => CheckState::Running,
                    (false, ..) => CheckState::Pending,
                    (true, _, Some("SUCCESS" | "NEUTRAL" | "SKIPPED")) => CheckState::Passed,
                    (true, ..) => CheckState::Failed,
                };
                let started = ms_at(node.get("startedAt"));
                let ended = if done {
                    ms_at(node.get("completedAt"))
                } else {
                    Some(now_ms)
                };
                let run = node
                    .pointer("/checkSuite/workflowRun/databaseId")
                    .and_then(Value::as_u64);
                let id = node.get("databaseId").and_then(Value::as_u64).unwrap_or_default();
                let job = CiJob {
                    name: text("name").unwrap_or_default().to_owned(),
                    state,
                    ms: started.zip(ended).map(|(s, e)| (e - s).max(0.0)),
                    url: text("detailsUrl").map(str::to_owned),
                    run,
                    // An Actions job's id is its check run's.
                    job: run.map(|_| id),
                    reran: false,
                    tail: None,
                };
                (job, id)
            }
            Some("StatusContext") => {
                let state = match text("state") {
                    Some("SUCCESS") => CheckState::Passed,
                    Some("FAILURE" | "ERROR") => CheckState::Failed,
                    _ => CheckState::Pending,
                };
                let job = CiJob {
                    name: text("context").unwrap_or_default().to_owned(),
                    state,
                    ms: None,
                    url: text("targetUrl").map(str::to_owned),
                    run: None,
                    job: None,
                    reran: false,
                    tail: None,
                };
                (job, 0)
            }
            _ => continue,
        };
        match jobs
            .iter_mut()
            .find(|(j, _)| j.run.is_some() && j.run == job.run && j.name == job.name)
        {
            Some(seen) if seen.1 < id => *seen = (job, id),
            Some(_) => {}
            None => jobs.push((job, id)),
        }
    }
    jobs.into_iter().map(|(job, _)| job).collect()
}

/// CHECK-047: a failed job's log, as `gh run view --log-failed` prints it,
/// without each line's leading job, step and time columns, kept as a
/// command's output is (CHECK-015).
pub(crate) fn failed_log(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| {
            let line = line.trim_start_matches('\u{feff}');
            let line = match line.splitn(3, '\t').collect::<Vec<_>>().as_slice() {
                [_, _, rest] => *rest,
                _ => line,
            };
            let line = line.trim_start_matches('\u{feff}');
            match line.split_once(' ') {
                Some((at, rest)) if chrono::DateTime::parse_from_rfc3339(at).is_ok() => rest,
                _ if chrono::DateTime::parse_from_rfc3339(line).is_ok() => "",
                _ => line,
            }
        })
        .collect();
    checks::tail(&lines.join("\n"))
}

/// One look at GitHub.
#[derive(Debug, Clone, PartialEq)]
enum Read {
    /// The pull requests GitHub described.
    Prs(Vec<Described>),
    /// `gh` can't ask at all: it's missing, or signed out.
    Unreadable(String),
    /// This ask failed, with why.
    Failed(String),
}

/// `gh`'s `--repo` for a pull request's repository.
pub(super) fn repo_arg(at: &PrRef) -> String {
    if at.host == "github.com" {
        format!("{}/{}", at.owner, at.name)
    } else {
        format!("{}/{}/{}", at.host, at.owner, at.name)
    }
}

/// Why a `gh` call that ran failed: its last words on its errors, else
/// what it printed.
pub(super) fn gh_said(out: &Output) -> String {
    if out.timed_out {
        return "GitHub didn’t answer in 30 s".to_owned();
    }
    [out.stderr_text(), out.stdout_text()]
        .into_iter()
        .find_map(|text| {
            text.lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(|l| l.chars().take(200).collect())
        })
        .unwrap_or_else(|| format!("gh exited with code {}", out.code().unwrap_or(-1)))
}

/// Why `gh` couldn't start.
pub(super) fn gh_missing(err: &SpawnError) -> String {
    if err.code == "ENOENT" {
        GH_MISSING.to_owned()
    } else {
        err.to_string()
    }
}

/// CHECK-045: the jobs of a workflow run that had failed, by name, with
/// the id of the attempt that failed.
type FailedJobs = Vec<(String, Option<u64>)>;

/// CHECK-045: the reruns asked for, by workflow run.
type Reruns = HashMap<u64, FailedJobs>;

/// CHECK-045: a job of a workflow run that was rerun is marked so; while
/// GitHub still shows the attempt that failed, it's rerunning.
fn mark_rerun(reran: &Reruns, job: &mut CiJob) {
    let Some(failed) = job.run.and_then(|run| reran.get(&run)) else {
        return;
    };
    let Some((_, attempt)) = failed.iter().find(|(name, _)| *name == job.name) else {
        return;
    };
    job.reran = true;
    if job.state == CheckState::Failed && job.job == *attempt {
        job.state = CheckState::Pending;
    }
}

/// A ticket's wait for CI, for one run of its rail's checks.
pub(crate) struct CiWatch {
    runner: Arc<dyn Runner>,
    env: EnvMap,
    /// Where `gh` and `git` run: the ticket's worktree (CHECK-013).
    dir: PathBuf,
    /// The commit its checks run on (CHECK-012); none outside git.
    commit: Option<String>,
    /// CHECK-040: what its changes are counted from, the first that git
    /// knows: its worktree's base on `origin`, then that base, or the
    /// commit its first try on the rail started from.
    count_from: Vec<String>,
    /// When the run began.
    began: Instant,
    /// What's kept on the ticket's run.
    pub(crate) wait: CiWait,
    reran: Reruns,
    /// CHECK-048: since when every ask has failed.
    failing: Option<Instant>,
}

impl CiWatch {
    pub(crate) fn new(
        runner: Arc<dyn Runner>,
        mut env: EnvMap,
        dir: PathBuf,
        commit: Option<String>,
        count_from: Vec<String>,
        wait: CiWait,
    ) -> Self {
        // Nothing waits for a key or a pager.
        env.insert("GH_PROMPT_DISABLED".into(), "1".into());
        env.insert("GH_PAGER".into(), "cat".into());
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        Self {
            runner,
            env,
            dir,
            commit,
            count_from,
            began: Instant::now(),
            wait,
            reran: Reruns::new(),
            failing: None,
        }
    }

    /// `gh` with these arguments, in the ticket's folder.
    async fn gh(&self, args: Vec<String>) -> Result<Output, SpawnError> {
        let request = RunRequest::new("gh")
            .args(args)
            .cwd(&self.dir)
            .env(self.env.clone())
            .timeout(GH_TIMEOUT);
        self.runner.run(request).await
    }

    /// CHECK-042: GitHub's answer about the pull requests at `urls`, one
    /// question to each repository.
    async fn read(&self, urls: &[String]) -> Read {
        let mut repos: BTreeMap<(String, String, String), Vec<u64>> = BTreeMap::new();
        let refs: Vec<PrRef> = urls.iter().filter_map(|u| PrRef::parse(u)).collect();
        for at in &refs {
            let numbers = repos
                .entry((at.host.clone(), at.owner.clone(), at.name.clone()))
                .or_default();
            if !numbers.contains(&at.number) {
                numbers.push(at.number);
            }
        }
        let now_ms = chrono::Utc::now().timestamp_millis() as f64;
        let mut found = Vec::new();
        for ((host, owner, name), numbers) in repos {
            let args = vec![
                "api".to_owned(),
                "graphql".into(),
                "--hostname".into(),
                host,
                "-f".into(),
                format!("query={}", query(&numbers)),
                "-f".into(),
                format!("owner={owner}"),
                "-f".into(),
                format!("name={name}"),
            ];
            let out = match self.gh(args).await {
                Ok(out) => out,
                Err(err) => return Read::Unreadable(gh_missing(&err)),
            };
            if out.code() == Some(GH_SIGNED_OUT) {
                return Read::Unreadable(SIGNED_OUT.to_owned());
            }
            // A number GitHub can't find fails only its own part.
            let json: Option<Value> = serde_json::from_str(&out.stdout_text()).ok();
            let Some(repo) = json
                .as_ref()
                .and_then(|j| j.pointer("/data/repository"))
                .filter(|r| r.is_object())
            else {
                return Read::Failed(gh_said(&out));
            };
            found.extend(
                numbers
                    .iter()
                    .filter_map(|n| repo.get(format!("p{n}")))
                    .filter_map(|pr| Described::read(pr, now_ms)),
            );
        }
        // In the order the ticket has them.
        let urls: Vec<String> = refs.iter().map(PrRef::url).collect();
        found.sort_by_key(|d| urls.iter().position(|u| *u == d.pr.url));
        Read::Prs(found)
    }

    /// Takes a look in: the pull requests that count, with their jobs
    /// (CHECK-040: closed ones don't, nor a merged one on another commit,
    /// which was earlier work). Why CI can't be read, once it can't
    /// (CHECK-048): `gh` is missing or signed out, or every ask has failed
    /// for 10 minutes.
    fn take_in(&mut self, read: Read) -> Option<String> {
        let found = match read {
            Read::Prs(found) => found,
            Read::Unreadable(why) => return Some(why),
            Read::Failed(why) => {
                tracing::warn!("[checks] couldn't ask GitHub about CI: {why}");
                let since = *self.failing.get_or_insert_with(Instant::now);
                return (since.elapsed() >= FAILING_FOR).then_some(why);
            }
        };
        self.failing = None;
        let commit = self.commit.as_deref();
        self.wait.prs = found
            .into_iter()
            .filter(|d| match d.state {
                PrState::Open => true,
                PrState::Merged => !checks::ran_elsewhere(&d.pr, commit),
                PrState::Closed => false,
            })
            .map(|d| d.pr)
            .collect();
        for pr in &mut self.wait.prs {
            for job in &mut pr.jobs {
                mark_rerun(&self.reran, job);
            }
        }
        None
    }

    /// Over, as `state`, with a note.
    fn over(&mut self, state: CiState, note: Option<String>) -> bool {
        self.wait.state = state;
        self.wait.note = note;
        true
    }

    /// CHECK-046: over once it has waited 60 minutes.
    fn too_long(&mut self) -> bool {
        self.began.elapsed() >= LIMIT && self.over(CiState::TooLong, None)
    }

    /// CHECK-040: whether the ticket's branch has commits its base doesn't.
    /// Outside a git repository there's nothing to tell, so no; when git
    /// knows none of what to count from, yes.
    async fn changed(&self) -> bool {
        let Some(commit) = self.commit.as_deref() else {
            return false;
        };
        for from in &self.count_from {
            let request = RunRequest::new("git")
                .args(["rev-list", "--count", &format!("{from}..{commit}")])
                .cwd(&self.dir)
                .env(self.env.clone())
                .timeout(GH_TIMEOUT);
            if let Ok(out) = self.runner.run(request).await
                && out.succeeded()
                && let Ok(count) = out.stdout_text().trim().parse::<u64>()
            {
                return count > 0;
            }
        }
        true
    }

    /// CHECK-045: `gh run rerun <run> --failed`; whether gh took it.
    async fn rerun(&self, at: &PrRef, run: u64) -> bool {
        let args = vec![
            "run".to_owned(),
            "rerun".into(),
            run.to_string(),
            "--failed".into(),
            "--repo".into(),
            repo_arg(at),
        ];
        match self.gh(args).await {
            Ok(out) if out.succeeded() => true,
            Ok(out) => {
                tracing::warn!("[checks] gh refused to rerun {run}: {}", gh_said(&out));
                false
            }
            Err(err) => {
                tracing::warn!("[checks] couldn't rerun {run}: {err}");
                false
            }
        }
    }

    /// CHECK-047: a failed job's last lines, when it has a log.
    async fn log(&self, at: &PrRef, run: u64, job: u64) -> Option<String> {
        let args = vec![
            "run".to_owned(),
            "view".into(),
            run.to_string(),
            "--job".into(),
            job.to_string(),
            "--log-failed".into(),
            "--repo".into(),
            repo_arg(at),
        ];
        let out = self.gh(args).await.ok().filter(Output::succeeded)?;
        Some(failed_log(&out.stdout_text())).filter(|t| !t.is_empty())
    }

    /// CHECK-047: the last lines of each failed Actions job on the checked
    /// commit.
    async fn fetch_logs(&mut self) {
        let commit = self.commit.clone();
        let mut asks = Vec::new();
        for (p, pr) in self.wait.prs.iter().enumerate() {
            let Some(at) = PrRef::parse(&pr.url).filter(|_| !checks::ran_elsewhere(pr, commit.as_deref())) else {
                continue;
            };
            for (j, job) in pr.jobs.iter().enumerate() {
                if let (CheckState::Failed, None, Some(run), Some(id)) = (job.state, &job.tail, job.run, job.job) {
                    asks.push((p, j, at.clone(), run, id));
                }
            }
        }
        for (p, j, at, run, id) in asks {
            self.wait.prs[p].jobs[j].tail = self.log(&at, run, id).await;
        }
    }

    /// Whether a job failed on the checked commit.
    fn any_failed(&self) -> bool {
        let commit = self.commit.as_deref();
        self.wait
            .prs
            .iter()
            .filter(|pr| !checks::ran_elsewhere(pr, commit))
            .any(|pr| pr.jobs.iter().any(|j| j.state == CheckState::Failed))
    }

    /// CHECK-040…CHECK-046: after a look, once the commands passed: whether
    /// CI is over, and how. A failed Actions job is rerun first, once a
    /// workflow run.
    async fn decide(&mut self) -> bool {
        let elapsed = self.began.elapsed();
        let commit = self.commit.clone();
        if self.wait.prs.is_empty() {
            if !self.changed().await {
                return self.over(CiState::Skipped, Some(NO_PR_NO_CHANGES.to_owned()));
            }
            if elapsed >= PUSH_WITHIN {
                return self.over(CiState::Failed, None);
            }
            return self.too_long();
        }
        let elsewhere = self
            .wait
            .prs
            .iter()
            .any(|pr| checks::ran_elsewhere(pr, commit.as_deref()));
        if elsewhere && elapsed >= PUSH_WITHIN {
            return self.over(CiState::Failed, None);
        }
        // CHECK-045: each workflow run with a failed job, once.
        let mut runs: Vec<(PrRef, u64, FailedJobs)> = Vec::new();
        for pr in self
            .wait
            .prs
            .iter()
            .filter(|pr| !checks::ran_elsewhere(pr, commit.as_deref()))
        {
            for job in pr.jobs.iter().filter(|j| j.state == CheckState::Failed) {
                let (Some(run), Some(at)) = (job.run, PrRef::parse(&pr.url)) else {
                    continue;
                };
                if self.reran.contains_key(&run) {
                    continue;
                }
                match runs.iter_mut().find(|(_, r, _)| *r == run) {
                    Some((_, _, failed)) => failed.push((job.name.clone(), job.job)),
                    None => runs.push((at, run, vec![(job.name.clone(), job.job)])),
                }
            }
        }
        for (at, run, failed) in runs {
            // One gh refuses counts at once: its jobs stay failed.
            if self.rerun(&at, run).await {
                self.reran.insert(run, failed);
            }
        }
        for pr in &mut self.wait.prs {
            for job in &mut pr.jobs {
                mark_rerun(&self.reran, job);
            }
        }
        if self.any_failed() {
            self.fetch_logs().await;
            return self.over(CiState::Failed, None);
        }
        if !elsewhere {
            let passed = |pr: &CiPr| !pr.jobs.is_empty() && pr.jobs.iter().all(|j| j.state == CheckState::Passed);
            if self.wait.prs.iter().all(passed) {
                return self.over(CiState::Passed, None);
            }
            // CHECK-044: no CI runs on a commit with no jobs after 5 minutes.
            let none = |pr: &CiPr| pr.jobs.is_empty();
            if elapsed >= NO_JOBS_AFTER && self.wait.prs.iter().all(|pr| passed(pr) || none(pr)) {
                let on = commit.or_else(|| self.wait.prs.iter().find_map(|pr| pr.commit.clone()));
                return self.over(CiState::Passed, Some(checks::no_ci_ran(&on.unwrap_or_default())));
            }
        }
        self.too_long()
    }

    /// CHECK-042: while the commands run, CI is read when the run begins
    /// and every 30 s, so its jobs show; nothing is rerun or decided. Until
    /// `done`; false once the ticket isn't on its run any more.
    pub(crate) async fn follow(
        &mut self,
        prs: impl Fn() -> Vec<String>,
        mut save: impl FnMut(&CiWait) -> bool,
        done: impl Future<Output = ()>,
    ) -> bool {
        tokio::pin!(done);
        let mut next = self.began;
        loop {
            tokio::select! {
                () = &mut done => return true,
                () = tokio::time::sleep_until(next) => {}
            }
            let urls = prs();
            let read = tokio::select! {
                () = &mut done => return true,
                read = self.read(&urls) => read,
            };
            self.take_in(read);
            if !save(&self.wait) {
                return false;
            }
            next = (next + ASK_EVERY).max(Instant::now());
        }
    }

    /// CHECK-043…CHECK-048: once the commands passed (or none ran), CI is
    /// read at once and every 30 s until it's over: passed, failed, skipped,
    /// too long or not readable, in `wait.state`. False once the ticket
    /// isn't on its run any more.
    pub(crate) async fn wait(&mut self, prs: impl Fn() -> Vec<String>, mut save: impl FnMut(&CiWait) -> bool) -> bool {
        loop {
            let urls = prs();
            let read = self.read(&urls).await;
            let failed_ask = matches!(read, Read::Failed(_));
            let over = match self.take_in(read) {
                Some(why) => self.over(CiState::CouldntRun, Some(why)),
                None if failed_ask => self.too_long(),
                None => self.decide().await,
            };
            if !save(&self.wait) {
                return false;
            }
            if over {
                return true;
            }
            tokio::time::sleep_until((Instant::now() + ASK_EVERY).min(self.began + LIMIT)).await;
        }
    }

    /// CHECK-022: the commands didn't pass, so CI isn't waited for. Jobs
    /// that had already failed are in the failure, without a rerun, with
    /// their last lines; otherwise CI is skipped.
    pub(crate) async fn give_up(&mut self) {
        if self.wait.state != CiState::Pending {
            return;
        }
        if self.any_failed() {
            self.fetch_logs().await;
            self.over(CiState::Failed, None);
        } else {
            self.over(CiState::Skipped, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use nodus_platform::process::Exit;
    use nodus_platform::runner::{BoxFuture, Program};
    use nodus_platform::{ClaudeNotFound, Env};
    use serde_json::json;

    use super::*;

    const COMMIT: &str = "abc1234def5678abc1234def5678abc1234def56";
    const PR: &str = "https://github.com/o/r/pull/93";

    fn output(code: i32, stdout: &str, stderr: &str) -> Output {
        Output {
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            exit: Exit::Code(code),
            timed_out: false,
            overflow: None,
            command: String::new(),
        }
    }

    /// A stand-in for `gh` (and the `git` the wait runs): `gh api graphql`
    /// answers with each of `answers` in turn, the last again and again;
    /// `gh run rerun` exits `rerun_exit`; `gh run view` prints `log`; `git
    /// rev-list` prints `count`. It keeps each command line, with when it
    /// was asked (since the watch began) and where.
    struct StandIn {
        answers: Mutex<VecDeque<Result<Output, &'static str>>>,
        rerun_exit: i32,
        log: String,
        count: String,
        began: Instant,
        asked: Mutex<Vec<(Duration, String, Option<PathBuf>)>>,
    }

    impl StandIn {
        fn new(answers: Vec<Result<Output, &'static str>>) -> Arc<Self> {
            Arc::new(Self {
                answers: Mutex::new(answers.into()),
                rerun_exit: 0,
                log: String::new(),
                count: "0".into(),
                began: Instant::now(),
                asked: Mutex::new(Vec::new()),
            })
        }

        /// The command lines asked that start with `start`, with when.
        fn asked(&self, start: &str) -> Vec<(Duration, String)> {
            self.asked
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, line, _)| line.starts_with(start))
                .map(|(at, line, _)| (*at, line.clone()))
                .collect()
        }
    }

    impl Runner for StandIn {
        fn run(&self, request: RunRequest) -> BoxFuture<Result<Output, SpawnError>> {
            let line = format!("{} {}", request.program, request.args.join(" "));
            self.asked
                .lock()
                .unwrap()
                .push((self.began.elapsed(), line.clone(), request.cwd.clone()));
            let answer = if line.starts_with("gh api graphql") {
                let mut answers = self.answers.lock().unwrap();
                let next = if answers.len() > 1 {
                    answers.pop_front()
                } else {
                    answers.front().cloned()
                };
                match next.expect("an answer") {
                    Ok(out) => Ok(out),
                    Err(code) => Err(SpawnError {
                        program: "gh".into(),
                        code,
                        source: std::io::Error::from(std::io::ErrorKind::NotFound),
                        reason: None,
                    }),
                }
            } else if line.starts_with("gh run rerun") {
                Ok(output(self.rerun_exit, "", "run cannot be rerun"))
            } else if line.starts_with("gh run view") {
                Ok(output(0, &self.log, ""))
            } else if line.starts_with("git rev-list") {
                Ok(output(0, &format!("{}\n", self.count), ""))
            } else {
                panic!("the stand-in wasn't asked {line}")
            };
            Box::pin(async move { answer })
        }

        fn claude(&self, _env: &Env) -> Result<Program, ClaudeNotFound> {
            Ok(Program::Claude)
        }
    }

    /// A check run; `run` 0 is another app's, with no workflow run.
    fn check_run(id: u64, run: u64, name: &str, status: &str, conclusion: Option<&str>) -> Value {
        json!({
            "__typename": "CheckRun", "databaseId": id, "name": name, "status": status, "conclusion": conclusion,
            "startedAt": "2026-12-10T10:00:00Z",
            "completedAt": (status == "COMPLETED").then_some("2026-12-10T10:01:12Z"),
            "detailsUrl": format!("https://github.com/o/r/actions/runs/{run}/job/{id}"),
            "checkSuite": { "workflowRun": (run > 0).then(|| json!({ "databaseId": run })) }
        })
    }

    fn status(context: &str, state: &str) -> Value {
        json!({
            "__typename": "StatusContext", "context": context, "state": state,
            "targetUrl": "https://ci.example/1", "createdAt": "2026-12-10T10:00:00Z"
        })
    }

    /// GitHub's answer about #93 (and any more), each with its state, head
    /// and jobs; `None` jobs is a commit with no checks at all.
    fn answer(prs: &[(u64, &str, &str, Option<Vec<Value>>)]) -> Result<Output, &'static str> {
        let mut repo = serde_json::Map::new();
        for (n, state, head, jobs) in prs {
            let rollup = jobs
                .as_ref()
                .map(|j| json!({ "state": "PENDING", "contexts": { "nodes": j } }));
            repo.insert(
                format!("p{n}"),
                json!({
                    "number": n, "url": format!("https://github.com/o/r/pull/{n}"), "state": state,
                    "headRefOid": head,
                    "commits": { "nodes": [{ "commit": { "oid": head, "statusCheckRollup": rollup } }] }
                }),
            );
        }
        Ok(output(0, &json!({ "data": { "repository": repo } }).to_string(), ""))
    }

    fn on_93(jobs: Vec<Value>) -> Result<Output, &'static str> {
        answer(&[(93, "OPEN", COMMIT, Some(jobs))])
    }

    fn watch(gh: &Arc<StandIn>) -> CiWatch {
        CiWatch::new(
            Arc::clone(gh) as Arc<dyn Runner>,
            EnvMap::new(),
            PathBuf::from("/work/t-41"),
            Some(COMMIT.into()),
            vec!["origin/main".into(), "main".into()],
            CiWait::pending(1.0),
        )
    }

    /// Waits as the core does, on PR #93, keeping each save.
    async fn wait_on(watch: &mut CiWatch, urls: &[&str]) -> Vec<CiWait> {
        let saves = RefCell::new(Vec::new());
        let urls: Vec<String> = urls.iter().map(|u| (*u).to_owned()).collect();
        let waited = watch
            .wait(
                || urls.clone(),
                |w| {
                    saves.borrow_mut().push(w.clone());
                    true
                },
            )
            .await;
        assert!(waited);
        saves.into_inner()
    }

    fn states(wait: &CiWait) -> Vec<(&str, CheckState, bool)> {
        wait.prs
            .iter()
            .flat_map(|p| &p.jobs)
            .map(|j| (j.name.as_str(), j.state, j.reran))
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn check_043_ci_passes_once_every_job_has_passed() {
        let gh = StandIn::new(vec![
            on_93(vec![
                check_run(101, 11, "build", "IN_PROGRESS", None),
                status("ci/lint", "PENDING"),
            ]),
            on_93(vec![
                check_run(101, 11, "build", "COMPLETED", Some("SUCCESS")),
                check_run(102, 11, "docs", "COMPLETED", Some("SKIPPED")),
                status("ci/lint", "SUCCESS"),
            ]),
        ]);
        let mut w = watch(&gh);
        let saves = wait_on(&mut w, &[PR, "https://github.com/o/r/pull/93/files"]).await;
        // One question to the repository, at once and 30 s later.
        let asks = gh.asked("gh api graphql --hostname github.com -f query=");
        assert_eq!(asks.iter().map(|(at, _)| at.as_secs()).collect::<Vec<_>>(), [0, 30]);
        assert!(asks[0].1.contains("p93: pullRequest(number: 93)"), "{}", asks[0].1);
        assert!(asks[0].1.ends_with("-f owner=o -f name=r"), "{}", asks[0].1);
        // The jobs show while CI runs.
        assert_eq!(saves[0].state, CiState::Pending);
        assert_eq!(
            states(&saves[0]),
            [
                ("build", CheckState::Running, false),
                ("ci/lint", CheckState::Pending, false)
            ]
        );
        let done = &saves[1];
        assert_eq!((done.state, done.note.as_deref()), (CiState::Passed, None));
        let pr = &done.prs[0];
        assert_eq!(
            (pr.url.as_str(), pr.number, pr.commit.as_deref()),
            (PR, 93, Some(COMMIT))
        );
        let build = &pr.jobs[0];
        assert_eq!(
            (build.ms, build.run, build.job, build.url.as_deref()),
            (
                Some(72_000.0),
                Some(11),
                Some(101),
                Some("https://github.com/o/r/actions/runs/11/job/101")
            )
        );
        assert_eq!((pr.jobs[2].run, pr.jobs[2].job, pr.jobs[2].ms), (None, None, None));
        assert!(gh.asked("gh run").is_empty(), "nothing rerun");
    }

    #[tokio::test(start_paused = true)]
    async fn check_045_a_flaky_job_is_rerun_once_and_then_passes() {
        let failed = check_run(101, 11, "test", "COMPLETED", Some("FAILURE"));
        let gh = StandIn::new(vec![
            on_93(vec![
                failed.clone(),
                check_run(100, 11, "lint", "COMPLETED", Some("SUCCESS")),
            ]),
            // GitHub still shows the attempt that failed for a moment.
            on_93(vec![failed, check_run(100, 11, "lint", "COMPLETED", Some("SUCCESS"))]),
            on_93(vec![
                check_run(102, 11, "test", "QUEUED", None),
                check_run(100, 11, "lint", "COMPLETED", Some("SUCCESS")),
            ]),
            on_93(vec![
                check_run(102, 11, "test", "COMPLETED", Some("SUCCESS")),
                check_run(100, 11, "lint", "COMPLETED", Some("SUCCESS")),
            ]),
        ]);
        let mut w = watch(&gh);
        let saves = wait_on(&mut w, &[PR]).await;
        let reruns = gh.asked("gh run rerun");
        assert_eq!(
            reruns,
            [(Duration::ZERO, "gh run rerun 11 --failed --repo o/r".to_owned())],
            "once"
        );
        let cwd = gh
            .asked
            .lock()
            .unwrap()
            .iter()
            .find(|(_, l, _)| l.starts_with("gh run rerun"))
            .unwrap()
            .2
            .clone();
        assert_eq!(cwd, Some(PathBuf::from("/work/t-41")), "in the worktree");
        // Rerunning: the wait goes on, the failed attempt as pending.
        for save in &saves[..3] {
            assert_eq!(save.state, CiState::Pending);
            assert_eq!(states(save)[0], ("test", CheckState::Pending, true));
            assert_eq!(states(save)[1], ("lint", CheckState::Passed, false), "not rerun");
        }
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::Passed);
        assert_eq!(states(last)[0], ("test", CheckState::Passed, true));
        assert_eq!(saves.len(), 4);
        assert!(gh.asked("gh run view").is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn check_045_check_047_a_job_that_fails_again_fails_ci_with_its_last_lines() {
        let mut gh = StandIn::new(vec![
            on_93(vec![check_run(101, 11, "test", "COMPLETED", Some("FAILURE"))]),
            on_93(vec![check_run(102, 11, "test", "IN_PROGRESS", None)]),
            on_93(vec![check_run(102, 11, "test", "COMPLETED", Some("FAILURE"))]),
        ]);
        Arc::get_mut(&mut gh).unwrap().log = "test\tRun cargo test\t2026-12-10T10:00:01.1234567Z running 3 tests\n\
             test\tRun cargo test\t2026-12-10T10:00:02.1234567Z \u{1b}[31mtest export ... FAILED\u{1b}[0m\n\
             test\tRun cargo test\t2026-12-10T10:00:03.1234567Z ##[error]Process completed with exit code 101.\n"
            .into();
        let mut w = watch(&gh);
        let saves = wait_on(&mut w, &[PR]).await;
        assert_eq!(gh.asked("gh run rerun").len(), 1, "rerun once, not twice");
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::Failed);
        assert_eq!(states(last), [("test", CheckState::Failed, true)]);
        assert_eq!(
            gh.asked("gh run view"),
            [(
                Duration::from_secs(60),
                "gh run view 11 --job 102 --log-failed --repo o/r".to_owned()
            )]
        );
        assert_eq!(
            last.prs[0].jobs[0].tail.as_deref(),
            Some("running 3 tests\ntest export ... FAILED\n##[error]Process completed with exit code 101.")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn check_045_a_failed_status_or_a_refused_rerun_counts_at_once() {
        let gh = StandIn::new(vec![on_93(vec![
            status("ci/lint", "ERROR"),
            check_run(101, 11, "test", "COMPLETED", Some("SUCCESS")),
        ])]);
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].state, CiState::Failed);
        assert!(gh.asked("gh run").is_empty(), "a status isn't rerun, and has no log");
        // One gh refuses to rerun fails at once.
        let mut gh = StandIn::new(vec![on_93(vec![check_run(
            101,
            11,
            "test",
            "COMPLETED",
            Some("CANCELLED"),
        )])]);
        Arc::get_mut(&mut gh).unwrap().rerun_exit = 1;
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(saves.len(), 1);
        assert_eq!(saves[0].state, CiState::Failed);
        assert_eq!(states(&saves[0]), [("test", CheckState::Failed, false)]);
        assert_eq!(gh.asked("gh run rerun").len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn check_046_waits_60_minutes_at_most() {
        let gh = StandIn::new(vec![on_93(vec![check_run(101, 11, "e2e", "IN_PROGRESS", None)])]);
        let mut w = watch(&gh);
        let started = Instant::now();
        let saves = wait_on(&mut w, &[PR]).await;
        assert_eq!(started.elapsed(), LIMIT);
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::TooLong);
        assert_eq!(states(last), [("e2e", CheckState::Running, false)]);
        // Asked when it began, then every 30 s up to the hour.
        assert_eq!(gh.asked("gh api").len(), 121);
        assert!(saves[..120].iter().all(|s| s.state == CiState::Pending));
    }

    #[tokio::test(start_paused = true)]
    async fn check_044_a_commit_with_no_jobs_after_5_minutes_passes() {
        let gh = StandIn::new(vec![answer(&[(93, "OPEN", COMMIT, None)])]);
        let started = Instant::now();
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(started.elapsed(), NO_JOBS_AFTER);
        let last = saves.last().unwrap();
        assert_eq!(
            (last.state, last.note.as_deref()),
            (CiState::Passed, Some("no CI ran on abc1234"))
        );
    }

    #[tokio::test(start_paused = true)]
    async fn check_041_a_pull_request_on_another_commit_fails_after_a_minute() {
        let other = "fff0000aaaa";
        let gh = StandIn::new(vec![answer(&[(
            93,
            "OPEN",
            other,
            Some(vec![check_run(101, 11, "test", "COMPLETED", Some("FAILURE"))]),
        )])]);
        let started = Instant::now();
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(started.elapsed(), PUSH_WITHIN);
        let last = saves.last().unwrap();
        assert_eq!(last.state, CiState::Failed);
        assert_eq!(last.prs[0].commit.as_deref(), Some(other));
        assert!(gh.asked("gh run").is_empty(), "its jobs are another commit's");
    }

    #[tokio::test(start_paused = true)]
    async fn check_040_a_ticket_without_a_pull_request() {
        // No changes against its base: skipped at once.
        let gh = StandIn::new(vec![]);
        let saves = wait_on(&mut watch(&gh), &[]).await;
        assert_eq!(
            (saves[0].state, saves[0].note.as_deref()),
            (CiState::Skipped, Some(NO_PR_NO_CHANGES))
        );
        assert_eq!(
            gh.asked("git"),
            [(Duration::ZERO, format!("git rev-list --count origin/main..{COMMIT}"))]
        );
        assert!(gh.asked("gh").is_empty());
        // Changes, and only a closed pull request and a merged one on
        // another commit: it fails a minute after the run began.
        let mut gh = StandIn::new(vec![answer(&[
            (93, "CLOSED", COMMIT, Some(vec![])),
            (94, "MERGED", "0ld", Some(vec![])),
        ])]);
        Arc::get_mut(&mut gh).unwrap().count = "2".into();
        let started = Instant::now();
        let saves = wait_on(&mut watch(&gh), &[PR, "https://github.com/o/r/pull/94"]).await;
        assert_eq!(started.elapsed(), PUSH_WITHIN);
        let last = saves.last().unwrap();
        assert_eq!((last.state, last.prs.len()), (CiState::Failed, 0));
        // A merged one on the commit counts.
        let gh = StandIn::new(vec![answer(&[(
            94,
            "MERGED",
            COMMIT,
            Some(vec![status("ci", "SUCCESS")]),
        )])]);
        let saves = wait_on(&mut watch(&gh), &["https://github.com/o/r/pull/94"]).await;
        assert_eq!((saves[0].state, saves[0].prs[0].number), (CiState::Passed, 94));
    }

    #[tokio::test(start_paused = true)]
    async fn check_048_ci_that_cant_be_read() {
        // gh isn't there: at once.
        let gh = StandIn::new(vec![Err("ENOENT")]);
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(
            (saves[0].state, saves[0].note.as_deref()),
            (CiState::CouldntRun, Some(GH_MISSING))
        );
        // Signed out: at once.
        let gh = StandIn::new(vec![Ok(output(
            4,
            "",
            "To get started with GitHub CLI, please run:  gh auth login",
        ))]);
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(saves[0].note.as_deref(), Some(SIGNED_OUT));
        // GitHub failing every ask: after 10 minutes, with what gh said.
        let gh = StandIn::new(vec![
            Ok(output(1, "", "HTTP 502: Bad Gateway")),
            Ok(output(1, "", "\nerror connecting to api.github.com\n")),
        ]);
        let started = Instant::now();
        let saves = wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(started.elapsed(), FAILING_FOR);
        let last = saves.last().unwrap();
        assert_eq!(
            (last.state, last.note.as_deref()),
            (CiState::CouldntRun, Some("error connecting to api.github.com"))
        );
        // One answer in between starts the 10 minutes again.
        let gh = StandIn::new(vec![
            Ok(output(1, "", "HTTP 502")),
            on_93(vec![status("ci", "PENDING")]),
            Ok(output(1, "", "HTTP 502")),
        ]);
        let started = Instant::now();
        wait_on(&mut watch(&gh), &[PR]).await;
        assert_eq!(started.elapsed(), Duration::from_secs(60) + FAILING_FOR);
    }

    #[tokio::test(start_paused = true)]
    async fn check_022_ci_is_followed_while_the_commands_run_and_not_waited_for_after_they_fail() {
        let mut gh = StandIn::new(vec![
            on_93(vec![check_run(101, 11, "test", "IN_PROGRESS", None)]),
            on_93(vec![
                check_run(101, 11, "test", "COMPLETED", Some("FAILURE")),
                check_run(103, 12, "lint", "IN_PROGRESS", None),
            ]),
        ]);
        Arc::get_mut(&mut gh).unwrap().log = "lint\tcheck\t2026-12-10T10:00:01Z boom".into();
        let mut w = watch(&gh);
        let saves = RefCell::new(Vec::new());
        let followed = w
            .follow(
                || vec![PR.to_owned()],
                |s| {
                    saves.borrow_mut().push(s.clone());
                    true
                },
                tokio::time::sleep(Duration::from_secs(65)),
            )
            .await;
        assert!(followed);
        // Read when the run began and every 30 s, nothing decided or rerun.
        assert_eq!(gh.asked("gh api").len(), 3);
        assert!(saves.borrow().iter().all(|s| s.state == CiState::Pending));
        assert_eq!(
            states(saves.borrow().last().unwrap())[0],
            ("test", CheckState::Failed, false)
        );
        assert!(gh.asked("gh run").is_empty());
        // A command failed: the job that had failed is in the failure,
        // with its log and without a rerun.
        w.give_up().await;
        assert_eq!(w.wait.state, CiState::Failed);
        assert_eq!(w.wait.prs[0].jobs[0].tail.as_deref(), Some("boom"));
        assert!(gh.asked("gh run rerun").is_empty());
        // With none failed, CI is skipped.
        let gh = StandIn::new(vec![on_93(vec![check_run(101, 11, "test", "IN_PROGRESS", None)])]);
        let mut w = watch(&gh);
        w.follow(
            || vec![PR.to_owned()],
            |_| true,
            tokio::time::sleep(Duration::from_secs(1)),
        )
        .await;
        w.give_up().await;
        assert_eq!(w.wait.state, CiState::Skipped);
    }

    #[test]
    fn check_047_reads_a_failed_jobs_log() {
        let log = "\u{feff}build\tSet up job\t2026-12-10T10:00:00.0000000Z Current runner version: '2.320.0'\n\
                   build\tRun tests\t2026-12-10T10:00:01.0000000Z error[E0425]: cannot find value `x`\n\
                   build\tRun tests\t2026-12-10T10:00:01.0000000Z\n\
                   plain line";
        assert_eq!(
            failed_log(log),
            "Current runner version: '2.320.0'\nerror[E0425]: cannot find value `x`\n\nplain line"
        );
        let long: String = (1..=60)
            .map(|i| format!("j\ts\t2026-12-10T10:00:00Z line {i}\n"))
            .collect();
        let kept = failed_log(&long);
        assert_eq!(kept.lines().count(), checks::TAIL_LINES);
        assert!(kept.ends_with("line 60"));
    }

    #[test]
    fn check_042_reads_check_runs_and_statuses() {
        let jobs = read_jobs(
            &[
                check_run(101, 11, "test", "COMPLETED", Some("TIMED_OUT")),
                check_run(105, 11, "test", "COMPLETED", Some("SUCCESS")),
                check_run(104, 11, "test", "COMPLETED", Some("FAILURE")),
                check_run(7, 0, "Vercel", "WAITING", None),
                status("ci/a", "EXPECTED"),
                status("ci/b", "FAILURE"),
                json!({ "__typename": "Unknown" }),
            ],
            0.0,
        );
        let seen: Vec<(&str, CheckState, Option<u64>)> =
            jobs.iter().map(|j| (j.name.as_str(), j.state, j.job)).collect();
        assert_eq!(
            seen,
            [
                ("test", CheckState::Passed, Some(105)),
                ("Vercel", CheckState::Pending, None),
                ("ci/a", CheckState::Pending, None),
                ("ci/b", CheckState::Failed, None),
            ]
        );
    }
}
