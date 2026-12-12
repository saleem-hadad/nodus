//! A checking ticket's agent checks (spec 28, part C). Once its commands
//! passed, each agent check is judged in turn by a quick headless `claude
//! -p` in its worktree (`nodus-actions` `check_agent.rs`), while CI is
//! waited for (CHECK-060). Before the first, Nodus gathers the ticket's
//! pull request through the user's `gh`: its words, and its pictures,
//! downloaded with the user's GitHub token into a folder of their own that
//! goes once the checks are over (CHECK-061). Each verdict's reason is kept
//! on its step (CHECK-065). A run that erred, timed out or gave no verdict
//! is run once more at once, and then couldn't run (CHECK-066).

use std::path::{Path, PathBuf};
use std::time::Duration;

use nodus_actions::{AgentAsk, Changes, PullRequest};
use nodus_domain::js::trim;
use nodus_domain::{BoardTicket, CheckRun, CheckState, CheckStep, CheckStepKind, PrRef, label};
use nodus_platform::env::EnvMap;
use nodus_platform::runner::{RunRequest, Runner};
use reqwest::Url;
use serde_json::Value;

use super::worktrees::GitIn;
use crate::Nodus;

/// How long one `gh` call may take, as CI's do.
const GH_TIMEOUT: Duration = Duration::from_secs(30);
/// CHECK-061: at most this many pictures, each at most this big.
pub(crate) const PICTURES_MAX: usize = 10;
pub(crate) const PICTURE_BYTES_MAX: usize = 10 * 1024 * 1024;
/// How long one picture's download may take.
const PICTURE_WAIT: Duration = Duration::from_secs(30);
/// At most this many redirects for one picture, as reqwest's own.
const REDIRECTS_MAX: usize = 10;
/// CHECK-061: GitHub's own hosts that a pull request's pictures come
/// from: attachments on github.com, and GitHub's user-content hosts.
const PICTURE_HOSTS: [&str; 5] = [
    "github.com",
    "user-images.githubusercontent.com",
    "private-user-images.githubusercontent.com",
    "raw.githubusercontent.com",
    "camo.githubusercontent.com",
];
/// Those of them the user's GitHub token goes to, for a private
/// repository's attachments and files. The others are public or signed.
const TOKEN_HOSTS: [&str; 2] = ["github.com", "raw.githubusercontent.com"];

/// CHECK-061: what a pull request's words are made of.
const PR_FIELDS: &str = "number,title,url,body,comments,reviews";

/// A folder of its own under the temporary folder, which goes when it's
/// dropped.
pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Self> {
        let dir = std::env::temp_dir().join(format!("nodus-check-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// CHECK-061: what an agent check reads of the ticket's pull request.
pub(crate) struct Gathered {
    url: String,
    words: String,
    /// The pictures' folder and their files' names, when any came.
    pictures: Option<(Scratch, Vec<String>)>,
    missed: usize,
}

impl Gathered {
    fn pr(&self) -> PullRequest<'_> {
        PullRequest {
            url: &self.url,
            words: &self.words,
            pictures: self
                .pictures
                .as_ref()
                .map(|(dir, names)| (dir.0.as_path(), names.as_slice())),
            missed: self.missed,
        }
    }
}

/// A string field of a JSON object, trimmed.
fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).map(trim).unwrap_or_default()
}

/// CHECK-064: a pull request's words, as `gh pr view --json` gives them:
/// its title and description, then each comment and review that has words,
/// oldest first, as `<login>: <words>`, a blank line between them.
pub(crate) fn pr_words(view: &Value) -> String {
    let mut parts: Vec<String> = Vec::new();
    let head: Vec<&str> = [text(view, "title"), text(view, "body")]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect();
    if !head.is_empty() {
        parts.push(head.join("\n\n"));
    }
    let mut said: Vec<(&str, String)> = Vec::new();
    for (key, at) in [("comments", "createdAt"), ("reviews", "submittedAt")] {
        for item in view.get(key).and_then(Value::as_array).into_iter().flatten() {
            let words = text(item, "body");
            if words.is_empty() {
                continue;
            }
            let login = item
                .pointer("/author/login")
                .and_then(Value::as_str)
                .unwrap_or("someone");
            said.push((text(item, at), format!("{login}: {words}")));
        }
    }
    said.sort_by(|a, b| a.0.cmp(b.0));
    parts.extend(said.into_iter().map(|(_, words)| words));
    parts.join("\n\n")
}

