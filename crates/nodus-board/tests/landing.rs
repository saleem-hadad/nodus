//! Landing on main on the board (spec 30, part A): `rails:change` turns it
//! on only for a rail that can land, as a step for ⌘Z; a ticket on such a
//! rail is told to commit and not push, its run of the rail's checks comes
//! between `Up to date with main` and `Land on main`, and the run ends done
//! with what landed, back in its session after a conflict with no try
//! spent, or the user's, its rail's brain hearing which (part B).
//! Part C: CI on main is followed after a landing, and red sends the
//! ticket whose commit it was back to fix it forward.

#![allow(clippy::needless_pass_by_value)]

mod common;

use common::*;
use nodus_board::geometry::Point;
use nodus_board::rails::checks::{CheckPlan, RunEnded};
use nodus_board::rails::landing::{FRESH_ONLY, FixForward, Landing, NEEDS_CHECKS, NOTHING_TO_LAND};
use nodus_board::rails::order;
use nodus_board::rails::setup::{rail_patch, settle_step};
use nodus_board::rails::text::{self, Checkout, FINISH_RULES, FINISH_RULES_LANDING};
use nodus_board::rails::{NewTicket, RailPatch};
use nodus_domain::{
    BoardRail, BoardTicket, CheckEnd, CheckState, CheckStepKind, CiJob, CiState, DraftedRail, Landed, Lands, MainCi,
    MainCiFailing, RailDraft, RailProcessor, TicketStatus, TicketWorktree,
};
use serde_json::json;

fn err<T: std::fmt::Debug>(result: Result<T, nodus_board::BoardError>) -> String {
    result.unwrap_err().to_string()
}

fn lands(on: bool) -> RailPatch {
    RailPatch {
        lands: Some(on.then_some(Lands::Main)),
        ..RailPatch::default()
    }
}

/// A rail whose checks are `cargo test` and an agent check, waiting for
/// CI, that lands its tickets on main.
fn landing_rail(f: &Fixture) -> BoardRail {
    let rail = f
        .board
        .create_rail("p", Some(Point { x: 3000.0, y: 0.0 }), None)
        .unwrap();
    let patch: RailPatch = serde_json::from_value(json!({
        "checks": {
            "list": [
                { "id": "", "kind": "command", "text": "cargo test" },
                { "id": "", "kind": "command", "text": "npm run e2e", "ciOnly": true },
                { "id": "", "kind": "agent", "text": "The change is covered by a test" }
            ],
            "ci": true
        },
        "lands": "main"
    }))
    .unwrap();
    f.board.change_rail("p", &rail.id, &patch).unwrap()
}

/// A ticket on `rail_id` in its worktree, whose fresh session `session`
/// has reported it done.
fn reported(f: &Fixture, rail_id: &str, session: &str) -> BoardTicket {
    let t = f
        .board
        .add_ticket("p", rail_id, &NewTicket::from_you("Show the rail's pace"))
        .unwrap();
    f.put(node(
        session,
        json!({ "rail": rail_id, "ticket": t.id, "createdByApp": true }),
    ));
    f.store.update(|s| {
        let ticket = s.board_mut("p").tickets.get_mut(&t.id).unwrap();
        ticket.status = TicketStatus::Working;
        ticket.tries = 1;
        ticket.sessions = vec![session.into()];
        ticket.worktree = Some(TicketWorktree {
            path: "/r/.claude/worktrees/nodus-0000000a".into(),
            branch: "nodus/t-1-pace".into(),
            base: "main".into(),
        });
        ticket.report = Some(nodus_domain::TicketReport {
            at: 1.0,
            done: true,
            summary: "Showed it.".into(),
            checks: Vec::new(),
            prs: Vec::new(),
            send_to: None,
        });
    });
    f.board.ticket("p", &t.id).unwrap()
}

