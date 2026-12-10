//! `ChatReader` against the fake machine (27 MOB-120, MOB-122, MOB-190): a
//! session's transcript read in `session:chat` chunks (SRV-166) and turned
//! into the Mac's `ChatEntry` rows.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use nodus_mobile::{ChatReader, ConnectionState, Machine, MachineError, MachineListener, MachineStatus};
use serde_json::{Value, json};
use tokio::sync::watch;

#[path = "../examples/fake-machine/machine.rs"]
mod fake;

use fake::{FakeMachine, Fixtures, TOKEN};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures")
}

/// Only the connection's state matters here.
struct Ears(watch::Sender<ConnectionState>);

impl MachineListener for Ears {
    fn status(&self, status: MachineStatus) {
        let _ = self.0.send(status.state);
    }
    fn event(&self, _: String) {}
    fn notice(&self, _: String) {}
}

/// A machine connected to the fake machine serving `dir`.
async fn connected(dir: &Path) -> (FakeMachine, Arc<Machine>) {
    let fake = FakeMachine::start("127.0.0.1:0", Fixtures::load(dir, TOKEN, None).unwrap())
        .await
        .unwrap();
    let (state, mut states) = watch::channel(ConnectionState::Connecting);
    let machine = Machine::connect(&fake.url(), TOKEN, Arc::new(Ears(state)));
    tokio::time::timeout(
        Duration::from_secs(20),
        states.wait_for(|state| *state == ConnectionState::Connected),
    )
    .await
    .expect("never connected")
    .unwrap();
    (fake, machine)
}

fn newest(reader: &ChatReader, count: u32) -> Value {
    serde_json::from_str(&reader.newest(count)).unwrap()
}

/// MOB-120: the fixtures' short transcript becomes the rows the Mac's chat
/// shows for it, as the domain writes `ChatEntry`: the user's message,
/// Claude's words, the tool call its result finished, and Claude's
/// question. Read again with nothing new, nothing changes.
#[tokio::test]
async fn a_transcript_becomes_the_macs_chat_entries() {
    let (_fake, machine) = connected(&fixtures()).await;
    let reader = ChatReader::new(&machine, "p-shop".into(), "s-1".into());
    assert_eq!(newest(&reader, 50), json!({ "total": 0, "entries": [], "shown": {} }));

    assert!(Arc::clone(&reader).read().await.unwrap());
    // 09:50 on 9 December 2026, in ms since the epoch.
    let at = |second: u64| 1_796_809_800_000 + second * 1000;
    assert_eq!(
        newest(&reader, 50),
        json!({
            "total": 4,
            "entries": [
                {
                    "kind": "user",
                    "id": "u-1",
                    "at": at(0),
                    "text": "The checkout total is a cent off sometimes. Can you find out why?",
                },
                {
                    "kind": "text",
                    "id": "a-1:0:0",
                    "at": at(4),
                    "markdown": "I'll look at how the total is rounded.",
                },
                {
                    "kind": "tool",
                    "id": "toolu_01",
                    "at": at(5),
                    "name": "Read",
                    "detail": "total.ts",
                    "done": true,
                },
                {
                    "kind": "text",
                    "id": "a-3:0:0",
                    "at": at(15),
                    "markdown": "Each line is **rounded before** the lines are added up, so the cents drift. Rounding once, at the end, fixes it.\n\nShall I make the change?",
                },
            ],
            // What the user's bubble shows: here, what was typed.
            "shown": {
                "u-1": { "words": "The checkout total is a cent off sometimes. Can you find out why?" },
            },
        })
    );
    assert_eq!(reader.total(), 4);
    assert!(!Arc::clone(&reader).read().await.unwrap(), "nothing new");
    assert_eq!(newest(&reader, 50)["total"], 4);
}