/// An HTTPS address on the usual port, with no name or password before
/// its host, whose host is one of `hosts` exactly.
fn https_on(url: &Url, hosts: &[&str]) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.host_str().is_some_and(|host| hosts.contains(&host))
}

/// CHECK-061: whether a link is a picture on GitHub's own hosts: an
/// attachment on github.com, or one on GitHub's user-content hosts. The
/// link is read as reqwest reads it, so the host checked is the host
/// asked.
pub(crate) fn on_github(url: &str) -> bool {
    let Ok(url) = Url::parse(url) else {
        return false;
    };
    https_on(&url, &PICTURE_HOSTS)
        && (url.host_str() != Some("github.com") || url.path().starts_with("/user-attachments/"))
}

/// CHECK-061: whether the user's GitHub token may go to `url`: only to
/// GitHub's hosts that need it.
fn takes_token(url: &Url) -> bool {
    https_on(url, &TOKEN_HOSTS)
}

/// The links of the pictures in some Markdown: `![…](<url>)` and
/// `<img src="<url>">`, in order.
fn links_in(text: &str, out: &mut Vec<String>) {
    let mut found: Vec<(usize, String)> = Vec::new();
    for (at, _) in text.match_indices("![") {
        let rest = &text[at..];
        let Some(open) = rest.find("](") else {
            continue;
        };
        if rest[..open].contains('\n') {
            continue;
        }
        let url = rest[open + 2..]
            .trim_start_matches('<')
            .split(|c: char| c == ')' || c == '>' || c.is_whitespace())
            .next()
            .unwrap_or_default();
        found.push((at, url.to_owned()));
    }
    let lower = text.to_ascii_lowercase();
    for (at, _) in lower.match_indices("<img") {
        let tag = &text[at..at + lower[at..].find('>').unwrap_or(lower.len() - at)];
        let Some(src) = tag.to_ascii_lowercase().find("src=") else {
            continue;
        };
        let value = &tag[src + 4..];
        let url = match value.chars().next() {
            Some(quote @ ('"' | '\'')) => value[1..].split(quote).next().unwrap_or_default(),
            _ => value
                .split(|c: char| c.is_whitespace() || c == '/')
                .next()
                .unwrap_or_default(),
        };
        found.push((at, url.to_owned()));
    }
    found.sort_by_key(|(at, _)| *at);
    out.extend(found.into_iter().map(|(_, url)| url));
}

/// CHECK-061: the pictures in a pull request's description, comments and
/// reviews that are on GitHub's own hosts, each once.
pub(crate) fn picture_links(view: &Value) -> Vec<String> {
    let mut links = Vec::new();
    links_in(text(view, "body"), &mut links);
    for key in ["comments", "reviews"] {
        for item in view.get(key).and_then(Value::as_array).into_iter().flatten() {
            links_in(text(item, "body"), &mut links);
        }
    }
    let mut out: Vec<String> = Vec::new();
    for url in links.into_iter().filter(|u| on_github(u)) {
        if !out.contains(&url) {
            out.push(url);
        }
    }
    out
}

/// A picture's file extension, from its type; none when it isn't one.
fn extension(content_type: &str) -> Option<&'static str> {
    let kind = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    Some(match kind.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => return None,
    })
}

/// What's at `url`, when it went well. Its redirects are followed here
/// rather than by reqwest, so that each request has the user's token only
/// when `token_to` allows its address: never on to another host.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    token_to: &(dyn Fn(&Url) -> bool + Sync),
) -> Option<reqwest::Response> {
    let mut at = Url::parse(url).ok()?;
    for _ in 0..=REDIRECTS_MAX {
        let mut request = client.get(at.clone());
        if let Some(token) = token.filter(|_| token_to(&at)) {
            request = request.header(reqwest::header::AUTHORIZATION, format!("token {token}"));
        }
        let response = request.send().await.ok()?;
        if !response.status().is_redirection() {
            return response.error_for_status().ok();
        }
        let location = response.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
        at = at.join(location).ok()?;
    }
    None
}