#[tokio::test]
async fn land_002_landing_is_turned_on_only_for_a_rail_that_can_land() {
    let f = Fixture::new();
    let rail = f.board.create_rail("p", None, None).unwrap();
    // No checks: refused, and nothing else in the patch is kept either.
    let named = RailPatch {
        name: Some("Building".into()),
        ..lands(true)
    };
    assert_eq!(err(f.board.change_rail("p", &rail.id, &named)), NEEDS_CHECKS);
    assert_eq!(f.board.rail("p", &rail.id).unwrap(), rail);
    // Only CI's commands, or agent checks, don't run here.
    let patch: RailPatch = serde_json::from_value(json!({
        "checks": { "list": [
            { "id": "", "kind": "command", "text": "npm run e2e", "ciOnly": true },
            { "id": "", "kind": "agent", "text": "It reads well" }
        ] },
        "lands": "main"
    }))
    .unwrap();
    assert_eq!(err(f.board.change_rail("p", &rail.id, &patch)), NEEDS_CHECKS);
    // A rail with one session for every ticket, or none, doesn't land.
    let patch: RailPatch = serde_json::from_value(json!({
        "checks": { "list": [{ "id": "", "kind": "command", "text": "cargo test" }] }
    }))
    .unwrap();
    f.board.change_rail("p", &rail.id, &patch).unwrap();
    for processor in [RailProcessor::Session, RailProcessor::None] {
        let patch = RailPatch {
            processor: Some(processor),
            ..lands(true)
        };
        assert_eq!(err(f.board.change_rail("p", &rail.id, &patch)), FRESH_ONLY);
    }
    let landing = f.board.change_rail("p", &rail.id, &lands(true)).unwrap();
    assert_eq!(landing.lands, Some(Lands::Main));
    // Landing, a rail keeps a command that runs here and a fresh session.
    let none: RailPatch = serde_json::from_value(json!({ "checks": null })).unwrap();
    assert_eq!(err(f.board.change_rail("p", &rail.id, &none)), NEEDS_CHECKS);
    let mut off = landing.checks.clone().unwrap();
    off.list[0].off = true;
    let ticked = RailPatch {
        checks: Some(Some(off)),
        ..RailPatch::default()
    };
    assert_eq!(err(f.board.change_rail("p", &rail.id, &ticked)), NEEDS_CHECKS);
    let one = RailPatch {
        processor: Some(RailProcessor::Session),
        ..RailPatch::default()
    };
    assert_eq!(err(f.board.change_rail("p", &rail.id, &one)), FRESH_ONLY);
    // Claude's checks don't take its last command away either (CHECK-087).
    let was = landing.checks.clone();
    let claude = nodus_domain::RailChecks::default();
    assert_eq!(
        err(f.board.set_rail_checks("p", &rail.id, was.as_ref(), &claude)),
        NEEDS_CHECKS
    );
    assert_eq!(f.board.rail("p", &rail.id).unwrap(), landing, "as it was");
    // A pull request again, and then checks can go.
    let back = f.board.change_rail("p", &rail.id, &lands(false)).unwrap();
    assert_eq!(back.lands, None);
    f.board.change_rail("p", &rail.id, &none).unwrap();
}

#[tokio::test]
async fn land_002_undos_patch_carries_landing() {
    let f = Fixture::new();
    let after = landing_rail(&f);
    let before = BoardRail {
        checks: None,
        lands: None,
        ..after.clone()
    };
    // RAIL-186: ⌘Z takes the checks and the landing away at once…
    let undo = rail_patch(&after, &before);
    assert_eq!(
        (undo.lands, undo.checks.as_ref().map(Option::is_none)),
        (Some(None), Some(true))
    );
    assert_eq!(
        serde_json::to_value(&undo).unwrap()["lands"],
        json!(null),
        "sent as null"
    );
    let undone = f.board.change_rail("p", &after.id, &undo).unwrap();
    assert_eq!((undone.lands, undone.checks.is_none()), (None, true));
    // …and ⇧⌘Z puts both back.
    let redo = rail_patch(&undone, &after);
    assert_eq!(serde_json::to_value(&redo).unwrap()["lands"], json!("main"));
    let redone = f.board.change_rail("p", &after.id, &redo).unwrap();
    assert_eq!((redone.lands, &redone.checks), (Some(Lands::Main), &after.checks));
    // A step settled onto the board keeps landing changed since: one that
    // renames the rail, from before it landed, leaves it landing.
    let renamed = BoardRail {
        name: "Builders".into(),
        ..before.clone()
    };
    let step = nodus_board::drawing::Change {
        rails: vec![(Some(before.clone()), Some(renamed))],
        ..Default::default()
    };
    let snapshot = f.board.load_board("p").unwrap();
    let settled = settle_step(&step, &snapshot);
    let to = settled.rails[0].1.as_ref().unwrap();
    assert_eq!((to.name.as_str(), to.lands), ("Builders", Some(Lands::Main)));
}

