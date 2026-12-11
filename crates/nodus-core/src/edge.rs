//! `window.api.edge`: edge builds (spec 30, part E). For the person
//! building Nodus: main, built on this Mac a few minutes after each change
//! lands, offered as an update (`Restart · 3 changes`).
//!
//! It's offered only to a packaged Mac copy with a Nodus checkout among its
//! projects and a Developer ID Application identity of its own team in the
//! keychain (EDGE-001). While `settings.edgeBuilds.on`, the checkout's
//! repository is fetched every 2 minutes and right after one of its
//! tickets lands; whenever `origin/<default>` is ahead of this copy's
//! commit, it's built in a detached worktree at `<userData>/edge/checkout`
//! with `bundle.sh` under `nice`, and the app it makes is staged through
//! the updater's `stage_local` (EDGE-004…EDGE-008). One build runs at a
//! time. The pass after each build finds main moved meanwhile and builds
//! its newest commit, once. A build that fails keeps whatever was staged
//! before, and its commit isn't built again until main moves or the user
//! asks (EDGE-010). The updater leaves releases alone meanwhile (EDGE-003).

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use nodus_domain::{EDGE_SUBJECTS, EdgeBuild, EdgeBuilds, EdgeState, EdgeStatus, Event, Project};
use nodus_platform::env::EnvMap;
use nodus_platform::process::Capture;
use nodus_platform::runner::{RunOutput, RunRequest, Runner};
use nodus_updater::Platform;
use tokio::sync::{Notify, OnceCell, watch};

use crate::Nodus;
use crate::nodus::{Inner, lock};

/// EDGE-004: how often main is fetched while edge builds are on.
pub const FETCH_EVERY: Duration = Duration::from_secs(2 * 60);
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// A build that runs this long has hung: a cold one takes about 20 minutes.
const BUILD_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);
/// EDGE-010: how much of the log a failed build shows.
const LOG_LINES: usize = 20;
/// EDGE-006: `bundle.sh <arch>`, under `nice`, into the log.
const BUILD_SCRIPT: &str = r#"exec /usr/bin/nice -n 10 /bin/bash packaging/macos/bundle.sh "$1" >>"$2" 2>&1"#;
/// EDGE-011: the build files go only while edge builds are off.
pub const STILL_ON: &str = "Turn edge builds off first.";

/// A boxed future, so [`EdgeHost`] works behind `Arc<dyn …>`.
pub(crate) type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// This copy of Nodus, as edge builds need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ThisCopy {
    /// A packaged copy, on a Mac (EDGE-001).
    pub(crate) packaged_mac: bool,
    pub(crate) version: String,
    /// `NodusBuildCommit` from its bundle (EDGE-007).
    pub(crate) commit: Option<String>,
    /// The team that signed it.
    pub(crate) team: Option<String>,
    /// `bundle.sh`'s name for this machine's build: `arm64` or `x64`.
    pub(crate) arch: &'static str,
}

/// What edge builds need from the app around them ([`CoreEdgeHost`]; tests
/// stand in).
pub(crate) trait EdgeHost: Send + Sync + 'static {
    /// `settings.edgeBuilds`.
    fn settings(&self) -> EdgeBuilds;
    /// The projects on this app's own boards.
    fn projects(&self) -> Vec<Project>;
    /// The user's environment, for git and the build.
    fn env(&self) -> BoxFuture<'_, EnvMap>;
    /// Asked once.
    fn this_copy(&self) -> BoxFuture<'_, ThisCopy>;
    /// The updater's `stage_local` (EDGE-008).
    fn stage(&self, app: PathBuf, build: EdgeBuild) -> BoxFuture<'_, Result<(), String>>;
    /// Every change of status, for the window.
    fn emit(&self, status: EdgeStatus);
}

/// A Nodus checkout builds come from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Checkout {
    id: String,
    repo: PathBuf,
}

