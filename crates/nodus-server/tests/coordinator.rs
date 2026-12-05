//! Coordinators on a server's board (18 SRV-240…SRV-247, 22
//! COORD-060…COORD-066), as members use them: the real binary on loopback,
//! its session host on a socket of its own as `nodus-host.service` runs it
//! (SRV-004), and a fake GitHub in this process, as tests/rails.rs has
//! them. The fake answers the App's calls, mints installation tokens,
//! serves the repository over git's smart HTTP, and answers GraphQL
//! questions about pull requests (SRV-224). Alice and Bob are signed in,
//! each on a device.
//!
//! The stand-in `claude` takes a turn on each prompt as Claude Code does
//! with Nodus's hooks: it says its turn started, writes the prompt and its
//! last words (`Done with turn <n>`) in its transcript, and says its turn
//! stopped. A prompt that says `PR <n>` puts a `gh pr create` for pull
//! request `<n>` on the fake GitHub in its transcript. One that says
//! `LIMIT` ends its first turn on `rate_limit`, after a status line saying
//! when its account's five hours reset; the turn it's resumed with
//! (`Continue.`) waits for `$LOG/go`. A coordinator, on its first turn,
//! starts the sessions `$LOG/plan` lists (`<title>|<prompt>` a line)
//! through its `start_session` tool, with its own token. Every prompt it's
//! given is kept in `$LOG/typed.<session>`. `$LOG/delay` slows each turn
//! by that many seconds. The real claude is never run.
//!
//! `live_server_for_apps` (ignored) is the live recipe: the same world on a
//! fixed port, for the app to connect to (see its comment).
#![cfg(unix)]

use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request as HttpRequest, Response};
use hyper_util::rt::TokioIo;
use nodus_core::{EnvSource, HostLauncher, Nodus, NodusConfig, SafeStorage};
use nodus_domain::{BoardSnapshot, CreatedBy, Event, PrState, Project, ServerInfo, ServerState, SessionCard};
use nodus_host_proto::HostPaths;
use nodus_wire::client::{Client, Events};
use nodus_wire::{Member, Request};
use serde_json::{Map, Value, json};

const WAIT: Duration = Duration::from_secs(60);
const APP_ID: u64 = 4242;
const INSTALLATION: u64 = 77;
const BOT_ID: u64 = 9999;
/// GitHub's path for the App's bot user, in two pieces so the pre-push check
/// doesn't take it for a personal macOS path.
const BOT_PATH: &str = concat!("/users", "/nodus-box[bot]");
const BOT: &str = "nodus-box[bot]";
const BOT_EMAIL: &str = "9999+nodus-box[bot]@users.noreply.github.com";
const ALICE_NAME: &str = "Alice Liddell";
const ALICE_EMAIL: &str = "100+alice@users.noreply.github.com";
const BOB_NAME: &str = "Bob";
const BOB_EMAIL: &str = "200+bob@users.noreply.github.com";
const ALICE_TOKEN: &str = "alice-device-token";
const BOB_TOKEN: &str = "bob-device-token";
/// COORD-063: the playbook's last line on a server's board, in part.
const SHARED_LINE: &str = "This board is on a Nodus server and shared by its members";

// ---------------------------------------------------------------------------
// A fake GitHub, with git over HTTP and pull requests over GraphQL.

#[derive(Clone)]
struct GitHub {
    url: String,
    fake: Arc<Mutex<Fake>>,
}

struct Fake {
    url: String,
    /// The App's key's public half.
    key: Vec<u8>,
    /// Where the bare repositories are: `<owner>/<name>.git`.
    repos: PathBuf,
    /// Every token minted, in order.
    minted: Vec<Minted>,
    /// The pull requests it knows: number, branch, state.
    prs: Vec<(u64, String, &'static str)>,
    /// The GraphQL questions it was asked, with the token's permissions.
    asked: Vec<Value>,
}

#[derive(Debug, Clone)]
struct Minted {
    token: String,
    repositories: Option<Vec<String>>,
    permissions: Value,
}

impl GitHub {
    async fn start(repos: PathBuf, pem: &str) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let fake = Arc::new(Mutex::new(Fake {
            url: url.clone(),
            key: public_key(pem),
            repos,
            minted: Vec::new(),
            prs: Vec::new(),
            asked: Vec::new(),
        }));
        let serving = Arc::clone(&fake);
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let fake = Arc::clone(&serving);
                tokio::spawn(async move {
                    let service = hyper::service::service_fn(move |req| answer(Arc::clone(&fake), req));
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        Self { url, fake }
    }

    fn fake(&self) -> MutexGuard<'_, Fake> {
        self.fake.lock().unwrap()
    }
}

async fn answer(fake: Arc<Mutex<Fake>>, req: HttpRequest<Incoming>) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().to_string();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();
    let headers: HashMap<String, String> = req
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_ascii_lowercase(), v.to_str().unwrap_or("").to_owned()))
        .collect();
    let body = req.into_body().collect().await.unwrap().to_bytes();
    if let Some((repo, rest)) = git_path(&path) {
        return Ok(git(&fake, &method, &repo, &rest, &query, &headers, body.to_vec()).await);
    }
    let bearer = headers
        .get("authorization")
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("token ")))
        .map(str::to_owned);
    let (status, reply) = fake.lock().unwrap().api(&method, &path, bearer.as_deref(), &body);
    let mut response = Response::new(Full::new(Bytes::from(reply.to_string())));
    *response.status_mut() = hyper::StatusCode::from_u16(status).unwrap();
    Ok(response)
}

impl Fake {
    fn api(&mut self, method: &str, path: &str, bearer: Option<&str>, body: &[u8]) -> (u16, Value) {
        let app = self.app_jwt(bearer);
        match (method, path) {
            ("GET", "/app/installations") if app => (
                200,
                json!([{
                    "id": INSTALLATION,
                    "account": { "login": "acme", "type": "Organization" },
                    "repository_selection": "selected",
                    "html_url": "https://github.com/organizations/acme/settings/installations/77"
                }]),
            ),
            ("POST", "/app/installations/77/access_tokens") if app => {
                let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let token = format!("ghs_fake{}", self.minted.len() + 1);
                self.minted.push(Minted {
                    token: token.clone(),
                    repositories: asked["repositories"]
                        .as_array()
                        .map(|names| names.iter().map(|n| n.as_str().unwrap_or("").to_owned()).collect()),
                    permissions: asked["permissions"].clone(),
                });
                (201, json!({ "token": token, "expires_at": "2099-01-01T00:00:00Z" }))
            }
            ("GET", "/installation/repositories") => {
                if !bearer.is_some_and(|b| self.minted.iter().any(|m| m.token == b)) {
                    return (401, json!({ "message": "Bad credentials" }));
                }
                (
                    200,
                    json!({
                        "total_count": 1,
                        "repositories": [
                            { "full_name": "acme/shop", "name": "shop", "private": true, "default_branch": "main" }
                        ]
                    }),
                )
            }
            ("POST", "/graphql") => self.graphql(bearer, body),
            ("POST", "/repos/acme/shop/pulls") => {
                if !bearer.is_some_and(|b| self.minted.iter().any(|m| m.token == b)) {
                    return (401, json!({ "message": "Bad credentials" }));
                }
                let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
                let number = 1 + self.prs.iter().map(|p| p.0).max().unwrap_or(0);
                let head = asked["head"].as_str().unwrap_or("").to_owned();
                self.prs.push((number, head, "OPEN"));
                let url = format!("{}/acme/shop/pull/{number}", self.url);
                (201, json!({ "number": number, "html_url": url }))
            }
            ("GET", path) if path == BOT_PATH => (200, json!({ "id": BOT_ID, "login": BOT })),
            _ => (404, json!({ "message": "Not Found" })),
        }
    }