#[tokio::test]
async fn land_013_a_landing_rail_checks_its_tickets_between_rebasing_and_landing() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let plan = CheckPlan::of(&rail);
    assert!(plan.runs() && plan.lands);
    // Its CI is CI on main after landing (part C): never a pull request's.
    assert!(!plan.ci && plan.ci_only.is_empty());
    let t = reported(&f, &rail.id, A);
    let run = f.board.start_checking("p", &t.id).unwrap();
    let steps: Vec<(&str, CheckStepKind)> = run.steps.iter().map(|s| (s.label.as_str(), s.kind)).collect();
    assert_eq!(
        steps,
        [
            ("Up to date with main", CheckStepKind::Rebase),
            ("cargo test", CheckStepKind::Command),
            ("The change is covered by a test", CheckStepKind::Agent),
            ("Land on main", CheckStepKind::Land),
        ]
    );
    assert!(run.lands() && run.ci.is_none());
    // CHECK-016 skips nothing for a commit made on another rail: what goes
    // on main is checked.
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&t.id).unwrap().start_commit = Some("c0ffee0".into());
    });
    let marked = f.board.check_commit("p", &t.id, run.at, Some("c0ffee0")).unwrap();
    assert!(
        marked.steps.iter().all(|s| s.state == CheckState::Pending),
        "{marked:?}"
    );
    // Main moved: its checks are pending again, its first and last kept.
    let mut rebased = marked.steps[0].clone();
    rebased.state = CheckState::Passed;
    let mut passed = marked.steps[1].clone();
    passed.state = CheckState::Passed;
    assert!(f.board.check_step("p", &t.id, run.at, &rebased));
    assert!(f.board.check_step("p", &t.id, run.at, &passed));
    let again = f.board.check_anew("p", &t.id, run.at).unwrap();
    let states: Vec<CheckState> = again.steps.iter().map(|s| s.state).collect();
    assert_eq!(
        states,
        [
            CheckState::Passed,
            CheckState::Pending,
            CheckState::Pending,
            CheckState::Pending
        ]
    );
    // A rail that ends with a pull request checks as before.
    let plain = f.board.change_rail("p", &rail.id, &lands(false)).unwrap();
    let plan = CheckPlan::of(&plain);
    assert!(!plan.lands && plan.ci && plan.ci_only.len() == 1);
}

#[tokio::test]
async fn land_014_a_landed_ticket_is_done_with_what_landed() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let run = f.board.start_checking("p", &t.id).unwrap();
    f.board.check_commit("p", &t.id, run.at, Some("bbbbbbb")).unwrap();
    for mut step in run.steps.clone() {
        step.state = CheckState::Passed;
        assert!(f.board.check_step("p", &t.id, run.at, &step));
    }
    let landed = Landed {
        commit: "bbbbbbb".into(),
        branch: "main".into(),
        commits: vec!["bbbbbbb".into()],
        at: NOW,
    };
    let ended = f
        .board
        .end_landing("p", &t.id, run.at, &Landing::Landed(landed.clone()));
    assert_eq!(ended, Some(RunEnded::Passed));
    let done = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(done.status, TicketStatus::Done);
    assert_eq!(done.results.landed, Some(landed));
    assert_eq!(done.results.summary.as_deref(), Some("Showed it."));
    assert_eq!(done.check_run.unwrap().end, Some(CheckEnd::Passed));
    let passed: Vec<&str> = done.passes.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(passed, ["cargo test", "The change is covered by a test"]);
    // A run that's over isn't ended again.
    assert_eq!(f.board.end_landing("p", &t.id, run.at, &Landing::NothingToLand), None);

    // LAND-003: it keeps what landed as it moves on; a copy starts without.
    let next = f.board.create_rail("p", None, None).unwrap();
    f.store.update(|s| {
        let board = s.board_mut("p");
        let copy = nodus_board::rails::outputs::copy_ticket(board, &t.id, &next.id, NOW).unwrap();
        assert!(copy.results.landed.is_none() && copy.results.summary.is_some());
        nodus_board::rails::outputs::move_ticket(board, &t.id, &next.id, NOW).unwrap();
        assert!(board.tickets.get(&t.id).unwrap().results.landed.is_some());
    });
}

#[tokio::test]
async fn land_013_a_ticket_with_nothing_ahead_of_main_is_done_with_nothing_to_land() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let run = f.board.start_checking("p", &t.id).unwrap();
    let ended = f.board.end_landing("p", &t.id, run.at, &Landing::NothingToLand);
    assert_eq!(ended, Some(RunEnded::Passed));
    let done = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(done.status, TicketStatus::Done);
    assert!(done.results.landed.is_none());
    let run = done.check_run.unwrap();
    let reasons: Vec<(CheckState, Option<&str>)> =
        run.steps[1..].iter().map(|s| (s.state, s.reason.as_deref())).collect();
    assert!(
        reasons
            .iter()
            .all(|r| *r == (CheckState::Skipped, Some(NOTHING_TO_LAND))),
        "{reasons:?}"
    );
}