/// EDGE-001: what's offered, when anything is.
#[derive(Debug, Clone)]
struct Offer {
    copy: ThisCopy,
    /// The identity builds are signed with, by its SHA-1.
    identity: String,
    /// The one picked, or the only one (EDGE-002).
    checkout: Option<Checkout>,
}

#[derive(Debug, Default)]
struct Shared {
    status: EdgeStatus,
    /// Whether it was offered when last looked; None before.
    offered: Option<bool>,
    /// The commit staged now.
    staged: Option<String>,
    /// EDGE-010: the commit whose build failed last, not built again until
    /// main moves on from it or the user asks.
    failed: Option<String>,
    /// Build now: main is built even when it's staged, failed, or this copy's.
    forced: bool,
}

/// The edge builder.
pub(crate) struct Edge {
    host: Arc<dyn EdgeHost>,
    runner: Arc<dyn Runner>,
    /// `<userData>/edge`.
    dir: PathBuf,
    copy: OnceCell<ThisCopy>,
    shared: Mutex<Shared>,
    /// A pass is due: settings changed, a ticket landed, or Build now.
    wake: Arc<Notify>,
    /// `settings.edgeBuilds.on`, which a running build stops on.
    on: watch::Sender<bool>,
    /// A pass, or removing the build files: one at a time.
    work: tokio::sync::Mutex<()>,
}

impl Edge {
    pub(crate) fn new(host: Arc<dyn EdgeHost>, runner: Arc<dyn Runner>, user_data: &Path) -> Arc<Self> {
        let on = host.settings().on;
        Arc::new(Self {
            host,
            runner,
            dir: user_data.join("edge"),
            copy: OnceCell::new(),
            shared: Mutex::new(Shared::default()),
            wake: Arc::new(Notify::new()),
            on: watch::channel(on).0,
            work: tokio::sync::Mutex::new(()),
        })
    }

    /// EDGE-003: whether the updater leaves releases alone: edge builds are
    /// on, and weren't found not to be offered.
    pub(crate) fn holds_releases(&self) -> bool {
        self.host.settings().on && lock(&self.shared).offered != Some(false)
    }

    /// `edgeBuilds` changed: turned off, a build under way stops; on, a
    /// pass starts now.
    pub(crate) fn settings_changed(&self) {
        self.on.send_replace(self.host.settings().on);
        self.wake.notify_one();
    }

    /// EDGE-004: a ticket of `project_id` just landed on main.
    pub(crate) fn landed(&self, project_id: &str) {
        let settings = self.host.settings();
        let ours = lock(&self.shared).status.project.as_deref() == Some(project_id);
        if settings.on && ours {
            self.wake.notify_one();
        }
    }

    /// EDGE-010, EDGE-011: Build now and Build again: main, now, whatever
    /// was built before.
    pub(crate) fn build_now(&self) {
        {
            let mut shared = lock(&self.shared);
            shared.forced = true;
            shared.failed = None;
        }
        self.wake.notify_one();
    }

    /// The status, looked at afresh: whether it's offered, and which
    /// projects are checkouts.
    pub(crate) async fn status(&self) -> EdgeStatus {
        let env = self.host.env().await;
        if let Some(offer) = self.look(&env).await
            && let Some(checkout) = &offer.checkout
        {
            let git = Git::new(&*self.runner, env);
            self.own_commit(&git, &checkout.repo, &offer.copy).await;
        }
        lock(&self.shared).status.clone()
    }

