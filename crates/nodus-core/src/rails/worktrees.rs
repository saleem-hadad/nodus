//! A ticket's own worktree (RAIL-070…RAIL-076). Nodus makes it before the
//! ticket's session starts, where Claude Code would make a card's
//! (`<repository>/.claude/worktrees/nodus-<first 8 of the session's id>`,
//! SESS-217), on a branch of the ticket's own, so the session's
//! `--worktree nodus-<…>` goes into it: Claude Code 2.1.281 reuses a
//! worktree of that name on the branch it's on, and locks it as it does its
//! own (probed). Its branch starts from the repository's base, or stacks on
//! what the ticket needs, or on the ticket it's a copy of; on a rail that
//! lands on main, always from `origin/<default>`, fetched then (30
//! LAND-010). The ticket keeps it as it moves on, and it goes as any
//! card's does once the last session that has it is taken off the board
//! (SESS-220).
//!
//! On a server (SRV-223) a ticket's worktree is where a server card's goes,
//! `projects/<slug>/worktrees/<first 8 of the session's id>`, made through
//! the session host with the App's credential helper; the card's setup,
//! trust and preview port follow as for any card (`hosting.rs`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nodus_board::rails::text;
use nodus_domain::{BoardTicket, PrState, Project, ProjectGithub, TicketWorktree};
use nodus_platform::env::EnvMap;
use nodus_platform::runner::{RunOutput, RunRequest, Runner};
use nodus_sessions::worktree;
use nodus_store::BoardState;

use crate::hosting::{GIT_TIMEOUT, Hosted, project_home, short_id};
use crate::nodus::{Inner, lock};

/// RAIL-070: why a ticket can't get its worktree in a folder Claude Code
/// doesn't trust yet.
pub(crate) const UNTRUSTED: &str =
    "Claude Code doesn’t trust this folder yet. Start a session in it, accept, then retry.";
/// RAIL-073: a project's repository is fetched at most this often.
const FETCH_EVERY: Duration = Duration::from_secs(60);
pub(crate) const FETCH_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// Git as these commands run it: the core's runner, the user's environment,
/// never asking for a password.
pub(crate) struct GitIn<'a> {
    runner: &'a dyn Runner,
    env: EnvMap,
}

impl<'a> GitIn<'a> {
    pub(crate) fn new(runner: &'a dyn Runner, mut env: EnvMap) -> Self {
        env.insert("GIT_TERMINAL_PROMPT".into(), "0".into());
        Self { runner, env }
    }

    pub(crate) async fn run(&self, cwd: &Path, args: &[&str], timeout: Duration) -> Result<RunOutput, String> {
        let request = RunRequest::new("git")
            .args(args.iter().copied())
            .cwd(cwd)
            .env(self.env.clone())
            .timeout(timeout);
        self.runner.run(request).await.map_err(|err| err.to_string())
    }

    /// 28 CHECK-012, CHECK-017: the commit a checkout is at; None outside
    /// a git repository, or before its first commit.
    pub(crate) async fn head(&self, cwd: &Path) -> Option<String> {
        let head = self.ok(cwd, &["rev-parse", "--verify", "-q", "HEAD"]).await.ok()?;
        Some(head.trim().to_owned()).filter(|h| !h.is_empty())
    }

    /// 28 CHECK-064: whether git knows a commit by this name here.
    pub(crate) async fn knows(&self, cwd: &Path, name: &str) -> bool {
        let commit = format!("{name}^{{commit}}");
        self.ok(cwd, &["rev-parse", "--verify", "-q", &commit]).await.is_ok()
    }

    /// Its output, or git's last line when it fails.
    pub(crate) async fn ok(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = self.run(cwd, args, GIT_TIMEOUT).await?;
        if out.succeeded() {
            return Ok(out.stdout_text());
        }
        Err(git_said(&out).unwrap_or_else(|| format!("git {} failed", args.first().unwrap_or(&""))))
    }
}

/// What git printed last: on its errors, else on its output (where a merge
/// says it stopped).
pub(crate) fn git_said(out: &RunOutput) -> Option<String> {
    [out.stderr_text(), out.stdout_text()].into_iter().find_map(|text| {
        text.lines()
            .rev()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .map(str::to_owned)
    })
}

