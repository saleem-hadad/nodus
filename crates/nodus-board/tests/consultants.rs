//! Consultants on the board (spec 25, part 3): their cards following the
//! data folder, and the consultations going on now (CONS-050…CONS-060).

#![allow(clippy::needless_pass_by_value)]

mod common;

use std::io::Write as _;
use std::path::{Path, PathBuf};

use common::*;
use nodus_board::consultants::{ConsultantError, consultants_folder};
use nodus_domain::{BoardConsult, Review, SessionStatus};
use serde_json::{Value, json};

/// A board whose consultants are read from a data folder of its own.
fn with_consultants() -> (Fixture, tempfile::TempDir) {
    let data = tempfile::TempDir::new().unwrap();
    let f = Fixture::new();
    let f = Fixture {
        board: f.board.with_consultants(data.path().to_owned()),
        ..f
    };
    (f, data)
}

fn folder(data: &tempfile::TempDir) -> PathBuf {
    consultants_folder(data.path(), "p").unwrap()
}

fn line(value: Value) -> String {
    format!("{value}\n")
}

fn append(path: &Path, lines: &[Value]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for value in lines {
        file.write_all(line(value.clone()).as_bytes()).unwrap();
    }
}

/// An Agent call to `agent`, sent to the background as a card's are.
fn consult(id: &str, agent: &str, agent_id: &str, s: u32) -> Vec<Value> {
    vec![
        json!({ "type": "user", "timestamp": ts(s), "message": { "content": "Write the empty state" } }),
        json!({
            "type": "assistant", "timestamp": ts(s + 1),
            "message": { "id": format!("m-{id}"), "role": "assistant", "stop_reason": "tool_use", "content": [
                { "type": "tool_use", "id": id, "name": "Agent",
                  "input": { "subagent_type": agent, "description": "Ask", "prompt": "Button or text?" } }
            ] }
        }),
        json!({
            "type": "user", "timestamp": ts(s + 2),
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": id,
                  "content": [{ "type": "text", "text": format!("Async agent launched successfully.\nagentId: {agent_id}") }] }
            ] },
            "toolUseResult": { "isAsync": true, "status": "async_launched", "agentId": agent_id }
        }),
    ]
}

fn copy_file(f: &Fixture, session: &str, agent_id: &str) -> PathBuf {
    f.dir()
        .join(session)
        .join("subagents")
        .join(format!("agent-{agent_id}.jsonl"))
}

fn counts(consults: &[BoardConsult], name: &str) -> usize {
    consults.iter().filter(|c| c.consultant == name).count()
}

#[tokio::test]
async fn cons_050_a_card_for_each_consultant_in_the_folder() {
    let (f, data) = with_consultants();
    assert!(f.board.load_board("p").unwrap().consultants.is_empty());
    let card = f
        .board
        .create_consultant("p", "UX", "Saleem", "UI, layout, copy", None)
        .unwrap();
    assert_eq!(card.name, "ux");
    assert_eq!(card.owner.as_deref(), Some("Saleem"));
    assert_eq!(card.topics.as_deref(), Some("UI, layout, copy"));
    assert_eq!(
        card.brain,
        folder(&data).join("ux/brain.md").to_string_lossy().replace('\\', "/")
    );
    // One the owner made by hand gets a card too.
    std::fs::create_dir_all(folder(&data).join("security")).unwrap();
    std::fs::write(folder(&data).join("security/brain.md"), "Owner: Ana\n").unwrap();
    let board = f.board.load_board("p").unwrap();
    let names: Vec<&str> = board.consultants.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["ux", "security"]);
    assert_eq!(board.consultants[1].owner.as_deref(), Some("Ana"));
    assert_eq!(
        f.board.create_consultant("p", "ux", "", "", None).unwrap_err(),
        ConsultantError::Taken("UX".into())
    );
    // Deleted, its folder is put away and its card goes.
    let docs = f.board.delete_consultant("p", &card.id).unwrap();
    assert!(docs.is_empty());
    let names: Vec<String> = f
        .board
        .load_board("p")
        .unwrap()
        .consultants
        .into_iter()
        .map(|c| c.name)
        .collect();
    assert_eq!(names, ["security"]);
    assert!(!folder(&data).join("ux").exists());
    // git status stays clean: nothing went into the project's folder.
    assert_eq!(std::fs::read_dir(&f.repo).unwrap().count(), 0);
}

