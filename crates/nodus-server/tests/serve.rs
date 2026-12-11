//! `nodus-server serve` as a service runs it, over its WebSocket: the real
//! binary on loopback with a scratch data folder, an env file, a dev token,
//! and a stand-in `claude` on the env file's PATH that answers `--version`,
//! turns on bracketed paste and echoes what it reads (as in nodus-core's
//! headless tests). The session host is this binary too, started by the
//! server. The real claude is never run, and every server and host a test
//! starts is stopped before it ends.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nodus_domain::{
    BoardSnapshot, Event, GuessProject, Need, NeedKind, OpenSessionResult, Project, ProjectGuess, SessionCard,
    SessionStatus,
};
use nodus_wire::client::{Client, ConnectError, Events, hello};
use nodus_wire::{MAX_FRAME, NOT_AVAILABLE, PROTOCOL, Request};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const WAIT: Duration = Duration::from_secs(20);
const TOKEN: &str = "a-dev-token";

// ---------------------------------------------------------------------------
// The world a test runs in.

struct World {
    dir: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        // Short, so the host's socket path fits macOS's 104 bytes.
        let dir = tempfile::Builder::new()
            .prefix("nodus-srv-")
            .tempdir_in("/tmp")
            .unwrap();
        let world = Self { dir };
        let root = world.root();
        for folder in ["home", "bin", "log", "data"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        write_stand_in(&root.join("bin/claude"), &root.join("log"));
        // SRV-141: the sessions' whole environment, but for HOME, which
        // `--run-home` gives.
        std::fs::write(
            world.data().join("env"),
            format!(
                "# The stand-in first.\nPATH={}/bin:/usr/bin:/bin\nHOME=/nowhere\nSHELL=/bin/sh\nLANG=en_US.UTF-8\n",
                root.display()
            ),
        )
        .unwrap();
        // SRV-101: one Claude account in the pool, so sessions can start.
        std::fs::write(
            world.data().join("claude-accounts.json"),
            r#"[{"id":"seed","label":"Test","token":"test-token","addedAt":1,"state":"ok"}]"#,
        )
        .unwrap();
        world
    }

    fn root(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn data(&self) -> PathBuf {
        self.root().join("data")
    }

    /// The binary, with nothing of this process's environment but a PATH.
    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nodus-server"));
        command
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.root().join("home"))
            .env("NODUS_USER_DATA", self.data());
        command
    }

    /// `serve --bind 127.0.0.1:0 --dev-token … --run-home …`, then `extra`.
    fn serve_command(&self, extra: &[&str]) -> Command {
        let home = self.root().join("home");
        let home = home.to_string_lossy();
        let mut args = vec![
            "serve",
            "--bind",
            "127.0.0.1:0",
            "--dev-token",
            TOKEN,
            "--run-home",
            &home,
        ];
        args.extend_from_slice(extra);
        self.command(&args)
    }

    /// The server, once it's listening.
    fn serve(&self) -> Server {
        self.serve_with(&[])
    }

    /// The server with more flags, once it's listening.
    fn serve_with(&self, extra: &[&str]) -> Server {
        let mut child = self
            .serve_command(extra)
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
        Server { child, url, output }
    }

    /// A repository with one commit, and a bare clone of it to add by URL.
    fn bare_repo(&self, name: &str) -> PathBuf {
        let work = self.root().join(format!("{name}-work"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("README.md"), "# Shop\n").unwrap();
        git(&work, &["init", "-q"]);
        git(&work, &["add", "README.md"]);
        git(
            &work,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-q",
                "-m",
                "First",
            ],
        );
        let bare = self.root().join(format!("{name}.git"));
        git(
            &self.root(),
            &[
                "clone",
                "-q",
                "--bare",
                &work.to_string_lossy(),
                &bare.to_string_lossy(),
            ],
        );
        bare
    }

    /// A folder on the server added with `projects:add`: a clone of `bare`
    /// when one is given. Projects from GitHub are tests/github.rs's.
    async fn add_project(&self, server: &Server, folder: &Path, bare: Option<&Path>) -> Project {
        if let Some(bare) = bare {
            git(
                &self.root(),
                &["clone", "-q", &bare.to_string_lossy(), &folder.to_string_lossy()],
            );
        }
        let (client, _events) = Client::connect(&server.url, TOKEN).await.unwrap();
        let added = client
            .call_as(&Request::ProjectsAdd {
                repo_path: folder.to_string_lossy().into_owned(),
                name: bare.map(|_| "shop".to_owned()),
            })
            .await
            .unwrap();
        client.close();
        added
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

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git").args(args).current_dir(dir).status().unwrap();
    assert!(status.success(), "git {args:?}");
}

