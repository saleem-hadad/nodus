//! Tickets held in views (spec 23 TICKET-050…TICKET-058, spec 04 VIEW-164
//! and VIEW-165): what a view's page makes, syncs and removes by key, its
//! list, and a held ticket dragged out of its view onto a rail or the board.

#![allow(clippy::needless_pass_by_value)]

mod common;

use common::*;
use nodus_board::geometry::Point;
use nodus_board::rails::held::{self, Place, ViewItem};
use nodus_board::rails::{IN_A_VIEW, NewTicket};
use nodus_domain::{BoardRail, BoardTicket, BoardView, Event, TicketSourceKind, TicketStatus, ViewTicketEventKind};
use serde_json::{Value, json};

const V: &str = "v1";

fn err<T: std::fmt::Debug>(result: Result<T, nodus_board::BoardError>) -> String {
    result.unwrap_err().to_string()
}

fn view(f: &Fixture, id: &str, title: &str) {
    let view: BoardView = serde_json::from_value(json!({
        "id": id, "title": title, "description": "Linear", "x": 0, "y": 0, "version": 1,
        "createdAt": 0, "updatedAt": 0,
    }))
    .unwrap();
    f.store.update(|s| {
        s.board_mut("p").views.insert(id.into(), view);
    });
}

fn rail(f: &Fixture) -> BoardRail {
    f.board
        .create_rail("p", Some(Point { x: 3000.0, y: 0.0 }), None)
        .unwrap()
}

fn items(v: Value) -> Vec<ViewItem> {
    held::items(Some(&v)).unwrap()
}

fn issue(key: &str, title: &str) -> Value {
    json!({ "key": key, "title": title })
}

/// The tickets the view holds, in its order.
fn holds(f: &Fixture, view_id: &str) -> Vec<BoardTicket> {
    f.store.read(|s| {
        held::held(s.board("p").unwrap().tickets.values(), view_id)
            .into_iter()
            .cloned()
            .collect()
    })
}

fn by_key(f: &Fixture, key: &str) -> BoardTicket {
    f.store.read(|s| {
        s.board("p")
            .unwrap()
            .tickets
            .values()
            .find(|t| t.key.as_deref() == Some(key))
            .cloned()
            .unwrap()
    })
}

fn changed(f: &Fixture) -> bool {
    f.events
        .take()
        .contains(&Event::BoardChanged { project_id: "p".into() })
}

#[test]
fn view_165_items_are_checked_in_order_before_anything_changes() {
    let check = |v: Value| held::items(Some(&v)).unwrap_err();
    // The shape, first.
    assert_eq!(held::items(None).unwrap_err(), held::ITEMS_SHAPE);
    for bad in [
        json!({ "key": "A" }),
        json!(["A"]),
        json!([{ "key": 1, "title": "x" }]),
        json!([{ "key": "A", "title": "x", "doneWhen": "one" }]),
        json!([{ "key": "A", "title": "x", "links": [1] }]),
        json!([{ "key": "A", "title": "x", "url": 5 }]),
    ] {
        assert_eq!(check(bad), held::ITEMS_SHAPE);
    }
    // Then how many: a shape error in the 201st is still a shape error.
    let many: Vec<Value> = (0..201).map(|i| issue(&format!("K-{i}"), "x")).collect();
    assert_eq!(check(json!(many)), held::AT_ONCE);
    // Then a key and a title on each, then no key twice, then each url.
    assert_eq!(
        check(json!([{ "key": "  ", "title": "x" }, { "key": "B", "url": "ftp://x" }])),
        held::KEY_AND_TITLE
    );
    assert_eq!(
        check(json!([{ "key": "A", "title": "x", "url": "ftp://x" }, { "key": " A ", "title": "y" }])),
        "There are two tickets with the key “A”"
    );
    assert_eq!(
        check(json!([{ "key": "A", "title": "x", "url": "ftp://x" }])),
        held::WEB_URL
    );

    // Clipped to TICKET-001's limits; the title stands for a missing brief.
    let long = "k".repeat(90);
    let got = items(json!([{
        "key": long, "title": "  Fix login\nmore", "doneWhen": ["Tests pass", " ", "Tests pass"],
        "links": ["src/login.rs"], "url": " HTTPS://linear.app/a/issue/ENG-1 ", "brief": null
    }]));
    assert_eq!(got[0].key.len(), 80);
    assert_eq!(got[0].title, "Fix login");
    assert_eq!(got[0].brief, "Fix login");
    assert_eq!(got[0].done_when, vec!["Tests pass".to_owned()]);
    assert_eq!(got[0].url.as_deref(), Some("HTTPS://linear.app/a/issue/ENG-1"));
    assert_eq!(held::refs(Some(&json!("A"))).unwrap_err(), held::REFS_SHAPE);
    assert_eq!(held::refs(Some(&json!(["A", 2]))).unwrap_err(), held::REFS_SHAPE);
}