/// Where a ticket's branch starts (RAIL-072, RAIL-073).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Start {
    /// What `git worktree add` cuts it from.
    pub(crate) point: String,
    /// The branch its pull request goes into.
    pub(crate) base: String,
    /// The other needs' branches, merged in in the order they were done.
    pub(crate) merge: Vec<String>,
}

/// RAIL-073: the repository's base: `origin/<default>`, its pull requests
/// going into `<default>`; with no remote or no such ref, the main
/// checkout's own branch. Whether it has a remote to fetch.
pub(crate) async fn repository_base(git: &GitIn<'_>, root: &Path) -> Result<(Start, bool), String> {
    let remote = git
        .ok(root, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .await
        .ok()
        .map(|head| head.trim().to_owned())
        .filter(|head| head.starts_with("origin/") && head.len() > "origin/".len());
    if let Some(head) = remote {
        let default = head["origin/".len()..].to_owned();
        return Ok((
            Start {
                point: head,
                base: default,
                merge: Vec::new(),
            },
            true,
        ));
    }
    let branch = git.ok(root, &["rev-parse", "--abbrev-ref", "HEAD"]).await?;
    let branch = branch.trim().to_owned();
    Ok((
        Start {
            point: branch.clone(),
            base: branch,
            merge: Vec::new(),
        },
        false,
    ))
}

/// RAIL-072: where a ticket stacks: on the branch of the ticket it's a copy
/// of, which is also its base; or on the branch of the need done last,
/// with the other needs' merged in. A need with no branch of its own, not
/// done yet, or whose pull requests are all merged, isn't stacked on. None
/// for the repository's base.
pub(crate) fn stacking(board: &BoardState, ticket: &BoardTicket) -> Option<Start> {
    if let Some(original) = ticket.copied_from.as_deref().and_then(|id| board.tickets.get(id))
        && let Some(worktree) = &original.worktree
    {
        return Some(Start {
            point: worktree.branch.clone(),
            base: worktree.branch.clone(),
            merge: Vec::new(),
        });
    }
    let mut needs: Vec<(f64, &str)> = ticket
        .needs
        .iter()
        .filter_map(|id| board.tickets.get(id))
        .filter(|need| !merged(board, need))
        .filter_map(|need| Some((need.done_at?, need.worktree.as_ref()?.branch.as_str())))
        .collect();
    needs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (_, last) = needs.pop()?;
    Some(Start {
        point: last.to_owned(),
        base: last.to_owned(),
        merge: needs.into_iter().map(|(_, b)| b.to_owned()).collect(),
    })
}

/// RAIL-072: a need counts as merged when its sessions' cards have pull
/// requests (19 DRAWER-012) and every one of them is merged.
fn merged(board: &BoardState, ticket: &BoardTicket) -> bool {
    let prs: Vec<_> = ticket
        .sessions
        .iter()
        .filter_map(|s| board.nodes.get(s))
        .flat_map(nodus_domain::BoardNode::prs)
        .collect();
    !prs.is_empty() && prs.iter().all(|p| p.state == Some(PrState::Merged))
}

/// RAIL-071: a ticket's worktree at `path`, made in the repository at
/// `root` from `start`: `nodus/t-41-<slug>` (with the first 4 of the
/// ticket's id when that branch exists). RAIL-072: the other needs are
/// merged in; one that stops on a conflict is aborted and the worktree
/// taken away.
pub(crate) async fn make_worktree(
    git: &GitIn<'_>,
    root: &Path,
    ticket: &BoardTicket,
    path: &str,
    start: &Start,
) -> Result<TicketWorktree, String> {
    let mut branch = text::ticket_branch(ticket, false);
    let exists = git
        .ok(
            root,
            &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")],
        )
        .await
        .is_ok();
    if exists {
        branch = text::ticket_branch(ticket, true);
    }
    git.ok(root, &["worktree", "add", "-b", &branch, path, &start.point])
        .await
        .map_err(|why| format!("Couldn’t start its session: {why}"))?;
    let folder = PathBuf::from(path);
    for other in &start.merge {
        let out = git.run(&folder, &["merge", "--no-edit", other], GIT_TIMEOUT).await?;
        if out.succeeded() {
            continue;
        }
        let why = git_said(&out).unwrap_or_else(|| "git merge failed".to_owned());
        let _ = git.run(&folder, &["merge", "--abort"], GIT_TIMEOUT).await;
        let _ = git
            .run(root, &["worktree", "remove", "--force", "--force", path], GIT_TIMEOUT)
            .await;
        let _ = git.run(root, &["branch", "-D", &branch], GIT_TIMEOUT).await;
        return Err(format!("What it needs doesn’t merge cleanly: {why}"));
    }
    Ok(TicketWorktree {
        path: path.to_owned(),
        branch,
        base: start.base.clone(),
    })
}

impl Inner {
    /// RAIL-070…RAIL-073: the worktree a ticket starts its session
    /// `session_id` in, and where its branch started. None for a project
    /// outside a git repository, which runs its tickets in its folder. Fails
    /// with what the ticket's reason says: a folder Claude Code doesn't
    /// trust, needs that don't merge, or git's own words.
    pub(crate) async fn ticket_worktree(
        &self,
        project: &Project,
        ticket: &BoardTicket,
        session_id: &str,
    ) -> Result<Option<(TicketWorktree, String)>, String> {
        // SRV-223: on a server, where a card's worktree goes.
        if let (Some(hosted), Some(github)) = (self.hosted(), project.github()) {
            return self
                .server_ticket_worktree(hosted, project, &github, ticket, session_id)
                .await
                .map(Some);
        }
        let folder = PathBuf::from(&project.repo_path);
        let Some(root) = worktree::git_root(&folder) else {
            return Ok(None);
        };
        let env = self.env().await;
        if !crate::worktrees::claude_trusts(&env, &folder, &root).await {
            return Err(UNTRUSTED.to_owned());
        }
        let git = GitIn::new(self.runner.as_ref(), env.spawn_env());
        // 30 LAND-010: a landing rail's tickets start from main, fetched now,
        // and never stack: a need of one is done only once it's on main.
        let (lands, stacked) = self.store.read(|state| {
            let board = state.board(&project.id);
            let lands = board
                .and_then(|b| b.rails.get(&ticket.rail))
                .is_some_and(nodus_domain::BoardRail::lands_on_main);
            (lands, board.filter(|_| !lands).and_then(|b| stacking(b, ticket)))
        });
        let start = match stacked {
            Some(start) => start,
            None => {
                let (start, remote) = repository_base(&git, &root)
                    .await
                    .map_err(|why| format!("Couldn’t start its session: {why}"))?;
                match remote {
                    true if lands => {
                        if let Err(why) = super::land::fetch(&git, &root, &start.base).await {
                            tracing::warn!("[rails] fetch failed {why}");
                        }
                    }
                    true => self.fetch_now_and_then(&git, &project.id, &root).await,
                    false => {}
                }
                start
            }
        };
        let path = worktree::for_card(&root, session_id).path;
        let made = make_worktree(&git, &root, ticket, &path, &start).await?;
        Ok(Some((made, start.point)))
    }

    /// SRV-223: a ticket's worktree on a server project from GitHub, at
    /// `projects/<slug>/worktrees/<first 8 of the session's id>`, made in
    /// the session host as `nodus-run`. It stacks as RAIL-072 says, else
    /// starts from `origin/<default>` after a fetch through the App's
    /// credential helper. Merging needs in commits as the App's bot, as a
    /// ticket's work is nobody's (SRV-228).
    async fn server_ticket_worktree(
        &self,
        hosted: &Hosted,
        project: &Project,
        github: &ProjectGithub,
        ticket: &BoardTicket,
        session_id: &str,
    ) -> Result<(TicketWorktree, String), String> {
        let root = PathBuf::from(&project.repo_path);
        let (mut env, _job) = self.job_env(hosted, github).await;
        if let Some(bot) = hosted.hosting.committer().await {
            for (key, value) in [
                ("GIT_AUTHOR_NAME", &bot.name),
                ("GIT_AUTHOR_EMAIL", &bot.email),
                ("GIT_COMMITTER_NAME", &bot.name),
                ("GIT_COMMITTER_EMAIL", &bot.email),
            ] {
                env.insert(key.to_owned(), value.clone());
            }
        }
        let git = GitIn::new(self.runner.as_ref(), env);
        let stacked = self
            .store
            .read(|state| state.board(&project.id).and_then(|board| stacking(board, ticket)));
        let start = match stacked {
            Some(start) => start,
            None => {
                self.fetch_now_and_then(&git, &project.id, &root).await;
                Start {
                    point: format!("origin/{}", github.default_branch),
                    base: github.default_branch.clone(),
                    merge: Vec::new(),
                }
            }
        };
        let path = project_home(project)
            .join("worktrees")
            .join(short_id(session_id, 8))
            .to_string_lossy()
            .into_owned();
        let made = make_worktree(&git, &root, ticket, &path, &start).await?;
        Ok((made, start.point))
    }

    /// RAIL-071, TICKET-015: the base a dropped card's worktree's pull
    /// request goes into: the repository's (RAIL-073). None outside one.
    pub(crate) async fn base_branch(&self, project: &Project) -> Option<String> {
        let root = worktree::git_root(Path::new(&project.repo_path))?;
        let env = self.env().await;
        let git = GitIn::new(self.runner.as_ref(), env.spawn_env());
        repository_base(&git, &root).await.ok().map(|(start, _)| start.base)
    }

    /// RAIL-073: `git fetch --prune origin`, at most once a minute a
    /// project. A failure is logged, and the branch is cut from what was
    /// fetched last.
    async fn fetch_now_and_then(&self, git: &GitIn<'_>, project_id: &str, root: &Path) {
        {
            let mut fetched = lock(&self.rails.fetched);
            if fetched.get(project_id).is_some_and(|at| at.elapsed() < FETCH_EVERY) {
                return;
            }
            fetched.insert(project_id.to_owned(), Instant::now());
        }
        match git.run(root, &["fetch", "--prune", "origin"], FETCH_TIMEOUT).await {
            Ok(out) if out.succeeded() => {}
            Ok(out) => tracing::warn!("[rails] fetch failed {}", git_said(&out).unwrap_or_default()),
            Err(err) => tracing::warn!("[rails] fetch failed {err}"),
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::sync::Arc;

    use nodus_domain::{BoardNode, CardPr};
    #[cfg(unix)]
    use nodus_platform::runner::LocalRunner;
    use serde_json::json;

    use super::*;

    // Git runs in a temp repository; like the other git tests here, only on unix.
    #[cfg(unix)]
    /// Git as a test runs it: the test's own PATH (so git is found on every
    /// platform), none of the caller's `GIT_*` settings, an empty config in
    /// place of the user's and the system's, and a fixed author.
    fn test_env(home: &Path) -> EnvMap {
        let config = home.join("gitconfig");
        std::fs::write(&config, "").unwrap();
        let mut env: EnvMap = std::env::vars().filter(|(k, _)| !k.starts_with("GIT_")).collect();
        let home = home.to_string_lossy().into_owned();
        let config = config.to_string_lossy().into_owned();
        for (k, v) in [
            ("HOME", home.as_str()),
            ("USERPROFILE", home.as_str()),
            ("GIT_CONFIG_GLOBAL", config.as_str()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@example.com"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@example.com"),
        ] {
            env.insert(k.to_owned(), v.to_owned());
        }
        env
    }

    #[cfg(unix)]
    struct Repo {
        _dir: tempfile::TempDir,
        root: PathBuf,
        runner: Arc<LocalRunner>,
        env: EnvMap,
    }

    #[cfg(unix)]
    impl Repo {
        /// A repository on `main` with one commit, cloned from a bare
        /// `origin` when `remote`.
        async fn new(remote: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().canonicalize().unwrap();
            let env = test_env(&base);
            let repo = Self {
                root: base.join("shop"),
                _dir: dir,
                runner: Arc::new(LocalRunner),
                env,
            };
            if remote {
                repo.at(&base, &["init", "-q", "--bare", "-b", "main", "origin.git"])
                    .await;
                repo.at(&base, &["clone", "-q", "origin.git", "shop"]).await;
                repo.write("README.md", "shop\n");
                repo.git(&["add", "-A"]).await;
                repo.git(&["commit", "-qm", "First"]).await;
                repo.git(&["push", "-q", "origin", "main"]).await;
                repo.git(&["remote", "set-head", "origin", "main"]).await;
            } else {
                std::fs::create_dir_all(&repo.root).unwrap();
                repo.git(&["init", "-q", "-b", "trunk"]).await;
                repo.write("README.md", "shop\n");
                repo.git(&["add", "-A"]).await;
                repo.git(&["commit", "-qm", "First"]).await;
            }
            repo
        }

        fn git_in(&self) -> GitIn<'_> {
            GitIn::new(self.runner.as_ref(), self.env.clone())
        }

        async fn at(&self, dir: &Path, args: &[&str]) -> String {
            self.git_in()
                .ok(dir, args)
                .await
                .unwrap_or_else(|e| panic!("git {args:?}: {e}"))
        }

        async fn git(&self, args: &[&str]) -> String {
            self.at(&self.root, args).await
        }

        fn write(&self, file: &str, text: &str) {
            std::fs::write(self.root.join(file), text).unwrap();
        }

        /// A commit on a new branch `name`, from `from`, changing `file`.
        async fn branch(&self, name: &str, from: &str, file: &str, text: &str) {
            self.git(&["checkout", "-q", "-b", name, from]).await;
            self.write(file, text);
            self.git(&["add", "-A"]).await;
            self.git(&["commit", "-qm", name]).await;
            self.git(&["checkout", "-q", "-"]).await;
        }
    }

    fn ticket(id: &str, number: u32, title: &str) -> BoardTicket {
        serde_json::from_value(json!({
            "id": id, "number": number, "title": title, "brief": "Do it.",
            "source": { "kind": "you" }, "rail": "r", "status": "waiting",
            "since": 1, "createdAt": 1
        }))
        .unwrap()
    }

    fn done_with_branch(id: &str, number: u32, branch: &str, done_at: f64) -> BoardTicket {
        let mut t = ticket(id, number, id);
        t.status = nodus_domain::TicketStatus::Done;
        t.done_at = Some(done_at);
        t.worktree = Some(TicketWorktree {
            path: format!("/w/{id}"),
            branch: branch.into(),
            base: "main".into(),
        });
        t
    }

    #[cfg(unix)]
    const SESSION: &str = "0123abcd-0000-4000-8000-000000000001";

    #[cfg(unix)]
    #[tokio::test]
    async fn rail_073_the_base_is_origins_default_branch() {
        let repo = Repo::new(true).await;
        let (start, remote) = repository_base(&repo.git_in(), &repo.root).await.unwrap();
        assert!(remote);
        assert_eq!((start.point.as_str(), start.base.as_str()), ("origin/main", "main"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rail_073_without_a_remote_the_base_is_the_checkouts_branch() {
        let repo = Repo::new(false).await;
        let (start, remote) = repository_base(&repo.git_in(), &repo.root).await.unwrap();
        assert!(!remote);
        assert_eq!((start.point.as_str(), start.base.as_str()), ("trunk", "trunk"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rail_071_a_ticket_gets_a_branch_of_its_own_where_claude_code_looks() {
        let repo = Repo::new(true).await;
        let t = ticket("c0ffee12-0000-4000-8000-000000000000", 41, "Export as CSV");
        let (start, _) = repository_base(&repo.git_in(), &repo.root).await.unwrap();
        let path = worktree::for_card(&repo.root, SESSION).path;
        let made = make_worktree(&repo.git_in(), &repo.root, &t, &path, &start)
            .await
            .unwrap();
        assert_eq!(made.branch, "nodus/t-41-export-as-csv");
        assert_eq!(made.base, "main");
        assert_eq!(
            PathBuf::from(&made.path),
            repo.root.join(".claude/worktrees/nodus-0123abcd")
        );
        let on = repo.at(Path::new(&made.path), &["branch", "--show-current"]).await;
        assert_eq!(on.trim(), "nodus/t-41-export-as-csv");

        // A branch of that name already: the ticket's id tells them apart.
        let again = make_worktree(
            &repo.git_in(),
            &repo.root,
            &t,
            &worktree::for_card(&repo.root, "99999999-0000-4000-8000-000000000001").path,
            &start,
        )
        .await
        .unwrap();
        assert_eq!(again.branch, "nodus/t-41-export-as-csv-c0ff");
    }

    #[test]
    fn rail_072_a_copy_starts_from_its_originals_branch() {
        let mut board = BoardState::default();
        let original = done_with_branch("o", 1, "nodus/t-1-x", 5.0);
        board.tickets.insert("o".into(), original);
        let mut copy = ticket("c", 2, "x");
        copy.copied_from = Some("o".into());
        let start = stacking(&board, &copy).unwrap();
        assert_eq!(
            (start.point.as_str(), start.base.as_str()),
            ("nodus/t-1-x", "nodus/t-1-x")
        );
        assert!(start.merge.is_empty());
    }

    #[test]
    fn rail_072_it_stacks_on_the_need_done_last_and_merges_the_others() {
        let mut board = BoardState::default();
        board
            .tickets
            .insert("a".into(), done_with_branch("a", 1, "nodus/t-1-a", 20.0));
        board
            .tickets
            .insert("b".into(), done_with_branch("b", 2, "nodus/t-2-b", 10.0));
        board
            .tickets
            .insert("c".into(), done_with_branch("c", 3, "nodus/t-3-c", 30.0));
        let mut t = ticket("t", 4, "t");
        t.needs = vec!["a".into(), "b".into(), "c".into()];
        let start = stacking(&board, &t).unwrap();
        assert_eq!(start.point, "nodus/t-3-c");
        assert_eq!(start.base, "nodus/t-3-c");
        assert_eq!(start.merge, vec!["nodus/t-2-b", "nodus/t-1-a"]);

        // A need whose pull requests are all merged counts as merged.
        let mut node: BoardNode =
            serde_json::from_value(json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0 }))
                .unwrap();
        node.set_prs(&[CardPr {
            url: "https://github.com/o/n/pull/3".into(),
            number: 3,
            title: String::new(),
            state: Some(PrState::Merged),
            checks: None,
        }]);
        board.nodes.insert("s".into(), node);
        board.tickets.get_mut("c").unwrap().sessions = vec!["s".into()];
        let start = stacking(&board, &t).unwrap();
        assert_eq!(start.point, "nodus/t-1-a");
        assert_eq!(start.merge, vec!["nodus/t-2-b"]);

        // Nothing to stack on: the repository's base.
        assert_eq!(stacking(&board, &ticket("u", 5, "u")), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rail_072_needs_branches_are_stacked_and_merged() {
        let repo = Repo::new(true).await;
        repo.branch("nodus/t-1-a", "main", "a.txt", "a\n").await;
        repo.branch("nodus/t-2-b", "main", "b.txt", "b\n").await;
        let start = Start {
            point: "nodus/t-2-b".into(),
            base: "nodus/t-2-b".into(),
            merge: vec!["nodus/t-1-a".into()],
        };
        let t = ticket("t0000000-0000-4000-8000-000000000000", 3, "Both");
        let path = worktree::for_card(&repo.root, SESSION).path;
        let made = make_worktree(&repo.git_in(), &repo.root, &t, &path, &start)
            .await
            .unwrap();
        assert_eq!(made.base, "nodus/t-2-b");
        let folder = PathBuf::from(&made.path);
        assert!(folder.join("a.txt").exists() && folder.join("b.txt").exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rail_072_a_conflict_is_aborted_and_leaves_no_worktree() {
        let repo = Repo::new(true).await;
        repo.branch("nodus/t-1-a", "main", "README.md", "a\n").await;
        repo.branch("nodus/t-2-b", "main", "README.md", "b\n").await;
        let start = Start {
            point: "nodus/t-2-b".into(),
            base: "nodus/t-2-b".into(),
            merge: vec!["nodus/t-1-a".into()],
        };
        let t = ticket("t0000000-0000-4000-8000-000000000000", 3, "Both");
        let path = worktree::for_card(&repo.root, SESSION).path;
        let err = make_worktree(&repo.git_in(), &repo.root, &t, &path, &start)
            .await
            .unwrap_err();
        assert!(err.starts_with("What it needs doesn’t merge cleanly: "), "{err}");
        assert!(!repo.root.join(".claude/worktrees/nodus-0123abcd").exists());
        assert_eq!(repo.git(&["branch", "--list", "nodus/t-3-both"]).await, "");
    }
}
