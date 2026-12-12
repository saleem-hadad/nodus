//! Counting (docs/specs/29-usage.md) end to end: a headless core sending to
//! a stub of PostHog's `/batch/` on this machine. Nothing arrives while any
//! rule turns counting off (USAGE-001) or before the note has been on
//! screen (USAGE-007); with counting on, the queue arrives as one batch.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nodus_core::domain::SettingsPatch;
use nodus_core::usage::{Board, By, Feature, Kind, Setup, Via};
use nodus_core::{EnvSource, Nodus, NodusConfig};
use serde_json::Value;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

const KEY: &str = "phc_test";

/// A stub of PostHog: every request's body, answered 200.
struct Stub {
    url: String,
    bodies: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let bodies = Arc::new(Mutex::new(Vec::new()));
        let got = Arc::clone(&bodies);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let got = Arc::clone(&got);
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 65536];
                    loop {
                        let n = socket.read(&mut buf).await.unwrap_or(0);
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&buf[..n]);
                        let text = String::from_utf8_lossy(&raw).into_owned();
                        let Some(end) = text.find("\r\n\r\n") else {
                            continue;
                        };
                        let length = text[..end]
                            .to_ascii_lowercase()
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>()))
                            .and_then(Result::ok)
                            .unwrap_or(0);
                        if raw.len() >= end + 4 + length {
                            assert!(text.starts_with("POST /batch/ HTTP/1.1\r\n"), "{text}");
                            got.lock().unwrap().push(text[end + 4..].to_owned());
                            break;
                        }
                    }
                    let reply = "HTTP/1.1 200 OK\r\ncontent-length: 15\r\nconnection: close\r\n\r\n{\"status\":\"Ok\"}";
                    let _ = socket.write_all(reply.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self { url, bodies }
    }

    fn batches(&self) -> Vec<Value> {
        let bodies = self.bodies.lock().unwrap();
        bodies.iter().map(|body| serde_json::from_str(body).unwrap()).collect()
    }

    /// The app's own process's variables, with this stub as where to send.
    fn vars(&self, more: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut vars = vec![
            ("NODUS_USAGE_URL".to_owned(), self.url.clone()),
            ("NODUS_USAGE_KEY".to_owned(), KEY.to_owned()),
        ];
        vars.extend(more.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        vars
    }
}

/// How often a batch may go in these tests.
const EVERY: Duration = Duration::from_millis(200);

/// What the process's environment says, as `Setup::read` reads it.
fn setup(vars: &[(String, String)]) -> Setup {
    Setup {
        every: EVERY,
        ..Setup::read(|name| vars.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()))
    }
}

/// A headless core counting with `setup`, its login shell's environment
/// holding `shell`.
fn start(user_data: &Path, setup: Setup, shell: &[(&str, &str)]) -> Nodus {
    let vars = shell.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
    Nodus::start(NodusConfig {
        env: EnvSource::Given(nodus_platform::Env::given(vars, None)),
        home: user_data.join("home"),
        usage: Some(setup),
        ..NodusConfig::new(user_data, tokio::runtime::Handle::current())
    })
    .unwrap()
}

fn use_features(nodus: &Nodus) {
    let usage = nodus.usage();
    usage.record(Feature::NoteNew, Via::Menu, None, By::You, Board::Laptop);
    usage.record(Feature::RingPick, Via::Ring, Some(Kind::Note), By::You, Board::Server);
    usage.record(Feature::BoardLook, Via::Tool, None, By::Claude, Board::Laptop);
    // Again within the minute: not recorded (USAGE-012).
    usage.record(Feature::NoteNew, Via::Menu, None, By::You, Board::Laptop);
}

/// Several send periods, then a quit, which sends what may go (USAGE-011).
async fn run_and_quit(nodus: &Nodus) {
    tokio::time::sleep(EVERY * 4).await;
    nodus.shutdown();
    tokio::time::sleep(EVERY).await;
}

fn state_json(user_data: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(user_data.join("state.json")).unwrap()).unwrap()
}