    /// SRV-224: what GitHub answers DRAWER-014's question: each pull
    /// request asked for by number, and the open one on each branch.
    fn graphql(&mut self, bearer: Option<&str>, body: &[u8]) -> (u16, Value) {
        let Some(minted) = bearer.and_then(|b| self.minted.iter().find(|m| m.token == b)) else {
            return (401, json!({ "message": "Bad credentials" }));
        };
        let permissions = minted.permissions.clone();
        let asked: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let query = asked["query"].as_str().unwrap_or("").to_owned();
        let variables = asked["variables"].clone();
        self.asked
            .push(json!({ "permissions": permissions, "variables": variables }));
        let pr = |(number, _, state): &(u64, String, &str)| {
            json!({
                "number": number, "title": format!("Pull request {number}"), "url": format!("{}/acme/shop/pull/{number}", self.url),
                "state": state, "isDraft": false, "commits": { "nodes": [] }
            })
        };
        let mut repo = Map::new();
        repo.insert("defaultBranchRef".into(), json!({ "name": "main" }));
        for part in query.split("pullRequest(number: ").skip(1) {
            let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
            let number: u64 = digits.parse().unwrap();
            let found = self.prs.iter().find(|p| p.0 == number).map_or(Value::Null, pr);
            repo.insert(format!("p{number}"), found);
        }
        for part in query.split("pullRequests(headRefName: $").skip(1) {
            let var: String = part.chars().take_while(char::is_ascii_alphanumeric).collect();
            let branch = variables[&var].as_str().unwrap_or("");
            let nodes: Vec<Value> = self
                .prs
                .iter()
                .filter(|p| p.1 == branch && p.2 == "OPEN")
                .map(pr)
                .collect();
            repo.insert(var, json!({ "nodes": nodes }));
        }
        (200, json!({ "data": { "repository": repo } }))
    }

    /// Whether `bearer` is a JWT for the App, in date and signed by its key.
    fn app_jwt(&self, bearer: Option<&str>) -> bool {
        let Some(jwt) = bearer else { return false };
        let parts: Vec<&str> = jwt.split('.').collect();
        let [_, claims, signature] = parts[..] else {
            return false;
        };
        let Ok(claims) = URL_SAFE_NO_PAD.decode(claims) else {
            return false;
        };
        let claims: Value = serde_json::from_slice(&claims).unwrap_or(Value::Null);
        if claims["iss"].as_str().and_then(|iss| iss.parse().ok()) != Some(APP_ID) {
            return false;
        }
        let signed = format!("{}.{}", parts[0], parts[1]);
        let signature = URL_SAFE_NO_PAD.decode(signature).unwrap_or_default();
        ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, &self.key)
            .verify(signed.as_bytes(), &signature)
            .is_ok()
    }

    /// Whether a git request carries a token minted for `repo` with
    /// `contents: write`.
    fn git_token(&self, repo: &str, headers: &HashMap<String, String>) -> bool {
        let Some(basic) = headers.get("authorization").and_then(|a| a.strip_prefix("Basic ")) else {
            return false;
        };
        let Some(decoded) = STANDARD.decode(basic).ok().and_then(|d| String::from_utf8(d).ok()) else {
            return false;
        };
        let Some((user, token)) = decoded.split_once(':') else {
            return false;
        };
        let name = repo.rsplit('/').next().unwrap_or("");
        self.minted.iter().any(|m| {
            m.token == token
                && m.repositories
                    .as_ref()
                    .is_some_and(|names| names.iter().any(|n| n == name))
                && m.permissions["contents"] == "write"
        }) && user == "x-access-token"
    }
}

/// `/<owner>/<name>.git/<rest>`: the repository and the rest.
fn git_path(path: &str) -> Option<(String, String)> {
    let at = path.find(".git/")?;
    let repo = path[1..at].to_owned();
    (repo.matches('/').count() == 1).then(|| (repo, path[at + ".git".len()..].to_owned()))
}

