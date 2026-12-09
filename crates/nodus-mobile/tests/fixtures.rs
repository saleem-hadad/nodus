//! The iOS app's fixtures in `apps/ios/Fixtures` (27 MOB-192, MOB-197),
//! written from real `nodus_domain` and `nodus_wire` values. The fake machine
//! serves them, and NodusKit's Swift tests decode them, so a change to the
//! domain's JSON that the app's Codable models don't follow fails there.
//!
//! When they're out of date, this test writes them again and fails: commit
//! what it wrote.

use std::fs;
use std::path::{Path, PathBuf};

use nodus_domain::{
    Event, FolderColor, Need, NeedKind, Project, ProjectStats, QueuedPrompt, RunningCounts, SessionStatus,
    TranscribeResult,
};
use nodus_wire::{FEATURES, Hello, MachineKind, PROTOCOL};
use serde_json::{Map, Value, json};

/// A day in December 2026, in ms since the epoch, that the fixtures happen on.
const DAY: f64 = 1_765_270_800_000.0;
const MINUTE: f64 = 60_000.0;

fn hello() -> Hello {
    Hello {
        name: "Studio".into(),
        kind: MachineKind::Mac,
        // Not this crate's version, so a release doesn't change the fixtures.
        version: "1.0.0".into(),
        protocol: PROTOCOL,
        needs_setup: false,
        features: FEATURES.iter().map(|&feature| feature.to_owned()).collect(),
        calls: true,
    }
}

fn project(id: &str, name: &str, color: FolderColor) -> Project {
    Project {
        id: id.into(),
        name: name.into(),
        repo_path: format!("/Users/example/Code/{}", name.to_lowercase()),
        color,
        created_at: DAY - 30.0 * 24.0 * 60.0 * MINUTE,
        opened_at: None,
        group_id: None,
        actions: None,
        focused: None,
        archived: None,
        server: None,
        worktrees: None,
        extra: Map::new(),
    }
}

fn projects() -> Vec<Project> {
    let shop = Project {
        opened_at: Some(DAY - 5.0 * MINUTE),
        worktrees: Some(true),
        ..project("p-shop", "Shop", FolderColor::Orange)
    };
    let site = Project {
        group_id: Some("g-web".into()),
        focused: Some(true),
        ..project("p-site", "Website", FolderColor::Blue)
    };
    let old = Project {
        archived: Some(true),
        ..project("p-old", "Prototype", FolderColor::Graphite)
    };
    vec![shop, site, old]
}

fn stats() -> Value {
    let shop = ProjectStats {
        total: 5,
        active: 4,
        working: 1,
        waiting: 2,
        running: RunningCounts {
            sessions: 3,
            background: 1,
            terminals: 0,
        },
    };
    let site = ProjectStats {
        total: 2,
        active: 1,
        working: 1,
        waiting: 1,
        running: RunningCounts {
            sessions: 1,
            background: 1,
            terminals: 1,
        },
    };
    json!({ "p-shop": shop, "p-site": site, "p-old": ProjectStats::default() })
}

fn need(kind: NeedKind, project: (&str, &str), title: &str, minutes_ago: f64) -> Need {
    Need {
        kind,
        project_id: project.0.into(),
        project_name: project.1.into(),
        session_id: None,
        ticket_id: None,
        view_id: None,
        title: title.into(),
        since: DAY - minutes_ago * MINUTE,
    }
}

/// One of each kind, oldest first, as `needs:list` gives them (MOB-060).
fn needs() -> Vec<Need> {
    const SHOP: (&str, &str) = ("p-shop", "Shop");
    const SITE: (&str, &str) = ("p-site", "Website");
    vec![
        Need {
            session_id: Some("s-4".into()),
            ticket_id: Some("t-4".into()),
            ..need(NeedKind::Ticket, SHOP, "T-4 Add the CSV export", 42.0)
        },
        Need {
            session_id: Some("s-1".into()),
            ..need(NeedKind::Waiting, SHOP, "Fix the checkout total", 12.0)
        },
        Need {
            session_id: Some("s-2".into()),
            ..need(NeedKind::Form, SITE, "Pick the hero image", 6.0)
        },
        Need {
            session_id: Some("s-6".into()),
            view_id: Some("v-sales".into()),
            ..need(NeedKind::View, SITE, "Sales this week", 1.0)
        },
    ]
}

