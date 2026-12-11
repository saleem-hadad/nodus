use super::*;
use serde_json::json;

fn card(id: &str, x: f64, y: f64, extra: Value) -> Value {
    let mut card = json!({
        "sessionId": id, "x": x, "y": y, "archived": false, "createdAt": 0,
        "meta": { "sessionId": id, "title": format!("Card {id}"), "messageCount": 2, "createdAt": 0,
            "updatedAt": 0, "transcriptPath": "/Users/example/t.jsonl" },
        "status": "done", "live": false,
    });
    let Value::Object(extra) = extra else { panic!("fields") };
    card.as_object_mut().unwrap().extend(extra);
    card
}

fn note(id: &str, x: f64, y: f64) -> Value {
    json!({ "id": id, "text": "Hi", "color": "yellow", "x": x, "y": y, "createdAt": 5 })
}

fn shape(id: &str, x: f64, y: f64) -> Value {
    json!({ "id": id, "kind": "rect", "x": x, "y": y, "w": 100, "h": 60, "color": "blue", "createdAt": 5 })
}

fn link(id: &str, from: &str, to: &str) -> Value {
    json!({ "id": id, "from": { "node": from }, "to": { "node": to }, "color": "graphite", "createdAt": 5 })
}

fn frame(id: &str, x: f64, y: f64, w: f64, h: f64) -> Value {
    json!({ "id": id, "name": "F", "color": "green", "x": x, "y": y, "w": w, "h": h, "createdAt": 5 })
}

fn board(parts: Value) -> String {
    let mut board = json!({
        "project": { "id": "p", "name": "P", "repoPath": "/Users/example/p", "color": "blue", "createdAt": 0 },
        "cards": [], "archive": { "x": -400, "y": 0, "w": 344, "h": 340 },
        "sections": [], "notes": [], "views": [], "ink": [],
    });
    let Value::Object(parts) = parts else { panic!("fields") };
    board.as_object_mut().unwrap().extend(parts);
    board.to_string()
}

fn change(board: &str, change: &Value) -> BoardChange {
    change_board(board, &change.to_string(), 1000.0).unwrap()
}

/// Each call as `{ call, args }`, for comparing.
fn calls(calls: &[BoardCall]) -> Vec<Value> {
    calls
        .iter()
        .map(|c| json!({ "call": c.name, "args": serde_json::from_str::<Value>(&c.args).unwrap() }))
        .collect()
}

fn read(board: &str) -> Value {
    serde_json::from_str(board).unwrap()
}

fn item<'a>(scene: &'a Value, id: &str) -> &'a Value {
    scene["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap()
}

/// What `board` is once `change` and then its undo are made: the board
/// before, as the board reads it back.
fn undone(made: &BoardChange) -> Value {
    read(&make_board_calls(&made.board, made.undo.clone(), 2000.0).unwrap().board)
}

fn as_read(board: &str) -> Value {
    read(&serde_json::to_string(&super::read(board).unwrap()).unwrap())
}

/// MOB-222, MOB-228: a card dragged goes as its patch, the board and its
/// scene show it moved, and the undo puts it back (MOB-233).
#[test]
fn mob_222_a_card_moves() {
    let before = board(json!({ "cards": [card("a", 0.0, 0.0, json!({}))] }));
    let made = change(&before, &json!({ "kind": "move", "ids": ["a"], "dx": 40.4, "dy": -10 }));
    assert_eq!(
        calls(&made.calls),
        [json!({ "call": "board:save-nodes", "args": { "projectId": "p",
            "patches": [{ "sessionId": "a", "x": 40.0, "y": -10.0 }] } })]
    );
    let scene: Value = serde_json::from_str(&made.scene).unwrap();
    assert_eq!(item(&scene, "a")["rect"]["x"], 40.0);
    assert_eq!(
        calls(&made.undo),
        [json!({ "call": "board:save-nodes", "args": { "projectId": "p",
            "patches": [{ "sessionId": "a", "x": 0.0, "y": 0.0 }] } })]
    );
    assert_eq!(undone(&made), as_read(&before));
}