/// git's smart HTTP, through `git http-backend`, for a token minted for the
/// repository; anything else gets a 401, as GitHub asks for one.
async fn git(
    fake: &Arc<Mutex<Fake>>,
    method: &str,
    repo: &str,
    rest: &str,
    query: &str,
    headers: &HashMap<String, String>,
    body: Vec<u8>,
) -> Response<Full<Bytes>> {
    let (allowed, root) = {
        let fake = fake.lock().unwrap();
        (fake.git_token(repo, headers), fake.repos.clone())
    };
    if !allowed {
        let mut response = Response::new(Full::new(Bytes::from("Authentication required")));
        *response.status_mut() = hyper::StatusCode::UNAUTHORIZED;
        response
            .headers_mut()
            .insert("WWW-Authenticate", "Basic realm=\"GitHub\"".parse().unwrap());
        return response;
    }
    let mut command = Command::new(real_git());
    command
        .arg("http-backend")
        .env_clear()
        .env("GIT_PROJECT_ROOT", &root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("PATH_INFO", format!("/{repo}.git{rest}"))
        .env("QUERY_STRING", query)
        .env("REQUEST_METHOD", method)
        .env("REMOTE_USER", "x-access-token")
        .env("REMOTE_ADDR", "127.0.0.1")
        .env("CONTENT_LENGTH", body.len().to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (header, var) in [
        ("content-type", "CONTENT_TYPE"),
        ("content-encoding", "HTTP_CONTENT_ENCODING"),
        ("git-protocol", "GIT_PROTOCOL"),
    ] {
        if let Some(value) = headers.get(header) {
            command.env(var, value);
        }
    }
    let output = tokio::task::spawn_blocking(move || {
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(&body).unwrap();
        child.wait_with_output().unwrap()
    })
    .await
    .unwrap();
    // A CGI answer: headers, a blank line, the body.
    let out = output.stdout;
    let split = out
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|at| (at, 4))
        .or_else(|| out.windows(2).position(|w| w == b"\n\n").map(|at| (at, 2)))
        .unwrap_or((out.len(), 0));
    let head = String::from_utf8_lossy(&out[..split.0]).into_owned();
    let mut response = Response::new(Full::new(Bytes::from(out[split.0 + split.1..].to_vec())));
    for line in head.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("status") {
            let code = value.split(' ').next().and_then(|c| c.parse().ok()).unwrap_or(200);
            *response.status_mut() = hyper::StatusCode::from_u16(code).unwrap();
        } else if let (Ok(name), Ok(value)) = (
            hyper::header::HeaderName::from_bytes(name.as_bytes()),
            hyper::header::HeaderValue::from_str(value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

/// The git this machine has.
fn real_git() -> &'static str {
    ["/usr/bin/git", "/usr/local/bin/git", "/opt/homebrew/bin/git"]
        .into_iter()
        .find(|git| Path::new(git).exists())
        .expect("git is installed")
}

/// A fresh App key, as GitHub hands one out.
fn new_key() -> String {
    let out = Command::new("openssl")
        .args(["genrsa", "2048"])
        .stderr(Stdio::null())
        .output()
        .expect("openssl is installed");
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

/// A PEM key's public half, as GitHub keeps it.
fn public_key(pem: &str) -> Vec<u8> {
    let begin = pem.find("-----BEGIN ").unwrap();
    let rest = &pem[begin + "-----BEGIN ".len()..];
    let (label, rest) = rest.split_once("-----").unwrap();
    let (body, _) = rest.split_once("-----END").unwrap();
    let body: String = body.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let der = STANDARD.decode(body).unwrap();
    let pair = match label {
        "RSA PRIVATE KEY" => ring::signature::RsaKeyPair::from_der(&der),
        _ => ring::signature::RsaKeyPair::from_pkcs8(&der),
    };
    pair.unwrap().public().as_ref().to_vec()
}

// ---------------------------------------------------------------------------
// The world a test runs in.

struct World {
    dir: tempfile::TempDir,
    github: GitHub,
}

impl World {
    /// The server as the wizard leaves it, with these Claude accounts in
    /// its pool, by label and token.
    async fn new(accounts: &[(&str, &str)]) -> Self {
        // Short, so the host's socket path fits macOS's 104 bytes.
        let dir = tempfile::Builder::new().prefix("nodus-rl-").tempdir_in("/tmp").unwrap();
        let root = dir.path().canonicalize().unwrap();
        for folder in [
            "home",
            "bin",
            "log",
            "data",
            "run",
            "sock",
            "github/acme",
            "shims",
            "app",
        ] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        let pem = new_key();
        let github = GitHub::start(root.join("github"), &pem).await;
        let world = Self { dir, github };
        world.stand_in(accounts);
        world.set_up(&pem);
        world.repository();
        world
    }

    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn data(&self) -> PathBuf {
        self.root().join("data")
    }

    fn log(&self) -> PathBuf {
        self.root().join("log")
    }

    /// Lets a stand-in that holds finish.
    fn go(&self) {
        std::fs::write(self.log().join("go"), "").unwrap();
    }

    /// The stand-in `claude`, the sessions' environment, and the pool.
    fn stand_in(&self, accounts: &[(&str, &str)]) {
        let script = r##"#!/bin/sh
LOG="@LOG@"
GITHUB="@GITHUB@"
if [ "$1" = "--version" ]; then echo "9.9.9 (Claude Code)"; exit 0; fi
if [ "$1" = "-p" ]; then echo '{"type":"result","is_error":false,"result":"OK"}'; exit 0; fi

n=1
while [ -e "$LOG/args.$NODUS_SESSION.$n" ]; do n=$((n+1)); done
env > "$LOG/env.$NODUS_SESSION.$n"
printf '%s\n' "$@" > "$LOG/args.$NODUS_SESSION.$n"
{ pwd -P; [ -f .nodus/ran ] && echo setup-ran; } > "$LOG/cwd.$NODUS_SESSION.$n"
coordinator=""
case "$*" in *"You are the coordinator"*) coordinator=1 ;; esac

dir="$HOME/.claude/projects/$(pwd -P | sed 's/[^A-Za-z0-9]/-/g')"
mkdir -p "$dir"
T="$dir/$NODUS_SESSION.jsonl"
line() { # type, uuid, message
  printf '%s\n' "{\"type\":\"$1\",\"sessionId\":\"$NODUS_SESSION\",\"cwd\":\"$(pwd -P)\",\"timestamp\":\"$(date -u +%Y-%m-%dT%H:%M:%S.000Z)\",\"uuid\":\"$2\",\"message\":$3}" >> "$T"
}
post() { # event, body
  printf '%s' "$2" | curl -s -m 5 -X POST -H 'Content-Type: application/json' --data-binary @- -K "$NODUS_HOOK_CONFIG" "http://127.0.0.1:$NODUS_PORT/hook?evt=$1&sid=$NODUS_SESSION" >/dev/null 2>&1
}
mcp() { # tool, arguments
  printf '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"%s","arguments":%s}}' "$1" "$2" \
    | curl -s -m 10 -X POST -H 'Content-Type: application/json' -H "Authorization: Bearer $NODUS_TOKEN" -H "X-Nodus-Session: $NODUS_SESSION" --data-binary @- "http://127.0.0.1:$NODUS_PORT/mcp" >> "$LOG/mcp.$NODUS_SESSION" 2>&1
  echo >> "$LOG/mcp.$NODUS_SESSION"
}
esc() { # text, as the inside of a JSON string
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g' | awk 'NR > 1 { printf "%s", "\\n" } { printf "%s", $0 }'
}
now=$(date +%s)
case "$CLAUDE_CODE_OAUTH_TOKEN" in
  tok-alpha) reset=$((now + 600)) ;;
  *) reset=$((now + 900)) ;;
esac
limit() {
  post StatusLine "{\"model\":{\"display_name\":\"Stand-in\"},\"rate_limits\":{\"five_hour\":{\"used_percentage\":100,\"resets_at\":$reset}}}"
  post StopFailure '{"hook_event_name":"StopFailure","error":"rate_limit"}'
}
t=0
turn() { # the prompt
  t=$((t+1))
  printf '%s\n' "$1" >> "$LOG/typed.$NODUS_SESSION"
  line user "u$n-$t" "{\"role\":\"user\",\"content\":\"$(esc "$1")\"}"
  post UserPromptSubmit '{"hook_event_name":"UserPromptSubmit","prompt":"go"}'
  case "$1" in
    *LIMIT*)
      if [ ! -e "$LOG/limited.$NODUS_SESSION" ]; then
        touch "$LOG/limited.$NODUS_SESSION"
        limit
        return
      fi ;;
    Continue.) while [ ! -e "$LOG/go" ]; do sleep 0.2; done ;;
  esac
  [ -f "$LOG/delay" ] && sleep "$(cat "$LOG/delay")"
  if [ -n "$coordinator" ] && [ -f "$LOG/plan" ] && [ ! -e "$LOG/planned" ]; then
    touch "$LOG/planned"
    while IFS='|' read -r title brief; do
      mcp start_session "{\"title\":\"$title\",\"prompt\":\"$brief\"}"
    done < "$LOG/plan"
  fi
  pr=$(printf '%s' "$1" | sed -n 's/.*PR \([0-9][0-9]*\).*/\1/p' | head -n 1)
  if [ -n "$pr" ]; then
    url="$GITHUB/acme/shop/pull/$pr"
    line assistant "a$n-$t" "{\"role\":\"assistant\",\"content\":[{\"type\":\"tool_use\",\"id\":\"tu$n-$t\",\"name\":\"Bash\",\"input\":{\"command\":\"gh pr create --fill\"}}]}"
    line user "r$n-$t" "{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"tu$n-$t\",\"content\":\"$url\"}]}"
  fi
  line assistant "w$n-$t" "{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"Done with turn $t\"}]}"
  post Stop '{"hook_event_name":"Stop"}'
  echo "turn $t done"
}

printf '\033[?2004h'
echo "stand-in ready"
prompt=""
seen=""
for arg in "$@"; do
  if [ "$seen" = "--" ]; then prompt="$arg"; fi
  [ "$arg" = "--" ] && seen="--"
done
[ -n "$prompt" ] && turn "$prompt"
# What's typed in comes as a paste, its lines together, then Return.
buf=""
pasting=""
while IFS= read -r typed; do
  case "$typed" in *'[200~'*) pasting=1 ;; esac
  buf="$buf$typed