fn queue() -> Vec<QueuedPrompt> {
    vec![QueuedPrompt {
        id: "q-1".into(),
        text: "Then add a test for it".into(),
        at: DAY - 2.0 * MINUTE,
    }]
}

fn events() -> Vec<Event> {
    vec![
        Event::Status {
            session_id: "s-1".into(),
            status: SessionStatus::Waiting,
            live: true,
        },
        Event::Needs { needs: needs() },
        Event::Queue {
            session_id: "s-1".into(),
            items: queue(),
        },
        Event::BoardChanged {
            project_id: "p-shop".into(),
        },
    ]
}

/// A short session as Claude Code writes its transcript: a prompt, words,
/// a tool call and its result, and a question back.
fn transcript() -> Vec<Value> {
    let at = |second: u32| format!("2026-12-09T09:{:02}:{:02}Z", 50 + second / 60, second % 60);
    let user = |uuid: &str, second: u32, content: Value| json!({ "type": "user", "uuid": uuid, "timestamp": at(second), "message": { "role": "user", "content": content } });
    let assistant = |uuid: &str, second: u32, block: Value| json!({ "type": "assistant", "uuid": uuid, "timestamp": at(second), "message": { "role": "assistant", "content": [block] } });
    vec![
        user(
            "u-1",
            0,
            json!("The checkout total is a cent off sometimes. Can you find out why?"),
        ),
        assistant(
            "a-1",
            4,
            json!({ "type": "text", "text": "I'll look at how the total is rounded." }),
        ),
        assistant(
            "a-2",
            5,
            json!({ "type": "tool_use", "id": "toolu_01", "name": "Read", "input": { "file_path": "/Users/example/Code/shop/src/checkout/total.ts" } }),
        ),
        user(
            "u-2",
            6,
            json!([{ "type": "tool_result", "tool_use_id": "toolu_01", "is_error": false, "content": [{ "type": "text", "text": "export const total = (lines: Line[]) =>\n  lines.reduce((sum, line) => sum + round(line.price * line.qty), 0);" }] }]),
        ),
        assistant(
            "a-3",
            15,
            json!({ "type": "text", "text": "Each line is **rounded before** the lines are added up, so the cents drift. Rounding once, at the end, fixes it.\n\nShall I make the change?" }),
        ),
    ]
}

/// Writes the fixtures that differ from what's there, and says which.
struct Writer {
    dir: PathBuf,
    changed: Vec<String>,
}

impl Writer {
    fn json<T: serde::Serialize>(&mut self, path: &str, value: &T) {
        let text = nodus_domain::json::to_string_pretty(value).unwrap();
        self.file(path, &format!("{text}\n"));
    }

    fn file(&mut self, path: &str, text: &str) {
        let file = self.dir.join(path);
        let was = fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        if was != text {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            self.changed.push(path.to_owned());
        }
    }
}

#[test]
fn the_ios_fixtures_are_the_domains_own_values() {
    let mut writer = Writer {
        dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures"),
        changed: Vec::new(),
    };
    writer.json("hello.json", &hello());
    writer.json("events.json", &events());
    writer.json("answers/projects/list.json", &projects());
    writer.json("answers/projects/stats.json", &stats());
    writer.json("answers/needs/list.json", &needs());
    writer.json("answers/session/queue.json", &queue());
    writer.json(
        "answers/voice/transcribe.json",
        &TranscribeResult::Text {
            text: "Round the total once, at the end".into(),
        },
    );
    let lines: String = transcript().iter().map(|line| format!("{line}\n")).collect();
    writer.file("chats/s-1.jsonl", &lines);
    assert!(
        writer.changed.is_empty(),
        "The iOS fixtures were out of date, so they've been written again; commit them: {}",
        writer.changed.join(", ")
    );
}