    /// EDGE-011: how much `<userData>/edge` holds, in bytes.
    pub(crate) async fn size(&self) -> u64 {
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || folder_size(&dir))
            .await
            .unwrap_or(0)
    }

    /// EDGE-011: Remove build files: the checkout (which its repository
    /// forgets), the target folder and the log. Only while off.
    pub(crate) async fn remove_build_files(&self) -> Result<(), String> {
        if self.host.settings().on {
            return Err(STILL_ON.into());
        }
        let _work = self.work.lock().await;
        let env = self.host.env().await;
        let git = Git::new(&*self.runner, env);
        let tree = self.dir.join("checkout");
        let common = if tree.join(".git").exists() {
            git.ok(&tree, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
                .await
                .ok()
        } else {
            None
        };
        let dir = self.dir.clone();
        tokio::task::spawn_blocking(move || remove_all(&dir))
            .await
            .map_err(|err| err.to_string())?
            .map_err(|err| err.to_string())?;
        if let Some(common) = common {
            let git_dir = format!("--git-dir={common}");
            let _ = git
                .run(Path::new("/"), &[git_dir.as_str(), "worktree", "prune"], GIT_TIMEOUT)
                .await;
        }
        Ok(())
    }

    /// The state line changed: kept, and sent when it's new.
    fn set_state(&self, state: EdgeState) {
        let status = {
            let mut shared = lock(&self.shared);
            if shared.status.state == state {
                return;
            }
            shared.status.state = state;
            shared.status.clone()
        };
        self.host.emit(status);
    }

    /// The status's other fields changed: kept, and sent when they're new.
    fn set_status(&self, change: impl FnOnce(&mut EdgeStatus)) {
        let status = {
            let mut shared = lock(&self.shared);
            let before = shared.status.clone();
            change(&mut shared.status);
            if shared.status == before {
                return;
            }
            shared.status.clone()
        };
        self.host.emit(status);
    }

    async fn this_copy(&self) -> ThisCopy {
        self.copy.get_or_init(|| self.host.this_copy()).await.clone()
    }

    /// EDGE-001, EDGE-002: whether it's offered, and from which checkout.
    async fn look(&self, env: &EnvMap) -> Option<Offer> {
        let copy = self.this_copy().await;
        let git = Git::new(&*self.runner, env.clone());
        let mut checkouts = Vec::new();
        let mut identity = None;
        if copy.packaged_mac
            && let Some(team) = &copy.team
        {
            for project in self.host.projects() {
                let repo = PathBuf::from(&project.repo_path);
                if project.server.is_none() && is_nodus(&repo) && on_github(&git, &repo).await {
                    checkouts.push(Checkout { id: project.id, repo });
                }
            }
            if !checkouts.is_empty() {
                let listing = git
                    .runner
                    .run(
                        RunRequest::new("/usr/bin/security")
                            .args(["find-identity", "-v", "-p", "codesigning"])
                            .env(git.env.clone())
                            .timeout(GIT_TIMEOUT),
                    )
                    .await;
                identity = listing.ok().and_then(|out| developer_id(&out.stdout_text(), team));
            }
        }
        let offered = identity.is_some();
        let settings = self.host.settings();
        let checkout = offered.then(|| pick(settings.project.as_deref(), &checkouts)).flatten();
        lock(&self.shared).offered = Some(offered);
        self.set_status(|status| {
            status.offered = offered;
            status.projects = if offered {
                checkouts.iter().map(|c| c.id.clone()).collect()
            } else {
                Vec::new()
            };
            status.project = checkout.as_ref().map(|c| c.id.clone());
        });
        Some(Offer {
            copy,
            identity: identity?,
            checkout,
        })
    }

    /// EDGE-007: this copy's commit: its bundle's, or the one its tag
    /// `v<version>` points at. EDGE-012: a commit other than its tag's is a
    /// copy built from main.
    async fn own_commit(&self, git: &Git<'_>, repo: &Path, copy: &ThisCopy) -> Option<String> {
        let tag = format!("v{}^{{commit}}", copy.version);
        let tagged = git.ok(repo, &["rev-parse", "--verify", "-q", &tag]).await.ok();
        let edge = copy.commit.clone().filter(|commit| Some(commit) != tagged.as_ref());
        self.set_status(|status| status.edge_commit = edge);
        copy.commit.clone().or(tagged)
    }

    /// One look at main, and a build when it's ahead (EDGE-004). True when
    /// a build ran, so the next pass comes at once: main may have moved
    /// meanwhile.
    async fn pass(&self) -> bool {
        let _work = self.work.lock().await;
        let on = self.host.settings().on;
        self.on.send_replace(on);
        if !on {
            lock(&self.shared).forced = false;
            self.set_state(EdgeState::Off);
            return false;
        }
        let env = self.host.env().await;
        let Some(offer) = self.look(&env).await else {
            self.set_state(EdgeState::Off);
            return false;
        };
        let Some(checkout) = offer.checkout.clone() else {
            self.set_state(EdgeState::ChooseProject);
            return false;
        };
        if matches!(lock(&self.shared).status.state, EdgeState::Off | EdgeState::ChooseProject) {
            self.set_state(EdgeState::Checking);
        }
        let git = Git::new(&*self.runner, env.clone());
        let repo = &checkout.repo;
        if let Err(why) = git.fetch(repo).await {
            tracing::warn!("[edge] fetch failed {why}");
        }
        let default = git.default_branch(repo).await;
        let Ok(main) = git
            .ok(repo, &["rev-parse", "--verify", "-q", &format!("origin/{default}^{{commit}}")])
            .await
        else {
            tracing::warn!("[edge] no origin/{default} in {}", repo.display());
            return false;
        };
        let own = self.own_commit(&git, repo, &offer.copy).await;
        let (staged, failed, forced) = {
            let mut shared = lock(&self.shared);
            let forced = std::mem::take(&mut shared.forced);
            (shared.staged.clone(), shared.failed.clone(), forced)
        };
        let count = match &own {
            Some(own) => git
                .ok(repo, &["rev-list", "--count", &format!("{own}..{main}")])
                .await
                .ok()
                .and_then(|count| count.parse::<u32>().ok()),
            // No commit to count from: main counts as ahead.
            None => None,
        };
        if !forced {
            if staged.as_deref() == Some(main.as_str()) || failed.as_deref() == Some(main.as_str()) {
                return false;
            }
            if own.as_deref() == Some(main.as_str()) || count == Some(0) {
                self.set_state(EdgeState::UpToDate { commit: main });
                return false;
            }
        }
        self.build(&git, &checkout, &offer, &main, own.as_deref(), count.unwrap_or(0), &env)
            .await;
        true
    }

    /// EDGE-005…EDGE-010: builds `commit` and stages it, or says it failed.
    #[allow(clippy::too_many_arguments)]
    async fn build(
        &self,
        git: &Git<'_>,
        checkout: &Checkout,
        offer: &Offer,
        commit: &str,
        own: Option<&str>,
        count: u32,
        env: &EnvMap,
    ) {
        self.set_state(EdgeState::Building {
            commit: commit.to_owned(),
            since: crate::projects::now_ms(),
        });
        let log = self.dir.join("build.log");
        let mut on = self.on.subscribe();
        let made = tokio::select! {
            made = self.make(git, checkout, offer, commit, env, &log) => made,
            _ = on.wait_for(|on| !on) => {
                append(&log, "▸ Stopped: edge builds were turned off");
                self.set_state(EdgeState::Off);
                return;
            }
        };
        let app = match made {
            Ok(app) => app,
            Err(why) => return self.failed(commit, &log, &why),
        };
        let subjects = match own {
            Some(own) => git
                .ok(
                    &checkout.repo,
                    &[
                        "log",
                        "--format=%s",
                        "-n",
                        &EDGE_SUBJECTS.to_string(),
                        &format!("{own}..{commit}"),
                    ],
                )
                .await
                .map(|text| text.lines().map(str::to_owned).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let build = EdgeBuild {
            commit: commit.to_owned(),
            count,
            subjects,
        };
        match self.host.stage(app, build).await {
            Ok(()) => {
                append(&log, "✓ Staged: restart to use it");
                {
                    let mut shared = lock(&self.shared);
                    shared.staged = Some(commit.to_owned());
                    shared.failed = None;
                }
                self.set_state(EdgeState::Ready {
                    commit: commit.to_owned(),
                    count,
                });
            }
            Err(why) => self.failed(commit, &log, &format!("The build couldn’t be staged: {why}")),
        }
    }

    /// EDGE-005, EDGE-006: the checkout at `commit`, then `bundle.sh`. The
    /// app it made, or why not.
    async fn make(
        &self,
        git: &Git<'_>,
        checkout: &Checkout,
        offer: &Offer,
        commit: &str,
        env: &EnvMap,
        log: &Path,
    ) -> Result<PathBuf, String> {
        std::fs::create_dir_all(&self.dir).map_err(|err| err.to_string())?;
        std::fs::write(log, format!("▸ Building {commit} of main\n")).map_err(|err| err.to_string())?;
        let tree = self.dir.join("checkout");
        self.check_out(git, &checkout.repo, &tree, commit).await?;
        let mut env = env.clone();
        // No notarizing (EDGE-006).
        env.retain(|key, _| !key.starts_with("APPLE_"));
        env.insert("NODUS_SIGN_IDENTITY".into(), offer.identity.clone());
        env.insert("NODUS_BUILD_COMMIT".into(), commit.to_owned());
        env.insert(
            "CARGO_TARGET_DIR".into(),
            self.dir.join("target").to_string_lossy().into_owned(),
        );
        let arch = offer.copy.arch;
        let request = RunRequest::new("/bin/sh")
            .args(["-c", BUILD_SCRIPT, "nodus-edge", arch])
            .arg(log.to_string_lossy())
            .cwd(&tree)
            .env(env)
            .stdout(Capture::Ignore)
            .stderr(Capture::Ignore)
            .timeout(BUILD_TIMEOUT);
        let out = self.runner.run(request).await.map_err(|err| err.to_string())?;
        if out.timed_out {
            return Err("The build ran for 2 hours and was stopped.".into());
        }
        if !out.succeeded() {
            return Err(match out.code() {
                Some(code) => format!("bundle.sh exited with code {code}."),
                None => "bundle.sh was stopped.".into(),
            });
        }
        let app = tree.join("dist").join(format!("mac-{arch}")).join("Nodus.app");
        if !app.is_dir() {
            return Err(format!("bundle.sh made no {}.", app.display()));
        }
        Ok(app)
    }

    /// EDGE-005: the detached worktree at `tree`, made once and kept warm,
    /// moved to `commit`. One that's gone or another repository's is made again.
    async fn check_out(&self, git: &Git<'_>, repo: &Path, tree: &Path, commit: &str) -> Result<(), String> {
        let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let ours = tree.join(".git").exists() && {
            let (theirs, mine) = tokio::join!(git.ok(repo, &common), git.ok(tree, &common));
            matches!((theirs, mine), (Ok(a), Ok(b)) if a == b)
        };
        let tree_arg = tree.to_string_lossy();
        if !ours {
            remove_all(tree).map_err(|err| err.to_string())?;
            let _ = git.run(repo, &["worktree", "prune"], GIT_TIMEOUT).await;
            git.ok(repo, &["worktree", "add", "--detach", &tree_arg, commit])
                .await
                .map_err(|why| format!("Couldn’t make the edge checkout: {why}"))?;
        }
        git.ok(tree, &["checkout", "--detach", "--force", commit])
            .await
            .map_err(|why| format!("Couldn’t check out {commit}: {why}"))?;
        Ok(())
    }

    /// EDGE-010: the build of `commit` failed; whatever was staged stays.
    fn failed(&self, commit: &str, log: &Path, why: &str) {
        tracing::warn!("[edge] the build of {commit} failed: {why}");
        append(log, why);
        lock(&self.shared).failed = Some(commit.to_owned());
        self.set_state(EdgeState::Failed {
            commit: commit.to_owned(),
            log: last_lines(log, LOG_LINES),
        });
    }
}

/// EDGE-004: a pass at once, then one every 2 minutes or when woken while
/// on, and only when woken while off. Ends with the core.
pub(crate) async fn follow(edge: Weak<Edge>) {
    let Some(wake) = edge.upgrade().map(|edge| Arc::clone(&edge.wake)) else {
        return;
    };
    loop {
        let (built, on) = {
            let Some(this) = edge.upgrade() else { return };
            let built = this.pass().await;
            (built, this.host.settings().on)
        };
        if built {
            continue;
        }
        if on {
            tokio::select! {
                () = wake.notified() => {}
                () = tokio::time::sleep(FETCH_EVERY) => {}
            }
        } else {
            wake.notified().await;
        }
    }
}

/// Git as edge builds run it: the core's runner, the user's environment,
/// never asking for a password.
struct Git<'a> {
    runner: &'a dyn Runner,
    env: EnvMap,
}

impl<'a> Git<'a> {
    fn new(runner: &'a dyn Runner, mut env: EnvMap) -> Self {
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        Self { runner, env }
    }

    async fn run(&self, cwd: &Path, args: &[&str], timeout: Duration) -> Result<RunOutput, String> {
        let request = RunRequest::new("git")
            .args(args.iter().copied())
            .cwd(cwd)
            .env(self.env.clone())
            .timeout(timeout);
        self.runner.run(request).await.map_err(|err| err.to_string())
    }

    /// Its output, trimmed, or git's last line when it fails.
    async fn ok(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = self.run(cwd, args, GIT_TIMEOUT).await?;
        if out.succeeded() {
            return Ok(out.stdout_text().trim().to_owned());
        }
        let said = out.stderr_text();
        let last = said.lines().rev().map(str::trim).find(|line| !line.is_empty());
        Err(last.map_or_else(|| format!("git {} failed", args.join(" ")), str::to_owned))
    }

    async fn fetch(&self, repo: &Path) -> Result<(), String> {
        let out = self.run(repo, &["fetch", "--quiet", "origin"], FETCH_TIMEOUT).await?;
        if out.succeeded() {
            Ok(())
        } else {
            Err(out.stderr_text().trim().to_owned())
        }
    }

    /// The repository's default branch, from `origin/HEAD`; `main` without one.
    async fn default_branch(&self, repo: &Path) -> String {
        self.ok(repo, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .await
            .ok()
            .and_then(|head| head.strip_prefix("origin/").map(str::to_owned))
            .filter(|branch| !branch.is_empty())
            .unwrap_or_else(|| "main".into())
    }
}

/// EDGE-001: a Nodus checkout's folder has `packaging/macos/bundle.sh` and
/// `crates/nodus/Cargo.toml`.
fn is_nodus(repo: &Path) -> bool {
    repo.join("packaging/macos/bundle.sh").is_file() && repo.join("crates/nodus/Cargo.toml").is_file()
}

/// EDGE-001: its origin is on GitHub.
async fn on_github(git: &Git<'_>, repo: &Path) -> bool {
    git.ok(repo, &["remote", "get-url", "origin"])
        .await
        .is_ok_and(|url| url.contains("github.com"))
}

/// EDGE-002: the checkout picked, while it's still one; else the only one.
fn pick(picked: Option<&str>, checkouts: &[Checkout]) -> Option<Checkout> {
    if let Some(found) = picked.and_then(|id| checkouts.iter().find(|c| c.id == id)) {
        return Some(found.clone());
    }
    match checkouts {
        [only] => Some(only.clone()),
        _ => None,
    }
}

/// EDGE-001: the `Developer ID Application` identity of `team` in `security
/// find-identity -v -p codesigning`'s list, by its SHA-1, which names it
/// even when two have the same name.
fn developer_id(listing: &str, team: &str) -> Option<String> {
    let team = format!("({team})\"");
    listing.lines().find_map(|line| {
        let (_, rest) = line.trim().split_once(") ")?;
        let (hash, name) = rest.split_once(' ')?;
        (name.starts_with("\"Developer ID Application:") && name.ends_with(&team)).then(|| hash.to_owned())
    })
}

/// Adds a line to the log, as the build's own output goes there.
fn append(log: &Path, line: &str) {
    use std::io::Write as _;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log) {
        let _ = writeln!(file, "{line}");
    }
}

/// The last `n` lines of a file that has any.
fn last_lines(path: &Path, n: usize) -> Vec<String> {
    let text = std::fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
    let text = text.unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|&line| line.to_owned())
        .collect()
}