#[tokio::test]
async fn ticket_051_a_page_makes_tickets_its_view_holds() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    f.events.take();
    let synced = f
        .board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([
                { "key": "ENG-2", "title": "Fix login", "brief": "The login form drops the email.",
                  "doneWhen": ["Login works"], "links": ["src/login.rs"], "url": "https://linear.app/a/issue/ENG-2" },
                issue("ENG-1", "Add dark mode"),
            ])),
            true,
        )
        .unwrap();
    assert_eq!((synced.added, synced.updated, synced.removed), (2, 0, 0));
    assert!(changed(&f));
    // TICKET-051: in the call's order, held by the view, on no rail, not
    // loose, with no number yet, waiting, from the view.
    let list = holds(&f, V);
    assert_eq!(
        list.iter().map(|t| t.key.as_deref().unwrap()).collect::<Vec<_>>(),
        ["ENG-2", "ENG-1"]
    );
    let t = &list[0];
    assert_eq!((t.number, t.status, t.rail.as_str()), (0, TicketStatus::Waiting, ""));
    assert_eq!(t.view.as_deref(), Some(V));
    assert!(!t.is_loose() && !t.on_rail() && t.x.is_none() && t.needs.is_empty());
    assert_eq!(
        (t.source.kind, t.source.id.as_deref(), t.source.title.as_deref()),
        (TicketSourceKind::View, Some(V), Some("Linear"))
    );
    assert_eq!(t.url.as_deref(), Some("https://linear.app/a/issue/ENG-2"));
    assert_eq!((t.since, list[1].since), (NOW, NOW + 1.0));
    // TICKET-052: its key stands for its number.
    assert_eq!(t.label(), "ENG-2");
    assert_eq!(list[1].brief, "Add dark mode");
}

#[tokio::test]
async fn ticket_054_syncing_again_goes_by_key() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let code = rail(&f);
    f.board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([
                issue("ENG-1", "One"),
                issue("ENG-2", "Two"),
                issue("ENG-3", "Three"),
                issue("ENG-4", "Four")
            ])),
            true,
        )
        .unwrap();
    // ENG-3 went onto a rail; ENG-9 was dropped into the view from elsewhere.
    f.board.move_ticket("p", &by_key(&f, "ENG-3").id, &code.id).unwrap();
    let dropped = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Dropped"))
        .unwrap();
    f.store.update(|s| {
        let t = s.board_mut("p").tickets.get_mut(&dropped.id).unwrap();
        t.rail = String::new();
        t.view = Some(V.into());
        t.key = Some("ENG-9".into());
        // Dropped in after the view made its own.
        t.since = NOW + 10.0;
    });
    let one = by_key(&f, "ENG-1").id;
    f.events.take();

    let synced = f
        .board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([
                issue("ENG-1", "One, renamed"),
                issue("ENG-2", "Two"),
                issue("ENG-3", "Three again"),
                issue("ENG-9", "Nine"),
                issue("ENG-5", "Five"),
            ])),
            true,
        )
        .unwrap();
    // ENG-1 takes the item's fields; ENG-2 is the same; ENG-3 left and ENG-9
    // wasn't made here, so both are skipped; ENG-5 is new; ENG-4 goes.
    assert_eq!((synced.added, synced.updated, synced.removed), (1, 1, 1));
    assert_eq!(synced.skipped, ["ENG-3", "ENG-9"]);
    let renamed = f.board.ticket("p", &one).unwrap();
    assert_eq!(
        (renamed.title.as_str(), renamed.brief.as_str()),
        ("One, renamed", "One, renamed")
    );
    let three = by_key(&f, "ENG-3");
    assert_eq!((three.title.as_str(), three.rail.as_str()), ("Three", code.id.as_str()));
    assert_eq!(
        f.store.read(|s| {
            s.board("p")
                .unwrap()
                .tickets
                .values()
                .filter(|t| t.key.as_deref() == Some("ENG-3"))
                .count()
        }),
        1,
        "not made again"
    );
    assert_eq!(f.board.ticket("p", &dropped.id).unwrap().title, "Dropped");
    let keys: Vec<String> = holds(&f, V).iter().map(|t| t.key.clone().unwrap()).collect();
    assert_eq!(keys, ["ENG-1", "ENG-2", "ENG-5", "ENG-9"]);
    assert!(changed(&f));

    // VIEW-165: `addTickets` deletes nothing.
    let added = f
        .board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-6", "Six")])), false)
        .unwrap();
    assert_eq!((added.added, added.removed), (1, 0));
    assert_eq!(holds(&f, V).len(), 5);
    // A sync with nothing new saves nothing and says nothing changed.
    f.events.take();
    let same = f
        .board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-6", "Six")])), false)
        .unwrap();
    assert_eq!((same.added, same.updated, same.removed), (0, 0, 0));
    assert!(!changed(&f));
    // [] deletes only what the view made: the dropped-in ticket stays.
    let cleared = f.board.sync_view_tickets("p", V, &[], true).unwrap();
    assert_eq!(cleared.removed, 4);
    assert_eq!(holds(&f, V).len(), 1);
    // A ticket deleted from the board frees its key: the next sync makes it.
    f.board.remove_ticket("p", &three.id).unwrap();
    let again = f
        .board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-3", "Three")])), false)
        .unwrap();
    assert_eq!(again.added, 1);
}