"
  case "$typed" in *'[201~'*) pasting="" ;; esac
  [ -n "$pasting" ] && continue
  text=$(printf '%s' "$buf" | tr -d '\033\r' | sed 's/\[20[01]~//g')
  buf=""
  [ -n "$text" ] && turn "$text"
done
"##
        .replace("@LOG@", &self.log().to_string_lossy())
        .replace("@GITHUB@", &self.github.url);
        stand_in(&self.root().join("bin/claude"), &script);
        // SRV-141: the sessions' environment.
        std::fs::write(
            self.data().join("env"),
            format!(
                "PATH={}/bin:/usr/bin:/bin\nSHELL=/bin/sh\nLANG=en_US.UTF-8\n",
                self.root().display()
            ),
        )
        .unwrap();
        // SRV-101: the pool.
        let accounts: Vec<Value> = accounts
            .iter()
            .map(|(label, token)| json!({ "id": label.to_lowercase(), "label": label, "token": token, "addedAt": 1, "state": "ok" }))
            .collect();
        std::fs::write(
            self.data().join("claude-accounts.json"),
            Value::Array(accounts).to_string(),
        )
        .unwrap();
    }

    /// The server as the wizard leaves it: the App and its key, and Alice
    /// and Bob signed in, each on a device.
    fn set_up(&self, pem: &str) {
        let data = self.data();
        let private = |name: &str, text: &str| {
            std::fs::write(data.join(name), text).unwrap();
            std::fs::set_permissions(data.join(name), std::fs::Permissions::from_mode(0o600)).unwrap();
        };
        private(
            "server.json",
            &json!({
                "name": "Box",
                "setup": [],
                "github": {
                    "appId": APP_ID, "slug": "nodus-box", "name": "Nodus · Box", "owner": "acme",
                    "htmlUrl": format!("{}/apps/nodus-box", self.github.url), "clientId": "Iv1.fake",
                    "clientSecret": "secret", "workflows": false, "createdAt": 1, "installations": [INSTALLATION]
                }
            })
            .to_string(),
        );
        private("github-app.pem", pem);
        let members = [(100, "alice", "Alice Liddell"), (200, "bob", "Bob")].map(|(github_id, login, name)| Member {
            github_id,
            login: login.into(),
            name: Some(name.into()),
            avatar_url: None,
            added_by: None,
            added_at: 1.0,
        });
        private("members.json", &serde_json::to_string(&members).unwrap());
        let device = |id: &str, token: &str, github_id: u64| {
            json!({
                "id": id, "tokenHash": sha256_hex(token), "githubId": github_id, "name": id,
                "createdAt": 1, "lastSeenAt": 1
            })
        };
        private(
            "devices.json",
            &json!([device("d-alice", ALICE_TOKEN, 100), device("d-bob", BOB_TOKEN, 200)]).to_string(),
        );
    }

    /// `acme/shop`, with a `.nodus/setup` that leaves a mark.
    fn repository(&self) {
        let work = self.root().join("shop-work");
        std::fs::create_dir_all(work.join(".nodus")).unwrap();
        std::fs::write(work.join("README.md"), "# Shop\n").unwrap();
        std::fs::write(work.join(".gitignore"), ".nodus/ran\n").unwrap();
        stand_in(
            &work.join(".nodus/setup"),
            "#!/bin/sh\necho installing\ntouch .nodus/ran\necho \"set up on port $PORT\"\n",
        );
        plain_git(&work, &["init", "-q", "-b", "main"]);
        plain_git(&work, &["add", "-A"]);
        plain_git(
            &work,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-q",
                "-m",
                "First",
            ],
        );
        let bare = self.root().join("github/acme/shop.git");
        plain_git(
            &self.root(),
            &[
                "clone",
                "-q",
                "--bare",
                &work.to_string_lossy(),
                &bare.to_string_lossy(),
            ],
        );
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nodus-server"));
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.root().join("home"))
            .env("NODUS_USER_DATA", self.data())
            .env("NODUS_GITHUB_API_URL", &self.github.url)
            .env("NODUS_GITHUB_URL", &self.github.url)
            .env("NODUS_SHIMS", self.root().join("shims"));
        command
    }

    fn socket(&self) -> String {
        self.root().join("sock/host.sock").to_string_lossy().into_owned()
    }

    /// The session host, on its own, as `nodus-host.service` runs it.
    fn host(&self) -> Host {
        Host(
            self.command(&["host", "--socket", &self.socket()])
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    /// `serve`, connected to that host, once it's listening; on `bind`.
    fn serve_on(&self, bind: &str) -> Server {
        let run = self.root().join("run");
        let run = run.to_string_lossy();
        let socket = self.socket();
        let args = ["serve", "--bind", bind, "--run-home", &run, "--host-socket", &socket];
        let mut child = self
            .command(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let output = Arc::new(Mutex::new(String::new()));
        let (listening, url) = std::sync::mpsc::channel();
        let stdout = child.stdout.take().unwrap();
        let kept = Arc::clone(&output);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(at) = line.find("listening http://") {
                    let _ = listening.send(line[at + "listening ".len()..].to_owned());
                }
                kept.lock().unwrap().push_str(&line);
                kept.lock().unwrap().push('\n');
            }
        });
        let url = url
            .recv_timeout(WAIT)
            .unwrap_or_else(|_| panic!("the server didn't listen: {}", output.lock().unwrap()));
        Server { child, url }
    }

    fn serve(&self) -> Server {
        self.serve_on("127.0.0.1:0")
    }

    /// Adds `acme/shop`.
    async fn shop(&self, client: &Client) -> Project {
        call(
            client,
            Request::ProjectsAddGithub {
                full_name: "acme/shop".into(),
                name: None,
                color: None,
            },
        )
        .await
    }

    /// The `n`th start of a session: its environment, its folder and its
    /// arguments, once it has started.
    async fn started(&self, session_id: &str, n: u32) -> Start {
        let log = self.log();
        let read = |what: &str| std::fs::read_to_string(log.join(format!("{what}.{session_id}.{n}"))).ok();
        let (env, cwd, args) =
            eventually(|| Some((read("env")?, read("cwd").filter(|c| !c.is_empty())?, read("args")?))).await;
        Start {
            env: env
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            cwd,
            args: args.lines().map(str::to_owned).collect(),
        }
    }

    /// The app's core, headless, as the app starts it, with a data folder
    /// of its own: it runs no sessions of its own.
    async fn app(&self, name: &str) -> Nodus {
        let home = self.root().join(format!("app/{name}-home"));
        std::fs::create_dir_all(&home).unwrap();
        let vars: BTreeMap<String, String> = [
            ("PATH", "/usr/bin:/bin".to_owned()),
            ("HOME", home.display().to_string()),
            ("SHELL", "/bin/sh".to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let env = nodus_platform::Env::with_vars(vars, Some(&home)).await;
        let nodus = Nodus::start(NodusConfig {
            env: EnvSource::Given(env),
            home,
            host_launcher: Some(Arc::new(NoHost)),
            secrets: Some(Arc::new(SafeStorage::with_mac_password(b"a test password"))),
            ..NodusConfig::new(
                self.root().join(format!("app/{name}")),
                tokio::runtime::Handle::current(),
            )
        })
        .unwrap();
        nodus.launch().await.unwrap();
        nodus
    }
}

impl Drop for World {
    /// The session host outlives its server, as it should; here it goes too.
    fn drop(&mut self) {
        let _ = Command::new("pkill")
            .args(["-f", &self.root().to_string_lossy()])
            .status();
    }
}

/// What a session's process started with.
struct Start {
    env: BTreeMap<String, String>,
    cwd: String,
    args: Vec<String>,
}

/// The app runs no sessions of its own here: its host is never started.
struct NoHost;

impl HostLauncher for NoHost {
    fn start(&self, _paths: &HostPaths) -> std::io::Result<()> {
        Err(std::io::Error::other("no local sessions in this test"))
    }
}

fn stand_in(file: &Path, script: &str) {
    std::fs::write(file, script).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn plain_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new(real_git()).args(args).current_dir(dir).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn sha256_hex(text: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The session host, stopped when the test ends.
struct Host(Child);

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Server {
    child: Child,
    url: String,
}

impl Server {
    async fn connect(&self, token: &str) -> (Client, Events) {
        Client::connect(&self.url, token).await.unwrap()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn call<T: serde::de::DeserializeOwned>(client: &Client, request: Request) -> T {
    let name = request.name();
    client
        .call_as(&request)
        .await
        .unwrap_or_else(|err| panic!("{name}: {}", err.message))
}

/// Waits for `check` to give something, a few times a second.
async fn eventually<T>(mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(tokio::time::Instant::now() < deadline, "waited too long");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

async fn board(client: &Client, project: &Project) -> BoardSnapshot {
    call(
        client,
        Request::BoardLoad {
            project_id: project.id.clone(),
        },
    )
    .await
}

/// Loads the board until `check` finds what it waits for in it.
async fn board_until<T>(client: &Client, project: &Project, mut check: impl FnMut(&BoardSnapshot) -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let snapshot = board(client, project).await;
        if let Some(found) = check(&snapshot) {
            return found;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "waited too long; rails {:?}, tickets {:?}",
            snapshot.rails,
            snapshot.tickets
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// POSTs to the session host's hook port.
async fn post(port: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let mut request = client
        .post(format!("http://127.0.0.1:{port}{path}"))
        .header("Content-Type", "application/json")
        .body(body.to_owned());
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.text().await.unwrap_or_default())
}

/// Waits for a `board-changed` about the project among `events`.
async fn heard_board_changed(events: &mut Events, project: &Project) {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match tokio::time::timeout(left, events.next()).await {
            Ok(Some(Event::BoardChanged { project_id })) if project_id == project.id => return,
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => panic!("no board-changed came"),
        }
    }
}

/// The server as the app shows it, once the app is connected to it.
async fn connected(app: &Nodus, server_id: &str) -> ServerInfo {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let info = app.servers().status(server_id).unwrap();
        if info.state == ServerState::Connected {
            return info;
        }
        assert!(tokio::time::Instant::now() < deadline, "never connected: {info:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A front for `upstream` that answers `GET /api/hello` as a server from
/// before rails would, with no `features`, and passes everything else on.
async fn old_hello(upstream: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = upstream.trim_start_matches("http://").to_owned();
    let hello = nodus_wire::client::hello(&format!("http://{upstream}")).await.unwrap();
    let body = json!({
        "name": hello.name, "version": hello.version, "protocol": hello.protocol, "needsSetup": false
    })
    .to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let (upstream, body) = (upstream.clone(), body.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read(&mut byte).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(byte[0]);
                }
                if head.starts_with(b"GET /api/hello") {
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                    return;
                }
                let Ok(mut there) = tokio::net::TcpStream::connect(&upstream).await else {
                    return;
                };
                if there.write_all(&head).await.is_ok() {
                    let _ = tokio::io::copy_bidirectional(&mut stream, &mut there).await;
                }
            });
        }
    });
    url
}

/// The project's events from now on, for this connection.
async fn watch(client: &Client, project: &Project) {
    let _: Value = call(
        client,
        Request::Watch {
            projects: vec![project.id.clone()],
        },
    )
    .await;
}

/// A Claude card a member starts on the board, on `prompt`.
async fn new_card(client: &Client, project: &Project, name: &str, prompt: &str, y: f64) -> String {
    let card: SessionCard = call(
        client,
        Request::SessionCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 0, "y": y, "name": name, "initialPrompt": prompt })).unwrap(),
        },
    )
    .await;
    card.node.session_id
}