/// MOB-222, FRAME-010: a frame carries what's drawn with its centre in it,
/// the frames wholly in it and the rails in it, each as the Mac saves it;
/// what's outside stays.
#[test]
fn mob_222_a_frame_carries_what_is_in_it() {
    let before = board(json!({
        "cards": [card("in", 20.0, 60.0, json!({})), card("out", 2000.0, 0.0, json!({}))],
        "sections": [frame("f", 0.0, 0.0, 1400.0, 1200.0), frame("g", 900.0, 100.0, 300.0, 200.0)],
        "notes": [note("n", 400.0, 60.0)],
        "shapes": [shape("s", 700.0, 400.0)],
        "views": [{ "id": "v", "title": "V", "description": "", "x": 20, "y": 400, "version": 1,
            "createdAt": 0, "updatedAt": 0 }],
        "rails": [nodus_domain::BoardRail::new("r", "Code", 20.0, 700.0, 0.0)],
    }));
    let made = change(&before, &json!({ "kind": "move", "ids": ["f"], "dx": 100, "dy": 50 }));
    let names: Vec<String> = made.calls.iter().map(|c| c.name.clone()).collect();
    assert_eq!(
        names,
        [
            "board:save-nodes",
            "board:save-note",
            "views:save",
            "board:save-section",
            "board:save-section",
            "board:save-shapes",
            "rails:change"
        ]
    );
    let all = calls(&made.calls);
    assert_eq!(
        all[0]["args"]["patches"],
        json!([{ "sessionId": "in", "x": 120.0, "y": 110.0 }])
    );
    assert_eq!(
        (
            all[1]["args"]["note"]["x"].clone(),
            all[1]["args"]["note"]["text"].clone()
        ),
        (json!(500.0), json!("Hi"))
    );
    assert_eq!(all[2]["args"]["patch"], json!({ "id": "v", "x": 120.0, "y": 450.0 }));
    assert_eq!(
        all[3]["args"]["section"],
        json!({ "id": "f", "name": "F", "color": "green", "x": 100.0, "y": 50.0, "w": 1400.0, "h": 1200.0, "createdAt": 5.0 })
    );
    assert_eq!(all[4]["args"]["section"]["id"], "g");
    assert_eq!(all[5]["args"]["shapes"][0]["x"], 800.0);
    assert_eq!(
        all[6]["args"],
        json!({ "projectId": "p", "railId": "r", "patch": { "x": 120.0, "y": 750.0 } })
    );
    // Undone, everything is where it was.
    assert_eq!(undone(&made), as_read(&before));
}

