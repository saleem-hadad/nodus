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