/// How many bytes a folder holds, its symlinks not followed.
fn folder_size(path: &Path) -> u64 {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return 0;
    };
    if !meta.is_dir() {
        return meta.len();
    }
    std::fs::read_dir(path)
        .map(|entries| entries.filter_map(Result::ok).map(|entry| folder_size(&entry.path())).sum())
        .unwrap_or(0)
}

/// Removes a folder and all it holds; one that isn't there is fine.
fn remove_all(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The app as edge builds need it.
pub(crate) struct CoreEdgeHost(pub(crate) Weak<Inner>);

impl EdgeHost for CoreEdgeHost {
    fn settings(&self) -> EdgeBuilds {
        self.0
            .upgrade()
            .map(|core| core.store.read(|state| state.settings.edge_builds.clone()))
            .unwrap_or_default()
    }

    fn projects(&self) -> Vec<Project> {
        self.0
            .upgrade()
            .map(|core| core.store.read(|state| state.projects.clone()))
            .unwrap_or_default()
    }

    fn env(&self) -> BoxFuture<'_, EnvMap> {
        Box::pin(async move {
            match self.0.upgrade() {
                Some(core) => core.env().await.spawn_env(),
                None => EnvMap::new(),
            }
        })
    }

    fn this_copy(&self) -> BoxFuture<'_, ThisCopy> {
        Box::pin(async move {
            let updater = self.0.upgrade().map(|core| Arc::clone(&core.updater));
            let packaged_mac = updater
                .as_ref()
                .is_some_and(|u| u.packaged() && u.platform() == Platform::Mac);
            let (commit, team) = match &updater {
                Some(updater) if packaged_mac => (updater.own_commit().await, updater.own_team().await),
                _ => (None, None),
            };
            ThisCopy {
                packaged_mac,
                version: crate::VERSION.into(),
                commit,
                team,
                arch: if updater.is_some_and(|u| u.arm64_machine()) {
                    "arm64"
                } else {
                    "x64"
                },
            }
        })
    }

    fn stage(&self, app: PathBuf, build: EdgeBuild) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async move {
            let updater = self
                .0
                .upgrade()
                .map(|core| Arc::clone(&core.updater))
                .ok_or_else(|| nodus_updater::QUITTING.to_owned())?;
            updater.stage_local(&app, build).await
        })
    }

    fn emit(&self, status: EdgeStatus) {
        if let Some(core) = self.0.upgrade() {
            let _ = core.events.send(Event::EdgeStatus(status));
        }
    }
}