/// MOB-222, FRAME-016: a thing let go of partly in a frame grows the frame
/// round it; a grouped thing brings its group (spec 17).
#[test]
fn mob_222_frames_grow_and_groups_move_together() {
    let before = board(json!({
        "sections": [frame("f", 0.0, 0.0, 400.0, 300.0)],
        "shapes": [shape("s", 600.0, 100.0), shape("t", 900.0, 100.0)],
        "groups": [{ "id": "gr", "members": ["s", "t"], "createdAt": 0 }],
    }));
    let made = change(&before, &json!({ "kind": "move", "ids": ["s"], "dx": -260, "dy": 0 }));
    let all = calls(&made.calls);
    assert_eq!(all[0]["call"], "board:save-shapes");
    let xs: Vec<f64> = all[0]["args"]["shapes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["x"].as_f64().unwrap())
        .collect();
    assert_eq!(xs, [340.0, 640.0]);
    // s's middle is in f now, and it pokes out of its right side.
    assert_eq!(all[1]["call"], "board:save-section");
    assert_eq!(all[1]["args"]["section"]["w"], 340.0 + 100.0 + 24.0);
    assert_eq!(undone(&made), as_read(&before));
}

/// MOB-223: a corner dragged keeps the opposite one, no smaller than the
/// Mac lets each be, each saved as the Mac saves it.
#[test]
fn mob_223_handles_resize_within_the_macs_limits() {
    let before = board(json!({
        "cards": [card("big", 0.0, 2000.0, json!({ "expanded": true })), card("small", 0.0, 3000.0, json!({}))],
        "notes": [note("n", 0.0, 0.0)],
        "shapes": [shape("s", 400.0, 0.0)],
        "sections": [frame("f", 0.0, 600.0, 500.0, 400.0)],
        "views": [{ "id": "v", "title": "V", "description": "", "x": 1000, "y": 0, "version": 1,
            "createdAt": 0, "updatedAt": 0 }],
    }));
    let resize = |id: &str, corner: &str, dx: f64, dy: f64| {
        calls(
            &change(
                &before,
                &json!({ "kind": "resize", "id": id, "corner": corner, "dx": dx, "dy": dy }),
            )
            .calls,
        )
    };
    let n = resize("n", "bottomRight", 50.0, -200.0);
    assert_eq!(n[0]["call"], "board:save-note");
    assert_eq!(
        (n[0]["args"]["note"]["w"].clone(), n[0]["args"]["note"]["h"].clone()),
        (json!(266.0), json!(120.0))
    );
    // The top-left corner past the bottom right stops at the smallest,
    // the bottom right where it was.
    let s = resize("s", "topLeft", 500.0, 10.0);
    let box_of = |r: &Value| [&r["x"], &r["y"], &r["w"], &r["h"]].map(|n| n.as_f64().unwrap());
    assert_eq!(box_of(&s[0]["args"]["shapes"][0]), [484.0, 10.0, 16.0, 50.0]);
    let f = resize("f", "topRight", -400.0, 0.0);
    assert_eq!(f[0]["args"]["section"]["w"], 200.0);
    let v = resize("v", "bottomLeft", 100.0, 100.0);
    assert_eq!(
        v[0]["args"]["patch"],
        json!({ "id": "v", "x": 1100.0, "y": 0.0, "w": 380.0, "h": 460.0 })
    );
    let big = resize("big", "bottomRight", -1000.0, 0.0);
    assert_eq!(
        big[0]["args"]["patches"],
        json!([{ "sessionId": "big", "x": 0.0, "y": 2000.0, "w": 360.0, "h": 480.0 }])
    );
    // A folded card has no handles.
    assert!(
        change_board(
            &before,
            &json!({ "kind": "resize", "id": "small", "corner": "topLeft", "dx": 1, "dy": 1 }).to_string(),
            0.0
        )
        .is_err()
    );
}

/// MOB-224: Delete takes a note with its links (as the core prunes them),
/// a shape with its links (as the Mac sends them), a frame leaving what's
/// in it, a stroke; it archives a card; each undo brings it all back.
#[test]
fn mob_224_delete_and_its_undo() {
    let before = board(json!({
        "cards": [card("a", 0.0, 0.0, json!({ "sectionId": "f", "expanded": true }))],
        "sections": [frame("f", -20.0, -50.0, 900.0, 700.0)],
        "notes": [note("n", 1000.0, 0.0)],
        "shapes": [shape("s", 1400.0, 0.0)],
        "links": [link("an", "a", "n"), link("ns", "n", "s")],
        "ink": [{ "id": "i", "kind": "pen", "color": "red", "points": [0, 0, 10, 10], "size": 1 }],
    }));
    let note = change(&before, &json!({ "kind": "remove", "id": "n" }));
    assert_eq!(
        calls(&note.calls),
        [json!({ "call": "board:remove-notes", "args": { "projectId": "p", "noteIds": ["n"] } })]
    );
    assert_eq!(read(&note.board)["links"], json!(null), "its links went with it");
    let undo: Vec<String> = note.undo.iter().map(|c| c.name.clone()).collect();
    assert_eq!(undo, ["board:save-note", "board:save-links"]);
    assert_eq!(undone(&note), as_read(&before));

    let shape = change(&before, &json!({ "kind": "remove", "id": "s" }));
    assert_eq!(
        calls(&shape.calls),
        [
            json!({ "call": "board:remove-links", "args": { "projectId": "p", "ids": ["ns"] } }),
            json!({ "call": "board:remove-shapes", "args": { "projectId": "p", "ids": ["s"] } }),
        ]
    );
    assert_eq!(undone(&shape), as_read(&before));

    let frame = change(&before, &json!({ "kind": "remove", "id": "f" }));
    assert_eq!(
        calls(&frame.calls),
        [json!({ "call": "board:remove-section", "args": { "projectId": "p", "sectionId": "f" } })]
    );
    assert_eq!(read(&frame.board)["cards"][0]["x"], 0.0, "what's in it stays");
    assert_eq!(undone(&frame), as_read(&before));

    let ink = change(&before, &json!({ "kind": "remove", "id": "i" }));
    assert_eq!(
        calls(&ink.calls),
        [json!({ "call": "board:remove-ink", "args": { "projectId": "p", "ids": ["i"] } })]
    );
    assert_eq!(undone(&ink), as_read(&before));

    // A card goes to the top of the archive's stack, out of its frame.
    let archived = change(&before, &json!({ "kind": "remove", "id": "a" }));
    assert_eq!(
        calls(&archived.calls),
        [json!({ "call": "board:save-nodes", "args": { "projectId": "p",
            "patches": [{ "sessionId": "a", "x": -372.0, "y": 52.0, "archived": true }] } })]
    );
    assert_eq!(
        calls(&archived.undo),
        [json!({ "call": "board:save-nodes", "args": { "projectId": "p",
            "patches": [{ "sessionId": "a", "x": 0.0, "y": 0.0, "archived": false, "sectionId": "f", "expanded": true }] } })]
    );
    let mut back = undone(&archived);
    back["cards"][0].as_object_mut().unwrap().remove("archivedAt");
    assert_eq!(back, as_read(&before));

    // A terminal, a view or a rail isn't deleted from an iPad.
    let others = board(json!({
        "cards": [card("t", 0.0, 0.0, json!({ "kind": "terminal" }))],
        "views": [{ "id": "v", "title": "V", "description": "", "x": 0, "y": 400, "version": 1,
            "createdAt": 0, "updatedAt": 0 }],
    }));
    for id in ["t", "v", "nothing"] {
        assert!(change_board(&others, &json!({ "kind": "remove", "id": id }).to_string(), 0.0).is_err());
    }
}

/// MOB-226: a new note is the Mac's, yellow and empty, centred where the
/// finger was; a new shape is the Mac's size for the zoom, graphite.
#[test]
fn mob_226_new_notes_and_shapes_are_the_macs() {
    let before = board(json!({}));
    let made = change(&before, &json!({ "kind": "addNote", "x": 500, "y": 300 }));
    let id = made.made.clone().unwrap();
    assert_eq!(
        calls(&made.calls),
        [json!({ "call": "board:save-note", "args": { "projectId": "p", "note": {
            "id": id, "text": "", "color": "yellow", "x": 392.0, "y": 192.0, "createdAt": 1000.0 } } })]
    );
    assert_eq!(
        calls(&made.undo),
        [json!({ "call": "board:remove-notes", "args": { "projectId": "p", "noteIds": [id] } })]
    );
    assert_eq!(undone(&made), as_read(&before));

    // At half size the shape is twice as big on the board.
    let made = change(
        &before,
        &json!({ "kind": "addShape", "shape": "diamond", "x": 0, "y": 0, "zoom": 0.5 }),
    );
    let shape = &calls(&made.calls)[0]["args"]["shapes"][0];
    assert_eq!(
        *shape,
        json!({ "id": made.made.unwrap(), "kind": "diamond", "x": -160.0, "y": -112.0, "w": 320.0, "h": 224.0,
            "color": "graphite", "createdAt": 1000.0 })
    );
    assert!(
        change_board(
            &before,
            &json!({ "kind": "addShape", "shape": "image", "x": 0, "y": 0, "zoom": 1 }).to_string(),
            0.0
        )
        .is_err()
    );
}

/// MOB-225: a link joins two things, as the Mac's edge dots make it; not a
/// thing to itself, nor a rail.
#[test]
fn mob_225_links_join_two_things() {
    let before = board(json!({
        "cards": [card("a", 0.0, 0.0, json!({}))],
        "shapes": [shape("s", 600.0, 0.0)],
        "rails": [nodus_domain::BoardRail::new("r", "Code", 0.0, 700.0, 0.0)],
    }));
    let made = change(&before, &json!({ "kind": "link", "from": "a", "to": "s" }));
    assert_eq!(
        calls(&made.calls),
        [
            json!({ "call": "board:save-links", "args": { "projectId": "p", "links": [{
            "id": made.made.clone().unwrap(), "from": { "node": "a", "x": 0.0, "y": 0.0 },
            "to": { "node": "s", "x": 0.0, "y": 0.0 }, "color": "graphite", "createdAt": 1000.0 }] } })
        ]
    );
    let scene: Value = serde_json::from_str(&made.scene).unwrap();
    assert_eq!(item(&scene, made.made.as_deref().unwrap())["kind"], "link");
    assert_eq!(undone(&made), as_read(&before));
    for (from, to) in [("a", "a"), ("a", "r"), ("a", "gone")] {
        let link = json!({ "kind": "link", "from": from, "to": to }).to_string();
        assert!(change_board(&before, &link, 0.0).is_err(), "{from} → {to}");
    }
}

/// MOB-227: a note's or shape's words.
#[test]
fn mob_227_words_go_into_notes_and_shapes() {
    let before = board(json!({ "notes": [note("n", 0.0, 0.0)], "shapes": [shape("s", 400.0, 0.0)] }));
    let made = change(&before, &json!({ "kind": "text", "id": "n", "text": "Ship it" }));
    assert_eq!(calls(&made.calls)[0]["args"]["note"]["text"], "Ship it");
    assert_eq!(calls(&made.undo)[0]["args"]["note"]["text"], "Hi");
    let made = change(&before, &json!({ "kind": "text", "id": "s", "text": "Basket  " }));
    assert_eq!(calls(&made.calls)[0]["args"]["shapes"][0]["text"], "Basket  ");
    assert_eq!(
        read(&made.board)["shapes"][0]["text"],
        "Basket",
        "kept as the core keeps it"
    );
}

/// MOB-232: a stroke is the Mac's pen stroke: its points simplified and
/// rounded as the Mac keeps them, as thick as it was on screen, in its
/// colour, sent by itself with `board:add-ink`.
#[test]
fn mob_232_strokes_are_the_macs_ink() {
    let before = board(json!({}));
    let made = change(
        &before,
        &json!({ "kind": "ink", "color": "blue", "zoom": 0.5,
            "points": [0, 0, 10.04, 0.1, 20, 0, 30, 0, 30, 20.06] }),
    );
    let id = made.made.clone().unwrap();
    assert_eq!(
        calls(&made.calls),
        [
            json!({ "call": "board:add-ink", "args": { "projectId": "p", "strokes": [{
            "id": id, "kind": "pen", "color": "blue", "points": [0.0, 0.0, 30.0, 0.0, 30.0, 20.1], "size": 2.0 }] } })
        ]
    );
    assert_eq!(
        calls(&made.undo),
        [json!({ "call": "board:remove-ink", "args": { "projectId": "p", "ids": [id] } })]
    );
    assert_eq!(undone(&made), as_read(&before));
    assert!(
        change(
            &before,
            &json!({ "kind": "ink", "color": "red", "zoom": 1, "points": [] })
        )
        .calls
        .is_empty()
    );
}

/// MOB-231: the eraser takes whole strokes its path touches, within the
/// Mac's 6 screen points, and nothing else.
#[test]
fn mob_231_the_eraser_takes_whole_strokes() {
    let before = board(json!({ "ink": [
        { "id": "near", "kind": "pen", "color": "red", "points": [0, 0, 100, 0], "size": 1 },
        { "id": "far", "kind": "pen", "color": "red", "points": [0, 100, 100, 100], "size": 1 },
    ] }));
    // Across `near` at 2 × zoom: 6 points is 3 units, plus half its width.
    let made = change(
        &before,
        &json!({ "kind": "erase", "zoom": 2, "points": [50, -20, 50, -4] }),
    );
    assert_eq!(
        calls(&made.calls),
        [json!({ "call": "board:remove-ink", "args": { "projectId": "p", "ids": ["near"] } })]
    );
    assert_eq!(read(&made.board)["ink"].as_array().unwrap().len(), 1);
    let missed = change(
        &before,
        &json!({ "kind": "erase", "zoom": 2, "points": [50, -20, 50, -5] }),
    );
    assert!(missed.calls.is_empty() && missed.undo.is_empty());
}