#[tokio::test]
async fn view_165_room_is_checked_before_anything_changes() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let many = |from: usize, n: usize| -> Vec<ViewItem> {
        items(json!(
            (from..from + n)
                .map(|i| issue(&format!("K-{i}"), "x"))
                .collect::<Vec<_>>()
        ))
    };
    f.board.sync_view_tickets("p", V, &many(0, 150), true).unwrap();
    assert_eq!(
        err(f.board.sync_view_tickets("p", V, &many(150, 60), false)),
        held::VIEW_FULL
    );
    assert_eq!(holds(&f, V).len(), 150);
    // A sync that removes as many as it adds has room.
    let swapped = f.board.sync_view_tickets("p", V, &many(100, 120), true).unwrap();
    assert_eq!((swapped.added, swapped.removed), (70, 100));
    // The board's 2000 count held tickets too.
    let code = rail(&f);
    f.store.update(|s| {
        let board = s.board_mut("p");
        for i in 0..1870 {
            let mut t = board.tickets.values().next().unwrap().clone();
            t.id = format!("filler-{i}");
            t.view = None;
            t.rail.clone_from(&code.id);
            t.key = None;
            board.tickets.insert(t.id.clone(), t);
        }
    });
    assert_eq!(
        err(f.board.sync_view_tickets("p", V, &many(500, 20), false)),
        held::BOARD_FULL
    );
    assert_eq!(
        err(f.board.sync_view_tickets("p", "gone", &many(0, 1), false)),
        "There’s no view with that id on this board"
    );
}

#[tokio::test]
async fn view_165_remove_takes_the_views_tickets_by_key_or_id() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let code = rail(&f);
    f.board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([issue("A", "a"), issue("B", "b"), issue("C", "c")])),
            true,
        )
        .unwrap();
    let b = by_key(&f, "B").id;
    let on_rail = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Elsewhere"))
        .unwrap();
    // Every ref is checked first: nothing goes when one isn't the view's.
    assert_eq!(
        err(f.board.remove_view_tickets("p", V, &["A".into(), on_rail.id.clone()])),
        format!("“{}” isn’t a ticket this view holds", on_rail.id)
    );
    assert_eq!(holds(&f, V).len(), 3);
    let removed = f
        .board
        .remove_view_tickets("p", V, &["A".into(), b.clone(), "A".into()])
        .unwrap();
    assert_eq!(removed, 2);
    assert_eq!(
        holds(&f, V).iter().map(|t| t.key.as_deref()).collect::<Vec<_>>(),
        [Some("C")]
    );
}