#[tokio::test]
async fn cons_050_a_server_has_no_consultants() {
    let f = Fixture::new();
    assert_eq!(
        f.board.create_consultant("p", "ux", "", "", None).unwrap_err(),
        ConsultantError::NotHere
    );
    assert!(f.board.load_board("p").unwrap().consultants.is_empty());
}

#[tokio::test]
async fn cons_060_the_consulting_count_follows_live_consultations() {
    let (f, _data) = with_consultants();
    f.board.create_consultant("p", "ux", "Saleem", "", None).unwrap();
    f.board.create_consultant("p", "api-design", "", "", None).unwrap();
    f.put(node(A, json!({ "createdByApp": true })));
    f.put(node(B, json!({ "createdByApp": true })));
    f.put(node(C, json!({ "createdByApp": true, "archived": true })));
    f.write(A, &consult("t1", "nodus:consult-ux", "a1", 10));
    f.write(B, &consult("t2", "nodus:consult-ux", "b1", 20));
    f.write(C, &consult("t3", "nodus:consult-ux", "c1", 30));
    f.sessions.set_live(A, SessionStatus::Working);
    f.sessions.set_live(B, SessionStatus::Working);
    f.sessions.set_live(C, SessionStatus::Working);

    let board = f.board.load_board("p").unwrap();
    assert_eq!(
        counts(&board.consults, "ux"),
        2,
        "two running sessions, the archived one left out"
    );
    assert_eq!(counts(&board.consults, "api-design"), 0);
    let sessions: Vec<&str> = board.consults.iter().map(|c| c.session.as_str()).collect();
    assert_eq!(sessions, [A, B]);

    // A's copy answers: A isn't consulting any more.
    append(
        &copy_file(&f, A, "a1"),
        &[
            json!({ "type": "user", "message": { "role": "user", "content": "Button or text?" } }),
            json!({ "type": "assistant", "message": { "id": "x1", "role": "assistant", "stop_reason": "end_turn",
                "content": [{ "type": "text", "text": "A button (brain.md).\n\n<consultation>\nsettled: yes\n</consultation>" }] } }),
        ],
    );
    let board = f.board.load_board("p").unwrap();
    assert_eq!(counts(&board.consults, "ux"), 1);
    assert_eq!(board.consults[0].session, B);

    // B asks API design too; then B's process ends, and a copy never works on without it.
    append(
        &f.dir().join(format!("{B}.jsonl")),
        &consult("t4", "nodus:consult-api-design", "b2", 40),
    );
    let board = f.board.load_board("p").unwrap();
    assert_eq!(
        (counts(&board.consults, "ux"), counts(&board.consults, "api-design")),
        (1, 1)
    );
    f.sessions.live.lock().unwrap().remove(B);
    let board = f.board.load_board("p").unwrap();
    assert!(board.consults.is_empty());

    // A consultant without a card counts nothing: its line has nowhere to go.
    let (g, _other) = with_consultants();
    g.put(node(A, json!({ "createdByApp": true })));
    g.write(A, &consult("t1", "nodus:consult-ux", "a1", 10));
    g.sessions.set_live(A, SessionStatus::Working);
    assert!(g.board.load_board("p").unwrap().consults.is_empty());
}