#[tokio::test]
async fn land_014_a_conflict_goes_back_to_its_session_without_spending_a_try() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let conflict = Landing::Conflict {
        branch: "main".into(),
        files: vec!["src/rail.rs".into(), "README.md".into()],
    };
    for round in 1..=2 {
        let run = f.board.start_checking("p", &t.id).unwrap();
        let Some(RunEnded::Conflict(retry)) = f.board.end_landing("p", &t.id, run.at, &conflict) else {
            panic!("round {round}: back to its session");
        };
        assert_eq!(retry.session_id, A);
        assert_eq!(
            retry.prompt,
            "[Nodus] T-1 isn’t finished: main moved since you started, and your commits conflict with it in: src/rail.rs, README.md. Run git rebase origin/main, resolve each conflict keeping both what main changed and what this ticket does, run the checks, and call finish_ticket again."
        );
        // RAIL-068 knows the prompt is the ticket's.
        assert_eq!(text::prompt_ticket(&retry.prompt), Some(1));
        let back = f.board.ticket("p", &t.id).unwrap();
        assert_eq!(
            (back.status, back.tries, back.conflicts, back.report.is_none()),
            (TicketStatus::Working, 1, round, true)
        );
        assert_eq!(back.check_run.unwrap().end, Some(CheckEnd::Conflict));
        f.store.update(|s| {
            let ticket = s.board_mut("p").tickets.get_mut(&t.id).unwrap();
            ticket.report = t.report.clone();
        });
    }
    // The third time, it needs the user.
    let run = f.board.start_checking("p", &t.id).unwrap();
    assert_eq!(
        f.board.end_landing("p", &t.id, run.at, &conflict),
        Some(RunEnded::NeedsYou("Kept conflicting with main".into()))
    );
    // The user's Retry counts them again from none.
    f.board.ticket_needs_you("p", &t.id, "Kept conflicting with main");
    f.board.retry_ticket("p", &t.id, None).unwrap();
    assert_eq!(f.board.ticket("p", &t.id).unwrap().conflicts, 0);

    // With its session gone, the user resolves it.
    let u = reported(&f, &rail.id, B);
    f.store.update(|s| {
        s.board_mut("p").nodes.shift_remove(B);
    });
    let run = f.board.start_checking("p", &u.id).unwrap();
    assert_eq!(
        f.board.end_landing("p", &u.id, run.at, &conflict),
        Some(RunEnded::NeedsYou(
            "Conflicts with main in: src/rail.rs, README.md".into()
        ))
    );
}

#[tokio::test]
async fn land_014_a_push_git_refused_needs_the_user() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let run = f.board.start_checking("p", &t.id).unwrap();
    let why = "Couldn’t push to main: protected branch hook declined";
    assert_eq!(
        f.board
            .end_landing("p", &t.id, run.at, &Landing::CouldntLand(why.into())),
        Some(RunEnded::CouldntLand(why.into()))
    );
    let t = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(
        (t.status, t.tries),
        (TicketStatus::Checking, 1),
        "the core says it needs you"
    );
    assert_eq!(t.check_run.unwrap().end, Some(CheckEnd::CouldntLand));
}