#[tokio::test]
async fn ticket_055_ticket_052_dragged_onto_a_rail_it_joins_the_queue_numbered() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let code = rail(&f);
    let first = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Already here"))
        .unwrap();
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&first.id).unwrap().since = NOW - 60_000.0;
    });
    f.board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([{ "key": "ENG-7", "title": "Fix login", "url": "https://linear.app/a/issue/ENG-7" }])),
            true,
        )
        .unwrap();
    let t = by_key(&f, "ENG-7");
    let moved = f.board.move_ticket("p", &t.id, &code.id).unwrap();
    // TICKET-052: the board's next number, the first time it leaves a view.
    assert_eq!(moved.number, first.number + 1);
    assert_eq!(moved.label(), format!("T-{}", first.number + 1));
    // TICKET-055: on the rail, waiting there from now after the ones there,
    // keeping its key, url and source.
    assert_eq!((moved.rail.as_str(), moved.view.as_ref()), (code.id.as_str(), None));
    assert_eq!((moved.status, moved.since), (TicketStatus::Waiting, NOW));
    assert_eq!(moved.key.as_deref(), Some("ENG-7"));
    assert_eq!(moved.url.as_deref(), Some("https://linear.app/a/issue/ENG-7"));
    assert_eq!(moved.source.kind, TicketSourceKind::View);
    let (rails, tickets) = f.board.rails_and_tickets("p");
    let all = nodus_board::rails::Tickets::new(&tickets);
    let starts: Vec<&str> = nodus_board::rails::order::to_start(&all, &rails[0], false)
        .into_iter()
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(starts, [first.id.as_str(), t.id.as_str()]);
    // It keeps its number from then on.
    let review = rail(&f);
    assert_eq!(
        f.board.move_ticket("p", &t.id, &review.id).unwrap().number,
        moved.number
    );
    // Its view's list says where it went.
    let list = f.board.view_tickets("p", V);
    assert_eq!(
        list[0].place,
        Place::Rail {
            name: review.name.clone()
        }
    );
    assert_eq!(list[0].number.as_deref(), Some(moved.label().as_str()));
}

#[tokio::test]
async fn ticket_055_dragged_onto_open_board_it_lands_loose() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-8", "Ship it")])), true)
        .unwrap();
    let t = by_key(&f, "ENG-8");
    let loose = f
        .board
        .ticket_to_board("p", &t.id, Point { x: 812.4, y: 300.6 })
        .unwrap();
    assert!(loose.is_loose());
    assert_eq!(
        (loose.x, loose.y, loose.view.as_ref()),
        (Some(812.0), Some(301.0), None)
    );
    assert_eq!(loose.number, 1);
    assert!(holds(&f, V).is_empty());
    assert_eq!(f.board.view_tickets("p", V)[0].place, Place::Board);
}

#[tokio::test]
async fn ticket_053_a_held_ticket_doesnt_run() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let code = rail(&f);
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-1", "One")])), true)
        .unwrap();
    let t = by_key(&f, "ENG-1");
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&t.id).unwrap().status = TicketStatus::NeedsYou;
    });
    assert_eq!(err(f.board.retry_ticket("p", &t.id, None)), IN_A_VIEW);
    assert_eq!(err(f.board.mark_done("p", &t.id)), IN_A_VIEW);
    // TICKET-052: one with no number can't be needed.
    let needing = NewTicket {
        needs: vec![t.id.clone()],
        ..NewTicket::from_you("After it")
    };
    assert_eq!(
        err(f.board.add_ticket("p", &code.id, &needing)),
        format!("There’s no ticket {} on this board", t.id)
    );
    // TICKET-053: it holds nothing up on a rail.
    let after = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("After it"))
        .unwrap();
    f.store.update(|s| {
        s.board_mut("p").tickets.get_mut(&after.id).unwrap().needs = vec![t.id.clone()];
    });
    let (rails, tickets) = f.board.rails_and_tickets("p");
    let all = nodus_board::rails::Tickets::new(&tickets);
    let starts: Vec<&str> = nodus_board::rails::order::to_start(&all, &rails[0], false)
        .into_iter()
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(starts, [after.id.as_str()]);
}

