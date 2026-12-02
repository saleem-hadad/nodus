//! Sessions that sessions start (04 TOOL-117): `create_session` on a board,
//! its defaults, where the card goes, and the limit on sessions starting
//! sessions.

#![allow(clippy::needless_pass_by_value)]

mod common;

use common::*;
use nodus_board::started::{STARTS_MAX, generation, may_start};
use nodus_domain::{BoardSection, Event, Rect};
use serde_json::{Value, json};

/// The board's card `id` as a box.
fn rect_of(f: &Fixture, id: &str) -> Rect {
    let n = f.node(id).unwrap();
    let size = nodus_board::geometry::card_size(Some(&n));
    Rect {
        x: n.x,
        y: n.y,
        w: size.w,
        h: size.h,
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

async fn start(f: &Fixture, launcher: &FakeLauncher, by: &str, args: Value) -> Result<Value, String> {
    f.board.start_from_session("p", by, &args, launcher).await
}

/// Starts a session as `by` and gives its id.
async fn started(f: &Fixture, launcher: &FakeLauncher, by: &str) -> String {
    let answer = start(f, launcher, by, json!({ "prompt": "Help out." })).await.unwrap();
    answer["session_id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn a_session_starts_another_beside_its_card_in_its_mode_and_on_its_model() {
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    f.put(node(
        A,
        json!({ "x": 400, "y": 300, "autoMode": true, "model": "sonnet", "effort": "high" }),
    ));
    f.events.take();
    let answer = start(
        &f,
        &launcher,
        A,
        json!({ "prompt": "  Write the release notes for 1.0.42.  ", "title": " Release notes " }),
    )
    .await
    .unwrap();
    let id = answer["session_id"].as_str().unwrap().to_owned();
    let node = f.node(&id).unwrap();
    // An ordinary card, compact, that says who started it.
    assert_eq!(node.started_by().as_deref(), Some(A));
    assert!(!node.inside() && node.expanded.is_none() && !node.archived);
    assert_eq!(node.title.as_deref(), Some("Release notes"));
    // The caller's permission mode, model and effort.
    assert_eq!(node.auto_mode, Some(true));
    assert_eq!((node.model(), node.effort()), (Some("sonnet"), Some("high")));
    // It runs the prompt, trimmed, and is on the board before it starts.
    let starts = launcher.starts.lock().unwrap();
    assert_eq!(
        starts.last().unwrap().initial_prompt.as_deref(),
        Some("Write the release notes for 1.0.42.")
    );
    drop(starts);
    assert_eq!(
        launcher.log.lock().unwrap().last().unwrap(),
        &format!("start:{id}:on-board=true")
    );
    // Beside the caller's card, clear of it.
    let (mine, theirs) = (rect_of(&f, &id), rect_of(&f, A));
    assert!(!overlaps(mine, theirs), "{mine:?} over {theirs:?}");
    let gap = (mine.x - (theirs.x + theirs.w)).max(theirs.x - (mine.x + mine.w));
    let gap = gap.max((mine.y - (theirs.y + theirs.h)).max(theirs.y - (mine.y + mine.h)));
    assert!(gap <= 100.0, "{mine:?} isn't beside {theirs:?}");
    assert_eq!(
        answer,
        json!({ "session_id": id, "title": "Release notes", "model": "sonnet", "x": node.x, "y": node.y })
    );
    assert!(
        f.events
            .take()
            .contains(&Event::BoardChanged { project_id: "p".into() })
    );
}

#[tokio::test]
async fn a_started_session_takes_the_model_its_asked_for_and_claude_code_names_it() {
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    f.put(node(A, json!({ "model": "opus", "effort": "max" })));
    let answer = start(&f, &launcher, A, json!({ "prompt": "Look.", "model": " Haiku " }))
        .await
        .unwrap();
    let card = f.node(answer["session_id"].as_str().unwrap()).unwrap();
    // A model of its own takes that model's own effort.
    assert_eq!((card.model(), card.effort()), (Some("haiku"), None));
    // Not in auto mode, as its caller isn't; no title, so Claude Code names it.
    assert_eq!(card.auto_mode, None);
    assert_eq!(card.title, None);
    assert!(answer.get("title").is_none());

    // An action run is in auto mode (VIEW-155), and a long title is cut to 60.
    f.put(node(B, json!({ "runOf": "a1" })));
    let long = "x".repeat(80);
    let answer = start(&f, &launcher, B, json!({ "prompt": "Go.", "title": long }))
        .await
        .unwrap();
    let card = f.node(answer["session_id"].as_str().unwrap()).unwrap();
    assert_eq!(card.auto_mode, Some(true));
    assert_eq!(card.title.as_deref(), Some("x".repeat(60).as_str()));
    // A caller on Claude Code's default model starts one on it too.
    assert_eq!(card.model(), None);
}

#[tokio::test]
async fn a_started_sessions_card_goes_near_a_point_or_inside_a_frame() {
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    f.put(node(A, json!({})));
    let frame: BoardSection = serde_json::from_value(json!({
        "id": "f1", "name": "Idea", "color": "blue", "x": 3000, "y": 0, "w": 300, "h": 200, "createdAt": 1
    }))
    .unwrap();
    f.store.update(|s| s.board_mut("p").sections.insert("f1".into(), frame));

    let answer = start(&f, &launcher, A, json!({ "prompt": "Go.", "at": "f1" }))
        .await
        .unwrap();
    assert_eq!(answer["frame"], "f1");
    let mine = rect_of(&f, answer["session_id"].as_str().unwrap());
    // FRAME-024: its first slot, which the frame grows to hold.
    let grown = f
        .store
        .read(|s| s.board("p").unwrap().sections.get("f1").cloned().unwrap());
    let (w, h) = (grown.w.unwrap(), grown.h.unwrap());
    assert!(w > 300.0 && h > 200.0, "{w} × {h}");
    assert!(
        mine.x >= 3000.0 && mine.y >= 0.0 && mine.x + mine.w <= 3000.0 + w && mine.y + mine.h <= h,
        "{mine:?} in {w} × {h}"
    );

    let answer = start(
        &f,
        &launcher,
        A,
        json!({ "prompt": "Go.", "at": { "x": 9000, "y": 9000 } }),
    )
    .await
    .unwrap();
    assert!(answer.get("frame").is_none());
    let near = rect_of(&f, answer["session_id"].as_str().unwrap());
    assert!(
        (near.x - 9000.0).abs() < 400.0 && (near.y - 9000.0).abs() < 400.0,
        "{near:?}"
    );
}

#[tokio::test]
async fn a_start_says_what_was_wrong_and_changes_nothing() {
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    f.put(node(A, json!({})));
    let frame: BoardSection = serde_json::from_value(json!({
        "id": "f1", "name": "Idea", "color": "blue", "x": 3000, "y": 0, "createdAt": 1
    }))
    .unwrap();
    f.store.update(|s| s.board_mut("p").sections.insert("f1".into(), frame));
    let cases = [
        (
            json!({}),
            "prompt is required: the new session’s first message, its whole brief",
        ),
        (
            json!({ "prompt": "   " }),
            "prompt is required: the new session’s first message, its whole brief",
        ),
        (
            json!({ "prompt": 5 }),
            "prompt must be a string: the new session’s first message",
        ),
        (json!({ "prompt": "Go.", "title": 5 }), "title must be a string"),
        (
            json!({ "prompt": "Go.", "model": "gpt-5" }),
            "model must be fable, opus, sonnet or haiku",
        ),
        (
            json!({ "prompt": "Go.", "model": 4 }),
            "model must be fable, opus, sonnet or haiku",
        ),
        (
            json!({ "prompt": "Go.", "at": "nowhere" }),
            "at: there’s no frame with the id “nowhere” on this board; list_board lists the frames",
        ),
        (
            json!({ "prompt": "Go.", "at": A }),
            "at: “00000000-0000-4000-8000-00000000000a” isn’t a frame; at takes a frame’s id from list_board, or {\"x\": …, \"y\": …}",
        ),
        (
            json!({ "prompt": "Go.", "at": { "x": 1 } }),
            "at must be {\"x\": …, \"y\": …} in board coordinates as list_board gives them, or a frame’s id from list_board",
        ),
    ];
    for (args, why) in cases {
        assert_eq!(start(&f, &launcher, A, args.clone()).await.unwrap_err(), why, "{args}");
    }
    assert!(launcher.starts.lock().unwrap().is_empty());
    assert_eq!(f.store.read(|s| s.board("p").unwrap().nodes.len()), 1);

    // A start that fails takes its card off again.
    let failing = FakeLauncher::new(&f.store, Some("claude isn’t installed"));
    let err = start(&f, &failing, A, json!({ "prompt": "Go." })).await.unwrap_err();
    assert_eq!(err, "Couldn’t start it: claude isn’t installed");
    assert_eq!(f.store.read(|s| s.board("p").unwrap().nodes.len()), 1);
}

#[tokio::test]
async fn sessions_started_by_sessions_start_only_a_few_more() {
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    f.put(node(A, json!({})));
    // The user's own session starts as many as it's asked to.
    let mut helpers = Vec::new();
    for _ in 0..=STARTS_MAX {
        helpers.push(started(&f, &launcher, A).await);
    }
    let helper = helpers[0].clone();
    let generations = f.store.read(|s| {
        let board = s.board("p").unwrap();
        (generation(board, A), generation(board, &helper))
    });
    assert_eq!(generations, (0, 1));

    // One it started starts STARTS_MAX, archived ones counting.
    let mut theirs = Vec::new();
    for _ in 0..STARTS_MAX {
        theirs.push(started(&f, &launcher, &helper).await);
    }
    f.store.update(|s| {
        let board = s.board_mut("p");
        board.nodes.get_mut(&theirs[0]).unwrap().archived = true;
    });
    let refused = start(&f, &launcher, &helper, json!({ "prompt": "One more." }))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "You were started by another session, so you can start at most 2 sessions, and you have: that keeps sessions from starting each other in a loop. Do the work yourself, or tell the user it needs another session."
    );
    // The limit comes before anything else it's given.
    let refused_too = start(&f, &launcher, &helper, json!({ "model": "gpt-5" }))
        .await
        .unwrap_err();
    assert_eq!(refused_too, refused);

    // One that one started starts none.
    let grandchild = theirs[1].clone();
    assert_eq!(f.store.read(|s| generation(s.board("p").unwrap(), &grandchild)), 2);
    let refused = start(&f, &launcher, &grandchild, json!({ "prompt": "And another." }))
        .await
        .unwrap_err();
    assert_eq!(
        refused,
        "You were started by a session that another session started, so you can’t start sessions: that keeps sessions from starting each other in a loop. Do the work yourself, or tell the user it needs another session."
    );
    // The other helpers still have their own starts.
    assert!(f.store.read(|s| may_start(s.board("p").unwrap(), &helpers[1])).is_ok());
    let count = f.store.read(|s| s.board("p").unwrap().nodes.len());
    assert_eq!(count, 1 + (STARTS_MAX + 1) + STARTS_MAX);
}

#[tokio::test]
async fn a_session_the_coordinator_started_inside_it_is_one_a_session_started() {
    use nodus_domain::CreateSessionOptions;
    let f = Fixture::new();
    let launcher = FakeLauncher::new(&f.store, None);
    let opts = CreateSessionOptions {
        initial_prompt: Some("Release in batches.".into()),
        ..Default::default()
    };
    let c = f
        .board
        .create_coordinator("p", &opts, &launcher)
        .await
        .unwrap()
        .node
        .session_id;
    // COORD-033 is unchanged: inside it, started by it, in auto mode.
    let inside = f
        .board
        .start_inside(&c, "Notes", "Draft them.", &launcher)
        .await
        .unwrap()
        .node
        .session_id;
    let node = f.node(&inside).unwrap();
    assert!(node.inside() && node.auto_mode == Some(true));
    assert_eq!(node.started_by().as_deref(), Some(c.as_str()));
    // The coordinator is the user's own session; what it started inside it
    // starts on the board, as any session another started, a few at most.
    let card = started(&f, &launcher, &c).await;
    assert!(!f.node(&card).unwrap().inside());
    for _ in 0..STARTS_MAX {
        started(&f, &launcher, &inside).await;
    }
    assert!(
        start(&f, &launcher, &inside, json!({ "prompt": "More." }))
            .await
            .is_err()
    );
}
