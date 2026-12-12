//! `Machine` against the fake machine (27 MOB-190, MOB-197), serving the
//! fixtures in `apps/ios/Fixtures`: connecting with proof, calls by name,
//! events, a token turned down, and reconnecting.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nodus_board::geometry::{EXPANDED_W, NEW_CARD_H, Size};
use nodus_board::spot::{DEFAULT_WINDOW, board_of, spot_on_board};
use nodus_domain::BoardSnapshot;
use nodus_mobile::{
    CallLink, CallListener, CallPhase, CallState, ConnectionState, Machine, MachineError, MachineListener,
    MachineStatus,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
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
        "rails:clear",
        json!({ "projectId": "p-shop", "railId": "r-build" }),
    )
    .await;
    assert_eq!(
        missing.unwrap_err(),
        MachineError::Call {
            channel: "rails:clear".into(),
            message: "The fake machine has no answer for rails:clear".into(),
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
            "rails:clear"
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

/// One request to one of the fake machine's own routes: its status line
/// and body.
async fn request(url: &str, method: &str, path: &str) -> (String, String) {
    let mut stream = TcpStream::connect(url.trim_start_matches("http://")).await.unwrap();
    let head = format!("{method} {path} HTTP/1.1\r\nHost: fake\r\nContent-Length: 0\r\n\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    // It closes once it has answered.
    let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await;
    let answer = String::from_utf8(answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap_or((&answer, ""));
    (head.lines().next().unwrap_or_default().to_owned(), body.to_owned())
}

/// The next event the listener hears, skipping statuses.
async fn next_event(hearing: &mut mpsc::UnboundedReceiver<Heard>) -> Value {
    let wait = async {
        loop {
            match hearing.recv().await {
                Some(Heard::Event(event)) => return event,
                Some(_) => {}
                None => panic!("the listener went"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .expect("no event")
}

/// 27 S10: a state answers from its own files, and from the fixtures' for
/// the rest; a call about one project answers that project's; and a state
/// that comes in while a socket is open sends it the state's events.
#[tokio::test]
async fn answers_from_a_state_and_tells_open_sockets_of_the_next() {
    let loaded = Fixtures::load(&fixtures(), TOKEN, None)
        .unwrap()
        .in_state(Some("many"))
        .unwrap();
    let fake = FakeMachine::start("127.0.0.1:0", loaded).await.unwrap();
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    let status = until(&mut hearing, ConnectionState::Connected).await;
    // The state has no hello of its own: Studio's.
    let hello: Value = serde_json::from_str(&status.hello.unwrap()).unwrap();
    assert_eq!(hello, fixture("hello.json"));
    assert_eq!(next_event(&mut hearing).await, fixture("states/many/events.json")[0]);

    let needs = call(&machine, "needs:list", Value::Null).await.unwrap();
    assert_eq!(needs, fixture("states/many/answers/needs/list.json"));
    let billing = call(&machine, "board:load", json!({ "projectId": "p-billing" }))
        .await
        .unwrap();
    assert_eq!(billing, fixture("states/many/answers/board/load/p-billing.json"));
    // A session's queue is as the state's events have it: `many` queues
    // nothing, where the fixtures queue a prompt for s-1.
    let queue = call(&machine, "session:queue", json!({ "sessionId": "s-1" }))
        .await
        .unwrap();
    assert_eq!(queue, json!([]));
    let nowhere = call(&machine, "board:load", json!({ "projectId": "p-nowhere" })).await;
    assert!(matches!(nowhere, Err(MachineError::Call { .. })), "{nowhere:?}");

    // Nothing needs you now: the open socket hears it.
    let (line, _) = request(&fake.url(), "POST", "/fake/state?name=none").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    let events = fixture("states/none/events.json");
    for event in events.as_array().unwrap() {
        assert_eq!(&next_event(&mut hearing).await, event);
    }
    assert_eq!(events[0]["p"]["needs"], json!([]));
    let needs = call(&machine, "needs:list", Value::Null).await.unwrap();
    assert_eq!(needs, json!([]));

    // Back to the fixtures as they are, with their events.
    let (line, _) = request(&fake.url(), "POST", "/fake/state").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    for event in fixture("events.json").as_array().unwrap() {
        assert_eq!(&next_event(&mut hearing).await, event);
    }
    let shop = call(&machine, "board:load", json!({ "projectId": "p-shop" }))
        .await
        .unwrap();
    assert_eq!(shop, fixture("answers/board/load/p-shop.json"));
    let queue = call(&machine, "session:queue", json!({ "sessionId": "s-1" }))
        .await
        .unwrap();
    assert_eq!(queue[0]["text"], "Then add a test for it");

    // A state that isn't there changes nothing.
    let (line, body) = request(&fake.url(), "POST", "/fake/state?name=nope").await;
    assert_eq!(line, "HTTP/1.1 404 Not Found", "{body}");
    let (line, _) = request(&fake.url(), "POST", "/fake/state?name=../states").await;
    assert_eq!(line, "HTTP/1.1 404 Not Found");
    let needs = call(&machine, "needs:list", Value::Null).await.unwrap();
    assert_eq!(needs, fixture("answers/needs/list.json"));
    machine.close();
}

/// 27 S10: a spare in a state of its own, with its own hello: Box, a
/// server.
#[tokio::test]
async fn a_spare_in_a_state_of_its_own() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (line, body) = request(&fake.url(), "POST", "/fake/spare?state=box").await;
    assert_eq!(line, "HTTP/1.1 200 OK", "{body}");
    let spare: Value = serde_json::from_str(&body).unwrap();
    let (machine, mut hearing) = connect(spare["url"].as_str().unwrap(), TOKEN);
    let status = until(&mut hearing, ConnectionState::Connected).await;
    let hello: Value = serde_json::from_str(&status.hello.unwrap()).unwrap();
    assert_eq!(hello, fixture("states/box/hello.json"));
    assert_eq!(hello["name"], "Box");
    let projects = call(&machine, "projects:list", Value::Null).await.unwrap();
    assert_eq!(projects, fixture("states/box/answers/projects/list.json"));

    let (line, _) = request(&fake.url(), "POST", "/fake/spare?state=nope").await;
    assert_eq!(line, "HTTP/1.1 404 Not Found");
    machine.close();
}

/// 27 S10: with live times, a need from 42 minutes before the fixtures'
/// now has waited 42 minutes now, in answers and events alike. Counts
/// aren't times, and stay as they are.
#[tokio::test]
async fn live_times_move_the_fixtures_times_to_now() {
    let loaded = Fixtures::load(&fixtures(), TOKEN, None).unwrap().live_times();
    let fake = FakeMachine::start("127.0.0.1:0", loaded).await.unwrap();
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as f64;
    let minutes_before = |since: &Value, then: f64| (then - since.as_f64().unwrap()) / 60_000.0;

    let given = fixture("answers/needs/list.json");
    let needs = call(&machine, "needs:list", Value::Null).await.unwrap();
    assert_eq!(needs.as_array().unwrap().len(), given.as_array().unwrap().len());
    for (need, as_given) in needs.as_array().unwrap().iter().zip(given.as_array().unwrap()) {
        let waited = minutes_before(&need["since"], now);
        let before = minutes_before(&as_given["since"], fake::FIXTURES_NOW);
        assert!((waited - before).abs() < 1.0, "waited {waited} minutes, not {before}");
    }
    let mut needs_event = None;
    for _ in 0..4 {
        let event = next_event(&mut hearing).await;
        if event["ev"] == "needs" {
            needs_event = Some(event);
            break;
        }
    }
    let event = needs_event.expect("no needs event");
    let waited = minutes_before(&event["p"]["needs"][0]["since"], now);
    assert!((waited - 42.0).abs() < 1.0, "{event}");

    let stats = call(&machine, "projects:stats", Value::Null).await.unwrap();
    assert_eq!(stats, fixture("answers/projects/stats.json"));
    machine.close();
}

/// The opening events, which every socket gets first.
async fn opening(hearing: &mut mpsc::UnboundedReceiver<Heard>) -> Vec<Value> {
    let mut events = Vec::new();
    for _ in 0..fixture("events.json").as_array().unwrap().len() {
        events.push(next_event(hearing).await);
    }
    events
}

/// The calls one fake machine had, by its own route.
async fn calls_of(url: &str) -> Vec<Value> {
    let (line, body) = request(url, "GET", "/fake/calls").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    body.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// 27 S12: what a phone sends a session lands as on a Mac. Sending starts a
/// turn, prompts queue and come out again, Esc ends the turn, and every
/// socket hears each change; a socket that opens later, and `board:load`,
/// see them too. Each machine keeps its own calls, and a state that comes
/// in forgets the changes.
#[tokio::test]
async fn a_phones_replies_land_as_on_a_mac() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    opening(&mut hearing).await;
    let s5 = |more: Value| {
        let mut args = json!({ "projectId": "p-shop", "sessionId": "s-5" });
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        args
    };

    assert_eq!(call(&machine, "session:queue", s5(json!({}))).await.unwrap(), json!([]));
    let sent = call(&machine, "session:send", s5(json!({ "text": "Make it shorter" })))
        .await
        .unwrap();
    assert_eq!(sent, Value::Null);
    assert_eq!(
        next_event(&mut hearing).await,
        json!({ "ev": "status", "p": { "sessionId": "s-5", "status": "working", "live": true } })
    );

    let first = call(
        &machine,
        "session:enqueue",
        s5(json!({ "text": "Then check the links" })),
    )
    .await
    .unwrap();
    assert_eq!(
        (&first["id"], &first["text"]),
        (&json!("fake-q-1"), &json!("Then check the links"))
    );
    let event = next_event(&mut hearing).await;
    assert_eq!(event["ev"], "queue");
    assert_eq!(event["p"]["items"], json!([first]));
    let second = call(&machine, "session:enqueue", s5(json!({ "text": "And the badges" })))
        .await
        .unwrap();
    assert_eq!(next_event(&mut hearing).await["p"]["items"], json!([first, second]));
    let queue = call(&machine, "session:queue", s5(json!({}))).await.unwrap();
    assert_eq!(queue, json!([first, second]));

    let set = call(&machine, "session:set-queue", s5(json!({ "items": [second] })))
        .await
        .unwrap();
    assert_eq!(set, Value::Null);
    assert_eq!(next_event(&mut hearing).await["p"]["items"], json!([second]));

    let shop = call(&machine, "board:load", json!({ "projectId": "p-shop" }))
        .await
        .unwrap();
    let card = shop["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["sessionId"] == "s-5")
        .unwrap();
    assert_eq!((&card["status"], &card["live"]), (&json!("working"), &json!(true)));

    // Keys without Esc change nothing; Esc ends the turn.
    call(&machine, "session:write", json!({ "sessionId": "s-5", "data": "1" }))
        .await
        .unwrap();
    call(
        &machine,
        "session:write",
        json!({ "sessionId": "s-5", "data": "\u{1b}" }),
    )
    .await
    .unwrap();
    assert_eq!(
        next_event(&mut hearing).await,
        json!({ "ev": "status", "p": { "sessionId": "s-5", "status": "done", "live": true } })
    );

    // A socket that opens now hears s-1's queue as the phone left it.
    call(
        &machine,
        "session:set-queue",
        json!({ "sessionId": "s-1", "items": [] }),
    )
    .await
    .unwrap();
    let (later, mut later_hearing) = connect(&fake.url(), TOKEN);
    until(&mut later_hearing, ConnectionState::Connected).await;
    let events = opening(&mut later_hearing).await;
    assert_eq!(
        events[2],
        json!({ "ev": "queue", "p": { "sessionId": "s-1", "items": [] } })
    );
    later.close();

    let names: Vec<String> = calls_of(&fake.url())
        .await
        .iter()
        .map(|call| call["call"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        names,
        [
            "session:queue",
            "session:send",
            "session:enqueue",
            "session:enqueue",
            "session:queue",
            "session:set-queue",
            "board:load",
            "session:write",
            "session:write",
            "session:set-queue",
        ]
    );
    // A spare keeps its own.
    let (_, body) = request(&fake.url(), "POST", "/fake/spare").await;
    let spare: Value = serde_json::from_str(&body).unwrap();
    assert!(calls_of(spare["url"].as_str().unwrap()).await.is_empty());

    // A state that comes in forgets what the phone changed.
    let (line, _) = request(&fake.url(), "POST", "/fake/state").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    assert_eq!(call(&machine, "session:queue", s5(json!({}))).await.unwrap(), json!([]));
    let queue = call(&machine, "session:queue", json!({ "sessionId": "s-1" }))
        .await
        .unwrap();
    assert_eq!(queue, fixture("events.json")[2]["p"]["items"]);
    let shop = call(&machine, "board:load", json!({ "projectId": "p-shop" }))
        .await
        .unwrap();
    assert_eq!(shop, fixture("answers/board/load/p-shop.json"));
    machine.close();
}

/// The hero options page's view, in the fixtures' s-2 chat.
const HERO_VIEW: &str = "6f1c2a9e-3b4d-4e8f-9a7c-2d5e8b1f0c34";

/// MOB-142, MOB-194: a view's page comes from its machine over the phone's
/// token, as the machine serves it: HTML with its own policy, the board's
/// theme and the page's bridge in its head. A page that isn't there is a
/// 404 to show, not a failed call.
#[tokio::test]
async fn mob_194_a_views_page_comes_from_its_machine() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;

    let page = machine.download(HERO_VIEW.into()).await.unwrap();
    assert_eq!(page.status, 200);
    assert_eq!(page.content_type, "text/html; charset=utf-8");
    assert!(page.content_security_policy.starts_with("default-src 'none'"));
    let html = String::from_utf8(page.body).unwrap();
    assert!(html.contains("--nodus-bg:"), "the board's theme");
    assert!(
        html.contains(&format!("\"viewId\":\"{HERO_VIEW}\"")),
        "the bridge's boot"
    );
    assert!(html.contains("nodus.submit({ hero: hero })"), "the page Claude wrote");

    let missing = machine
        .download("00000000-0000-4000-8000-000000000000".into())
        .await
        .unwrap();
    assert_eq!(missing.status, 404);

    // Without the token's proof, the route turns the request down.
    let (line, _) = request(&fake.url(), "GET", &format!("/api/files/{HERO_VIEW}")).await;
    assert_eq!(line, "HTTP/1.1 401 Unauthorized");
    machine.close();
}

/// CHAT-031, MOB-143: a page's `nodus.submit` is `views:call`'s `submit`,
/// which reaches the machine with the answers; the machine hands them to
/// the session that put the page up.
#[tokio::test]
async fn mob_143_a_pages_submit_reaches_its_machine() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    let args = json!({
        "projectId": "p-site",
        "viewId": HERO_VIEW,
        "method": "submit",
        "args": { "answers": { "hero": "Dusk" } }
    });
    assert_eq!(call(&machine, "views:call", args.clone()).await.unwrap(), Value::Null);
    let calls = calls_of(&fake.url()).await;
    assert!(
        calls.contains(&json!({ "call": "views:call", "args": args })),
        "{calls:?}"
    );
    machine.close();
}

/// 27 MOB-071, MOB-164, MOB-165: one line. The fake machine's stand-in
/// for Claude guesses the project the line names. `Machine::start` reads
/// the board and makes the card where floating capture would put it, as an
/// expanded card in auto mode with the words as its first prompt, then
/// sticks the words on it as a yellow note. The card is on the board from
/// then on, Claude works, and its chat starts with the words. A line that
/// can't start makes nothing, and says why in the machine's words.
#[tokio::test]
async fn mob_164_one_line_starts_a_session_where_capture_would() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    opening(&mut hearing).await;
    let projects = json!([
        { "id": "p-shop", "name": "Shop", "machine": "Studio" },
        { "id": "p-api", "name": "API", "machine": "Box" },
        { "id": "p-site", "name": "Website", "machine": "Studio" },
    ]);
    let guessed = call(
        &machine,
        "capture:guess",
        json!({ "text": "Fix the footer on the website", "projects": projects, "defaultProjectId": "p-shop" }),
    )
    .await
    .unwrap();
    assert_eq!(guessed, json!({ "projectId": "p-site", "why": "It names Website." }));
    let unnamed = call(
        &machine,
        "capture:guess",
        json!({ "text": "Tidy up", "projects": projects }),
    )
    .await
    .unwrap();
    assert_eq!(unnamed, json!({ "why": "Claude couldn’t say where it goes." }));

    let board: BoardSnapshot = serde_json::from_value(fixture("answers/board/load/p-site.json")).unwrap();
    let size = Size {
        w: EXPANDED_W,
        h: NEW_CARD_H,
    };
    let at = spot_on_board(&board_of(board), size, DEFAULT_WINDOW);
    let words = "Fix the footer on the website";
    let id = machine.start("p-site".into(), format!("  {words}\n")).await.unwrap();
    assert_eq!(id, "fake-s-1");
    let calls: Vec<Value> = calls_of(&fake.url())
        .await
        .into_iter()
        .filter(|c| c["call"] != "capture:guess")
        .collect();
    assert_eq!(
        calls[0],
        json!({ "call": "board:load", "args": { "projectId": "p-site" } })
    );
    // Numbers as the wire writes them: 640, not 640.0.
    let spot = |v: f64| json!(v as i64);
    assert!(at.x.fract() == 0.0 && at.y.fract() == 0.0);
    assert_eq!(
        calls[1],
        json!({ "call": "session:create", "args": {
            "projectId": "p-site",
            "opts": { "x": spot(at.x), "y": spot(at.y), "initialPrompt": words, "expanded": true, "autoMode": true },
        } })
    );
    let note = &calls[2]["args"]["note"];
    assert_eq!(calls[2]["call"], "board:save-note");
    assert_eq!(calls[2]["args"]["projectId"], "p-site");
    assert_eq!(
        (
            &note["text"],
            &note["color"],
            &note["sessionId"],
            &note["x"],
            &note["y"]
        ),
        (&json!(words), &json!("yellow"), &json!(id), &spot(at.x), &spot(at.y))
    );
    assert!(note["createdAt"].as_f64().unwrap() > 1e12);
    assert_eq!(calls.len(), 3, "{calls:?}");

    // Claude works on it, it's on the board, and its chat is the words.
    assert_eq!(
        next_event(&mut hearing).await,
        json!({ "ev": "status", "p": { "sessionId": id, "status": "working", "live": true } })
    );
    let board = call(&machine, "board:load", json!({ "projectId": "p-site" }))
        .await
        .unwrap();
    let card = board["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["sessionId"] == id.as_str())
        .unwrap()
        .clone();
    assert_eq!((&card["x"], &card["y"]), (&spot(at.x), &spot(at.y)));
    assert_eq!(card["meta"]["title"], words);
    let shop = call(&machine, "board:load", json!({ "projectId": "p-shop" }))
        .await
        .unwrap();
    assert!(
        !shop["cards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["sessionId"] == id.as_str())
    );
    let chat = call(
        &machine,
        "session:chat",
        json!({ "projectId": "p-site", "sessionId": id }),
    )
    .await
    .unwrap();
    let line: Value = serde_json::from_str(chat["text"].as_str().unwrap().trim_end()).unwrap();
    assert_eq!(line["message"]["content"], words);

    // MOB-165: nothing is made, and the machine says why.
    let before = calls_of(&fake.url()).await.len();
    let refused = machine
        .start("p-site".into(), "CANT-START it".into())
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        MachineError::Call {
            channel: "session:create".into(),
            message: "Claude Code isn’t installed on this machine. Install it and try again.".into(),
        }
    );
    let after = calls_of(&fake.url()).await;
    let tried: Vec<&str> = after[before..].iter().map(|c| c["call"].as_str().unwrap()).collect();
    assert_eq!(tried, ["board:load", "session:create"]);
    let empty = machine.start("p-site".into(), " \n ".into()).await.unwrap_err();
    assert_eq!(
        empty,
        MachineError::Call {
            channel: "session:create".into(),
            message: nodus_mobile::NO_TEXT.into(),
        }
    );
    assert_eq!(
        calls_of(&fake.url()).await.len(),
        after.len(),
        "an empty line asked the machine"
    );
    machine.close();
}

/// A ticket of a board's, as `board:load` has it now.
async fn ticket_now(machine: &Machine, id: &str) -> Value {
    let shop = call(machine, "board:load", json!({ "projectId": "p-shop" }))
        .await
        .unwrap();
    shop["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id)
        .unwrap()
        .clone()
}

/// The events until a `needs` one, which comes last when a ticket settles.
async fn until_needs(hearing: &mut mpsc::UnboundedReceiver<Heard>) -> Vec<Value> {
    let mut events = Vec::new();
    loop {
        let event = next_event(hearing).await;
        let last = event["ev"] == "needs";
        events.push(event);
        if last {
            return events;
        }
    }
}

/// 27 S16 (MOB-183): a ticket that needs you, settled from the phone as a
/// machine settles it. Retry puts it back to work with its session, Mark
/// done moves it on along its rail's arrow, and each time every socket
/// hears that the board and What needs you changed. One that doesn't need
/// you is refused, and the Rails tab reads the board as it is now.
#[tokio::test]
async fn mob_183_a_ticket_that_needs_you_is_retried_or_marked_done() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    opening(&mut hearing).await;
    let t4 = json!({ "projectId": "p-shop", "ticketId": "t-4" });
    assert_eq!(ticket_now(&machine, "t-4").await["status"], "needsYou");

    assert_eq!(call(&machine, "rails:retry", t4.clone()).await.unwrap(), Value::Null);
    let heard = until_needs(&mut hearing).await;
    assert_eq!(
        heard[0],
        json!({ "ev": "status", "p": { "sessionId": "s-4", "status": "working", "live": true } })
    );
    assert_eq!(
        heard[1],
        json!({ "ev": "board-changed", "p": { "projectId": "p-shop" } })
    );
    let needs = heard[2]["p"]["needs"].as_array().unwrap();
    assert!(needs.iter().all(|n| n["kind"] != "ticket"), "{needs:?}");
    assert_eq!(
        call(&machine, "needs:list", json!({}))
            .await
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        needs.len()
    );
    let retried = ticket_now(&machine, "t-4").await;
    assert_eq!((&retried["status"], &retried["tries"]), (&json!("working"), &json!(1)));
    assert!(retried.get("reason").is_none());
    let glance: Value = serde_json::from_str(
        &nodus_mobile::rails_at_a_glance(
            &call(&machine, "board:load", json!({ "projectId": "p-shop" }))
                .await
                .unwrap()
                .to_string(),
            0.0,
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        glance[0]["counts"],
        json!([{ "text": "2 waiting" }, { "text": "1 working" }, { "text": "3 moved on" }])
    );
    assert_eq!(glance[0]["tickets"][0]["state"], "Working");

    let again = call(&machine, "rails:retry", t4.clone()).await.unwrap_err();
    assert_eq!(
        again,
        MachineError::Call {
            channel: "rails:retry".into(),
            message: "That ticket doesn’t need you".into(),
        }
    );

    // A state that comes in forgets it; Mark done moves it on to Review.
    let (line, _) = request(&fake.url(), "POST", "/fake/state").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    opening(&mut hearing).await;
    let done = call(&machine, "rails:mark-done", t4).await.unwrap();
    assert_eq!(
        (&done["id"], &done["status"], &done["rail"], &done["passed"]),
        (
            &json!("t-4"),
            &json!("waiting"),
            &json!("r-review"),
            &json!(["r-build"])
        )
    );
    let heard = until_needs(&mut hearing).await;
    assert_eq!(heard[0]["ev"], "board-changed");
    assert_eq!(ticket_now(&machine, "t-4").await, done);
    let calls: Vec<String> = calls_of(&fake.url())
        .await
        .iter()
        .filter(|c| c["call"].as_str().unwrap().starts_with("rails:"))
        .map(|c| {
            format!(
                "{} {}",
                c["call"].as_str().unwrap(),
                c["args"]["ticketId"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(calls, ["rails:retry t-4", "rails:retry t-4", "rails:mark-done t-4"]);
    machine.close();
}

/// 27 S18 (MOB-228, MOB-197): an iPad's changes, made with `change_board`
/// and sent as their calls, are kept as a machine keeps them: every socket
/// hears the board changed, `board:load` answers with them, a note's links
/// go with it, and the undo's calls put it all back.
#[tokio::test]
async fn mob_228_an_ipads_changes_are_kept_as_a_machine_keeps_them() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (machine, mut hearing) = connect(&fake.url(), TOKEN);
    until(&mut hearing, ConnectionState::Connected).await;
    opening(&mut hearing).await;
    let shop = json!({ "projectId": "p-shop" });
    let load = async || call(&machine, "board:load", shop.clone()).await.unwrap();
    let before = load().await;
    let mut send = async |calls: &[nodus_mobile::BoardCall]| {
        for c in calls {
            let args: Value = serde_json::from_str(&c.args).unwrap();
            assert_eq!(call(&machine, &c.name, args).await.unwrap(), Value::Null);
            assert_eq!(
                next_event(&mut hearing).await,
                json!({ "ev": "board-changed", "p": { "projectId": "p-shop" } })
            );
        }
    };

    let moved = nodus_mobile::change_board(
        &before.to_string(),
        &json!({ "kind": "move", "ids": ["s-1"], "dx": 100, "dy": 0 }).to_string(),
        0.0,
    )
    .unwrap();
    send(&moved.calls).await;
    let gone = nodus_mobile::change_board(
        &load().await.to_string(),
        &json!({ "kind": "remove", "id": "n-coupons" }).to_string(),
        0.0,
    )
    .unwrap();
    send(&gone.calls).await;
    let now = load().await;
    let s1 = now["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["sessionId"] == "s-1")
        .unwrap();
    assert_eq!(s1["x"], 100.0);
    assert!(now["notes"].as_array().unwrap().iter().all(|n| n["id"] != "n-coupons"));
    assert!(
        now["links"].as_array().unwrap().iter().all(|l| l["id"] != "l-5"),
        "the note's link went with it"
    );
    // What the iPad shows is what the machine kept.
    let kept: Value = serde_json::from_str(&nodus_mobile::board_scene(&now.to_string(), 0.0).unwrap()).unwrap();
    let shown: Value = serde_json::from_str(&gone.scene).unwrap();
    assert_eq!(kept, shown);

    // Undone, last first: the board is as it was.
    send(&gone.undo).await;
    send(&moved.undo).await;
    let back = load().await;
    let scene = |board: &Value| -> Value {
        serde_json::from_str(&nodus_mobile::board_scene(&board.to_string(), 0.0).unwrap()).unwrap()
    };
    assert_eq!(scene(&back), scene(&before));
    machine.close();
}

/// What a phone's call tells it.
#[derive(Debug)]
enum CallHeard {
    Changed(CallState),
    Ended(Option<String>),
}

struct CallEars(mpsc::UnboundedSender<CallHeard>);

impl CallListener for CallEars {
    fn changed(&self, state: CallState) {
        let _ = self.0.send(CallHeard::Changed(state));
    }

    fn ended(&self, message: Option<String>) {
        let _ = self.0.send(CallHeard::Ended(message));
    }
}

/// What the call next says: a state `wanted` picks, or its end.
async fn call_heard(
    hearing: &mut mpsc::UnboundedReceiver<CallHeard>,
    wanted: impl Fn(&CallState) -> bool,
) -> CallHeard {
    let wait = async {
        loop {
            match hearing.recv().await {
                Some(CallHeard::Changed(state)) if !wanted(&state) => {}
                Some(heard) => return heard,
                None => panic!("the call's listener went"),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(20), wait)
        .await
        .expect("the call as wanted")
}

/// The next `call` event, skipping the rest: who's in, as `login@slot`.
async fn next_roster(hearing: &mut mpsc::UnboundedReceiver<Heard>) -> Vec<String> {
    loop {
        let event = next_event(hearing).await;
        if event["ev"] == "call" {
            assert_eq!(event["p"]["project"], "p-api");
            let people = event["p"]["people"].as_array().unwrap();
            return people
                .iter()
                .map(|p| {
                    format!(
                        "{}@{}{}",
                        p["login"].as_str().unwrap(),
                        p["slot"],
                        if p["prompting"] == true { " prompting" } else { "" }
                    )
                })
                .collect();
        }
    }
}

/// A second of a voice saying syllables (180 ms on, 70 ms off, its loudest
/// at −22 dBFS) over quiet room noise, 48 kHz, starting `from` samples in:
/// what the call's voice detection takes for speech, as in nodus-server's
/// tests/call.rs.
fn talking(from: usize) -> Vec<f32> {
    use std::f32::consts::{PI, TAU};
    let gain = 10f32.powf(-22.0 / 20.0) / 0.883;
    let mut seed = 99u32 ^ from as u32;
    (from..from + 48_000)
        .map(|i| {
            let t = i as f32 / 48_000.0;
            let syllable = t % 0.25;
            let envelope = if syllable < 0.18 {
                (PI * syllable / 0.18).sin()
            } else {
                0.0
            };
            let phase = TAU * (130.0 * t - 12.0 / (TAU * 3.0) * (TAU * 3.0 * t).cos());
            let voiced: f32 = (1..12).map(|h| (phase * h as f32).sin() / h as f32).sum();
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.005;
            gain * envelope * voiced + noise
        })
        .collect()
}

/// How many audio frames the fake machine's call sockets were sent.
async fn call_frames(url: &str) -> u64 {
    let (line, body) = request(url, "GET", "/fake/call-audio").await;
    assert_eq!(line, "HTTP/1.1 200 OK");
    serde_json::from_str::<Value>(&body).unwrap()["frames"]
        .as_u64()
        .unwrap()
}

/// 27 S19, MOB-241…MOB-248: Box's API board has a call with Sam and Ana in
/// it. The phone's own `CallLink` joins it muted, and every socket hears
/// it's in; its talking is sent only once unmuted; a voice prompt shows in
/// the roster; Leave takes it out. An unknown project is refused. Each
/// control is recorded.
#[tokio::test(flavor = "multi_thread")]
async fn mob_242_the_fake_machines_call_is_joined_muted_and_left() {
    let fake = fake_machine("127.0.0.1:0", None).await;
    let (line, body) = request(&fake.url(), "POST", "/fake/spare?state=box").await;
    assert_eq!(line, "HTTP/1.1 200 OK", "{body}");
    let url = serde_json::from_str::<Value>(&body).unwrap()["url"]
        .as_str()
        .unwrap()
        .to_owned();
    let (machine, mut hearing) = connect(&url, TOKEN);
    let status = until(&mut hearing, ConnectionState::Connected).await;
    let hello: Value = serde_json::from_str(&status.hello.unwrap()).unwrap();
    assert_eq!(hello["calls"], true);
    assert_eq!(next_roster(&mut hearing).await, ["sam@0", "ana@1"]);

    let (ears, mut heard) = mpsc::unbounded_channel();
    let link = CallLink::join(&machine, "p-api".into(), Arc::new(CallEars(ears))).unwrap();
    let CallHeard::Changed(joined) = call_heard(&mut heard, |s| s.phase == CallPhase::In).await else {
        panic!("ended before it was in");
    };
    assert_eq!((joined.slot, joined.muted), (Some(2), true));
    assert_eq!(next_roster(&mut hearing).await, ["sam@0", "ana@1", "octo@2"]);

    // Muted, nothing is sent; unmuted, the talking is.
    let mut at = 0;
    link.input(talking(at), nodus_mobile::CALL_RATE);
    at += 48_000;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(call_frames(&url).await, 0);
    link.set_muted(false);
    call_heard(&mut heard, |s| !s.muted).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while call_frames(&url).await < 20 {
        assert!(tokio::time::Instant::now() < deadline, "the phone's talking never came");
        link.input(talking(at), nodus_mobile::CALL_RATE);
        at += 48_000;
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    link.set_prompting(true);
    assert_eq!(next_roster(&mut hearing).await, ["sam@0", "ana@1", "octo@2 prompting"]);
    link.set_prompting(false);
    assert_eq!(next_roster(&mut hearing).await, ["sam@0", "ana@1", "octo@2"]);

    link.leave();
    assert!(matches!(
        call_heard(&mut heard, |_| false).await,
        CallHeard::Ended(None)
    ));
    assert_eq!(next_roster(&mut hearing).await, ["sam@0", "ana@1"]);

    let (ears, mut heard) = mpsc::unbounded_channel();
    let _refused = CallLink::join(&machine, "p-nope".into(), Arc::new(CallEars(ears))).unwrap();
    let CallHeard::Ended(message) = call_heard(&mut heard, |_| false).await else {
        unreachable!()
    };
    assert_eq!(message.as_deref(), Some("Unknown project p-nope"));

    let controls: Vec<Value> = calls_of(&url)
        .await
        .into_iter()
        .filter(|call| call["call"].as_str().is_some_and(|name| name.starts_with("call:")))
        .collect();
    assert_eq!(
        controls,
        [
            json!({ "call": "call:join", "args": { "project": "p-api" } }),
            json!({ "call": "call:prompting", "args": { "on": true } }),
            json!({ "call": "call:prompting", "args": { "on": false } }),
            json!({ "call": "call:leave", "args": {} }),
            json!({ "call": "call:join", "args": { "project": "p-nope" } }),
        ]
    );
    machine.close();
}
