//! `nodus git-credential`, git's credential helper in sessions (SRV-084),
//! and the `gh` shim that uses it (SRV-083). Both run as `nodus-run`, in a
//! session or in the core's own git work, and hold no secret: they ask the
//! session host's local port (`NODUS_PORT`) with the session's own token
//! (`NODUS_TOKEN`, SRV-143) and id (`NODUS_SESSION`), the host asks `nodus
//! serve`, and the server checks the token and mints a token for that one
//! repository with the App's key, which never leaves it.
//!
//! ```text
//! nodus git-credential get      git's helper: reads the request on stdin
//! nodus git-credential gh       prints a token for the session's repository
//! gh …                          (as the shim) runs the real gh with it
//! gh pr create …                the same, then has the server name the
//!                               session's driver on the pull request
//! ```

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::Duration;

use serde_json::{Map, Value};

/// How long the helper waits on the server.
const WAIT: Duration = Duration::from_secs(30);
/// How much of `gh pr create`'s output the shim keeps, to find the pull
/// request's address in.
const SAID_MAX: usize = 64 * 1024;

/// `git-credential <action>`: the exit code.
pub(crate) fn helper(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("get") => {
            let mut input = String::new();
            if std::io::stdin().read_to_string(&mut input).is_err() {
                return 1;
            }
            let mut request = parse_request(&input);
            request.insert("kind".into(), Value::from("git"));
            match ask(Value::Object(request)) {
                Ok(answer) => {
                    let text = |key: &str| answer.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
                    let mut out = std::io::stdout().lock();
                    let _ = writeln!(out, "username={}", text("username"));
                    let _ = writeln!(out, "password={}", text("password"));
                    0
                }
                // git carries on without, and says it couldn't authenticate.
                Err(why) => {
                    let _ = writeln!(std::io::stderr().lock(), "nodus git-credential: {why}");
                    0
                }
            }
        }
        // Nothing is kept, so nothing is stored or forgotten.
        Some("store" | "erase") => 0,
        Some("gh") => match gh_token() {
            Ok(token) => {
                let _ = writeln!(std::io::stdout().lock(), "{token}");
                0
            }
            Err(why) => {
                let _ = writeln!(std::io::stderr().lock(), "nodus git-credential: {why}");
                1
            }
        },
        _ => {
            let _ = writeln!(
                std::io::stderr().lock(),
                "Usage: nodus git-credential <get|store|erase|gh>"
            );
            2
        }
    }
}

/// SRV-083: `gh` in a session, through the shim placed first on its
/// `PATH`: the real `gh`, with `GH_TOKEN` a token for the session's own
/// repository with pull requests and issues too. Pull requests open as the
/// App's bot, and one `gh pr create` opens is then named for the session's
/// driver (SRV-249).
pub(crate) fn gh(args: &[String]) -> i32 {
    let Some(real) = real_gh() else {
        let _ = writeln!(std::io::stderr().lock(), "gh isn't installed on this server");
        return 127;
    };
    let token = match gh_token() {
        Ok(token) => token,
        Err(why) => {
            let _ = writeln!(std::io::stderr().lock(), "nodus: no GitHub token for gh: {why}");
            return 1;
        }
    };
    let mut command = Command::new(real);
    command.args(args).env("GH_TOKEN", token).env_remove("GITHUB_TOKEN");
    // On a terminal gh asks its questions, which it can't with its output
    // read, so it runs as it is. Claude Code runs commands without one.
    if opens_pr(args) && !std::io::stdout().is_terminal() {
        return open_pr(command);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = command.exec();
        let _ = writeln!(std::io::stderr().lock(), "nodus: can't run gh: {err}");
        126
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(err) => {
            let _ = writeln!(std::io::stderr().lock(), "nodus: can't run gh: {err}");
            126
        }
    }
}

/// `gh pr create`, or its other name `gh pr new`.
fn opens_pr(args: &[String]) -> bool {
    matches!(
        (args.first().map(String::as_str), args.get(1).map(String::as_str)),
        (Some("pr"), Some("create" | "new"))
    )
}

