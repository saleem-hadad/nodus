//! Landing on main on the board (spec 30, part A): `rails:change` turns it
//! on only for a rail that can land, as a step for ⌘Z; a ticket on such a
//! rail is told to commit and not push, its run of the rail's checks comes
//! between `Up to date with main` and `Land on main`, and the run ends done
//! with what landed, back in its session after a conflict with no try
//! spent, or the user's, its rail's brain hearing which (part B).

#![allow(clippy::needless_pass_by_value)]

mod common;

use common::*;
use nodus_board::geometry::Point;
use nodus_board::rails::checks::{CheckPlan, RunEnded};
use nodus_board::rails::landing::{FRESH_ONLY, Landing, NEEDS_CHECKS, NOTHING_TO_LAND};
use nodus_board::rails::setup::{rail_patch, settle_step};
use nodus_board::rails::text::{self, Checkout, FINISH_RULES, FINISH_RULES_LANDING};
use nodus_board::rails::{NewTicket, RailPatch};
use nodus_domain::{
    BoardRail, BoardTicket, CheckEnd, CheckState, CheckStepKind, DraftedRail, Landed, Lands, RailDraft, RailProcessor,
    TicketStatus, TicketWorktree,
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