#[tokio::test]
async fn view_164_a_views_list_says_where_its_tickets_are() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    view(&f, "v2", "Outbox");
    let code = rail(&f);
    f.board
        .sync_view_tickets(
            "p",
            V,
            &items(json!([
                { "key": "ENG-1", "title": "One", "url": "https://linear.app/a/issue/ENG-1" },
                issue("ENG-2", "Two"),
                issue("ENG-3", "Three"),
                issue("ENG-4", "Four")
            ])),
            true,
        )
        .unwrap();
    let (two, three, four) = (by_key(&f, "ENG-2"), by_key(&f, "ENG-3"), by_key(&f, "ENG-4"));
    f.board.move_ticket("p", &two.id, &code.id).unwrap();
    f.board
        .ticket_to_board("p", &three.id, Point { x: 0.0, y: 0.0 })
        .unwrap();
    f.store.update(|s| {
        let board = s.board_mut("p");
        let t = board.tickets.get_mut(&two.id).unwrap();
        t.status = TicketStatus::Done;
        t.results.summary = Some("Fixed.".into());
        t.results.prs = vec!["https://github.com/a/b/pull/9".into()];
        // ENG-4 sits in another view; ENG-3 was made a moment later.
        board.tickets.get_mut(&four.id).unwrap().view = Some("v2".into());
        board.tickets.get_mut(&three.id).unwrap().created_at = NOW + 5.0;
    });
    let list = f.board.view_tickets("p", V);
    let keys: Vec<&str> = list.iter().map(|t| t.key.as_deref().unwrap()).collect();
    // What it holds first, then what came out of it, newest first.
    assert_eq!(keys, ["ENG-1", "ENG-3", "ENG-2", "ENG-4"]);
    assert_eq!(
        list.iter().map(|t| t.place.clone()).collect::<Vec<_>>(),
        [
            Place::Here,
            Place::Board,
            Place::Rail {
                name: code.name.clone()
            },
            Place::View { name: "Outbox".into() },
        ]
    );
    // As a page gets it.
    let page = serde_json::to_value(&list).unwrap();
    assert_eq!(
        page[0],
        json!({
            "id": list[0].id, "key": "ENG-1", "number": null, "title": "One", "brief": "One",
            "doneWhen": [], "links": [], "url": "https://linear.app/a/issue/ENG-1",
            "status": "waiting", "place": { "kind": "here" }
        })
    );
    assert_eq!(page[2]["number"], json!("T-1"));
    assert_eq!(page[2]["status"], json!("done"));
    assert_eq!(page[2]["place"], json!({ "kind": "rail", "name": code.name }));
    assert_eq!(page[2]["summary"], json!("Fixed."));
    assert_eq!(page[2]["pullRequests"], json!(["https://github.com/a/b/pull/9"]));
    assert_eq!(page[1]["place"], json!({ "kind": "board" }));
    assert_eq!(page[3]["place"], json!({ "kind": "view", "name": "Outbox" }));
}

#[tokio::test]
async fn ticket_058_a_view_going_takes_the_tickets_it_holds() {
    let f = Fixture::new();
    view(&f, V, "Linear");
    let code = rail(&f);
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("A", "a"), issue("B", "b")])), true)
        .unwrap();
    let out = by_key(&f, "B");
    f.board.move_ticket("p", &out.id, &code.id).unwrap();
    f.board.delete_view_tickets("p", V);
    assert!(holds(&f, V).is_empty());
    let kept = f.board.ticket("p", &out.id).unwrap();
    assert_eq!(
        (kept.key.as_deref(), kept.source.kind),
        (Some("B"), TicketSourceKind::View)
    );
}

// ---- (b) dropping tickets into a view, and its brain (TICKET-060…TICKET-064)

/// The view's brain, a hidden node, as VIEW-088 has it.
const BRAIN: &str = "brain-v1";

/// A view that takes tickets (VIEW-173), with a brain node or without.
fn taker(f: &Fixture, id: &str, title: &str, brain: bool) {
    view(f, id, title);
    if brain {
        f.put(node(BRAIN, json!({ "viewOf": id })));
    }
    f.store.update(|s| {
        let v = s.board_mut("p").views.get_mut(id).unwrap();
        v.accepts_tickets = Some(true);
        if brain {
            v.session_id = Some(BRAIN.into());
        }
    });
}

fn pending(f: &Fixture, view_id: &str) -> Vec<(ViewTicketEventKind, String)> {
    f.store.read(|s| {
        s.board("p").unwrap().views[view_id]
            .pending
            .iter()
            .map(|e| (e.kind, e.text.clone()))
            .collect()
    })
}

fn set(f: &Fixture, ticket_id: &str, change: impl FnOnce(&mut BoardTicket)) {
    f.store
        .update(|s| change(s.board_mut("p").tickets.get_mut(ticket_id).unwrap()));
}