/// One picture's bytes and extension: a picture of at most 10 MB.
async fn download(
    client: &reqwest::Client,
    url: &str,
    token: Option<&str>,
    token_to: &(dyn Fn(&Url) -> bool + Sync),
) -> Option<(Vec<u8>, &'static str)> {
    let mut response = fetch(client, url, token, token_to).await?;
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)?
        .to_str()
        .ok()?
        .to_owned();
    let ext = extension(&content_type)?;
    if response.content_length().is_some_and(|n| n > PICTURE_BYTES_MAX as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > PICTURE_BYTES_MAX {
            return None;
        }
    }
    Some((bytes, ext))
}

/// CHECK-061: the first 10 pictures at `links`, downloaded into `dir`
/// with the user's GitHub token where GitHub needs it, as `picture-1.png`
/// and on: the names of those that came, and how many didn't.
pub(crate) async fn download_pictures(links: &[String], token: Option<&str>, dir: &Path) -> (Vec<String>, usize) {
    download_pictures_with(links, token, &takes_token, dir).await
}

/// [`download_pictures`], with the token going where `token_to` allows.
async fn download_pictures_with(
    links: &[String],
    token: Option<&str>,
    token_to: &(dyn Fn(&Url) -> bool + Sync),
    dir: &Path,
) -> (Vec<String>, usize) {
    let links = &links[..links.len().min(PICTURES_MAX)];
    let client = reqwest::Client::builder()
        .timeout(PICTURE_WAIT)
        .redirect(reqwest::redirect::Policy::none())
        .build();
    let Ok(client) = client else {
        return (Vec::new(), links.len());
    };
    let mut names = Vec::new();
    for (i, url) in links.iter().enumerate() {
        let Some((bytes, ext)) = download(&client, url, token, token_to).await else {
            tracing::warn!("[checks] couldn't download a picture from {url}");
            continue;
        };
        let name = format!("picture-{}.{ext}", i + 1);
        if tokio::fs::write(dir.join(&name), bytes).await.is_ok() {
            names.push(name);
        }
    }
    let missed = links.len() - names.len();
    (names, missed)
}

/// CHECK-061: the ticket's latest pull request: the last its report
/// names, else the last of the rest that CHECK-040 gathers (`prs`).
fn latest_pr(reported: &[String], prs: &[String]) -> Option<String> {
    reported
        .iter()
        .rev()
        .chain(prs.iter().rev())
        .find(|url| PrRef::parse(url).is_some())
        .cloned()
}

/// `gh` with these arguments in `dir`, as the CI wait runs it: the user's
/// environment, nothing waiting for a key or a pager, 30 s. What it
/// printed, when it went well.
async fn gh_in(runner: &dyn Runner, dir: &Path, env: &EnvMap, args: &[&str]) -> Option<String> {
    let mut env = env.clone();
    env.insert("GH_PROMPT_DISABLED".into(), "1".into());
    env.insert("GH_PAGER".into(), "cat".into());
    let request = RunRequest::new("gh")
        .args(args.iter().copied())
        .cwd(dir)
        .env(env)
        .timeout(GH_TIMEOUT);
    match runner.run(request).await {
        Ok(out) if out.succeeded() => Some(out.stdout_text()),
        Ok(out) => {
            tracing::warn!("[checks] gh {} failed: {}", args.join(" "), out.stderr_text().trim());
            None
        }
        Err(err) => {
            tracing::warn!("[checks] couldn't run gh: {err}");
            None
        }
    }
}