/// `window.api.edge`: edge builds, for Settings › Updates (EDGE-011). They
/// turn on and off, and their project is picked, with `settings.update`'s
/// `edgeBuilds`. Every change of status arrives as `Event::EdgeStatus`.
pub struct EdgeApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl EdgeApi<'_> {
    /// Where edge builds stand, looked at afresh: whether Settings shows
    /// them at all (EDGE-001), the Nodus checkouts, and the state line.
    pub async fn status(&self) -> EdgeStatus {
        self.nodus.on_core(self.nodus.inner.edge.status()).await
    }

    /// `Build now`, and EDGE-010's `Build again`.
    pub fn build_now(&self) {
        self.nodus.inner.edge.build_now();
    }

    /// EDGE-011: how big `<userData>/edge` is, in bytes.
    pub async fn size(&self) -> u64 {
        self.nodus.on_core(self.nodus.inner.edge.size()).await
    }

    /// EDGE-011: `Remove build files`, only while edge builds are off
    /// ([`STILL_ON`] otherwise).
    pub async fn remove_build_files(&self) -> Result<(), String> {
        self.nodus.on_core(self.nodus.inner.edge.remove_build_files()).await
    }

    /// EDGE-004: a ticket of `project_id` landed on main, so main is
    /// fetched now rather than in up to 2 minutes (LAND-014).
    pub fn landed(&self, project_id: &str) {
        self.nodus.inner.edge.landed(project_id);
    }
}