#[tokio::test]
async fn ticket_060_a_ticket_let_go_over_a_view_that_takes_tickets_moves_into_it() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", false);
    let code = rail(&f);
    let on_rail = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Add a CSV export"))
        .unwrap();
    set(&f, &on_rail.id, |t| {
        t.status = TicketStatus::NeedsYou;
        t.tries = 2;
        t.reason = Some("Checks failed".into());
        t.looked = true;
        t.since = NOW - 60_000.0;
        t.results.summary = Some("Half of it.".into());
    });
    f.events.take();
    let (moved, did) = f.board.ticket_to_view("p", &on_rail.id, V).unwrap();
    assert!(did);
    // Held by the view, on no rail, last in its order; its tries, reason
    // and `looked` go, and it keeps its number, status and results.
    assert_eq!((moved.view.as_deref(), moved.rail.as_str()), (Some(V), ""));
    assert_eq!((moved.x, moved.y, moved.since), (None, None, NOW));
    assert_eq!((moved.tries, moved.reason.as_ref(), moved.looked), (0, None, false));
    assert_eq!((moved.number, moved.status), (on_rail.number, TicketStatus::NeedsYou));
    assert_eq!(moved.results.summary.as_deref(), Some("Half of it."));
    assert!(!moved.is_loose() && !moved.on_rail());
    assert!(changed(&f));
    assert_eq!(f.board.view_tickets("p", V)[0].place, Place::Here);

    // From the open board, its x and y go.
    let loose = f
        .board
        .add_loose_ticket("p", Point { x: 40.0, y: 50.0 }, &NewTicket::from_you("Loose one"))
        .unwrap();
    let (moved, _) = f.board.ticket_to_view("p", &loose.id, V).unwrap();
    assert_eq!((moved.x, moved.y, moved.view.as_deref()), (None, None, Some(V)));
    // A done one stays done (TICKET-053).
    let done = f
        .board
        .add_loose_ticket("p", Point { x: 0.0, y: 0.0 }, &NewTicket::from_you("Done one"))
        .unwrap();
    set(&f, &done.id, |t| t.status = TicketStatus::Done);
    assert_eq!(
        f.board.ticket_to_view("p", &done.id, V).unwrap().0.status,
        TicketStatus::Done
    );
    assert_eq!(holds(&f, V).len(), 3);

    // The view that holds it already changes nothing.
    f.events.take();
    let (again, did) = f.board.ticket_to_view("p", &loose.id, V).unwrap();
    assert!(!did);
    assert_eq!(again.since, NOW);
    assert!(!changed(&f));
}

#[tokio::test]
async fn ticket_060_from_another_view_it_leaves_that_one_numbered() {
    let f = Fixture::new();
    view(&f, "v2", "Linear");
    taker(&f, V, "Outbox", false);
    f.board
        .sync_view_tickets("p", "v2", &items(json!([issue("ENG-1", "One")])), true)
        .unwrap();
    let t = by_key(&f, "ENG-1");
    assert_eq!(t.number, 0);
    let (moved, _) = f.board.ticket_to_view("p", &t.id, V).unwrap();
    // TICKET-052: numbered as it first leaves a view; it keeps its key and source.
    assert_eq!(moved.number, 1);
    assert_eq!(moved.view.as_deref(), Some(V));
    assert_eq!(
        (moved.key.as_deref(), moved.source.kind),
        (Some("ENG-1"), TicketSourceKind::View)
    );
    // The view it came from lists it as in the other.
    assert_eq!(
        f.board.view_tickets("p", "v2")[0].place,
        Place::View { name: "Outbox".into() }
    );
    // TICKET-054: the view that made it doesn't make it again.
    let synced = f
        .board
        .sync_view_tickets("p", "v2", &items(json!([issue("ENG-1", "One")])), true)
        .unwrap();
    assert_eq!((synced.added, synced.skipped), (0, vec!["ENG-1".to_owned()]));
    // TICKET-054: and the view it's in now doesn't delete it on a sync.
    f.board.sync_view_tickets("p", V, &items(json!([])), true).unwrap();
    assert_eq!(holds(&f, V).len(), 1);
}