#[tokio::test]
async fn land_020_create_rail_lands_on_main_when_asked() {
    let f = Fixture::new();
    f.put(node(A, json!({ "x": 0, "y": 0, "createdByApp": true })));
    let args = json!({ "name": "Building", "checks": { "commands": ["cargo test"] }, "lands": "main" });
    let made = f.board.create_rail_from("p", A, &args).unwrap();
    assert_eq!(made.answer["lands"], "main");
    assert!(f.board.rail("p", &made.rail_id).unwrap().lands_on_main());
    assert_eq!(f.board.list_rails("p")["rails"][0]["lands"], "main");
    // A rail whose tickets open pull requests says nothing of it.
    let review = f
        .board
        .create_rail_from("p", A, &json!({ "name": "Review", "lands": null }))
        .unwrap();
    assert!(review.answer.get("lands").is_none());
    assert_eq!(f.board.rail("p", &review.rail_id).unwrap().lands, None);
    // LAND-002's refusals, with what to change; nothing is made.
    let must = "lands must be main, to land each ticket on the default branch; leave it out for pull requests";
    for (args, said) in [
        (
            json!({ "name": "A", "lands": "main" }),
            "A rail that lands on main needs checks first: give it checks.commands, or leave lands out",
        ),
        (
            json!({ "name": "B", "lands": "main", "checks": { "before": "npm ci" } }),
            "A rail that lands on main needs checks first: give it checks.commands, or leave lands out",
        ),
        (
            json!({ "name": "C", "lands": "main", "processor": "session", "checks": { "commands": ["cargo test"] } }),
            "Only a rail with a fresh session per ticket lands on main: leave processor out, or leave lands out",
        ),
        (json!({ "name": "D", "lands": "release" }), must),
        (json!({ "name": "E", "lands": true }), must),
    ] {
        assert_eq!(f.board.create_rail_from("p", A, &args).unwrap_err(), said);
    }
    assert_eq!(f.board.list_rails("p")["rails"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn land_022_its_rails_brain_hears_what_landed_conflicted_or_couldnt_land() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    f.put(node(C, json!({ "rail": rail.id, "createdByApp": true })));
    f.store.update(|s| {
        let rail = s.board_mut("p").rails.get_mut(&rail.id).unwrap();
        rail.mode = nodus_domain::RailMode::Brain;
        rail.brain_id = Some(C.into());
    });
    let heard = || {
        f.board
            .rail("p", &rail.id)
            .unwrap()
            .pending
            .last()
            .unwrap()
            .text
            .clone()
    };

    let t = reported(&f, &rail.id, A);
    let run = f.board.start_checking("p", &t.id).unwrap();
    let landed = Landed {
        commit: "a1b2c3d4e5f60718".into(),
        branch: "main".into(),
        commits: vec!["a1b2c3d4e5f60718".into()],
        at: NOW,
    };
    let ended = f.board.end_landing("p", &t.id, run.at, &Landing::Landed(landed));
    assert_eq!(ended, Some(RunEnded::Passed));
    assert_eq!(heard(), "landed on main as a1b2c3d");

    let u = reported(&f, &rail.id, B);
    let run = f.board.start_checking("p", &u.id).unwrap();
    let conflict = Landing::Conflict {
        branch: "main".into(),
        files: vec!["src/rail.rs".into()],
    };
    let ended = f.board.end_landing("p", &u.id, run.at, &conflict);
    assert!(matches!(ended, Some(RunEnded::Conflict(_))), "{ended:?}");
    assert_eq!(heard(), "conflicts with main, back to its session");

    f.store.update(|s| {
        let ticket = s.board_mut("p").tickets.get_mut(&u.id).unwrap();
        ticket.report = t.report.clone();
    });
    let run = f.board.start_checking("p", &u.id).unwrap();
    let why = "Main kept moving";
    let ended = f
        .board
        .end_landing("p", &u.id, run.at, &Landing::CouldntLand(why.into()));
    assert_eq!(ended, Some(RunEnded::CouldntLand(why.into())));
    f.board.ticket_couldnt_land("p", &u.id, why);
    let u = f.board.ticket("p", &u.id).unwrap();
    assert_eq!((u.status, u.reason.as_deref()), (TicketStatus::NeedsYou, Some(why)));
    assert_eq!(heard(), "couldn’t land: Main kept moving");
}

#[tokio::test]
async fn land_024_a_rails_draft_never_sets_landing_nor_ends_it() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let drafted = |name: &str, processor| DraftedRail {
        name: name.into(),
        job: "Build it.".into(),
        does: "builds it".into(),
        processor,
        pace: 1,
        brain: false,
        checks: None,
    };
    let draft = RailDraft {
        rail: drafted("Building", RailProcessor::Session),
        more: vec![drafted("Review", RailProcessor::Fresh)],
        arrows: Vec::new(),
    };
    let set = f.board.apply_rail_draft("p", &rail.id, &rail, &draft).unwrap();
    // The landing rail keeps its fresh sessions; the rest of the draft applies.
    assert_eq!(
        (set.rail.processor, set.rail.lands, set.rail.pace),
        (RailProcessor::Fresh, Some(Lands::Main), 1)
    );
    assert!(set.rail.lands_on_main());
    // The rails it makes end with pull requests.
    assert_eq!(set.made.len(), 1);
    assert!(set.made.iter().all(|r| r.lands.is_none()));
}

#[tokio::test]
async fn land_012_its_session_commits_and_nodus_lands_it() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let prompt = text::first_prompt(
        &t,
        Some(&rail),
        None,
        &[],
        &[],
        Checkout::Worktree { start: "origin/main" },
    );
    assert!(
        prompt.contains(
            "You’re in a worktree of your own, on the branch nodus/t-1-pace, which starts from origin/main. Work only on this ticket. When it’s done, commit your work on this branch, with the ticket’s number at the end of each commit’s subject, like `Show the rail’s pace (T-1)`. Don’t push and don’t open a pull request: once you call finish_ticket, Nodus runs the rail’s checks and lands your commits on main itself."
        ),
        "{prompt}"
    );
    assert!(prompt.ends_with(FINISH_RULES_LANDING), "{prompt}");
    assert!(!prompt.contains("pull request’s URL"));
    // CHECK-032: its checks, with no word of CI on a pull request.
    assert!(
        prompt.contains(
            "Before it’s done, Nodus runs this rail’s checks itself:\n\
             - cargo test\n\
             - A fresh Claude checks: The change is covered by a test\n\
             Run the commands yourself and fix what fails before you call finish_ticket."
        ),
        "{prompt}"
    );
    // A pull-request rail's prompt is as before.
    let plain = f.board.change_rail("p", &rail.id, &lands(false)).unwrap();
    let prompt = text::first_prompt(
        &t,
        Some(&plain),
        None,
        &[],
        &[],
        Checkout::Worktree { start: "origin/main" },
    );
    assert!(prompt.contains("open a pull request with gh pr create --base main"));
    assert!(prompt.contains("- CI on your pull request passes, so push every commit."));
    assert!(prompt.ends_with(FINISH_RULES));
}