/// The stand-in `claude`: `--version` answers at once, and leaves
/// `version-asked` in the log folder; `-p` is a capture's guess (07
/// CAP-069), which leaves its question and its account's token in
/// `guessed` and picks the project of the shop on Box when it's asked
/// about it, or one that isn't there; otherwise it turns on bracketed
/// paste, says it's ready and echoes every line it reads. A line with
/// `ASK-ME` in it stops at a permission prompt, and one with `CARRY-ON`
/// ends the turn, as Claude Code tells Nodus's hooks.
fn write_stand_in(file: &Path, log: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then touch "{log}/version-asked"; echo "9.9.9 (Claude Code)"; exit 0; fi
if [ "$1" = "-p" ]; then
  for a in "$@"; do last="$a"; done
  printf '%s\n%s\n--\n' "$CLAUDE_CODE_OAUTH_TOKEN" "$last" >> "{log}/guessed"
  case "$last" in
    *"the shop on Box"*) project=p-box ;;
    *) project=p-nowhere ;;
  esac
  echo '{{"type":"result","is_error":false,"structured_output":{{"kind":"session","project":"'$project'","session":"","reason":"It names the shop on Box."}}}}'
  exit 0
fi
env > "{log}/env.$NODUS_SESSION"
post() {{ # event
  printf '{{"hook_event_name":"%s"}}' "$1" | curl -s -m 5 -X POST -H 'Content-Type: application/json' --data-binary @- -K "$NODUS_HOOK_CONFIG" "http://127.0.0.1:$NODUS_PORT/hook?evt=$1&sid=$NODUS_SESSION" >/dev/null 2>&1
}}
printf '\033[?2004h'
echo "stand-in ready"
while IFS= read -r line; do
  echo "got: $line"
  case "$line" in
    *ASK-ME*) post PermissionRequest ;;
    *CARRY-ON*) post Stop ;;
  esac
done
"#,
        log = log.display()
    );
    std::fs::write(file, script).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Server {
    child: Child,
    url: String,
    output: Arc<Mutex<String>>,
}

impl Server {
    fn port(&self) -> u16 {
        self.url.rsplit(':').next().unwrap().parse().unwrap()
    }

    async fn connect(&self) -> (Client, Watcher) {
        let (client, events) = Client::connect(&self.url, TOKEN).await.unwrap();
        (client, Watcher::new(events))
    }