#[tokio::test]
async fn ticket_061_ticket_062_what_cant_go_into_a_view() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", false);
    view(&f, "plain", "Notes");
    let code = rail(&f);
    let t = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Add a CSV export"))
        .unwrap();
    assert_eq!(err(f.board.ticket_to_view("p", "nope", V)), "That ticket is gone");
    assert_eq!(err(f.board.ticket_to_view("p", &t.id, "nope")), "That view is gone");
    assert_eq!(
        err(f.board.ticket_to_view("p", &t.id, "plain")),
        "That view doesn’t take tickets"
    );
    // TICKET-061: a working one, on a rail or loose where it is.
    let working = "It’s working. Wait for it, or use Mark done.";
    set(&f, &t.id, |t| t.status = TicketStatus::Working);
    assert_eq!(err(f.board.ticket_to_view("p", &t.id, V)), working);
    let loose = f
        .board
        .add_loose_ticket("p", Point { x: 0.0, y: 0.0 }, &NewTicket::from_you("Here"))
        .unwrap();
    set(&f, &loose.id, |t| t.status = TicketStatus::Working);
    assert_eq!(err(f.board.ticket_to_view("p", &loose.id, V)), working);
    // A view holds at most 200.
    let many: Vec<Value> = (0..200).map(|i| issue(&format!("K-{i}"), "x")).collect();
    f.board.sync_view_tickets("p", V, &items(json!(many)), true).unwrap();
    set(&f, &t.id, |t| t.status = TicketStatus::Waiting);
    assert_eq!(
        err(f.board.ticket_to_view("p", &t.id, V)),
        "A view holds at most 200 tickets"
    );
    // Nothing changed.
    assert_eq!(f.board.ticket("p", &t.id).unwrap().rail, code.id);
}

#[tokio::test]
async fn view_178_its_brain_hears_what_went_in_and_came_out() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", true);
    taker(&f, "v2", "Linear", false);
    let code = rail(&f);
    // Dropped in, then out onto a rail, the board and another view.
    let t = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Add a CSV export"))
        .unwrap();
    f.board.ticket_to_view("p", &t.id, V).unwrap();
    f.board.move_ticket("p", &t.id, &code.id).unwrap();
    f.board.ticket_to_view("p", &t.id, V).unwrap();
    f.board.ticket_to_board("p", &t.id, Point { x: 0.0, y: 0.0 }).unwrap();
    f.board.ticket_to_view("p", &t.id, V).unwrap();
    f.board.ticket_to_view("p", &t.id, "v2").unwrap();
    // Its moves from there make no events.
    f.board.move_ticket("p", &t.id, &code.id).unwrap();
    let onto = format!("went onto “{}”", code.name);
    assert_eq!(
        pending(&f, V),
        [
            (ViewTicketEventKind::In, "was dropped in".to_owned()),
            (ViewTicketEventKind::Left, onto.clone()),
            (ViewTicketEventKind::In, "was dropped in".to_owned()),
            (ViewTicketEventKind::Left, "went onto the board".to_owned()),
            (ViewTicketEventKind::In, "was dropped in".to_owned()),
            (ViewTicketEventKind::Left, "went into “Linear”".to_owned()),
        ]
    );
}

#[tokio::test]
async fn view_178_its_brain_hears_one_it_made_is_done_or_needs_the_user() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", true);
    let code = rail(&f);
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-9", "Fix login")])), true)
        .unwrap();
    let made = by_key(&f, "ENG-9");
    f.board.move_ticket("p", &made.id, &code.id).unwrap();
    // Not while its session waits for the user mid-turn (RAIL-062).
    set(&f, &made.id, |t| t.status = TicketStatus::Working);
    f.board.ticket_session_waiting("p", &made.id, true);
    f.board.ticket_session_waiting("p", &made.id, false);
    f.board.ticket_needs_you("p", &made.id, "Its session was archived");
    set(&f, &made.id, |t| {
        t.status = TicketStatus::Working;
        t.report = Some(
            serde_json::from_value(json!({
                "at": NOW, "done": true, "summary": "Fixed the login.",
                "prs": ["https://github.com/a/b/pull/9", "https://github.com/a/b/pull/10"]
            }))
            .unwrap(),
        );
    });
    f.board.mark_done("p", &made.id).unwrap();
    assert_eq!(
        pending(&f, V),
        [
            (ViewTicketEventKind::Left, format!("went onto “{}”", code.name)),
            (
                ViewTicketEventKind::NeedsYou,
                "needs the user: Its session was archived".to_owned()
            ),
            (
                ViewTicketEventKind::Done,
                format!(
                    "is done on “{}”: Fixed the login. Pull requests: https://github.com/a/b/pull/9, https://github.com/a/b/pull/10",
                    code.name
                )
            ),
        ]
    );
    // A loose one done where it is (TICKET-037), with no pull requests.
    let mut board = f.store.read(|s| s.board("p").unwrap().clone());
    board.views.get_mut(V).unwrap().pending.clear();
    let mut done = f.board.ticket("p", &made.id).unwrap();
    done.rail = String::new();
    done.results = Default::default();
    done.report = Some(serde_json::from_value(json!({ "at": NOW, "done": true, "summary": "Again." })).unwrap());
    nodus_board::rails::outputs::ticket_done(&mut done, &[], NOW);
    held::heard_done(&mut board, &done, NOW);
    assert_eq!(board.views[V].pending[0].text, "is done: Again.");
    // One made elsewhere tells this view nothing.
    let other = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Not the view's"))
        .unwrap();
    held::heard_done(&mut board, &other, NOW);
    assert_eq!(board.views[V].pending.len(), 1);
}