/// CHECK-061: the pull request at `url`, read through `gh` in `dir`: its
/// words and its pictures. When gh can't read it, the agent check has its
/// link alone.
pub(crate) async fn gather(runner: &dyn Runner, env: &EnvMap, dir: &Path, url: String) -> Gathered {
    let mut gathered = Gathered {
        url,
        words: String::new(),
        pictures: None,
        missed: 0,
    };
    let view: Option<Value> = gh_in(runner, dir, env, &["pr", "view", &gathered.url, "--json", PR_FIELDS])
        .await
        .and_then(|out| serde_json::from_str(&out).ok());
    let Some(view) = view else {
        return gathered;
    };
    gathered.words = pr_words(&view);
    let links = picture_links(&view);
    if links.is_empty() {
        return gathered;
    }
    // The pictures are on github.com's hosts, so only its token goes
    // there: never a GitHub Enterprise one.
    let token = if PrRef::parse(&gathered.url).is_some_and(|at| at.host == "github.com") {
        gh_in(runner, dir, env, &["auth", "token", "--hostname", "github.com"])
            .await
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
    } else {
        None
    };
    let Ok(scratch) = Scratch::new() else {
        gathered.missed = links.len().min(PICTURES_MAX);
        return gathered;
    };
    let (names, missed) = download_pictures(&links, token.as_deref(), &scratch.0).await;
    gathered.missed = missed;
    gathered.pictures = Some((scratch, names));
    gathered
}

/// CHECK-064: where a ticket's changes start: its worktree's base on
/// `origin` when git knows it there, else that base (`true` and the base);
/// outside a worktree, the commit its first try on the rail started from
/// (`false` and the commit).
async fn changes_from(runner: &dyn Runner, env: &EnvMap, ticket: &BoardTicket, dir: &Path) -> Option<(bool, String)> {
    match (&ticket.worktree, &ticket.start_commit) {
        (Some(worktree), _) => {
            let remote = format!("origin/{}", worktree.base);
            let base = if GitIn::new(runner, env.clone()).knows(dir, &remote).await {
                remote
            } else {
                worktree.base.clone()
            };
            Some((true, base))
        }
        (None, Some(start)) => Some((false, start.clone())),
        (None, None) => None,
    }
}