/// `t` landed as `commit` at `at` through a landing run, as the core ends it.
fn land(f: &Fixture, t: &BoardTicket, commit: &str, at: f64) -> BoardTicket {
    let run = f.board.start_checking("p", &t.id).unwrap();
    let landed = Landed {
        commit: commit.into(),
        branch: "main".into(),
        commits: vec![commit.into()],
        at,
    };
    let ended = f.board.end_landing("p", &t.id, run.at, &Landing::Landed(landed));
    assert_eq!(ended, Some(RunEnded::Passed));
    f.board.ticket("p", &t.id).unwrap()
}

/// CI on main for `t`, over as `state` on `commit`, with a failed job.
fn ci_over(t: &BoardTicket, state: CiState, commit: &str) -> MainCi {
    let mut ci = t.main_ci.clone().expect("followed");
    ci.state = state;
    ci.commit = commit.into();
    ci.run = Some("https://github.com/o/shop/actions/runs/11".into());
    ci.jobs = vec![CiJob {
        name: "test".into(),
        state: if state == CiState::Failed {
            CheckState::Failed
        } else {
            CheckState::Passed
        },
        ms: Some(1000.0),
        url: Some("https://github.com/o/shop/actions/runs/11/job/101".into()),
        run: Some(11),
        job: Some(101),
        reran: true,
        tail: (state == CiState::Failed).then(|| "test export ... FAILED".into()),
    }];
    ci
}

/// Back on its rail after its fix landed, `t` is working on it.
fn report_again(f: &Fixture, t: &BoardTicket) {
    f.store.update(|s| {
        let ticket = s.board_mut("p").tickets.get_mut(&t.id).unwrap();
        ticket.status = TicketStatus::Working;
        ticket.report = t.report.clone();
    });
}

#[tokio::test]
async fn land_030_a_landing_on_a_rail_that_waits_for_ci_follows_ci_on_main() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let done = land(&f, &t, "a1b2c3d4e5f60718", NOW);
    let ci = done.main_ci.clone().unwrap();
    assert_eq!(ci, MainCi::pending("a1b2c3d4e5f60718", NOW, &rail.id, 0));
    assert_eq!(f.board.main_ci_of("p"), [(t.id.clone(), ci.clone(), "main".to_owned())]);
    // What the follow sees is kept while it's the ticket's.
    let mut seen = ci.clone();
    seen.jobs = ci_over(&done, CiState::Pending, &ci.commit).jobs;
    assert!(f.board.main_ci("p", &t.id, &seen));
    assert_eq!(f.board.ticket("p", &t.id).unwrap().main_ci, Some(seen.clone()));
    let older = MainCi {
        since: NOW - 1.0,
        ..seen.clone()
    };
    assert!(!f.board.main_ci("p", &t.id, &older), "landed again since");
    // Over, it's kept, and not followed any more.
    let passed = ci_over(&done, CiState::Passed, &ci.commit);
    assert!(f.board.main_ci("p", &t.id, &passed));
    assert!(!f.board.main_ci("p", &t.id, &passed));
    // A rail that doesn't wait for CI doesn't follow it.
    let mut checks = rail.checks.clone().unwrap();
    checks.ci = false;
    let patch = RailPatch {
        checks: Some(Some(checks)),
        ..RailPatch::default()
    };
    f.board.change_rail("p", &rail.id, &patch).unwrap();
    let u = reported(&f, &rail.id, B);
    assert_eq!(land(&f, &u, "b2c3d4e5", NOW).main_ci, None);
}

