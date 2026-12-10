//! `Machine` against the fake machine (27 MOB-190, MOB-197), serving the
//! fixtures in `apps/ios/Fixtures`: connecting with proof, calls by name,
//! events, a token turned down, and reconnecting.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nodus_mobile::{ConnectionState, Machine, MachineError, MachineListener, MachineStatus};
use serde_json::{Value, json};
use tokio::sync::mpsc;

#[path = "../examples/fake-machine/machine.rs"]
mod fake;

use fake::{FakeMachine, Fixtures, TOKEN};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures")
}

fn fixture(path: &str) -> Value {
    let text = std::fs::read_to_string(fixtures().join(path)).unwrap();
    serde_json::from_str(&text).unwrap()
}

async fn fake_machine(bind: &str, record: Option<&Path>) -> FakeMachine {
    let loaded = Fixtures::load(&fixtures(), TOKEN, record).unwrap();
    FakeMachine::start(bind, loaded).await.unwrap()
}

/// What the listener heard.
#[derive(Debug)]
enum Heard {
    Status(MachineStatus),
    Event(Value),
    Notice(Value),
}

struct Ears(mpsc::UnboundedSender<Heard>);

impl MachineListener for Ears {
    fn status(&self, status: MachineStatus) {
        let _ = self.0.send(Heard::Status(status));
    }

    fn event(&self, event: String) {
        let _ = self.0.send(Heard::Event(serde_json::from_str(&event).unwrap()));
    }

    fn notice(&self, notice: String) {
        let _ = self.0.send(Heard::Notice(serde_json::from_str(&notice).unwrap()));
    }
}

fn connect(url: &str, token: &str) -> (Arc<Machine>, mpsc::UnboundedReceiver<Heard>) {
    let (heard, hearing) = mpsc::unbounded_channel();
    let machine = Machine::connect(url, token, Arc::new(Ears(heard)));
    (machine, hearing)
}