/// The board's coordinator, started by `client` on `prompt`.
async fn new_coordinator(client: &Client, project: &Project, prompt: &str) -> String {
    let card: SessionCard = call(
        client,
        Request::CoordinatorCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 900, "y": 0, "initialPrompt": prompt })).unwrap(),
        },
    )
    .await;
    card.node.session_id
}

/// A card on the board, inside sessions included.
fn card(snapshot: &BoardSnapshot, session_id: &str) -> Option<SessionCard> {
    snapshot.cards.iter().find(|c| c.node.session_id == session_id).cloned()
}

/// What a session has been given as prompts so far, as its stand-in kept it.
fn typed(world: &World, session_id: &str) -> String {
    std::fs::read_to_string(world.log().join(format!("typed.{session_id}"))).unwrap_or_default()
}

/// The reports a coordinator has been given so far.
fn reports(world: &World, coordinator: &str) -> Vec<String> {
    typed(world, coordinator)
        .split("[Nodus] Board report")
        .skip(1)
        .map(str::to_owned)
        .collect()
}

/// Waits for a report to the coordinator with a line about `member`, and
/// gives that line.
async fn reported(world: &World, coordinator: &str, member: &str) -> String {
    eventually(|| {
        reports(world, coordinator)
            .iter()
            .flat_map(|r| r.lines())
            .find(|line| line.contains(member))
            .map(str::to_owned)
    })
    .await
}