#[tokio::test]
async fn view_178_a_view_with_no_brain_hears_nothing() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", false);
    let code = rail(&f);
    let t = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Add a CSV export"))
        .unwrap();
    f.board.ticket_to_view("p", &t.id, V).unwrap();
    f.board.move_ticket("p", &t.id, &code.id).unwrap();
    assert!(pending(&f, V).is_empty());
    assert!(f.board.due_view_reports("p", NOW + 60_000.0).is_empty());
}

#[tokio::test]
async fn view_178_reports_go_once_settled_at_most_200_a_view_a_day() {
    let f = Fixture::new();
    taker(&f, V, "Outbox", true);
    let code = rail(&f);
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-9", "Fix  the \t login")])), true)
        .unwrap();
    let made = by_key(&f, "ENG-9");
    let mine = f
        .board
        .add_ticket("p", &code.id, &NewTicket::from_you("Add a CSV export"))
        .unwrap();
    f.board.ticket_to_view("p", &mine.id, V).unwrap();
    f.board.move_ticket("p", &made.id, &code.id).unwrap();
    // Not until the oldest is 3 s old.
    assert!(f.board.due_view_reports("p", NOW + 2_999.0).is_empty());
    let due = f.board.due_view_reports("p", NOW + 3_000.0);
    let time = nodus_board::coordinator::time_label(NOW);
    assert_eq!(
        due,
        [(
            V.to_owned(),
            format!(
                "[Nodus] View report\n- {time} · T-1 · “Add a CSV export” was dropped in\n- {time} · T-2 · ENG-9 · “Fix the login” went onto “{}”",
                code.name
            )
        )]
    );
    let after = f.store.read(|s| s.board("p").unwrap().views[V].clone());
    assert!(after.pending.is_empty());
    assert_eq!(after.today.map(|t| t.count), Some(1));

    // A ticket no longer on the board is left out; with none left, no report.
    f.board
        .ticket_to_board("p", &mine.id, Point { x: 0.0, y: 0.0 })
        .unwrap();
    f.board.remove_ticket("p", &mine.id).unwrap();
    assert!(f.board.due_view_reports("p", NOW + 10_000.0).is_empty());
    assert!(pending(&f, V).is_empty());

    // One still in the view has no number in its line.
    f.board
        .sync_view_tickets("p", V, &items(json!([issue("ENG-10", "Two")])), true)
        .unwrap();
    let two = by_key(&f, "ENG-10");
    f.board.ticket_needs_you("p", &two.id, "Look at it");
    let due = f.board.due_view_reports("p", NOW + 10_000.0);
    assert_eq!(
        due[0].1,
        format!("[Nodus] View report\n- {time} · ENG-10 · “Two” needs the user: Look at it")
    );

    // At most 200 a view a day.
    f.board.ticket_needs_you("p", &two.id, "Again");
    f.store.update(|s| {
        s.board_mut("p").views.get_mut(V).unwrap().today.as_mut().unwrap().count = 200;
    });
    assert!(f.board.due_view_reports("p", NOW + 20_000.0).is_empty());
    assert_eq!(pending(&f, V).len(), 1);

    // A view whose brain has gone keeps nothing for it.
    f.store.update(|s| {
        s.board_mut("p").nodes.shift_remove(BRAIN);
    });
    assert!(f.board.due_view_reports("p", NOW + 20_000.0).is_empty());
    assert!(pending(&f, V).is_empty());
}