/// Why counting is off, the setup that turns it off, and the login shell's
/// variables.
type OffCase = (&'static str, Setup, Vec<(&'static str, &'static str)>);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usage_001_nothing_arrives_while_a_rule_turns_counting_off() {
    let stub = Stub::start().await;
    let cases: Vec<OffCase> = vec![
        (
            "DO_NOT_TRACK=1 in the app's environment",
            setup(&stub.vars(&[("DO_NOT_TRACK", "1")])),
            vec![],
        ),
        (
            "DO_NOT_TRACK=1 in the login shell's",
            setup(&stub.vars(&[])),
            vec![("DO_NOT_TRACK", "1")],
        ),
        // Pointed at the stub with a key, but NODUS_AUTOMATION or CI set:
        // as the e2e harness, the smoke test and CI run it (USAGE-005).
        (
            "NODUS_AUTOMATION",
            Setup {
                host: stub.url.clone(),
                key: Some(KEY.into()),
                ..setup(&[("NODUS_AUTOMATION".into(), "/tmp/driver.sock".into())])
            },
            vec![],
        ),
        (
            "CI",
            Setup {
                host: stub.url.clone(),
                key: Some(KEY.into()),
                ..setup(&[("CI".into(), "true".into())])
            },
            vec![],
        ),
        // A build with no key, as every dev build is (USAGE-004).
        ("no key", setup(&[("NODUS_USAGE_URL".into(), stub.url.clone())]), vec![]),
    ];
    for (why, setup, shell) in cases {
        let dir = tempfile::tempdir().unwrap();
        let nodus = start(dir.path(), setup, &shell);
        assert!(!nodus.usage().state().await.on, "{why}");
        nodus.usage().notice_seen();
        use_features(&nodus);
        nodus.usage().prompted();
        run_and_quit(&nodus).await;
        assert!(stub.batches().is_empty(), "{why}: something was sent");
        assert!(
            !dir.path().join("usage/queue.jsonl").exists(),
            "{why}: something was queued"
        );
        assert!(
            state_json(dir.path())["usage"].get("installId").is_none(),
            "{why}: an install id was made"
        );
    }

    // The switch off.
    let dir = tempfile::tempdir().unwrap();
    let nodus = start(dir.path(), setup(&stub.vars(&[])), &[]);
    nodus
        .settings()
        .update(SettingsPatch {
            count_usage: Some(false),
            ..SettingsPatch::default()
        })
        .await;
    let state = nodus.usage().state().await;
    assert!(!state.on && !state.do_not_track && !state.note_due);
    nodus.usage().notice_seen();
    use_features(&nodus);
    run_and_quit(&nodus).await;
    assert!(stub.batches().is_empty(), "the switch off: something was sent");
    assert!(!dir.path().join("usage/queue.jsonl").exists());
    assert_eq!(state_json(dir.path())["settings"]["countUsage"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg_attr(
    not(any(target_os = "macos", windows)),
    ignore = "the app counts only on macOS and Windows (USAGE-013)"
)]
async fn usage_007_events_wait_for_the_note_then_go_as_one_batch() {
    let stub = Stub::start().await;
    let dir = tempfile::tempdir().unwrap();
    let nodus = start(dir.path(), setup(&stub.vars(&[])), &[]);
    let state = nodus.usage().state().await;
    assert!(state.on && state.note_due && !state.do_not_track);
    use_features(&nodus);
    tokio::time::sleep(EVERY * 4).await;
    assert!(stub.batches().is_empty(), "nothing goes before the note");
    let queue = dir.path().join("usage/queue.jsonl");
    assert!(queue.exists(), "the events wait in the queue");

    nodus.usage().notice_seen();
    // USAGE-190: seen, it stays due until it's answered.
    assert!(nodus.usage().state().await.note_due);
    nodus.usage().note_closed();
    assert!(!nodus.usage().state().await.note_due);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while stub.batches().is_empty() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(EVERY / 4).await;
    }
    // Long enough for a second batch, were there one.
    tokio::time::sleep(EVERY * 3).await;
    let batches = stub.batches();
    assert_eq!(batches.len(), 1, "one batch: {batches:?}");
    assert!(!queue.exists(), "what went is out of the queue");
    nodus.shutdown();
    assert_eq!(stub.batches().len(), 1, "nothing left for the quit to send");

    let batch = &batches[0];
    assert_eq!(batch["api_key"], KEY);
    let events = batch["batch"].as_array().unwrap();
    let install_id = state_json(dir.path())["usage"]["installId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(uuid::Uuid::parse_str(&install_id).is_ok());
    // The launch's app_daily (USAGE-030), and the three features.
    let (daily, used): (Vec<&Value>, Vec<&Value>) = events.iter().partition(|e| e["event"] == "app_daily");
    assert_eq!((daily.len(), used.len()), (1, 3), "{events:?}");
    assert!(used.iter().all(|e| e["event"] == "feature_used"));
    for event in events {
        assert_eq!(event["distinct_id"], install_id.as_str());
        let properties = event["properties"].as_object().unwrap();
        assert_eq!(properties["$geoip_disable"], true);
        assert!(!properties.contains_key("$ip"));
        assert_eq!(properties["app_version"], env!("CARGO_PKG_VERSION"));
        assert!(properties["os"] == "macos" || properties["os"] == "windows");
    }
    let features: Vec<String> = used
        .iter()
        .map(|e| {
            let p = &e["properties"];
            let kind = p.get("kind").and_then(Value::as_str).unwrap_or("-");
            format!("{} {} {kind} {} {}", p["feature"], p["via"], p["by"], p["board"])
        })
        .collect();
    assert_eq!(
        features,
        [
            r#""note_new" "menu" - "you" "laptop""#,
            r#""ring_pick" "ring" note "you" "server""#,
            r#""board_look" "tool" - "claude" "laptop""#,
        ]
    );
    // A first day: no day before to tell of.
    let daily = daily[0]["properties"].as_object().unwrap();
    assert!(!daily.contains_key("hours_open") && !daily.contains_key("prompts"));
    assert_eq!(daily["projects"], "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[cfg_attr(
    not(any(target_os = "macos", windows)),
    ignore = "the app counts only on macOS and Windows (USAGE-013)"
)]
async fn usage_011_quitting_sends_whats_queued() {
    let stub = Stub::start().await;
    let dir = tempfile::tempdir().unwrap();
    // A minute between batches, so only the quit sends.
    let nodus = start(
        dir.path(),
        Setup {
            every: Duration::from_secs(60),
            ..setup(&stub.vars(&[]))
        },
        &[],
    );
    assert!(nodus.usage().state().await.on);
    nodus.usage().notice_seen();
    use_features(&nodus);
    tokio::time::sleep(EVERY).await;
    assert!(stub.batches().is_empty());
    let quitting = std::time::Instant::now();
    nodus.shutdown();
    assert!(quitting.elapsed() < Duration::from_secs(3));
    let batches = stub.batches();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0]["batch"].as_array().unwrap().len(), 4);
    assert!(!dir.path().join("usage/queue.jsonl").exists());
}