/// The next status the listener hears in `state`, skipping the rest.
async fn until(hearing: &mut mpsc::UnboundedReceiver<Heard>, state: ConnectionState) -> MachineStatus {
    let wait = async {
        loop {
            match hearing.recv().await {
                Some(Heard::Status(status)) if status.state == state => return status,
                Some(_) => {}
                None => panic!("the listener went before {state:?}"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .unwrap_or_else(|_| panic!("no {state:?} status"))
}

async fn call(machine: &Machine, name: &str, args: Value) -> Result<Value, MachineError> {
    let answer = machine.call(name.to_owned(), args.to_string()).await?;
    Ok(serde_json::from_str(&answer).unwrap())
}

/// MOB-190, MOB-197: the proof first, then the socket; the fixtures'
/// events as it opens; and every call by name, `voice:transcribe` (no
/// `Request`) and chat chunks among them, recorded as they came.
#[tokio::test]
async fn connects_with_proof_and_answers_calls_by_name() {
    let record = std::env::temp_dir().join(format!("nodus-mobile-calls-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&record);
    let fake = fake_machine("127.0.0.1:0", Some(&record)).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    assert_eq!(machine.url(), fake.url());
    assert_eq!(machine.status().state, ConnectionState::Connecting);

    let status = until(&mut hearing, ConnectionState::Connected).await;
    let hello: Value = serde_json::from_str(&status.hello.unwrap()).unwrap();
    assert_eq!(hello, fixture("hello.json"));
    assert_eq!(status.error, None);
    assert_eq!(machine.status().state, ConnectionState::Connected);

    let mut events = Vec::new();
    while events.len() < fixture("events.json").as_array().unwrap().len() {
        match tokio::time::timeout(Duration::from_secs(10), hearing.recv())
            .await
            .unwrap()
        {
            Some(Heard::Event(event)) => events.push(event),
            Some(Heard::Notice(notice)) => panic!("no notices in the fixtures: {notice}"),
            Some(Heard::Status(status)) => panic!("still connected: {status:?}"),
            None => panic!("the listener went"),
        }
    }
    assert_eq!(Value::Array(events), fixture("events.json"));

    let projects = call(&machine, "projects:list", Value::Null).await.unwrap();
    assert_eq!(projects, fixture("answers/projects/list.json"));
    let projects = machine.call("projects:list".into(), String::new()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&projects).unwrap(),
        fixture("answers/projects/list.json")
    );

    let words = call(
        &machine,
        "voice:transcribe",
        json!({ "audio": "AAAA", "mimeType": "audio/mp4" }),
    )
    .await
    .unwrap();
    assert_eq!(words, fixture("answers/voice/transcribe.json"));

    let chat = json!({ "projectId": "p-shop", "sessionId": "s-1", "file": "", "offset": 0 });
    let chunk = call(&machine, "session:chat", chat).await.unwrap();
    let transcript = std::fs::read_to_string(fixtures().join("chats/s-1.jsonl")).unwrap();
    assert_eq!(chunk["text"], transcript.as_str());
    assert_eq!(chunk["offset"], transcript.len());
    // Off Unix a chunk names no file (no device and inode to name it by).
    assert_eq!(chunk["file"] != "", cfg!(unix), "{chunk}");
    let next = json!({ "projectId": "p-shop", "sessionId": "s-1", "file": chunk["file"], "offset": chunk["offset"] });
    let next = call(&machine, "session:chat", next).await.unwrap();
    assert_eq!((next["text"].as_str(), next.get("restart")), (Some(""), None));

    let missing = call(
        &machine,
        "rails:retry",
        json!({ "projectId": "p-shop", "ticketId": "t-4" }),
    )
    .await;
    assert_eq!(
        missing.unwrap_err(),
        MachineError::Call {
            channel: "rails:retry".into(),
            message: "The fake machine has no answer for rails:retry".into(),
        }
    );
    let bad = machine.call("projects:list".into(), "{nope".into()).await.unwrap_err();
    assert!(matches!(bad, MachineError::BadArguments { .. }), "{bad:?}");

    let recorded: Vec<Value> = std::fs::read_to_string(&record)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let names: Vec<&str> = recorded.iter().map(|call| call["call"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "projects:list",
            "projects:list",
            "voice:transcribe",
            "session:chat",
            "session:chat",
            "rails:retry"
        ]
    );
    assert_eq!(recorded[0]["args"], json!({}));
    assert_eq!(recorded[2]["args"]["mimeType"], "audio/mp4");

    machine.close();
    let _ = std::fs::remove_file(&record);
}

/// SRV-030: a machine that doesn't keep the token's hash never gets it, and
/// says so as a token turned down; calls fail at once while it's offline.
#[tokio::test]
async fn a_token_the_machine_doesnt_keep_is_turned_down() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), "not-the-token");
    let status = until(&mut hearing, ConnectionState::Offline).await;
    assert_eq!(status.error.as_deref(), Some(nodus_remote::TOKEN_REFUSED));
    assert!(status.token_refused);
    assert!(status.hello.is_some());
    let err = call(&machine, "projects:list", Value::Null).await.unwrap_err();
    assert_eq!(
        err,
        MachineError::Call {
            channel: "projects:list".into(),
            message: nodus_remote::OFFLINE.into(),
        }
    );
}

/// SRV-028: when the machine goes, the status says so, and once it's back
/// the machine connects again by itself.
#[tokio::test]
async fn reconnects_when_the_machine_comes_back() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let url = fake.url();
    let (machine, mut hearing) = connect(&url, TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;

    fake.stop();
    let status = until(&mut hearing, ConnectionState::Offline).await;
    assert!(status.error.is_some());
    assert!(!status.token_refused, "{status:?}");

    let _back = fake_machine(url.trim_start_matches("http://"), None).await;
    until(&mut hearing, ConnectionState::Connected).await;
    let projects = call(&machine, "projects:list", Value::Null).await.unwrap();
    assert_eq!(projects, fixture("answers/projects/list.json"));
}