/// A board tool's call as `session_id`, with its own token: the tool's
/// result.
async fn tool(world: &World, session_id: &str, name: &str, args: Value) -> Value {
    let start = world.started(session_id, 1).await;
    let bearer = format!("Bearer {}", start.env["NODUS_TOKEN"]);
    let body = json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": { "name": name, "arguments": args } });
    let (status, said) = post(
        &start.env["NODUS_PORT"],
        "/mcp",
        &[("Authorization", &bearer), ("X-Nodus-Session", session_id)],
        &body.to_string(),
    )
    .await;
    assert_eq!(status, 200, "{said}");
    serde_json::from_str::<Value>(&said).unwrap()["result"].clone()
}

/// A tool's answer, read from its text.
fn said(result: &Value) -> Value {
    assert!(result["isError"].is_null(), "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
}

/// Whom a session's commits are authored and committed as: name and email
/// each (SRV-082).
fn author_and_committer(start: &Start) -> [&str; 4] {
    [
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ]
    .map(|key| start.env.get(key).map_or("", String::as_str))
}

/// The argument after `flag`, if it's there.
fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

/// A session's own worktree on the server (SRV-122).
fn worktree_of(world: &World, session_id: &str) -> PathBuf {
    let short: String = session_id.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    world.root().join("run/projects/shop/worktrees").join(short)
}

// ---------------------------------------------------------------------------

/// SRV-222, SRV-241, SRV-242, SRV-243, COORD-061…COORD-063: the hello says
/// `coordinators`; one Alice starts is the board's, which Bob's app sees and
/// may change and stop; its session is a server session nobody started,
/// in a worktree of its own, with the playbook's server line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_coordinator_started_by_one_member_is_the_boards_and_every_member_sees_it() {
    let world = World::new(&[("Alpha", "tok-alpha")]).await;
    let _host = world.host();
    let server = world.serve();

    // SRV-222: the hello says it has coordinators.
    let hello = nodus_wire::client::hello(&server.url).await.unwrap();
    assert!(
        hello.features.iter().any(|f| f == "coordinators"),
        "{:?}",
        hello.features
    );

    let (alice, _a) = server.connect(ALICE_TOKEN).await;
    let (bob, mut bob_events) = server.connect(BOB_TOKEN).await;
    let project = world.shop(&alice).await;
    watch(&bob, &project).await;
    // A card of Bob's from before the coordinator.
    let early = new_card(&bob, &project, "Fix the cart", "Fix the cart.", 900.0).await;
    world.started(&early, 1).await;

    // SRV-241: Alice starts it, and Bob's app hears the board changed.
    let c = new_coordinator(&alice, &project, "Look after the shop.").await;
    heard_board_changed(&mut bob_events, &project).await;
    let seen = board(&bob, &project).await;
    assert_eq!(
        seen.coordinator.as_ref().map(|k| k.session_id.as_str()),
        Some(c.as_str())
    );
    // SRV-242: the board's, started by nobody; its first words are Alice's.
    let node = card(&seen, &c).unwrap().node;
    assert_eq!(node.created_by(), None);
    let mine = board_until(&bob, &project, |b| {
        let prompts = card(b, &c)?.node.prompts();
        (!prompts.is_empty()).then_some(prompts)
    })
    .await;
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].by, "alice");

    // SRV-243, COORD-031, COORD-063: in its own worktree, in auto mode, with
    // the playbook's server line and the ask rules; the App's bot is its
    // commits' author.
    let start = world.started(&c, 1).await;
    let mut lines = start.cwd.lines();
    assert_eq!(Path::new(lines.next().unwrap()), worktree_of(&world, &c));
    assert_eq!(lines.next(), Some("setup-ran"));
    assert_eq!(arg_after(&start.args, "--permission-mode"), Some("auto"));
    // The stand-in keeps an argument's lines as lines.
    let playbook = arg_after(&start.args, "--append-system-prompt").unwrap();
    assert!(playbook.starts_with("You are the coordinator"), "{playbook}");
    let shared = start.args.iter().filter(|line| line.starts_with(SHARED_LINE)).count();
    assert_eq!(shared, 1, "{:?}", start.args);
    let settings: Value = serde_json::from_str(arg_after(&start.args, "--settings").unwrap()).unwrap();
    assert!(
        settings["permissions"]["ask"]
            .as_array()
            .unwrap()
            .contains(&json!("Bash(git push:*)"))
    );
    assert_eq!(author_and_committer(&start), [BOT, BOT_EMAIL, BOT, BOT_EMAIL]);
    assert_eq!(node.driven_by(), None);
    assert_eq!(start.args.last().map(String::as_str), Some("Look after the shop."));

    // COORD-001: one a board, whoever asks.
    let again = bob
        .call_as::<SessionCard>(&Request::CoordinatorCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 0, "y": 0, "initialPrompt": "Another." })).unwrap(),
        })
        .await
        .unwrap_err();
    assert_eq!(again.message, "This board already has a coordinator");

    // SRV-242: every member may tuck members in, take them out, put them
    // back, and stop it; Alice's app sees each.
    let set = |request: Request| {
        let bob = &bob;
        async move {
            let _: Value = call(bob, request).await;
        }
    };
    set(Request::CoordinatorInside {
        project_id: project.id.clone(),
        session_id: early.clone(),
        inside: true,
    })
    .await;
    assert!(card(&board(&alice, &project).await, &early).unwrap().node.inside());
    set(Request::CoordinatorMember {
        project_id: project.id.clone(),
        session_id: early.clone(),
        member: false,
    })
    .await;
    let out = card(&board(&alice, &project).await, &early).unwrap().node;
    assert!(!out.inside() && out.no_coordinator());
    set(Request::CoordinatorMember {
        project_id: project.id.clone(),
        session_id: early.clone(),
        member: true,
    })
    .await;
    assert!(
        !card(&board(&alice, &project).await, &early)
            .unwrap()
            .node
            .no_coordinator()
    );
    set(Request::CoordinatorStop {
        project_id: project.id.clone(),
    })
    .await;
    let stopped = board(&alice, &project).await;
    assert!(stopped.coordinator.is_none());
    assert!(card(&stopped, &c).is_some(), "its card stays");
}