    /// SIGTERM, as systemd stops it, then waits for it to go.
    fn stop(mut self) {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap();
        assert!(status.success());
        let exited = self.child.wait().unwrap();
        assert!(exited.success(), "{}", self.output.lock().unwrap());
        // The thread reading its output may not have the last line yet.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !self.output.lock().unwrap().contains("stopping") {
            assert!(
                std::time::Instant::now() < deadline,
                "it never said stopping: {}",
                self.output.lock().unwrap()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------------------
// Events, as a connection receives them.

struct Watcher {
    events: Events,
    /// Output so far, by session, starting with what `session:open` replayed.
    output: BTreeMap<String, String>,
    seen: Vec<Event>,
}

impl Watcher {
    fn new(events: Events) -> Self {
        Self {
            events,
            output: BTreeMap::new(),
            seen: Vec::new(),
        }
    }

    fn keep(&mut self, event: Event) -> Event {
        if let Event::PtyData { session_id, data } = &event {
            self.output.entry(session_id.clone()).or_default().push_str(data);
        }
        self.seen.push(event.clone());
        event
    }

    async fn next(&mut self) -> Event {
        let event = tokio::time::timeout(WAIT, self.events.next())
            .await
            .unwrap_or_else(|_| panic!("no event in time; seen {:#?}", self.seen))
            .expect("the connection is open");
        self.keep(event)
    }

    /// The first event, from now, that `wanted` picks.
    async fn until(&mut self, wanted: impl Fn(&Event) -> bool) -> Event {
        loop {
            let event = self.next().await;
            if wanted(&event) {
                return event;
            }
        }
    }

    /// Waits until a session has printed `text`.
    async fn printed(&mut self, session_id: &str, text: &str) {
        while !self.output.get(session_id).is_some_and(|out| out.contains(text)) {
            self.next().await;
        }
    }

    /// Every event that has arrived and not been taken yet.
    fn arrived(&mut self) -> Vec<Event> {
        let mut arrived = Vec::new();
        while let Some(event) = self.events.try_next() {
            arrived.push(self.keep(event));
        }
        arrived
    }
}

fn status(session_id: &str, status: SessionStatus, live: bool) -> impl Fn(&Event) -> bool {
    let want = Event::Status {
        session_id: session_id.to_owned(),
        status,
        live,
    };
    move |event| *event == want
}

fn is_output_of(event: &Event, id: &str) -> bool {
    matches!(event, Event::PtyData { session_id, .. } if session_id == id)
}

/// `GET path` with these headers, raw, and the status and body.
async fn get(port: u16, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
    let mut request = format!("GET {path} HTTP/1.1\r\nConnection: close\r\n");
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    // To the end, or to the end of a 101's head: the socket stays open then.
    let mut answer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = tokio::time::timeout(WAIT, stream.read(&mut chunk))
            .await
            .expect("an answer")
            .unwrap();
        answer.extend_from_slice(&chunk[..read]);
        let switched = answer.starts_with(b"HTTP/1.1 101") && answer.windows(4).any(|w| w == b"\r\n\r\n");
        if read == 0 || switched {
            break;
        }
    }
    let answer = String::from_utf8_lossy(&answer);
    let status = answer[9..12].parse().unwrap();
    let body = answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn with_a_host_of_its_own_the_server_runs_everything_there() {
    let world = World::new();
    // SRV-004: the host `nodus-host.service` runs, on its own socket, which
    // the server connects to instead of starting one.
    let socket = world.root().join("run/host.sock");
    let socket = socket.to_string_lossy();
    let mut host = world
        .command(&["host", "--socket", &socket])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let server = world.serve_with(&["--host-socket", &socket]);
    // SRV-005: the server runs no program itself, not even `claude
    // --version`: the `claude` on the sessions' PATH is theirs to change.
    assert!(!world.root().join("log/version-asked").exists());
    let bare = world.bare_repo("shop");
    let clone = world.root().join("projects/shop/main");
    world.add_project(&server, &clone, Some(&bare)).await;

    let (app, mut events) = server.connect().await;
    let projects: Vec<Project> = app.call_as(&Request::ProjectsList {}).await.unwrap();
    let project = projects[0].clone();
    app.call(&Request::Watch {
        projects: vec![project.id.clone()],
    })
    .await
    .unwrap();

    // SRV-005: git runs in the host, through its `exec`, and answers as if
    // it ran here.
    let git: Value = app
        .call_as(&Request::GitStatus {
            project_id: project.id.clone(),
            session_id: None,
        })
        .await
        .unwrap();
    assert!(git["branch"].is_string(), "{git}");

    // And sessions run there, as ever.
    let card: SessionCard = app
        .call_as(&Request::SessionCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 0, "y": 0, "name": "Look", "initialPrompt": "look" })).unwrap(),
        })
        .await
        .unwrap();
    let id = card.node.session_id.clone();
    let opened: OpenSessionResult = app
        .call_as(&Request::SessionOpen {
            project_id: project.id.clone(),
            session_id: id.clone(),
            cols: Some(100.0),
            rows: Some(30.0),
        })
        .await
        .unwrap();
    events.output.insert(id.clone(), opened.replay);
    events.printed(&id, "stand-in ready").await;

    let _ = host.kill();
    let _ = host.wait();
}