impl Nodus {
    /// CHECK-060…CHECK-066: a run's agent checks that are still to run,
    /// one after another in the rail's order. Whether every one passed;
    /// false as soon as one failed or couldn't run, which ends the run.
    /// None once the ticket isn't on this run any more.
    pub(super) async fn run_agents(
        &self,
        project_id: &str,
        ticket_id: &str,
        at: f64,
        run: &CheckRun,
        dir: &Path,
    ) -> Option<bool> {
        let board = &self.inner.board;
        let pending: Vec<&CheckStep> = run
            .steps
            .iter()
            .filter(|s| s.kind == CheckStepKind::Agent && s.state == CheckState::Pending)
            .collect();
        if pending.is_empty() {
            return Some(true);
        }
        let ticket = board.ticket(project_id, ticket_id)?;
        let runner = self.inner.runner.as_ref();
        let env = self.env().await;
        let spawn_env = env.spawn_env();
        let changes = changes_from(runner, &spawn_env, &ticket, dir).await;
        let prs = board.ticket_prs(project_id, ticket_id);
        let reported = ticket.report.as_ref().map_or(&[][..], |r| r.prs.as_slice());
        let gathered = match latest_pr(reported, &prs) {
            Some(url) => Some(gather(runner, &spawn_env, dir, url).await),
            None => None,
        };
        let number = label(ticket.number);
        let careful: Vec<String> = board
            .rail(project_id, &run.rail)
            .and_then(|r| r.checks)
            .map(|c| c.list.into_iter().filter(|l| l.careful).map(|l| l.id).collect())
            .unwrap_or_default();
        for step in pending {
            let ask = AgentAsk {
                sentence: &step.text,
                careful: careful.contains(&step.id),
                ticket: &number,
                title: &ticket.title,
                brief: &ticket.brief,
                changes: match &changes {
                    Some((true, base)) => Changes::Base(base),
                    Some((false, start)) => Changes::Since(start),
                    None => Changes::Unknown,
                },
                pr: gathered.as_ref().map(Gathered::pr),
            };
            let judged = async {
                match nodus_actions::judge(runner, &env, dir, &ask).await {
                    // CHECK-066: once more, at once.
                    Err(err) => {
                        tracing::warn!("[checks] {number}'s agent check couldn't run, again: {}", err.message());
                        nodus_actions::judge(runner, &env, dir, &ask).await
                    }
                    judged => judged,
                }
            };
            let (judged, ms) = self.timed(project_id, ticket_id, at, step, judged).await?;
            let done = match judged {
                Ok(verdict) => CheckStep {
                    state: if verdict.passed {
                        CheckState::Passed
                    } else {
                        CheckState::Failed
                    },
                    ms: Some(ms),
                    reason: Some(verdict.reason),
                    ..step.clone()
                },
                Err(err) => CheckStep {
                    state: CheckState::CouldntRun,
                    ms: Some(ms),
                    reason: Some(err.message()),
                    ..step.clone()
                },
            };
            board.check_step(project_id, ticket_id, at, &done).then_some(())?;
            if done.state != CheckState::Passed {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The run ended while an agent check ran (CI failed meanwhile): it's
    /// stopped, and pending again. Whether the ticket is still on the run.
    pub(super) fn agents_stopped(&self, project_id: &str, ticket_id: &str, at: f64) -> bool {
        let board = &self.inner.board;
        let Some(run) = board
            .ticket(project_id, ticket_id)
            .and_then(|t| t.check_run)
            .filter(|r| r.at == at)
        else {
            return false;
        };
        run.steps
            .iter()
            .filter(|s| s.kind == CheckStepKind::Agent && s.state == CheckState::Running)
            .all(|s| {
                let pending = CheckStep::pending(&s.id, s.kind, &s.label, &s.text);
                board.check_step(project_id, ticket_id, at, &pending)
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    use super::*;

    #[test]
    fn check_064_a_pull_requests_words() {
        let view = json!({
            "number": 93, "title": " Add an export ", "url": "https://github.com/o/shop/pull/93",
            "body": "Adds a CSV export.\n",
            "comments": [
                { "author": { "login": "bob" }, "body": "Done, see the screenshot.", "createdAt": "2026-12-10T10:05:00Z" },
                { "author": { "login": "alice" }, "body": "  ", "createdAt": "2026-12-10T10:06:00Z" },
                { "author": { "login": "alice" }, "body": "Can it do dark mode?", "createdAt": "2026-12-10T10:01:00Z" }
            ],
            "reviews": [
                { "author": { "login": "carol" }, "body": "Approved.", "state": "APPROVED", "submittedAt": "2026-12-10T10:03:00Z" },
                { "author": { "login": "carol" }, "body": "", "state": "COMMENTED", "submittedAt": "2026-12-10T10:04:00Z" }
            ]
        });
        assert_eq!(
            pr_words(&view),
            "Add an export\n\nAdds a CSV export.\n\n\
             alice: Can it do dark mode?\n\n\
             carol: Approved.\n\n\
             bob: Done, see the screenshot."
        );
        assert_eq!(pr_words(&json!({ "title": "", "body": "" })), "");
    }

    #[test]
    fn check_061_pictures_on_githubs_own_hosts() {
        let view = json!({
            "body": "Light:\n![light](https://github.com/user-attachments/assets/aaa)\n\
                     <img width=\"600\" alt=\"dark\" src=\"https://github.com/user-attachments/assets/bbb\" />\n\
                     ![elsewhere](https://example.com/x.png) ![old](<https://user-images.githubusercontent.com/1/c.png> \"old\")\n\
                     Not a picture: [link](https://github.com/user-attachments/files/1/log.txt)\n\
                     ![again](https://github.com/user-attachments/assets/aaa)",
            "comments": [{ "body": "<IMG SRC='https://private-user-images.githubusercontent.com/2/d.png?jwt=x'>" }],
            "reviews": [{ "body": "![repo file](https://github.com/o/shop/blob/main/a.png)" }]
        });
        assert_eq!(
            picture_links(&view),
            [
                "https://github.com/user-attachments/assets/aaa",
                "https://github.com/user-attachments/assets/bbb",
                "https://user-images.githubusercontent.com/1/c.png",
                "https://private-user-images.githubusercontent.com/2/d.png?jwt=x",
            ]
        );
        assert!(!on_github("http://github.com/user-attachments/assets/aaa"));
        assert!(!on_github("https://githubusercontent.com.evil.example/x.png"));
        assert!(on_github("https://raw.githubusercontent.com/o/shop/main/a.png"));
    }

    #[test]
    fn check_061_the_token_goes_only_to_github() {
        for url in [
            "https://github.com/user-attachments/assets/aaa",
            "https://GitHub.com/user-attachments/assets/aaa",
            "https://github.com:443/user-attachments/files/1/log.txt",
            "https://user-images.githubusercontent.com/1/c.png",
            "https://private-user-images.githubusercontent.com/2/d.png?jwt=x",
            "https://raw.githubusercontent.com/o/shop/main/a.png",
            "https://camo.githubusercontent.com/abc/def",
        ] {
            assert!(on_github(url), "{url}");
        }
        for url in [
            "https://evil.tld?.githubusercontent.com/a.png",
            "https://evil.tld#.githubusercontent.com/a.png",
            "https://evil.tld\\.githubusercontent.com/a.png",
            "https://github.com@evil.tld/",
            "https://github.com@evil.tld/user-attachments/assets/aaa",
            "https://me:secret@github.com/user-attachments/assets/aaa",
            "https://github.com.evil.tld/",
            "https://github.com.evil.tld/user-attachments/assets/aaa",
            "https://evil.tld/#github.com",
            "https://evil.tld/user-attachments/assets/aaa#github.com",
            "https://githubusercontent.com.evil.example/x.png",
            "https://evil.githubusercontent.com/x.png",
            "https://evilgithub.com/user-attachments/assets/aaa",
            "https://gіthub.com/user-attachments/assets/aaa",
            "https://github.com:8443/user-attachments/assets/aaa",
            "https://raw.githubusercontent.com:444/o/shop/main/a.png",
            "https://140.82.112.3/user-attachments/assets/aaa",
            "http://github.com/user-attachments/assets/aaa",
            "//github.com/user-attachments/assets/aaa",
            "",
        ] {
            assert!(!on_github(url), "{url}");
        }
        let view = json!({ "body": "![x](https://evil.tld?.githubusercontent.com/a.png)" });
        assert!(picture_links(&view).is_empty());

        let url = |s: &str| Url::parse(s).unwrap();
        assert!(takes_token(&url("https://github.com/user-attachments/assets/aaa")));
        assert!(takes_token(&url("https://raw.githubusercontent.com/o/shop/main/a.png")));
        for s in [
            "https://user-images.githubusercontent.com/1/c.png",
            "https://private-user-images.githubusercontent.com/2/d.png?jwt=x",
            "https://camo.githubusercontent.com/abc/def",
            "https://evil.tld/?.github.com",
            "https://github.com@evil.tld/",
            "https://github.com.evil.tld/",
            "https://github.com:8443/",
            "http://github.com/",
        ] {
            assert!(!takes_token(&url(s)), "{s}");
        }
        // A redirect to another host leaves the token behind.
        let from = url("https://github.com/user-attachments/assets/aaa");
        assert!(takes_token(&from.join("/user-attachments/assets/bbb").unwrap()));
        assert!(!takes_token(&from.join("https://evil.tld/a.png").unwrap()));
        assert!(!takes_token(&from.join("//evil.tld/a.png").unwrap()));
    }

    #[test]
    fn check_061_the_latest_pull_request() {
        let pr = |n: u32| format!("https://github.com/o/shop/pull/{n}");
        let others = [pr(90), "https://example.com/x".to_owned()];
        assert_eq!(latest_pr(&[], &others), Some(pr(90)));
        assert_eq!(latest_pr(&[pr(93), pr(94)], &others), Some(pr(94)));
        assert_eq!(latest_pr(&[], &["https://example.com/x".to_owned()]), None);
    }

    /// A web server on this machine that answers each path from `pages`
    /// (status, a header such as its type, body), and keeps each
    /// request's headers.
    async fn serve(
        pages: Vec<(&'static str, &'static str, String, Vec<u8>)>,
    ) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (seen, heard) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut asked = Vec::new();
                let mut buf = [0u8; 4096];
                while !asked.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    asked.extend_from_slice(&buf[..n]);
                }
                let asked = String::from_utf8_lossy(&asked).into_owned();
                let path = asked.split_whitespace().nth(1).unwrap_or_default().to_owned();
                let _ = seen.send(asked);
                let page = pages.iter().find(|(p, ..)| *p == path);
                let (status, header, length, body) = match page {
                    Some((_, status, header, body)) => (*status, header.as_str(), body.len().to_string(), body.clone()),
                    None => ("404 Not Found", "Content-Type: text/plain", "0".into(), Vec::new()),
                };
                let length = if path == "/huge.png" {
                    (PICTURE_BYTES_MAX + 1).to_string()
                } else {
                    length
                };
                let head =
                    format!("HTTP/1.1 {status}\r\n{header}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(&body).await;
            }
        });
        (base, heard)
    }

    /// Runs here, as the app does, printing what each `claude -p` printed.
    struct Printing;

    impl Runner for Printing {
        #[allow(clippy::print_stderr)] // A manual check says what it found.
        fn run(
            &self,
            request: RunRequest,
        ) -> nodus_platform::runner::BoxFuture<
            Result<nodus_platform::process::Output, nodus_platform::process::SpawnError>,
        > {
            let claude = request.args.first().is_some_and(|a| a == "-p");
            let running = nodus_platform::runner::LocalRunner.run(request);
            Box::pin(async move {
                let out = running.await;
                if let (true, Ok(out)) = (claude, &out) {
                    eprintln!("claude -p printed:\n{}\n{}", out.stdout_text(), out.stderr_text());
                }
                out
            })
        }

        fn claude(
            &self,
            env: &nodus_platform::Env,
        ) -> Result<nodus_platform::runner::Program, nodus_platform::ClaudeNotFound> {
            nodus_platform::runner::LocalRunner.claude(env)
        }
    }

    /// The live recipe (CHECK-061…CHECK-066), run by hand: a real pull
    /// request read through your `gh`, and a check on it judged by your
    /// `claude`, in a checkout of it:
    ///
    /// `NODUS_JUDGE_DIR=<checkout> NODUS_JUDGE_PR=<url> NODUS_JUDGE_BASE=origin/main
    /// NODUS_JUDGE_CHECK='<sentence>' [NODUS_JUDGE_TITLE=…] [NODUS_JUDGE_CAREFUL=1]
    /// cargo test -p nodus-core --lib a_real_claude_judges -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "runs your gh and claude -p, with your accounts"]
    #[allow(clippy::print_stderr)] // A manual check says what it found.
    async fn a_real_claude_judges_a_check() {
        let var = |key: &str| std::env::var(key).unwrap_or_default();
        let env = nodus_platform::Env::init().await;
        let dir = PathBuf::from(var("NODUS_JUDGE_DIR"));
        let gathered = gather(&Printing, &env.spawn_env(), &dir, var("NODUS_JUDGE_PR")).await;
        eprintln!(
            "gathered {} units of words, pictures {:?}, {} missed",
            gathered.words.encode_utf16().count(),
            gathered.pictures.as_ref().map(|(_, names)| names),
            gathered.missed
        );
        let (sentence, title, base) = (
            var("NODUS_JUDGE_CHECK"),
            var("NODUS_JUDGE_TITLE"),
            var("NODUS_JUDGE_BASE"),
        );
        let ask = AgentAsk {
            sentence: &sentence,
            careful: var("NODUS_JUDGE_CAREFUL") == "1",
            ticket: "T-209",
            title: &title,
            brief: "",
            changes: Changes::Base(&base),
            pr: Some(gathered.pr()),
        };
        eprintln!("asked:\n{}\n", nodus_actions::agent_prompt(&ask));
        let started = std::time::Instant::now();
        let verdict = nodus_actions::judge(&Printing, &env, &dir, &ask).await;
        eprintln!(
            "verdict after {:.1}s: {:?}",
            started.elapsed().as_secs_f64(),
            verdict.map_err(|e| e.message())
        );
    }

    #[tokio::test]
    async fn check_061_downloads_pictures_with_the_users_token() {
        let png = vec![0x89, b'P', b'N', b'G'];
        let (base, mut heard) = serve(vec![
            ("/a", "200 OK", "Content-Type: image/png".into(), png.clone()),
            (
                "/b",
                "200 OK",
                "Content-Type: image/jpeg; charset=binary".into(),
                vec![1, 2, 3],
            ),
            (
                "/page",
                "200 OK",
                "Content-Type: text/html".into(),
                b"<html>sign in</html>".to_vec(),
            ),
            ("/huge.png", "200 OK", "Content-Type: image/png".into(), Vec::new()),
        ])
        .await;
        let links: Vec<String> = ["/a", "/page", "/gone", "/huge.png", "/b"]
            .iter()
            .map(|p| format!("{base}{p}"))
            .collect();
        let scratch = Scratch::new().unwrap();
        // This server stands in for GitHub.
        let (names, missed) = download_pictures_with(&links, Some("secret"), &|_| true, &scratch.0).await;
        assert_eq!(names, ["picture-1.png", "picture-5.jpg"]);
        assert_eq!(missed, 3, "a page, a link that's gone and one over 10 MB");
        assert_eq!(std::fs::read(scratch.0.join("picture-1.png")).unwrap(), png);
        let asked = heard.recv().await.unwrap();
        assert!(
            asked.to_ascii_lowercase().contains("authorization: token secret"),
            "{asked}"
        );
        while heard.try_recv().is_ok() {}
        // Anywhere that isn't GitHub, the picture comes without the token.
        let (names, _) = download_pictures(&links[..1], Some("secret"), &scratch.0).await;
        assert_eq!(names, ["picture-1.png"]);
        let asked = heard.try_recv().unwrap();
        assert!(!asked.to_ascii_lowercase().contains("authorization"), "{asked}");
        // At most 10.
        let many: Vec<String> = (0..12).map(|_| format!("{base}/a")).collect();
        let (names, missed) = download_pictures(&many, None, &scratch.0).await;
        assert_eq!((names.len(), missed), (10, 0));
        // The folder goes with its last check.
        let dir = scratch.0.clone();
        drop(scratch);
        assert!(!dir.exists());
    }

    #[tokio::test]
    async fn check_061_a_redirect_never_takes_the_token_to_another_host() {
        let png = vec![0x89, b'P', b'N', b'G'];
        let (elsewhere, mut heard_elsewhere) = serve(vec![(
            "/a.png",
            "200 OK",
            "Content-Type: image/png".into(),
            png.clone(),
        )])
        .await;
        let (github, mut heard) = serve(vec![
            ("/here", "302 Found", "Location: /a.png".into(), Vec::new()),
            ("/a.png", "200 OK", "Content-Type: image/png".into(), png.clone()),
            ("/away", "302 Found", format!("Location: {elsewhere}/a.png"), Vec::new()),
            ("/round", "302 Found", "Location: /round".into(), Vec::new()),
        ])
        .await;
        // The first server stands in for GitHub, the second for anywhere else.
        let port = Url::parse(&github).unwrap().port();
        let token_to = move |url: &Url| url.port() == port;
        let links = [
            format!("{github}/here"),
            format!("{github}/away"),
            format!("{github}/round"),
        ];
        let scratch = Scratch::new().unwrap();
        let (names, missed) = download_pictures_with(&links, Some("secret"), &token_to, &scratch.0).await;
        assert_eq!(names, ["picture-1.png", "picture-2.png"]);
        assert_eq!(missed, 1, "one that only ever redirects");
        assert_eq!(std::fs::read(scratch.0.join("picture-2.png")).unwrap(), png);
        let has_token = |asked: &str| asked.to_ascii_lowercase().contains("authorization: token secret");
        // On GitHub, each request has it, redirected or not.
        let mut asked = Vec::new();
        while let Ok(one) = heard.try_recv() {
            asked.push(one);
        }
        assert_eq!(asked.len(), 3 + REDIRECTS_MAX + 1);
        assert!(asked.iter().all(|a| has_token(a)), "{asked:?}");
        // Elsewhere, never.
        let asked = heard_elsewhere.try_recv().unwrap();
        assert!(asked.starts_with("GET /a.png "), "{asked}");
        assert!(!asked.to_ascii_lowercase().contains("authorization"), "{asked}");
        assert!(heard_elsewhere.try_recv().is_err());
    }
}