/// SRV-240, SRV-243, SRV-244, SRV-249, COORD-064, COORD-065: a member's
/// turn ending is reported into the coordinator within the report loop's
/// time; its `start_session` makes a server card inside it, and its
/// `create_session` one on the board, each in a worktree of its own,
/// started by nobody and committing as the member whose message it was
/// answering; any other session's `create_session` is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_coordinator_hears_from_members_and_is_the_one_that_starts_sessions() {
    let world = World::new(&[("Alpha", "tok-alpha")]).await;
    let _host = world.host();
    let server = world.serve();
    let (alice, _a) = server.connect(ALICE_TOKEN).await;
    let (bob, _b) = server.connect(BOB_TOKEN).await;
    let project = world.shop(&alice).await;
    let c = new_coordinator(&alice, &project, "Look after the shop.").await;
    world.started(&c, 1).await;

    // COORD-020…COORD-022: Bob's card is a member; its turn ending is
    // reported into the coordinator, by the server, as one line.
    let member = new_card(&bob, &project, "Fix the cart", "Fix the cart.", 900.0).await;
    let line = reported(&world, &c, &member).await;
    assert!(
        line.contains("“Fix the cart” ended its turn: Done with turn 1"),
        "{line}"
    );

    // SRV-243, SRV-249, COORD-064: start_session makes a server card inside
    // it, while it answers Alice's message (her first words, SRV-142).
    let last = board_until(&alice, &project, |b| card(b, &c)?.node.prompts().pop()).await;
    assert_eq!(last.by, "alice");
    let started = said(
        &tool(
            &world,
            &c,
            "start_session",
            json!({ "title": "Check the totals", "prompt": "Check the cart totals." }),
        )
        .await,
    );
    assert_eq!(started["inside"], json!(true));
    let inside = started["session_id"].as_str().unwrap().to_owned();
    let start = world.started(&inside, 1).await;
    assert_eq!(
        Path::new(start.cwd.lines().next().unwrap()),
        worktree_of(&world, &inside)
    );
    // Alice authors its commits and the App's bot commits them, though
    // nobody started it.
    assert_eq!(author_and_committer(&start), [ALICE_NAME, ALICE_EMAIL, BOT, BOT_EMAIL]);
    let node = card(&board(&bob, &project).await, &inside).unwrap().node;
    assert!(node.inside());
    assert_eq!(node.started_by().as_deref(), Some(c.as_str()));
    assert_eq!(node.created_by(), None);
    assert_eq!(node.driven_by(), Some("alice"));
    // COORD-040: told who started it.
    let note = arg_after(&start.args, "--append-system-prompt").unwrap();
    assert!(note.contains("started you"), "{note}");
    // It reports too.
    let line = reported(&world, &c, &inside).await;
    assert!(line.contains("“Check the totals” ended its turn"), "{line}");

    // TOOL-117 on a server: the coordinator's create_session starts a card
    // on the board; anyone else's is refused, the members' and the one it
    // started alike. SRV-249: Bob's message is the one it answers now.
    let _: Value = call(
        &bob,
        Request::SessionSend {
            project_id: project.id.clone(),
            session_id: c.clone(),
            text: "Tidy up next.".into(),
        },
    )
    .await;
    board_until(&bob, &project, |b| {
        card(b, &c)?.node.prompts().pop().filter(|p| p.by == "bob")
    })
    .await;
    let made = said(
        &tool(
            &world,
            &c,
            "create_session",
            json!({ "title": "Tidy the README", "prompt": "Tidy the README." }),
        )
        .await,
    );
    let helper = made["session_id"].as_str().unwrap().to_owned();
    let start = world.started(&helper, 1).await;
    assert_eq!(
        Path::new(start.cwd.lines().next().unwrap()),
        worktree_of(&world, &helper)
    );
    assert_eq!(author_and_committer(&start), [BOB_NAME, BOB_EMAIL, BOT, BOT_EMAIL]);
    let node = card(&board(&alice, &project).await, &helper).unwrap().node;
    assert!(!node.inside());
    assert_eq!(node.started_by().as_deref(), Some(c.as_str()));
    assert_eq!(node.created_by(), None);
    assert_eq!(node.driven_by(), Some("bob"));
    for other in [&member, &inside] {
        let refused = tool(&world, other, "create_session", json!({ "prompt": "Go." })).await;
        assert_eq!(refused["isError"], json!(true), "{refused}");
        assert_eq!(
            refused["content"][0]["text"],
            json!("Sessions can’t start other sessions here")
        );
    }
}

/// SRV-224, SRV-244, COORD-065: a member's pull request merging on GitHub is
/// reported as `pr`, from the server's own look at GitHub.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_members_pull_request_merging_is_reported() {
    let world = World::new(&[("Alpha", "tok-alpha")]).await;
    let _host = world.host();
    let server = world.serve();
    let (alice, _a) = server.connect(ALICE_TOKEN).await;
    let project = world.shop(&alice).await;
    world.github.fake().prs.push((1, "feature/cart".into(), "OPEN"));
    world.github.fake().prs.push((2, "feature/readme".into(), "OPEN"));
    let c = new_coordinator(&alice, &project, "Look after the shop.").await;
    world.started(&c, 1).await;

    // Its session opens #1, which GitHub says is open.
    let member = new_card(&alice, &project, "Fix the cart", "Fix the cart and open PR 1.", 900.0).await;
    board_until(&alice, &project, |b| {
        let prs = card(b, &member)?.node.prs();
        prs.iter()
            .any(|pr| pr.number == 1 && pr.state == Some(PrState::Open))
            .then_some(())
    })
    .await;

    // GitHub merges it. The server sees it the next time it asks, which a
    // pull request it hasn't asked about yet brings forward (SRV-224).
    world.github.fake().prs[0].2 = "MERGED";
    let _: Value = call(
        &alice,
        Request::SessionSend {
            project_id: project.id.clone(),
            session_id: member.clone(),
            text: "Now open PR 2.".into(),
        },
    )
    .await;
    // The board loading is what puts #2 on the card (DRAWER-011).
    let merged = board_until(&alice, &project, |_| {
        reports(&world, &c)
            .iter()
            .flat_map(|r| r.lines())
            .find(|line| line.contains(&member) && line.contains("#1 ") && line.contains("merged"))
            .map(str::to_owned)
    })
    .await;
    assert!(merged.contains("“Fix the cart” #1 Pull request 1 · merged"), "{merged}");
    let asked = world.github.fake().asked.first().cloned().expect("GitHub was asked");
    assert_eq!(
        asked["permissions"],
        json!({ "pull_requests": "read", "checks": "read" })
    );
}