/// A's copy `agent_id` answers `answer`, after the asker's question.
fn answer(f: &Fixture, agent_id: &str, answer: &str) {
    append(
        &copy_file(f, A, agent_id),
        &[
            json!({ "type": "user", "message": { "role": "user", "content": "Button or text?" } }),
            json!({ "type": "assistant", "message": { "id": format!("x-{agent_id}"), "role": "assistant", "stop_reason": "end_turn",
                "content": [{ "type": "text", "text": answer }] } }),
        ],
    );
}

#[tokio::test]
async fn cons_080_088_a_settled_consultation_comes_to_review_and_the_owner_reviews_it() {
    let (f, data) = with_consultants();
    let ux = f.board.create_consultant("p", "ux", "Saleem", "", None).unwrap();
    f.put(node(A, json!({ "createdByApp": true, "title": "Settings sheet" })));
    f.write(A, &consult("t1", "nodus:consult-ux", "a1", 10));
    f.sessions.set_live(A, SessionStatus::Working);
    assert!(f.board.load_board("p").unwrap().consultants[0].review.is_empty());

    answer(
        &f,
        "a1",
        "A link in the sentence (brain.md).\n\nAssumption: narrow sheets take links.\n\n<consultation>\nsettled: yes\nlesson: Every empty state offers the next step.\nassumption: Narrow sheets take links, not buttons.\nassumption: Captions at 11px are fine.\n</consultation>",
    );
    let card = f.board.load_board("p").unwrap().consultants.remove(0);
    let lines: Vec<(&str, &str)> = card
        .review
        .iter()
        .map(|l| (l.text.as_str(), l.asker.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            ("Every empty state offers the next step.", "Settings sheet"),
            ("Narrow sheets take links, not buttons.", "Settings sheet"),
            ("Captions at 11px are fine.", "Settings sheet"),
        ]
    );
    assert_eq!(card.recent.len(), 1);
    assert_eq!(card.recent[0].question, "Button or text?");
    assert_eq!(card.recent[0].assumptions, 2);
    // Loaded again, nothing is added twice.
    assert_eq!(f.board.load_board("p").unwrap().consultants[0].review.len(), 3);

    let dir = folder(&data).join("ux");
    let lessons = || std::fs::read_to_string(dir.join("lessons.md")).unwrap();
    let day = nodus_board::consult_review::lesson_day(NOW);
    // Accept.
    let done = f
        .board
        .review_consultant_line("p", &ux.id, &card.review[0].id, &Review::Accept)
        .unwrap();
    assert_eq!(done.ticket, None);
    assert_eq!(lessons(), format!("- {day}: Every empty state offers the next step.\n"));
    // Correct, with a ticket to fix what followed.
    let correct = Review::Correct {
        text: "Narrow sheets take a link in the sentence.".into(),
        ticket: true,
    };
    let done = f
        .board
        .review_consultant_line("p", &ux.id, &card.review[1].id, &correct)
        .unwrap();
    assert_eq!(
        lessons(),
        format!(
            "- {day}: Every empty state offers the next step.\n- {day}: Narrow sheets take a link in the sentence.\n"
        )
    );
    let ticket = done.ticket.expect("a loose ticket");
    assert!(ticket.is_loose());
    assert_eq!(ticket.title, "Follow UX's correction in Settings sheet");
    // Skip.
    f.board
        .review_consultant_line("p", &ux.id, &card.review[2].id, &Review::Skip)
        .unwrap();
    assert_eq!(lessons().lines().count(), 2);

    let board = f.board.load_board("p").unwrap();
    assert!(board.consultants[0].review.is_empty());
    assert_eq!(board.consultants[0].week.lessons, 2);
    assert!(board.tickets.iter().any(|t| t.id == ticket.id));
    assert_eq!(
        f.board
            .review_consultant_line("p", &ux.id, &card.review[2].id, &Review::Skip)
            .unwrap_err(),
        ConsultantError::Reviewed
    );
    // Nothing went into the project's folder.
    assert_eq!(std::fs::read_dir(&f.repo).unwrap().count(), 0);
}