#[tokio::test]
async fn land_033_red_ci_on_main_sends_the_ticket_back_to_its_session_to_fix_it_forward() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    f.put(node(C, json!({ "rail": rail.id, "createdByApp": true })));
    f.store.update(|s| {
        let rail = s.board_mut("p").rails.get_mut(&rail.id).unwrap();
        rail.mode = nodus_domain::RailMode::Brain;
        rail.brain_id = Some(C.into());
    });
    // T-1 was green; T-2 landed after it, then T-3, whose CI fails.
    let green = reported(&f, &rail.id, "s-1");
    let green = land(&f, &green, "1111111aaaa", NOW - 3000.0);
    f.board
        .main_ci("p", &green.id, &ci_over(&green, CiState::Passed, "1111111aaaa"));
    let between = reported(&f, &rail.id, B);
    land(&f, &between, "2222222bbbb", NOW - 2000.0);
    let t = reported(&f, &rail.id, A);
    let t = land(&f, &t, "3333333cccc", NOW - 1000.0);

    let red = ci_over(&t, CiState::Failed, "3333333cccc");
    let Some(FixForward::Retry(retry)) = f.board.main_ci_failed("p", &t.id, &red, NOW - 900.0) else {
        panic!("back to its session");
    };
    assert_eq!(retry.session_id, A);
    assert_eq!(
        retry.prompt,
        "[Nodus] T-3 isn’t finished: CI on main failed after this ticket landed as 3333333:\n\n\
         test failed (https://github.com/o/shop/actions/runs/11/job/101). Its last lines:\n\
         ```\ntest export ... FAILED\n```\n\n\
         Landed since main was last green: T-2 Show the rail's pace (2222222), T-3 Show the rail's pace (3333333). \
         Fix it forward: commit a fix starting from origin/main and call finish_ticket. Nodus lands it as before."
    );
    // RAIL-068 knows the prompt is the ticket's.
    assert_eq!(text::prompt_ticket(&retry.prompt), Some(3));
    let back = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(
        (back.status, back.tries, back.report.is_none()),
        (TicketStatus::Working, 1, true),
        "a try"
    );
    let ci = back.main_ci.clone().unwrap();
    assert_eq!((ci.state, ci.fixes), (CiState::Failed, 1));
    assert!(back.fixing_forward());
    let heard = f.board.rail("p", &rail.id).unwrap().pending.last().unwrap().clone();
    assert_eq!(
        (heard.ticket_id.as_str(), heard.text.as_str()),
        (
            t.id.as_str(),
            "CI on main failed after it landed as 3333333, back to fix it forward"
        )
    );
    // Asked again, nothing more happens.
    assert_eq!(f.board.main_ci_failed("p", &t.id, &red, NOW), None);

    // Its fix lands; CI on main follows it, counting the fix.
    report_again(&f, &back);
    let fixed = land(&f, &back, "4444444dddd", NOW);
    let ci = fixed.main_ci.clone().unwrap();
    assert_eq!(
        (ci.state, ci.commit.as_str(), ci.fixes),
        (CiState::Pending, "4444444dddd", 1)
    );
    assert!(!fixed.fixing_forward());
    // Red again: its second fix is its second try.
    let red = ci_over(&fixed, CiState::Failed, "4444444dddd");
    let Some(FixForward::Retry(_)) = f.board.main_ci_failed("p", &t.id, &red, NOW) else {
        panic!("back again");
    };
    let back = f.board.ticket("p", &t.id).unwrap();
    assert_eq!((back.tries, back.main_ci.unwrap().fixes), (2, 2));
    // The third time, it needs the user.
    report_again(&f, &t);
    let fixed = land(&f, &t, "5555555eeee", NOW);
    let red = ci_over(&fixed, CiState::Failed, "5555555eeee");
    assert_eq!(
        f.board.main_ci_failed("p", &t.id, &red, NOW),
        Some(FixForward::NeedsYou)
    );
    let stuck = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(
        (stuck.status, stuck.reason.as_deref()),
        (TicketStatus::NeedsYou, Some("CI on main kept failing after it landed"))
    );
}