/// SRV-244, COORD-065: a member whose turn hits its account's limit is
/// moved to another account and goes on with the same turn, which the
/// coordinator hears of once, when it really ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_moved_at_its_limit_reports_once_its_turn_really_ends() {
    let world = World::new(&[("Alpha", "tok-alpha"), ("Beta", "tok-beta")]).await;
    let _host = world.host();
    let server = world.serve();
    let (alice, _a) = server.connect(ALICE_TOKEN).await;
    let project = world.shop(&alice).await;
    let c = new_coordinator(&alice, &project, "Look after the shop.").await;
    world.started(&c, 1).await;

    let member = new_card(&alice, &project, "Fix the cart", "Fix the cart. LIMIT", 900.0).await;
    let first = world.started(&member, 1).await.env["CLAUDE_CODE_OAUTH_TOKEN"].clone();
    // The pool moves it to the other account with `Continue.`, where it
    // holds.
    let moved = world.started(&member, 2).await;
    assert_ne!(moved.env["CLAUDE_CODE_OAUTH_TOKEN"], first);
    assert_eq!(moved.args.last().map(String::as_str), Some("Continue."));
    eventually(|| typed(&world, &member).contains("Continue.").then_some(())).await;
    // Neither the failed turn nor its process stopping for the move is an
    // end: nothing waits for a report, past the time one would have gone.
    tokio::time::sleep(Duration::from_secs(22)).await;
    let snapshot = board(&alice, &project).await;
    let pending = snapshot.coordinator.map(|k| k.pending).unwrap_or_default();
    assert!(pending.is_empty(), "{pending:?}");
    assert!(reports(&world, &c).is_empty(), "{:?}", reports(&world, &c));

    // The turn really ends: one report, of the turn's end.
    world.go();
    let line = reported(&world, &c, &member).await;
    assert!(
        line.contains("“Fix the cart” ended its turn: Done with turn 1"),
        "{line}"
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    let lines: usize = reports(&world, &c)
        .iter()
        .flat_map(|r| r.lines())
        .filter(|line| line.contains(&member))
        .count();
    assert_eq!(lines, 1);
}

/// SRV-241, COORD-061: an app sends a server board's coordinator commands
/// to its server, and refuses them itself for a server whose hello doesn't
/// say `coordinators`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_app_refuses_coordinator_commands_for_a_server_without_coordinators() {
    let world = World::new(&[("Alpha", "tok-alpha")]).await;
    let _host = world.host();
    let server = world.serve();
    let (alice, _a) = server.connect(ALICE_TOKEN).await;
    let project = world.shop(&alice).await;
    let opts: nodus_domain::CreateSessionOptions =
        serde_json::from_value(json!({ "x": 900, "y": 0, "initialPrompt": "Look after the shop." })).unwrap();

    // Through the server itself: the call goes there.
    let app = world.app("direct").await;
    let added = app.servers().add(&server.url, ALICE_TOKEN).await.unwrap();
    let info = connected(&app, &added.id).await;
    app.servers().link(&added.id, &project.id).await.unwrap();
    assert!(
        info.features.contains(&"coordinators".to_owned()),
        "{:?}",
        info.features
    );
    let made = app.coordinator().create(&project.id, &opts).await.unwrap();
    let seen = board(&alice, &project).await;
    assert_eq!(
        seen.coordinator.as_ref().map(|k| k.session_id.as_str()),
        Some(made.node.session_id.as_str())
    );
    // Its first words are the member's whose app started it.
    let prompts = board_until(&alice, &project, |b| {
        let prompts = card(b, &made.node.session_id)?.node.prompts();
        (!prompts.is_empty()).then_some(prompts)
    })
    .await;
    assert_eq!(prompts[0].by, "alice");

    // Through a front that answers an older server's hello.
    let old = old_hello(&server.url).await;
    let app = world.app("old").await;
    let added = app.servers().add(&old, ALICE_TOKEN).await.unwrap();
    assert!(connected(&app, &added.id).await.features.is_empty());
    app.servers().link(&added.id, &project.id).await.unwrap();
    let refused = app.coordinator().stop(&project.id).await.unwrap_err();
    assert_eq!(refused.channel, "coordinator:stop");
    assert_eq!(
        refused.message(),
        "Coordinators aren’t on a Nodus server yet. Update the server in Settings → Servers."
    );
    let refused = app.coordinator().create(&project.id, &opts).await.unwrap_err();
    assert_eq!(refused.channel, "coordinator:create");
    assert!(board(&alice, &project).await.coordinator.is_some(), "still there");
}

/// The live recipe (T-65), run by hand: `cargo test -p nodus-server --test
/// coordinator live_server_for_apps -- --ignored --nocapture`. The world
/// above on `127.0.0.1:$NODUS_LIVE_PORT` (7462 by default), with `acme/shop`
/// added, each turn taking 6 s. A coordinator started there starts the two
/// sessions in its plan inside it on its first turn. It prints the server's
/// address and Alice's and Bob's device tokens for the app (the driver's
/// `connect`). It stops when `<world>/stop` appears, or after 30 minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "the live recipe: run by hand, for the app to connect to"]
async fn live_server_for_apps() {
    let world = World::new(&[("Alpha", "tok-alpha")]).await;
    std::fs::write(world.log().join("delay"), "6").unwrap();
    std::fs::write(
        world.log().join("plan"),
        "Check the cart totals|Check that the cart totals add up, and fix them if they don't.\nTidy the README|Tidy the README's install steps.\n",
    )
    .unwrap();
    let _host = world.host();
    let port = std::env::var("NODUS_LIVE_PORT").unwrap_or_else(|_| "7462".into());
    let server = world.serve_on(&format!("127.0.0.1:{port}"));
    let (bob, _b) = server.connect(BOB_TOKEN).await;
    let project = world.shop(&bob).await;
    say(&format!(
        "LIVE url={} alice={ALICE_TOKEN} bob={BOB_TOKEN} project={} world={}",
        server.url,
        project.name,
        world.root().display()
    ));
    let stop = world.root().join("stop");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30 * 60);
    while !stop.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// A line for whoever runs the live recipe.
fn say(line: &str) {
    let _ = writeln!(std::io::stdout().lock(), "{line}");
}