/// SRV-005: the host `nodus-host.service` runs lets `nodus serve`, in its
/// group, read the transcripts Claude Code wrote 0600 in 0700 folders
/// before it started. On Linux, where servers run.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_servers_host_lets_its_group_read_the_transcripts() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    let claude = world.root().join("home/.claude");
    let folder = claude.join("projects/-srv-projects-shop-worktrees-aa8a1c4d");
    let subagents = folder.join("s1/subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    let (transcript, agent) = (folder.join("s1.jsonl"), subagents.join("agent-a1.jsonl"));
    let set = |path: &Path, mode| std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    for file in [&transcript, &agent] {
        std::fs::write(file, "{}\n").unwrap();
        set(file, 0o600);
    }
    for dir in [
        &claude,
        &claude.join("projects"),
        &folder,
        &folder.join("s1"),
        &subagents,
    ] {
        set(dir, 0o700);
    }
    let socket = world.root().join("run/host.sock");
    let mut host = world
        .command(&["host", "--socket", &socket.to_string_lossy()])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let deadline = std::time::Instant::now() + WAIT;
    while mode(&agent) != 0o640 {
        assert!(std::time::Instant::now() < deadline, "never shared: {:o}", mode(&agent));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(mode(&claude), 0o710);
    assert_eq!(mode(&claude.join("projects")), 0o750);
    assert_eq!(mode(&folder), 0o750);
    assert_eq!(mode(&subagents), 0o750);
    assert_eq!(mode(&transcript), 0o640);
    let _ = host.kill();
    let _ = host.wait();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_runs_on_the_server_and_streams_to_the_app() {
    let world = World::new();
    let server = world.serve();

    // SRV-022, SRV-027
    let said = hello(&server.url).await.unwrap();
    assert_eq!(said.protocol, PROTOCOL);
    assert_eq!(said.version, env!("CARGO_PKG_VERSION"));
    // No member has signed in: a dev token gets in all the same (SRV-060).
    assert!(said.needs_setup && !said.name.is_empty());

    // A folder on the server, added by its path.
    let bare = world.bare_repo("shop");
    let clone = world.root().join("projects/shop/main");
    let added = world.add_project(&server, &clone, Some(&bare)).await;
    assert_eq!(added.name, "shop");

    let (app, mut events) = server.connect().await;
    // Another app, watching nothing.
    let (_other, mut elsewhere) = server.connect().await;
    let projects: Vec<Project> = app.call_as(&Request::ProjectsList {}).await.unwrap();
    assert_eq!(projects.len(), 1);
    let project = projects[0].clone();
    assert_eq!(project, added);
    assert_eq!(Path::new(&project.repo_path), clone.canonicalize().unwrap());

    // SRV-026: the project's events from now on.
    app.call(&Request::Watch {
        projects: vec![project.id.clone()],
    })
    .await
    .unwrap();
    let board: BoardSnapshot = app
        .call_as(&Request::BoardLoad {
            project_id: project.id.clone(),
        })
        .await
        .unwrap();
    assert!(board.cards.is_empty());

    // A card with a first prompt, working at once, in the host.
    let card: SessionCard = app
        .call_as(&Request::SessionCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 0, "y": 0, "name": "Fix login", "initialPrompt": "look" }))
                .unwrap(),
        })
        .await
        .unwrap();
    let id = card.node.session_id.clone();
    assert!(card.live && card.status == SessionStatus::Working);
    assert_eq!(card.node.title.as_deref(), Some("Fix login"));
    events.until(status(&id, SessionStatus::Working, true)).await;

    // SRV-026: its output only once it's open, after what the open replays.
    // Nothing of it before the open; once the open has answered, what it
    // prints next may already be on its way, which is right.
    assert!(
        events.arrived().iter().all(|e| !is_output_of(e, &id)),
        "{:#?}",
        events.seen
    );
    let opened: OpenSessionResult = app
        .call_as(&Request::SessionOpen {
            project_id: project.id.clone(),
            session_id: id.clone(),
            cols: Some(100.0),
            rows: Some(30.0),
        })
        .await
        .unwrap();
    assert!(opened.live);
    events.output.insert(id.clone(), opened.replay);
    events.printed(&id, "stand-in ready").await;
    // In the env file's environment, and only that (SRV-141).
    let env = std::fs::read_to_string(world.root().join(format!("log/env.{id}"))).unwrap();
    assert!(env.contains(&format!("HOME={}/home", world.root().display())), "{env}");
    assert!(env.contains(&format!("PATH={}/bin:", world.root().display())), "{env}");
    assert!(!env.contains("NODUS_USER_DATA"), "{env}");

    // Typing reaches the process, and its echo comes back.
    for key in ["t", "y", "p", "e", "d", "\r"] {
        app.call(&Request::SessionWrite {
            session_id: id.clone(),
            data: key.into(),
        })
        .await
        .unwrap();
    }
    events.printed(&id, "got: typed").await;
    app.call(&Request::SessionResize {
        session_id: id.clone(),
        cols: 90.0,
        rows: 25.0,
    })
    .await
    .unwrap();

    // Closed, it sends no more output here, though the session runs on.
    app.call(&Request::SessionClose { session_id: id.clone() })
        .await
        .unwrap();
    app.call(&Request::SessionWrite {
        session_id: id.clone(),
        data: "quiet\r".into(),
    })
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let reopened: OpenSessionResult = app
        .call_as(&Request::SessionOpen {
            project_id: project.id.clone(),
            session_id: id.clone(),
            cols: Some(100.0),
            rows: Some(30.0),
        })
        .await
        .unwrap();
    assert!(reopened.replay.contains("got: quiet"), "{:?}", reopened.replay);
    let between = events.arrived();
    assert!(between.iter().all(|e| !is_output_of(e, &id)), "{between:#?}");

    // SRV-025: what stays on the app, and arguments that don't fit.
    let err = app.call_named("settings:get", Value::Null).await.unwrap_err();
    assert_eq!(
        (err.channel.as_str(), err.message.as_str()),
        ("settings:get", NOT_AVAILABLE)
    );
    let err = app
        .call_named("projects:reveal", json!({ "id": project.id }))
        .await
        .unwrap_err();
    assert_eq!(err.message, NOT_AVAILABLE);
    let err = app.call_named("board:load", json!({})).await.unwrap_err();
    assert!(err.message.starts_with("Bad arguments: "), "{}", err.message);
    // The core's own errors, in its words.
    let err = app
        .call(&Request::BoardLoad {
            project_id: "nope".into(),
        })
        .await
        .unwrap_err();
    assert_eq!(
        (err.channel.as_str(), err.message.as_str()),
        ("board:load", "Unknown project nope")
    );

    // Killing it waits for the exit, then it reads as done and gone.
    app.call(&Request::SessionKill { session_id: id.clone() })
        .await
        .unwrap();
    events.until(status(&id, SessionStatus::Done, false)).await;
    events
        .until(|e| matches!(e, Event::PtyExit { session_id, .. } if *session_id == id))
        .await;

    // The other app watched nothing, so it heard nothing of the session:
    // only that the projects and the server's Claude accounts changed.
    let heard = elsewhere.arrived();
    assert!(
        heard
            .iter()
            .all(|e| matches!(e, Event::ProjectsChanged | Event::AccountsChanged { .. })),
        "{heard:#?}"
    );

    // Disconnected and back, the board is as it was left.
    app.close();
    app.closed().await;
    drop(app);
    let (app, _events) = server.connect().await;
    let board: BoardSnapshot = app
        .call_as(&Request::BoardLoad {
            project_id: project.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(board.cards.len(), 1);
    assert_eq!(board.cards[0].node.session_id, id);
    assert!(!board.cards[0].live);
    drop(app);

    // So it is after the server restarts: its state was saved on the way out.
    server.stop();
    let server = world.serve();
    let (app, _events) = server.connect().await;
    let board: BoardSnapshot = app
        .call_as(&Request::BoardLoad {
            project_id: project.id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(board.cards[0].node.title.as_deref(), Some("Fix login"));
    drop(app);
    server.stop();
}

/// 27 MOB-060, MOB-062, MOB-069: a session waiting on the user is in
/// `needs:list`, and `ev:needs` says so to every app, even one watching
/// nothing; once it carries on, both say nothing needs them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_session_needs_you_until_it_carries_on() {
    let world = World::new();
    let server = world.serve();
    let bare = world.bare_repo("shop");
    let project = world
        .add_project(&server, &world.root().join("projects/shop/main"), Some(&bare))
        .await;
    let (app, mut events) = server.connect().await;
    let (_other, mut elsewhere) = server.connect().await;
    let nothing: Vec<Need> = app.call_as(&Request::NeedsList {}).await.unwrap();
    assert!(nothing.is_empty());

    let card: SessionCard = app
        .call_as(&Request::SessionCreate {
            project_id: project.id.clone(),
            opts: serde_json::from_value(json!({ "x": 0, "y": 0, "name": "Fix login", "initialPrompt": "look" }))
                .unwrap(),
        })
        .await
        .unwrap();
    let id = card.node.session_id.clone();
    let opened: OpenSessionResult = app
        .call_as(&Request::SessionOpen {
            project_id: project.id.clone(),
            session_id: id.clone(),
            cols: Some(100.0),
            rows: Some(30.0),
        })
        .await
        .unwrap();
    events.output.insert(id.clone(), opened.replay);
    events.printed(&id, "stand-in ready").await;

    app.call(&Request::SessionWrite {
        session_id: id.clone(),
        data: "ASK-ME\r".into(),
    })
    .await
    .unwrap();
    let needs = heard_needs(&mut events).await;
    assert_eq!(
        needs,
        [Need {
            kind: NeedKind::Waiting,
            project_id: project.id.clone(),
            project_name: "shop".into(),
            session_id: Some(id.clone()),
            ticket_id: None,
            view_id: None,
            title: "Fix login".into(),
            since: needs[0].since,
        }]
    );
    assert_eq!(heard_needs(&mut elsewhere).await, needs);
    let listed: Vec<Need> = app.call_as(&Request::NeedsList {}).await.unwrap();
    assert_eq!(listed, needs);

    app.call(&Request::SessionWrite {
        session_id: id.clone(),
        data: "CARRY-ON\r".into(),
    })
    .await
    .unwrap();
    assert_eq!(heard_needs(&mut events).await, []);
    assert_eq!(heard_needs(&mut elsewhere).await, []);
    let listed: Vec<Need> = app.call_as(&Request::NeedsList {}).await.unwrap();
    assert!(listed.is_empty());
    server.stop();
}

/// 27 MOB-071…MOB-073: `capture:guess` runs floating capture's guess on
/// the server, through its host with an account from the pool, over the
/// projects the phone sends from all its machines, each marked with its
/// machine and nothing else read; with no answer it says why, and no
/// project.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_phone_gets_the_servers_guess_over_its_projects() {
    let world = World::new();
    let server = world.serve();
    let (app, _events) = server.connect().await;
    let projects = vec![
        GuessProject {
            id: "p-mac".into(),
            name: "Shop".into(),
            machine: "Studio".into(),
        },
        GuessProject {
            id: "p-box".into(),
            name: "Shop".into(),
            machine: "Box".into(),
        },
    ];
    let guessed: ProjectGuess = app
        .call_as(&Request::CaptureGuess {
            text: "fix the total in the shop on Box".into(),
            projects: projects.clone(),
            default_project_id: Some("p-mac".into()),
        })
        .await
        .unwrap();
    assert_eq!(
        guessed,
        ProjectGuess {
            project_id: Some("p-box".into()),
            why: "It names the shop on Box.".into(),
        }
    );
    let asked = std::fs::read_to_string(world.root().join("log/guessed")).unwrap();
    assert_eq!(
        asked,
        "test-token\n\
         Projects (default: Shop, p-mac):\n\
         - project p-mac: Shop (on the server Studio)\n  (no sessions)\n\
         - project p-box: Shop (on the server Box)\n  (no sessions)\n\
         \n\nThe capture:\n\"\"\"\nfix the total in the shop on Box\n\"\"\"\n--\n"
    );

    // A project Claude made up is no guess, with no default to fall to.
    let made_up: ProjectGuess = app
        .call_as(&Request::CaptureGuess {
            text: "tidy up".into(),
            projects,
            default_project_id: None,
        })
        .await
        .unwrap();
    assert_eq!(
        made_up,
        ProjectGuess {
            project_id: None,
            why: "Claude couldn’t say where it goes.".into(),
        }
    );
    let raw = app
        .call_named("capture:guess", json!({ "text": "", "projects": [] }))
        .await
        .unwrap();
    assert_eq!(raw, json!({ "why": "Claude couldn’t say where it goes." }));
    server.stop();
}

/// The next `ev:needs`'s list.
async fn heard_needs(events: &mut Watcher) -> Vec<Need> {
    match events.until(|e| matches!(e, Event::Needs { .. })).await {
        Event::Needs { needs } => needs,
        _ => unreachable!(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_on_the_server_is_added_as_it_is() {
    let world = World::new();
    let server = world.serve();
    let folder = world.root().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let added = world.add_project(&server, &folder, None).await;
    assert_eq!(added.name, "docs");
    // One server to a data folder.
    let second = world.serve_command(&[]).output().unwrap();
    assert_eq!(second.status.code(), Some(1));
    let said = String::from_utf8_lossy(&second.stdout);
    assert!(said.contains("Another nodus-server serve is using"), "{said}");
    // Every connected app hears the projects changed.
    let (app, mut events) = server.connect().await;
    app.call(&Request::GroupsCreate { name: "Ops".into() }).await.unwrap();
    assert_eq!(events.next().await, Event::ProjectsChanged);
    let projects: Vec<Project> = app.call_as(&Request::ProjectsList {}).await.unwrap();
    assert_eq!(Path::new(&projects[0].repo_path), folder);
    assert!(!world.data().join("projects").exists());
    drop(app);
    server.stop();
}

/// SESS-091 on a server: archiving a card keeps it, archived, unless its
/// session has no transcript at all. One `serve` can't read counts as said:
/// before 1.0.28 Claude Code's 0600 transcripts in 0700 folders looked
/// empty to it, and archiving removed the card and its worktree.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn archiving_a_card_keeps_it_unless_nothing_was_said() {
    use std::os::unix::fs::OpenOptionsExt;
    let world = World::new();
    let server = world.serve();
    let folder = world.root().join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let project = world.add_project(&server, &folder, None).await;
    let (app, mut events) = server.connect().await;
    app.call(&Request::Watch {
        projects: vec![project.id.clone()],
    })
    .await
    .unwrap();
    let mut ids = Vec::new();
    for name in ["Said", "Unreadable", "Nothing"] {
        let card: SessionCard = app
            .call_as(&Request::SessionCreate {
                project_id: project.id.clone(),
                opts: serde_json::from_value(json!({ "x": 0, "y": 0, "name": name })).unwrap(),
            })
            .await
            .unwrap();
        ids.push(card.node.session_id);
    }
    // Where Claude Code writes them, in the sessions' home: one readable,
    // and one made unreadable from the start, as another user's is.
    let conversation = "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Fix the docs\"}}\n\
         {\"type\":\"assistant\",\"message\":{\"id\":\"m1\",\"content\":[{\"type\":\"text\",\"text\":\"Fixed.\"}]}}\n";
    let home = world.root().join("home");
    for (id, mode) in [(&ids[0], 0o600), (&ids[1], 0o000)] {
        let file = nodus_transcripts::transcript_path(&home, &project.repo_path, id);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&file)
            .unwrap();
        std::io::Write::write_all(&mut out, conversation.as_bytes()).unwrap();
    }
    let patches = ids
        .iter()
        .map(|id| serde_json::from_value(json!({ "sessionId": id, "archived": true })).unwrap())
        .collect();
    app.call(&Request::BoardSaveNodes {
        project_id: project.id.clone(),
        patches,
    })
    .await
    .unwrap();
    // SRV-186: and the app loads the board again.
    events
        .until(|e| matches!(e, Event::BoardChanged { project_id } if *project_id == project.id))
        .await;
    let board: BoardSnapshot = app
        .call_as(&Request::BoardLoad {
            project_id: project.id.clone(),
        })
        .await
        .unwrap();
    let archived = |id: &str| {
        board
            .cards
            .iter()
            .find(|c| c.node.session_id == id)
            .map(|c| c.node.archived)
    };
    assert_eq!(archived(&ids[0]), Some(true));
    assert_eq!(archived(&ids[1]), Some(true));
    assert_eq!(archived(&ids[2]), None);
    drop(app);
    server.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_token_in_its_header_and_the_servers_own_names_get_in() {
    let world = World::new();
    let server = world.serve();
    let port = server.port();
    let host = format!("127.0.0.1:{port}");

    // SRV-022: the token in the Authorization header, and only there.
    let wrong = Client::connect(&server.url, "not-the-token").await;
    assert!(matches!(wrong, Err(ConnectError::Refused(401))), "{:?}", wrong.err());
    let upgrade = [
        ("Host", host.as_str()),
        ("Connection", "Upgrade"),
        ("Upgrade", "websocket"),
        ("Sec-WebSocket-Version", "13"),
        ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="), // RFC 6455's sample key. gitleaks:allow
    ];
    assert_eq!(get(port, "/api/ws", &upgrade).await.0, 401);
    assert_eq!(get(port, &format!("/api/ws?token={TOKEN}"), &upgrade).await.0, 401);
    let token_cookie = format!("token={TOKEN}");
    let cookie = [upgrade.as_slice(), &[("Cookie", token_cookie.as_str())]].concat();
    assert_eq!(get(port, "/api/ws", &cookie).await.0, 401);
    let bearer = format!("Bearer {TOKEN}");
    let signed = [upgrade.as_slice(), &[("Authorization", bearer.as_str())]].concat();
    assert_eq!(get(port, "/api/ws", &signed).await.0, 101);

    // SRV-021: a name the server doesn't go by is turned away, hello too.
    let (status, body) = get(port, "/api/hello", &[("Host", &host)]).await;
    assert_eq!(status, 200);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["protocol"], PROTOCOL);
    assert_eq!(
        get(port, "/api/hello", &[("Host", &format!("localhost:{port}"))])
            .await
            .0,
        200
    );
    for name in [format!("evil.example:{port}"), "rebound.example".to_owned()] {
        assert_eq!(get(port, "/api/hello", &[("Host", &name)]).await.0, 403, "{name}");
    }
    let rebound = [&[("Host", "evil.example")], &signed[1..]].concat();
    assert_eq!(get(port, "/api/ws", &rebound).await.0, 403);
    assert_eq!(get(port, "/api/elsewhere", &[("Host", &host)]).await.0, 404);
    server.stop();
}

/// SRV-030: whatever answers at a server's address, a session that took
/// its port while `serve` restarted or another machine where its name
/// resolves, is sent no token unless it proves it keeps the token's hash.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_token_goes_only_to_the_server_that_keeps_it() {
    // Something that answers every request as a server would, with a
    // proof that isn't one, and keeps all it was sent.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let impostor = format!("http://{}", listener.local_addr().unwrap());
    let heard = Arc::new(Mutex::new(Vec::<u8>::new()));
    let kept = Arc::clone(&heard);
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let kept = Arc::clone(&kept);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(read) = stream.read(&mut buf).await {
                    if read == 0 {
                        break;
                    }
                    kept.lock().unwrap().extend_from_slice(&buf[..read]);
                    let body = format!(r#"{{"proof":"{}"}}"#, "0".repeat(64));
                    let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    let _ = stream.write_all(answer.as_bytes()).await;
                }
            });
        }
    });
    let not_it = |err: ConnectError| assert!(matches!(err, ConnectError::NotTheServer), "{err:?}");
    not_it(Client::connect(&impostor, TOKEN).await.err().unwrap());
    not_it(
        nodus_wire::client::upload(&impostor, TOKEN, "a.txt", b"x")
            .await
            .unwrap_err(),
    );
    not_it(nodus_wire::client::download(&impostor, TOKEN, "a").await.unwrap_err());
    let nonce = nodus_wire::client::github_nonce(&impostor, TOKEN, &Default::default()).await;
    not_it(nonce.unwrap_err());
    let heard = String::from_utf8_lossy(&heard.lock().unwrap()).into_owned();
    assert!(heard.contains("GET /api/prove?nonce="), "{heard}");
    assert!(!heard.contains(TOKEN), "{heard}");

    // The server itself proves it, and only for a token it keeps.
    let world = World::new();
    let server = world.serve();
    let (app, _events) = server.connect().await;
    drop(app);
    let hash = nodus_wire::secret_hash(TOKEN);
    let nonce = "ab".repeat(32);
    let host = format!("127.0.0.1:{}", server.port());
    let asked = format!("/api/prove?nonce={nonce}&hint={}", nodus_wire::hint(&hash));
    let (status, body) = get(server.port(), &asked, &[("Host", &host)]).await;
    assert_eq!(status, 200, "{body}");
    let proof: nodus_wire::Proof = serde_json::from_str(&body).unwrap();
    assert!(nodus_wire::proves(&hash, &nonce, &proof.proof));
    let other = nodus_wire::hint(&nodus_wire::secret_hash("not-the-token"));
    let other = format!("/api/prove?nonce={nonce}&hint={other}");
    assert_eq!(get(server.port(), &other, &[("Host", &host)]).await.0, 404);
    server.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_frame_over_4_mb_closes_the_connection() {
    let world = World::new();
    let server = world.serve();

    // Just under the cap is a frame like any other.
    let (app, _events) = server.connect().await;
    let big = "x".repeat(MAX_FRAME - 100);
    app.call(&Request::SessionWrite {
        session_id: "not-running".into(),
        data: big,
    })
    .await
    .unwrap();

    // SRV-023: one byte over, and the server closes with 1009.
    let over = format!(
        "{{\"id\":1,\"call\":\"session:write\",\"args\":{{\"data\":\"{}\"}}}}",
        "x".repeat(MAX_FRAME)
    );
    assert!(app.send_text(over));
    let closed = tokio::time::timeout(WAIT, app.closed()).await.expect("closed");
    assert_eq!(closed.code, Some(1009), "{closed:?}");
    assert!(app.call(&Request::ProjectsList {}).await.is_err());

    // The server carries on for everyone else.
    let (other, _events) = server.connect().await;
    let projects: Vec<Project> = other.call_as(&Request::ProjectsList {}).await.unwrap();
    assert!(projects.is_empty());
    drop(other);
    server.stop();
}