#[tokio::test]
async fn land_033_with_its_session_gone_it_waits_first_in_line_for_a_fresh_one() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let t = land(&f, &t, "a1b2c3d4e5f6", NOW);
    // A ticket waiting on the rail since before.
    let waiting = f
        .board
        .add_ticket("p", &rail.id, &NewTicket::from_you("Export the board"))
        .unwrap();
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&waiting.id).unwrap().since = NOW - 10_000.0;
        s.board_mut("p").nodes.get_mut(A).unwrap().archived = true;
    });

    let red = ci_over(&t, CiState::Failed, "a1b2c3d4e5f6");
    assert_eq!(f.board.main_ci_failed("p", &t.id, &red, NOW), Some(FixForward::Fresh));
    let back = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(
        (back.status, back.tries, back.worktree.is_none()),
        (TicketStatus::Waiting, 0, true),
        "a worktree of its own again, from origin/main"
    );
    // Ahead of the rail's other ready tickets, taking a place by pace.
    let first = f.store.read(|s| {
        let board = s.board("p").unwrap();
        let tickets = order::Tickets::new(board.tickets.values());
        let rail = board.rails.get(&rail.id).unwrap();
        order::to_start(&tickets, rail, false)
            .iter()
            .map(|t| t.id.clone())
            .collect::<Vec<_>>()
    });
    assert_eq!(first, [t.id.clone(), waiting.id.clone()]);
    // Its fresh session is told what failed after its brief.
    let claimed = f.board.claim_ticket("p", &t.id).unwrap();
    assert_eq!(claimed.tries, 1, "a try");
    let launcher = FakeLauncher::new(&f.store, None);
    f.board.start_ticket("p", &t.id, D, None, &launcher).await.unwrap();
    let prompt = launcher.starts.lock().unwrap()[0].initial_prompt.clone().unwrap();
    assert!(
        prompt.contains(
            "Show the rail's pace\n\nCI on main failed after this ticket landed as a1b2c3d:\n\ntest failed (https://github.com/o/shop/actions/runs/11/job/101)."
        ),
        "{prompt}"
    );
    assert!(prompt.contains("Fix it forward: commit a fix starting from origin/main and call finish_ticket."));
}

#[tokio::test]
async fn land_033_ci_failing_on_a_commit_no_ticket_landed_is_the_rails_footer() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let t = reported(&f, &rail.id, A);
    let t = land(&f, &t, "a1b2c3d4e5f6", NOW - 5000.0);
    // Its run was superseded by a push from elsewhere, whose CI fails.
    let red = ci_over(&t, CiState::Failed, "f0f0f0f0f0f0");
    assert_eq!(
        f.board.main_ci_failed("p", &t.id, &red, NOW - 4000.0),
        Some(FixForward::Failing)
    );
    let done = f.board.ticket("p", &t.id).unwrap();
    assert_eq!(done.status, TicketStatus::Done, "nothing goes back");
    assert_eq!(done.main_ci.unwrap().state, CiState::Failed);
    let failing = f.board.rail("p", &rail.id).unwrap().main_ci_failing.unwrap();
    assert_eq!(
        failing,
        MainCiFailing {
            commit: "f0f0f0f0f0f0".into(),
            run: Some("https://github.com/o/shop/actions/runs/11".into()),
            at: NOW - 4000.0,
        }
    );
    // Another ticket whose own commit it is: its own follow sends it back.
    let u = reported(&f, &rail.id, B);
    let u = land(&f, &u, "b0b0b0b0b0b0", NOW);
    let other = ci_over(&t, CiState::Failed, "b0b0b0b0b0b0");
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&t.id).unwrap().main_ci = t.main_ci.clone();
    });
    assert_eq!(
        f.board.main_ci_failed("p", &t.id, &other, NOW),
        Some(FixForward::Elsewhere)
    );
    // A ticket that landed after the failed run began passing clears it.
    assert!(
        f.board
            .main_ci("p", &u.id, &ci_over(&u, CiState::Passed, "b0b0b0b0b0b0"))
    );
    assert_eq!(f.board.rail("p", &rail.id).unwrap().main_ci_failing, None);
}

#[tokio::test]
async fn land_033_a_ticket_landed_on_a_red_main_leaves_it_to_the_one_fixing_it() {
    let f = Fixture::new();
    let rail = landing_rail(&f);
    let first = reported(&f, &rail.id, A);
    let first = land(&f, &first, "1111111aaaa", NOW - 2000.0);
    let second = reported(&f, &rail.id, B);
    let second = land(&f, &second, "2222222bbbb", NOW - 1000.0);
    let red = ci_over(&first, CiState::Failed, "1111111aaaa");
    assert!(matches!(
        f.board.main_ci_failed("p", &first.id, &red, NOW),
        Some(FixForward::Retry(_))
    ));
    // T-2's CI fails too, on top of T-1's break: T-1 is fixing it.
    let red = ci_over(&second, CiState::Failed, "2222222bbbb");
    assert_eq!(
        f.board.main_ci_failed("p", &second.id, &red, NOW),
        Some(FixForward::Elsewhere)
    );
    let second = f.board.ticket("p", &second.id).unwrap();
    assert_eq!(second.status, TicketStatus::Done);
    assert_eq!(second.main_ci.unwrap().state, CiState::Failed);
}
