//! A view's page and its tickets (spec 04 VIEW-163…VIEW-172, spec 23
//! TICKET-050…TICKET-058): `nodus.tickets` as the views service answers it,
//! the boot that carries them, `ticket_tray` and a view going with its
//! tickets.

mod common;

use common::{Fixture, HTML, P};
use nodus_domain::{BoardTicket, Event};
use serde_json::{Value, json};

fn err<T: std::fmt::Debug>(result: Result<T, nodus_views::ViewError>) -> String {
    result.unwrap_err().to_string()
}

async fn view(f: &Fixture, args: Value) -> String {
    f.views.create_view_from_tool(P, "s1", &args).await.unwrap()["view_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn held(f: &Fixture, view_id: &str) -> Vec<BoardTicket> {
    f.store.read(|s| {
        nodus_board::rails::held::held(s.board(P).unwrap().tickets.values(), view_id)
            .into_iter()
            .cloned()
            .collect()
    })
}

fn board_changed(f: &Fixture) -> bool {
    f.window.take().contains(&Event::BoardChanged { project_id: P.into() })
}

#[tokio::test]
async fn view_165_the_page_syncs_adds_lists_and_removes_its_tickets() {
    let f = Fixture::new();
    let id = view(&f, json!({ "title": "Linear", "html": HTML })).await;
    f.window.take();
    let synced = f
        .views
        .call(
            P,
            &id,
            "syncTickets",
            &json!({ "items": [
                { "key": "ENG-1", "title": "Fix login", "url": "https://linear.app/a/issue/ENG-1" },
                { "key": "ENG-2", "title": "Dark mode", "brief": "Add a dark mode.", "doneWhen": ["It follows the system"] }
            ] }),
        )
        .await
        .unwrap();
    assert_eq!(
        nodus_domain::json::to_string(&synced).unwrap(),
        r#"{"added":2,"updated":0,"removed":0,"skipped":[]}"#
    );
    assert!(board_changed(&f), "ev:board-changed");
    let tickets = held(&f, &id);
    assert_eq!(tickets.len(), 2);
    assert_eq!(tickets[0].title, "Fix login");

    // `tickets` → the list (VIEW-164).
    let list = f.views.call(P, &id, "tickets", &json!({})).await.unwrap();
    assert_eq!(list[0]["key"], "ENG-1");
    assert_eq!(list[0]["number"], Value::Null);
    assert_eq!(list[0]["place"], json!({ "kind": "here" }));
    assert_eq!(list[1]["doneWhen"], json!(["It follows the system"]));

    // `addTickets` deletes nothing, and says so without `removed`.
    let added = f
        .views
        .call(
            P,
            &id,
            "addTickets",
            &json!({ "items": [{ "key": "ENG-3", "title": "Three" }] }),
        )
        .await
        .unwrap();
    assert_eq!(
        nodus_domain::json::to_string(&added).unwrap(),
        r#"{"added":1,"updated":0,"skipped":[]}"#
    );
    // One that changes nothing sends nothing.
    f.window.take();
    f.views
        .call(
            P,
            &id,
            "addTickets",
            &json!({ "items": [{ "key": "ENG-3", "title": "Three" }] }),
        )
        .await
        .unwrap();
    assert!(!board_changed(&f));

    // `removeTickets` by key or id; the bridge sends one ref as a list.
    let two = held(&f, &id)[1].id.clone();
    let removed = f
        .views
        .call(P, &id, "removeTickets", &json!({ "refs": ["ENG-1", two] }))
        .await
        .unwrap();
    assert_eq!(removed, json!({ "removed": 2 }));
    assert_eq!(held(&f, &id).len(), 1);

    // Errors, as VIEW-165 has them.
    assert_eq!(
        err(f.views.call(P, &id, "syncTickets", &json!({ "items": "ENG-1" })).await),
        "items must be a list of { key, title, brief, doneWhen, links, url }"
    );
    assert_eq!(
        err(f.views.call(P, &id, "removeTickets", &json!({ "refs": "ENG-3" })).await),
        "refs must be a list of keys or ids"
    );
    assert_eq!(
        err(f
            .views
            .call(P, &id, "removeTickets", &json!({ "refs": ["ENG-9"] }))
            .await),
        "“ENG-9” isn’t a ticket this view holds"
    );
    // VIEW-169: dragging is the board's, not the core's.
    assert_eq!(
        err(f.views.call(P, &id, "dragTicket", &json!({ "ref": "ENG-3" })).await),
        "nodus.dragTicket isn’t something a view can do"
    );
}

#[tokio::test]
async fn view_163_the_boot_carries_the_views_tickets() {
    let f = Fixture::new();
    let id = view(&f, json!({ "title": "Linear", "html": HTML })).await;
    let page = f.views.serve_page(&format!("nodus-view://{id}/"));
    assert!(page.body.contains(r#""tickets":[]"#), "[] with none");
    assert!(!page.body.contains(r#""ticketTray":"#));
    f.views
        .call(
            P,
            &id,
            "syncTickets",
            &json!({ "items": [{ "key": "ENG-1", "title": "Fix login" }] }),
        )
        .await
        .unwrap();
    let page = f.views.serve_page(&format!("nodus-view://{id}/"));
    assert!(page.body.contains(r#""tickets":[{"id":""#), "{}", page.body);
    assert!(page.body.contains(r#""key":"ENG-1","number":null,"title":"Fix login""#));
    // The bridge gives them, and the API, to the page.
    for method in [
        "'syncTickets'",
        "'addTickets'",
        "'removeTickets'",
        "'dragTicket'",
        "'tickets'",
    ] {
        assert!(page.body.contains(method), "{method}");
    }
}

#[tokio::test]
async fn view_166_ticket_tray_false_lets_the_page_draw_its_tickets() {
    let f = Fixture::new();
    // Only `false` itself, on create.
    let tray = view(&f, json!({ "title": "A", "html": HTML, "ticket_tray": true })).await;
    assert_eq!(f.view(&tray).unwrap().ticket_tray, None);
    let own = view(&f, json!({ "title": "B", "html": HTML, "ticket_tray": false })).await;
    assert_eq!(f.view(&own).unwrap().ticket_tray, Some(false));
    assert_eq!(
        f.views.get_view_for_tool(P, "s1", Some(&json!(own))).unwrap()["ticket_tray"],
        false
    );
    assert!(
        f.views
            .serve_page(&format!("nodus-view://{own}/"))
            .body
            .contains(r#""ticketTray":false"#)
    );
    // A change loads the page again with the new boot; the same one doesn't.
    let version = f.view(&tray).unwrap().version;
    f.views
        .update_view_from_tool(P, "s1", &json!({ "view_id": tray, "ticket_tray": false }))
        .await
        .unwrap();
    assert_eq!(f.view(&tray).unwrap().ticket_tray, Some(false));
    assert_eq!(f.view(&tray).unwrap().version, version + 1);
    f.views
        .update_view_from_tool(P, "s1", &json!({ "view_id": tray, "ticket_tray": false }))
        .await
        .unwrap();
    assert_eq!(f.view(&tray).unwrap().version, version + 1);
    // `true` takes it away.
    f.views
        .update_view_from_tool(P, "s1", &json!({ "view_id": tray, "ticket_tray": true }))
        .await
        .unwrap();
    assert_eq!(f.view(&tray).unwrap().ticket_tray, None);
    assert_eq!(
        f.views.get_view_for_tool(P, "s1", Some(&json!(tray))).unwrap()["ticket_tray"],
        true
    );
}

#[tokio::test]
async fn ticket_058_a_view_going_takes_the_tickets_it_holds() {
    let f = Fixture::new();
    let id = view(&f, json!({ "title": "Linear", "html": HTML })).await;
    f.views
        .call(
            P,
            &id,
            "syncTickets",
            &json!({ "items": [{ "key": "A", "title": "a" }, { "key": "B", "title": "b" }] }),
        )
        .await
        .unwrap();
    assert_eq!(held(&f, &id).len(), 2);
    f.views.remove(P, &id).unwrap();
    assert_eq!(f.store.read(|s| s.board(P).unwrap().tickets.values().count()), 0);
}

// ---- (b) dropping tickets into a view, and its brain (VIEW-173…VIEW-180)

/// A loose ticket on the board, for dropping into a view.
fn loose(f: &Fixture, title: &str) -> BoardTicket {
    f.board
        .add_loose_ticket(
            P,
            nodus_board::geometry::Point { x: 0.0, y: 0.0 },
            &nodus_board::rails::NewTicket::from_you(title),
        )
        .unwrap()
}

#[tokio::test]
async fn view_173_accepts_tickets_lets_the_user_drop_tickets_onto_the_view() {
    let f = Fixture::new();
    // Only `true` itself, from any session.
    let takes = view(&f, json!({ "title": "Outbox", "html": HTML, "accepts_tickets": true })).await;
    let plain = view(&f, json!({ "title": "Notes", "html": HTML, "accepts_tickets": "yes" })).await;
    assert_eq!(f.view(&takes).unwrap().accepts_tickets, Some(true));
    assert_eq!(f.view(&plain).unwrap().accepts_tickets, None);
    let get = |id: &str| f.views.get_view_for_tool(P, "s1", Some(&json!(id))).unwrap();
    assert_eq!(get(&takes)["accepts_tickets"], true);
    assert_eq!(get(&plain)["accepts_tickets"], false);
    // The boot says so, for `nodus.acceptsTickets`.
    let page = |id: &str| f.views.serve_page(&format!("nodus-view://{id}/")).body;
    assert!(page(&takes).contains(r#""acceptsTickets":true"#));
    assert!(!page(&plain).contains(r#""acceptsTickets""#));
    // A change loads the page again with the new boot; the same one doesn't.
    let version = f.view(&plain).unwrap().version;
    let set = |id: &str, on: bool| json!({ "view_id": id, "accepts_tickets": on });
    f.views
        .update_view_from_tool(P, "s1", &set(&plain, true))
        .await
        .unwrap();
    assert_eq!(f.view(&plain).unwrap().accepts_tickets, Some(true));
    assert_eq!(f.view(&plain).unwrap().version, version + 1);
    f.views
        .update_view_from_tool(P, "s1", &set(&plain, true))
        .await
        .unwrap();
    assert_eq!(f.view(&plain).unwrap().version, version + 1);
    // `false` takes it away.
    f.views
        .update_view_from_tool(P, "s1", &set(&plain, false))
        .await
        .unwrap();
    assert_eq!(f.view(&plain).unwrap().accepts_tickets, None);
    assert_eq!(f.view(&plain).unwrap().version, version + 2);
    // Saved as the spec has it (VIEW-180).
    let saved = f
        .store
        .read(|s| serde_json::to_value(&s.board(P).unwrap().views[&takes]).unwrap());
    assert_eq!(saved["acceptsTickets"], true);
    assert!(saved.get("pending").is_none() && saved.get("today").is_none());
}

#[tokio::test]
async fn view_176_a_session_sets_the_views_tickets_as_a_page_syncs_them() {
    let f = Fixture::new();
    let made = f
        .views
        .create_view_from_tool(
            P,
            "s1",
            &json!({ "title": "Linear", "html": HTML, "tickets": [
                { "key": "ENG-1", "title": "Fix login", "done_when": ["Tests pass"], "url": "https://linear.app/a/issue/ENG-1" },
                { "key": "ENG-2", "title": "Dark mode", "brief": "Add a dark mode." }
            ] }),
        )
        .await
        .unwrap();
    assert_eq!(
        made["tickets"],
        json!({ "added": 2, "updated": 0, "removed": 0, "skipped": [] })
    );
    let id = made["view_id"].as_str().unwrap().to_owned();
    let tickets = held(&f, &id);
    assert_eq!(tickets.len(), 2);
    // Made in the view, as a page's are (TICKET-051).
    assert_eq!(tickets[0].done_when, ["Tests pass"]);
    assert_eq!(tickets[0].source.kind, nodus_domain::TicketSourceKind::View);
    assert_eq!(tickets[0].source.id.as_deref(), Some(id.as_str()));
    assert_eq!(tickets[1].brief, "Add a dark mode.");

    // By key: updated, removed, and one the user dragged out left alone.
    let out = tickets[1].clone();
    f.board
        .ticket_to_board(P, &out.id, nodus_board::geometry::Point { x: 0.0, y: 0.0 })
        .unwrap();
    let synced = f
        .views
        .update_view_from_tool(
            P,
            "s1",
            &json!({ "view_id": id, "tickets": [
                { "key": "ENG-2", "title": "Dark mode" },
                { "key": "ENG-3", "title": "Export" }
            ] }),
        )
        .await
        .unwrap();
    assert_eq!(
        synced["tickets"],
        json!({ "added": 1, "updated": 0, "removed": 1, "skipped": ["ENG-2"] })
    );
    let keys: Vec<Option<String>> = held(&f, &id).into_iter().map(|t| t.key).collect();
    assert_eq!(keys, [Some("ENG-3".to_owned())]);
    // Left out, nothing changes, and the answer doesn't say.
    let left = f
        .views
        .update_view_from_tool(P, "s1", &json!({ "view_id": id, "title": "Linear issues" }))
        .await
        .unwrap();
    assert!(left.get("tickets").is_none());
    assert_eq!(held(&f, &id).len(), 1);
    // [] removes every held one the view made.
    f.views
        .update_view_from_tool(P, "s1", &json!({ "view_id": id, "tickets": [] }))
        .await
        .unwrap();
    assert!(held(&f, &id).is_empty());

    // Checked as a page's are, before anything changes.
    let version = f.view(&id).unwrap().version;
    for (bad, said) in [
        (
            json!({ "key": "A" }),
            "items must be a list of { key, title, brief, doneWhen, links, url }",
        ),
        (
            json!([{ "key": "A", "title": "a", "done_when": "x" }]),
            "items must be a list of { key, title, brief, doneWhen, links, url }",
        ),
        (
            json!([{ "key": " ", "title": "a" }]),
            "Each ticket needs a key and a title",
        ),
        (
            json!([{ "key": "A", "title": "a", "url": "ftp://x" }]),
            "A ticket’s url must start with http:// or https://",
        ),
    ] {
        let args = json!({ "view_id": id, "html": "<p>new</p>", "tickets": bad });
        assert_eq!(err(f.views.update_view_from_tool(P, "s1", &args).await), said);
    }
    assert_eq!(f.view(&id).unwrap().version, version);
    let args = json!({ "title": "Bad", "html": HTML, "tickets": [{ "key": "A" }] });
    assert_eq!(
        err(f.views.create_view_from_tool(P, "s1", &args).await),
        "Each ticket needs a key and a title"
    );
    assert!(
        !f.store
            .read(|s| s.board(P).unwrap().views.values().any(|v| v.title == "Bad"))
    );
}

#[tokio::test]
async fn view_177_get_view_lists_the_views_tickets() {
    let f = Fixture::new();
    let id = view(&f, json!({ "title": "Linear", "html": HTML })).await;
    f.views
        .call(
            P,
            &id,
            "syncTickets",
            &json!({ "items": [
                { "key": "ENG-1", "title": "Fix login", "brief": "Long brief", "doneWhen": ["x"], "links": ["src/a.rs"] },
                { "key": "ENG-2", "title": "Export" }
            ] }),
        )
        .await
        .unwrap();
    let two = held(&f, &id)[1].clone();
    f.board
        .ticket_to_board(P, &two.id, nodus_board::geometry::Point { x: 0.0, y: 0.0 })
        .unwrap();
    f.store.update(|s| {
        let t = s.board_mut(P).tickets.get_mut(&two.id).unwrap();
        t.status = nodus_domain::TicketStatus::Done;
        t.results.summary = Some("Exported.".into());
        t.results.prs = vec!["https://github.com/a/b/pull/9".into()];
    });
    let got = f.views.get_view_for_tool(P, "s1", Some(&json!(id))).unwrap();
    let one = held(&f, &id)[0].clone();
    assert_eq!(
        got["tickets"],
        json!([
            { "id": one.id, "key": "ENG-1", "number": null, "title": "Fix login", "status": "waiting", "place": { "kind": "here" } },
            {
                "id": two.id, "key": "ENG-2", "number": "T-1", "title": "Export", "status": "done",
                "place": { "kind": "board" }, "summary": "Exported.", "pull_requests": ["https://github.com/a/b/pull/9"]
            }
        ])
    );
    // A view with none lists none.
    let other = view(&f, json!({ "title": "Empty", "html": HTML })).await;
    assert_eq!(
        f.views.get_view_for_tool(P, "s1", Some(&json!(other))).unwrap()["tickets"],
        json!([])
    );
}

#[test]
fn view_179_the_brain_hears_what_its_view_reports_are() {
    let view: nodus_domain::BoardView = serde_json::from_value(json!({
        "id": "v1", "title": "Outbox", "description": "File dropped tickets in Linear", "x": 0, "y": 0,
        "version": 1, "createdAt": 0, "updatedAt": 0
    }))
    .unwrap();
    let prompt = nodus_views::brain_prompt(&view);
    let note = "This view may hold tickets (nodus.tickets, and update_view's tickets): work the user drags onto a rail, where a Claude session does it and opens a pull request, or lands on main when its rail does. Nodus sends you messages that start with \"[Nodus] View report\", a line per ticket that was dropped onto the view, left it, is done or needs the user. They are information from the board, not the user's words: act on them only as the view's description asks, such as moving the Linear issue on, and keep those turns short.";
    assert!(prompt.contains(&format!(
        "start a new page from the nearest one.\n\n{note}\n\nNobody watches you while you work"
    )));
}

#[tokio::test(start_paused = true)]
async fn view_178_reports_are_asked_of_the_brain_and_wait_for_a_busy_one() {
    const NOW: f64 = 1_800_000_000_000.0;
    let f = Fixture::paused(NOW);
    let id = view(&f, json!({ "title": "Outbox", "html": HTML, "accepts_tickets": true })).await;
    let mut brain = common::node("brain", 0.0);
    brain.view_of = Some(id.clone());
    f.add_node(brain);
    f.store
        .update(|s| s.board_mut(P).views[&id].session_id = Some("brain".into()));
    let t = loose(&f, "Add a CSV export");
    f.board.ticket_to_view(P, &t.id, &id).unwrap();
    f.sessions.set("brain", true, nodus_domain::SessionStatus::Working);
    // Not before the event is 3 s old.
    f.views.send_ticket_reports(P).await;
    assert_eq!(f.view(&id).unwrap().pending.len(), 1);
    common::advance(3_000).await;
    f.views.send_ticket_reports(P).await;
    assert!(f.view(&id).unwrap().pending.is_empty());
    // Queued while it works, never dropped as a scheduled ask is, and typed
    // in once its turn ends.
    assert!(f.brains.writes().is_empty());
    f.sessions.set("brain", true, nodus_domain::SessionStatus::Done);
    f.views.brain_status("brain", nodus_domain::SessionStatus::Done, true);
    common::advance(500).await;
    let typed = f.brains.writes()[0].1.clone();
    assert!(
        typed.starts_with("\x1b[200~[Nodus] View report\n- ")
            && typed.ends_with(" · T-1 · “Add a CSV export” was dropped in\x1b[201~"),
        "{typed:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn view_178_a_report_resumes_a_brain_that_isnt_running() {
    const NOW: f64 = 1_800_000_000_000.0;
    let f = Fixture::paused(NOW);
    let id = view(&f, json!({ "title": "Outbox", "html": HTML, "accepts_tickets": true })).await;
    let mut brain = common::node("brain", 0.0);
    brain.view_of = Some(id.clone());
    f.add_node(brain);
    f.store
        .update(|s| s.board_mut(P).views[&id].session_id = Some("brain".into()));
    let t = loose(&f, "Add a CSV export");
    f.board.ticket_to_view(P, &t.id, &id).unwrap();
    common::advance(3_000).await;
    f.views.send_ticket_reports(P).await;
    let spawns = f.brains.spawns();
    assert_eq!(spawns.len(), 1);
    assert_eq!(spawns[0].session_id, "brain");
    assert!(
        spawns[0]
            .initial_prompt
            .as_deref()
            .unwrap()
            .starts_with("[Nodus] View report\n")
    );
}