/// MOB-120, MOB-122: a long chat with a row of each kind the phone draws.
/// The phone asks for the newest rows it shows, and for more of them as
/// it loads earlier ones.
#[tokio::test]
async fn a_long_chat_comes_newest_first_in_as_many_rows_as_asked() {
    let (_fake, machine) = connected(&fixtures()).await;
    let reader = ChatReader::new(&machine, "p-shop".into(), "s-3".into());
    assert!(Arc::clone(&reader).read().await.unwrap());
    let all = newest(&reader, u32::MAX);
    let entries = all["entries"].as_array().unwrap();
    let total = entries.len();
    assert_eq!(all["total"], total);
    assert!(total > 60, "more rows than the phone shows at first: {total}");

    let kinds: Vec<&str> = entries.iter().map(|entry| entry["kind"].as_str().unwrap()).collect();
    for kind in ["user", "text", "tool", "questions", "notice", "error"] {
        assert!(kinds.contains(&kind), "no {kind} row");
    }
    let notices: Vec<&str> = entries
        .iter()
        .filter(|entry| entry["kind"] == "notice")
        .map(|entry| entry["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        notices,
        ["Earlier messages were summarized to free up context", "Interrupted"]
    );
    // The form, answered, and its answers' card.
    let form = entries.iter().find(|entry| entry["kind"] == "questions").unwrap();
    assert_eq!(form["answered"]["Round where?"], "Once, on the order total");
    let answers = entries.iter().find(|entry| entry.get("answers").is_some()).unwrap();
    assert_eq!(answers["kind"], "user");
    assert_eq!(answers["answers"]["to"], form["id"]);
    assert_eq!(answers["answers"]["title"], "Where the rounding goes");
    // The answers' card is drawn from the entry; every other message of the
    // user's has its words.
    let shown = all["shown"].as_object().unwrap();
    let users = entries.iter().filter(|entry| entry["kind"] == "user").count();
    assert_eq!(shown.len(), users - 1);
    assert!(!shown.contains_key(answers["id"].as_str().unwrap()));
    assert_eq!(
        shown["l-1"]["words"],
        "Get the shop running on my Mac first, and check its tests pass."
    );
    // The failed test, the edits' line counts and the API error.
    let tests: Vec<Option<&Value>> = entries
        .iter()
        .filter(|entry| entry["detail"] == "npm test")
        .map(|entry| entry.get("failed"))
        .collect();
    assert_eq!(tests, [None, Some(&json!(true)), None]);
    let edit = entries
        .iter()
        .find(|entry| entry["detail"] == "pdf.ts" && entry["name"] == "Edit")
        .unwrap();
    assert_eq!(edit["changes"], json!({ "added": 1, "removed": 1 }));
    let error = entries.iter().find(|entry| entry["kind"] == "error").unwrap();
    assert_eq!(error["passing"], true);
    assert!(error["text"].as_str().unwrap().starts_with("API Error: 529 Overloaded"));
    // The last call is still running.
    let last = entries.last().unwrap();
    assert_eq!(
        (last["detail"].as_str(), last.get("done")),
        (Some("npm run lint"), None)
    );

    // The newest 20, then 40 as earlier ones load: the same rows, from the end.
    let first = newest(&reader, 20);
    assert_eq!(first["total"], total);
    assert_eq!(first["entries"].as_array().unwrap()[..], entries[total - 20..]);
    let more = newest(&reader, 40);
    assert_eq!(more["entries"].as_array().unwrap()[..], entries[total - 40..]);
}

/// SRV-166, CHAT-002, CHAT-003: a transcript longer than one answer comes
/// in pieces, and opens once it's all in; one that's replaced starts the
/// chat over; and a read the machine can't answer keeps what was read.
#[tokio::test]
async fn a_transcript_in_pieces_opens_whole_and_one_replaced_starts_over() {
    let dir = std::env::temp_dir().join(format!("nodus-mobile-chat-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("chats")).unwrap();
    std::fs::copy(fixtures().join("hello.json"), dir.join("hello.json")).unwrap();
    // 1,200 messages of 1 KiB each: more than two of the machine's 512 KiB
    // answers.
    let words = "a cent off ".repeat(93);
    let lines: String = (0..1200)
        .map(|n| {
            let line = json!({ "type": "user", "uuid": format!("u-{n}"), "timestamp": "2026-12-09T09:00:00Z", "message": { "role": "user", "content": format!("{n}: {words}") } });
            format!("{line}\n")
        })
        .collect();
    assert!(lines.len() > 2 * 512 * 1024);
    let transcript = dir.join("chats/big.jsonl");
    std::fs::write(&transcript, &lines).unwrap();

    let (fake, machine) = connected(&dir).await;
    let reader = ChatReader::new(&machine, "p-shop".into(), "big".into());
    assert!(Arc::clone(&reader).read().await.unwrap());
    assert_eq!(reader.total(), 1200, "every piece read in one go");
    let last = newest(&reader, 1);
    assert_eq!(last["entries"][0]["id"], "u-1199");

    // Another, shorter file in its place.
    std::fs::write(
        &transcript,
        "{\"type\":\"user\",\"uuid\":\"again\",\"timestamp\":\"2026-12-09T10:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"From the top\"}}\n",
    )
    .unwrap();
    assert!(Arc::clone(&reader).read().await.unwrap());
    let again = newest(&reader, 10);
    assert_eq!(again["total"], 1);
    assert_eq!(again["entries"][0]["text"], "From the top");

    // The machine goes: the read fails, and the rows stay.
    fake.stop();
    let mut failed = None;
    for _ in 0..100 {
        match Arc::clone(&reader).read().await {
            Err(err) => {
                failed = Some(err);
                break;
            }
            Ok(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
    assert!(
        matches!(&failed, Some(MachineError::Call { channel, .. }) if channel == "session:chat"),
        "{failed:?}"
    );
    assert_eq!(reader.total(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A session with no transcript yet is an empty chat (CHAT-001).
#[tokio::test]
async fn no_transcript_is_an_empty_chat() {
    let (_fake, machine) = connected(&fixtures()).await;
    let reader = ChatReader::new(&machine, "p-shop".into(), "s-new".into());
    assert!(!Arc::clone(&reader).read().await.unwrap());
    assert_eq!(newest(&reader, 50), json!({ "total": 0, "entries": [], "shown": {} }));
}

/// MOB-140, MOB-141: s-2's visual and form come read for Swift, beside the
/// entries: the visual's stats, chart and table, and the form's questions
/// with their choices lettered, not answered yet. The page is an entry of
/// its own, with its view.
#[tokio::test]
async fn mob_141_visuals_and_forms_come_read() {
    let (_fake, machine) = connected(&fixtures()).await;
    let reader = ChatReader::new(&machine, "p-site".into(), "s-2".into());
    assert!(Arc::clone(&reader).read().await.unwrap());
    let page = newest(&reader, 50);
    let entries = page["entries"].as_array().unwrap();
    let kinds: Vec<&str> = entries.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["user", "text", "visual", "text", "page", "questions"]);
    assert_eq!(entries[4]["viewId"], "6f1c2a9e-3b4d-4e8f-9a7c-2d5e8b1f0c34");

    let shows = page["shows"].as_object().unwrap();
    assert_eq!(shows.len(), 2);
    let visual = &shows[entries[2]["id"].as_str().unwrap()]["visual"];
    assert_eq!(visual["title"], "Landing page this week");
    let parts: Vec<&str> = visual["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|part| part["kind"].as_str().unwrap())
        .collect();
    assert_eq!(parts, ["stats", "chart", "table"]);
    let chart = &visual["rows"][1]["chart"];
    assert_eq!(chart["keys"], json!(["Search", "Direct", "Social"]));
    assert_eq!(chart["marks"].as_array().unwrap().len(), 21);
    assert_eq!(visual["rows"][2]["table"]["numeric"], json!([false, true, true]));

    let form = &shows[entries[5]["id"].as_str().unwrap()]["form"];
    assert_eq!(form["title"], "Pick the hero image");
    assert_eq!(form["questions"].as_array().unwrap().len(), 3);
    assert_eq!(form["questions"][0]["choices"][3]["label"], "Other / none of these");
    assert!(form.get("answered").is_none());

    // Every fixture chat's visuals and forms are ones the board's tools
    // would have taken (TOOLCHAT-001, TOOLCHAT-002): none reads as broken.
    for (project, session) in [("p-shop", "s-1"), ("p-shop", "s-3"), ("p-shop", "s-5")] {
        let reader = ChatReader::new(&machine, project.into(), session.into());
        Arc::clone(&reader).read().await.unwrap();
        let page = newest(&reader, 1000);
        for (id, show) in page["shows"].as_object().into_iter().flatten() {
            assert!(show.get("cant").is_none(), "{session}'s {id}: {show}");
        }
    }
}