/// SRV-083: `gh pr create` as a child, its output passed on as it comes and
/// its exit code given back, so the session sees just what gh says. When it
/// opened a pull request, the server is asked to name the session's driver
/// on it. Whatever comes of that, gh's answer stands.
fn open_pr(mut command: Command) -> i32 {
    let mut child = match command.stdout(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(err) => {
            let _ = writeln!(std::io::stderr().lock(), "nodus: can't run gh: {err}");
            return 126;
        }
    };
    let mut said = Vec::new();
    if let Some(mut out) = child.stdout.take() {
        let mut stdout = std::io::stdout();
        let mut chunk = [0u8; 8192];
        loop {
            match out.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    let _ = stdout.write_all(&chunk[..n]);
                    let _ = stdout.flush();
                    let room = SAID_MAX.saturating_sub(said.len());
                    said.extend_from_slice(&chunk[..n.min(room)]);
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }
    let code = child.wait().map_or(1, exit_code);
    if code == 0
        && let Some(url) = pr_url(&String::from_utf8_lossy(&said))
    {
        let mut request = Map::new();
        request.insert("kind".into(), Value::from("gh-pr"));
        request.insert("url".into(), Value::from(url));
        let _ = ask(Value::Object(request));
    }
    code
}

/// The pull request `gh pr create` printed: the last
/// `…/<owner>/<repo>/pull/<number>` address in what it said.
fn pr_url(said: &str) -> Option<&str> {
    said.split_whitespace().rev().find(|word| {
        word.starts_with("http")
            && word
                .rsplit_once("/pull/")
                .is_some_and(|(_, number)| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// A child's exit code as a shell gives it: 128 and the signal for one a
/// signal ended.
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(1)
}

fn gh_token() -> Result<String, String> {
    let mut request = Map::new();
    request.insert("kind".into(), Value::from("gh"));
    let answer = ask(Value::Object(request))?;
    answer
        .get("token")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "the server gave no token".to_owned())
}

/// git's request: `key=value` lines, up to a blank one.
fn parse_request(input: &str) -> Map<String, Value> {
    let mut request = Map::new();
    for line in input.lines() {
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once('=')
            && matches!(key, "protocol" | "host" | "path")
        {
            request.insert(key.to_owned(), Value::from(value));
        }
    }
    request
}

/// Asks the session host's port, which asks the server: its answer, or why
/// there's none.
fn ask(request: Value) -> Result<Value, String> {
    let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let port = var("NODUS_PORT").ok_or("NODUS_PORT isn't set: not in a Nodus session")?;
    let token = var("NODUS_TOKEN").ok_or("NODUS_TOKEN isn't set: not in a Nodus session")?;
    let session = var("NODUS_SESSION");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| err.to_string())?;
    runtime.block_on(async move {
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(WAIT)
            .build()
            .map_err(|err| err.to_string())?;
        let mut post = client
            .post(format!("http://127.0.0.1:{port}{}", nodus_host_proto::CREDENTIAL_PATH))
            .bearer_auth(token)
            .header("Content-Type", "application/json")
            .body(request.to_string());
        if let Some(session) = session {
            post = post.header(nodus_host_proto::MCP_SESSION_HEADER, session);
        }
        let response = post.send().await.map_err(|err| format!("can't reach Nodus: {err}"))?;
        let status = response.status();
        let bytes = response.bytes().await.unwrap_or_default();
        let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        if status.is_success() {
            return Ok(body);
        }
        Err(body
            .get("error")
            .and_then(Value::as_str)
            .map_or_else(|| format!("refused ({status})"), str::to_owned))
    })
}

/// The real `gh`: the first on the `PATH` that isn't this shim, whether
/// the shim is a link to this program or sits in the shims folder.
fn real_gh() -> Option<PathBuf> {
    let me = std::env::current_exe().ok().and_then(|exe| exe.canonicalize().ok());
    let shims = crate::data::shims_dir();
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| !same_dir(dir, &shims))
        .map(|dir| dir.join("gh"))
        .find(|candidate| candidate.is_file() && candidate.canonicalize().ok().is_none_or(|real| Some(real) != me))
}

fn same_dir(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_gits_request_up_to_the_blank_line() {
        let request = parse_request("protocol=https\nhost=github.com\npath=acme/shop.git\nwwwauth[]=x\n\nhost=evil\n");
        assert_eq!(
            Value::Object(request),
            serde_json::json!({ "protocol": "https", "host": "github.com", "path": "acme/shop.git" })
        );
    }

    #[test]
    fn finds_the_pull_request_gh_pr_create_opened() {
        let args = |line: &str| line.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert!(opens_pr(&args("pr create --fill")) && opens_pr(&args("pr new")));
        assert!(!opens_pr(&args("pr list")) && !opens_pr(&args("issue create")) && !opens_pr(&[]));
        // Without a terminal gh prints just the address; on one, more.
        assert_eq!(
            pr_url("https://github.com/acme/shop/pull/12\n"),
            Some("https://github.com/acme/shop/pull/12")
        );
        assert_eq!(
            pr_url("Creating pull request for nodus/x into main in acme/shop\n\nhttps://github.com/acme/shop/pull/3\n"),
            Some("https://github.com/acme/shop/pull/3")
        );
        // `--web` and `--dry-run` open none.
        assert_eq!(
            pr_url("Opening https://github.com/acme/shop/compare/main...x in your browser.\n"),
            None
        );
        assert_eq!(pr_url("Would have created a Pull Request with:\ntitle:\tFix\n"), None);
        assert_eq!(pr_url(""), None);
    }
}
