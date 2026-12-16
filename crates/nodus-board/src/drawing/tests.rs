use serde_json::{Map, json};

use super::*;
use nodus_domain::{InkColor, InkKind, ShapeKind};

fn shape(id: &str, x: f64) -> BoardShape {
    BoardShape {
        id: id.into(),
        kind: ShapeKind::Rect,
        x,
        y: 0.0,
        w: 100.0,
        h: 60.0,
        color: InkColor::Blue,
        text: String::new(),
        image: None,
        by: None,
        created_at: 1.0,
        style: Default::default(),
        extra: Map::new(),
    }
}

fn pen(id: &str) -> InkStroke {
    InkStroke {
        id: id.into(),
        kind: InkKind::Pen,
        color: InkColor::Red,
        points: vec![0.0, 0.0],
        size: 1.0,
        text: None,
        extra: Map::new(),
    }
}

fn from<T: DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).unwrap()
}

fn note(id: &str, x: f64, text: &str) -> BoardNote {
    from(json!({ "id": id, "text": text, "color": "yellow", "x": x, "y": 0, "createdAt": 1 }))
}

fn card(id: &str, x: f64) -> Value {
    json!({ "sessionId": id, "x": x, "y": 0, "archived": false, "createdAt": 1, "status": "done", "live": false })
}

fn view(id: &str, x: f64) -> BoardView {
    from(json!({
        "id": id, "title": "Sales", "description": "d", "x": x, "y": 0,
        "version": 1, "createdAt": 1, "updatedAt": 1, "sessionId": "brain",
    }))
}

fn doc(id: &str, x: f64) -> BoardDoc {
    from(
        json!({ "id": id, "path": "docs/plan.md", "x": x, "y": 0, "createdAt": 1,
        "comments": [{ "id": "c1", "anchor": { "text": "q", "line": 1 }, "text": "Why?", "at": 1 }] }),
    )
}

fn frame(id: &str, x: f64) -> BoardSection {
    from(json!({ "id": id, "name": "", "color": "blue", "x": x, "y": 0, "w": 400, "h": 300, "createdAt": 1 }))
}

fn group(id: &str, members: &[&str]) -> BoardGroup {
    from(json!({ "id": id, "members": members, "createdAt": 1 }))
}

fn ticket(id: &str, rail: &str, at: Option<(f64, f64)>) -> BoardTicket {
    let mut t = json!({ "id": id, "number": 1, "title": "t", "brief": "b", "source": { "kind": "you" },
        "rail": rail, "status": "waiting", "since": 1, "createdAt": 1 });
    if let Some((x, y)) = at {
        t["x"] = json!(x);
        t["y"] = json!(y);
    }
    from(t)
}

fn tile(id: &str, x: f64) -> BoardTile {
    from(json!({ "id": id, "x": x, "y": 0, "handled": 0, "createdAt": 1 }))
}

fn action(id: &str) -> ProjectAction {
    from(json!({
        "id": id, "name": "PR sweep", "icon": "zap", "description": "", "prompt": "Sum up the open PRs",
        "createdAt": 1, "schedule": { "days": [1, 2, 3, 4, 5], "at": "09:00" },
    }))
}

fn goal(id: &str, x: f64) -> BoardGoal {
    from(
        json!({ "id": id, "title": "g", "mission": "m", "sessionId": "gs", "x": x, "y": 0,
        "status": "active", "every": 60, "maxCheckIns": 10, "createdAt": 1 }),
    )
}

fn rail(id: &str, x: f64) -> BoardRail {
    from(
        json!({ "id": id, "name": "Building", "x": x, "y": 0, "w": 600, "h": 200,
        "mode": "simple", "pace": 1, "processor": "fresh", "createdAt": 1 }),
    )
}

fn consultant(id: &str, x: f64) -> ConsultantCard {
    from(json!({ "id": id, "name": "UX", "x": x, "y": 0, "brain": "/b.md" }))
}

/// A board with one of everything, nowhere in particular.
fn board() -> BoardSnapshot {
    let mut b: BoardSnapshot = from(json!({
        "project": { "id": "p", "name": "p", "repoPath": "/p", "color": "blue", "createdAt": 1 },
        "cards": [card("s1", 0.0), card("s2", 400.0)],
        "archive": { "x": -500, "y": 0, "w": 344, "h": 300 },
        "sections": [], "notes": [], "views": [], "ink": [],
    }));
    b.notes = vec![note("n1", 0.0, "hello"), note("n2", 300.0, "")];
    b.views = vec![view("v1", 0.0)];
    b.docs = vec![doc("d1", 0.0)];
    b.shapes = vec![shape("a", 0.0)];
    b.sections = vec![frame("f1", -50.0)];
    b.tickets = vec![ticket("t1", "", Some((0.0, 900.0))), ticket("t2", "r1", None)];
    b.project.actions = Some(vec![action("tile")]);
    b.tiles = vec![tile("tile", 0.0)];
    b.goals = vec![goal("goal", 0.0)];
    b.rails = vec![rail("r1", 0.0)];
    b.consultants = vec![consultant("c1", 0.0)];
    b
}

/// A settled change made on a snapshot, as the window makes it on its
/// board: each thing as the change leaves it.
fn apply(board: &mut BoardSnapshot, change: &Change) {
    fn put<T: Thing>(list: &mut Vec<T>, edits: &[Edit<T>]) {
        for edit in edits {
            let key = edit_key(edit).unwrap().to_owned();
            match &edit.1 {
                Some(t) => match list.iter_mut().find(|x| x.key() == key) {
                    Some(x) => *x = t.clone(),
                    None => list.push(t.clone()),
                },
                None => list.retain(|x| x.key() != key),
            }
        }
    }
    put(&mut board.shapes, &change.shapes);
    put(&mut board.links, &change.links);
    put(&mut board.notes, &change.notes);
    put(&mut board.views, &change.views);
    put(&mut board.docs, &change.docs);
    put(&mut board.sections, &change.frames);
    put(&mut board.groups, &change.groups);
    put(&mut board.tickets, &change.tickets);
    put(&mut board.tiles, &change.tiles);
    put(&mut board.goals, &change.goals);
    put(&mut board.rails, &change.rails);
    put(&mut board.consultants, &change.consultants);
    // BTN-026: a button and its place come and go together.
    for edit in &change.buttons {
        let key = edit_key(edit).unwrap().to_owned();
        let actions = board.project.actions.get_or_insert_with(Vec::new);
        actions.retain(|a| a.id != key);
        board.tiles.retain(|t| t.id != key);
        if let Some(button) = &edit.1 {
            actions.push(button.action.clone());
            board.tiles.push(button.tile.clone());
        }
    }
    for (_, node) in &change.cards {
        let node = node.clone().expect("cards neither come nor go");
        let c = board
            .cards
            .iter_mut()
            .find(|c| c.node.session_id == node.session_id)
            .unwrap();
        c.node = node;
    }
    if let Some((_, to)) = change.archive {
        board.archive = to;
    }
}

/// The board with every list in id order, to compare two boards whatever
/// order things came back in.
fn sorted(mut b: BoardSnapshot) -> BoardSnapshot {
    fn by_key<T: Thing>(list: &mut [T]) {
        list.sort_by(|a, b| a.key().cmp(b.key()));
    }
    by_key(&mut b.shapes);
    by_key(&mut b.links);
    by_key(&mut b.notes);
    by_key(&mut b.views);
    by_key(&mut b.docs);
    by_key(&mut b.sections);
    by_key(&mut b.groups);
    by_key(&mut b.tickets);
    by_key(&mut b.tiles);
    by_key(&mut b.goals);
    by_key(&mut b.rails);
    by_key(&mut b.consultants);
    if let Some(actions) = b.project.actions.as_mut() {
        actions.sort_by(|a, b| a.id.cmp(&b.id));
    }
    b.cards.sort_by(|a, b| a.node.session_id.cmp(&b.node.session_id));
    b
}

/// The user's gesture `f`, as the window records it: the board before
/// and after, one step.
fn gesture(history: &mut BoardHistory, b: &mut BoardSnapshot, f: impl FnOnce(&mut BoardSnapshot)) {
    let before = b.clone();
    f(b);
    history.commit(None, Change::between(&before, b));
}

fn undo(history: &mut BoardHistory, b: &mut BoardSnapshot) {
    let step = history.undo(&b.ink).expect("something to undo");
    apply(b, &step.change.onto(b));
}

fn redo(history: &mut BoardHistory, b: &mut BoardSnapshot) {
    let step = history.redo(&b.ink).expect("something to redo");
    apply(b, &step.change.onto(b));
}

/// `f` is one step, which ⌘Z takes back to the board as it was and ⇧⌘Z
/// makes again.
fn round_trip(f: impl FnOnce(&mut BoardSnapshot)) {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    gesture(&mut history, &mut b, f);
    let done = b.clone();
    assert_ne!(
        sorted(done.clone()),
        sorted(start.clone()),
        "the gesture changed nothing"
    );
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start), "⌘Z");
    assert!(!history.can_undo());
    redo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(done), "⇧⌘Z");
    assert!(!history.can_redo());
}

fn note_mut<'a>(b: &'a mut BoardSnapshot, id: &str) -> &'a mut BoardNote {
    b.notes.iter_mut().find(|n| n.id == id).unwrap()
}

fn node_mut<'a>(b: &'a mut BoardSnapshot, id: &str) -> &'a mut BoardNode {
    &mut b.cards.iter_mut().find(|c| c.node.session_id == id).unwrap().node
}

// ---- ink, shapes and links (INKUI-021, SHAPE-040) -------------------------------------

#[test]
fn undoes_and_redoes_shapes_one_by_one() {
    let mut history = BoardHistory::default();
    let mut add = Change::default();
    add.shape(None, Some(shape("a", 0.0)));
    history.commit(None, add);
    let mut moved = Change::default();
    moved.shape(Some(shape("a", 0.0)), Some(shape("a", 50.0)));
    history.commit(None, moved);

    let back = history.undo(&[]).unwrap();
    assert_eq!(back.ink, None);
    assert_eq!(back.change.outcome().save_shapes, vec![shape("a", 0.0)]);
    let back = history.undo(&[]).unwrap();
    assert_eq!(back.change.outcome().remove_shapes, vec!["a".to_owned()]);
    assert!(history.undo(&[]).is_none());

    let again = history.redo(&[]).unwrap();
    assert_eq!(again.change.outcome().save_shapes, vec![shape("a", 0.0)]);
    let again = history.redo(&[]).unwrap();
    assert_eq!(again.change.outcome().save_shapes, vec![shape("a", 50.0)]);
    assert!(history.redo(&[]).is_none());
}

#[test]
fn takes_ink_back_as_whole_lists_beside_shapes() {
    let mut history = BoardHistory::default();
    let mut erased = Change::default();
    erased.shape(Some(shape("a", 0.0)), None);
    // The eraser took a stroke and a shape in one go.
    history.commit(Some(vec![pen("p")]), erased);
    let back = history.undo(&[]).unwrap();
    assert_eq!(back.ink, Some(vec![pen("p")]));
    assert_eq!(back.change.outcome().save_shapes, vec![shape("a", 0.0)]);
    let again = history.redo(&[pen("p")]).unwrap();
    assert_eq!(again.ink, Some(Vec::new()));
    assert_eq!(again.change.outcome().remove_shapes, vec!["a".to_owned()]);
}

/// SRV-184
#[test]
fn on_a_server_board_undo_leaves_what_others_drew() {
    let mut history = BoardHistory::default();
    // I draw `mine`.
    history.commit_ink(
        Some(vec![pen("a")]),
        Some(vec![pen("a"), pen("mine")]),
        Change::default(),
    );
    // Meanwhile someone draws `theirs`.
    let now = vec![pen("a"), pen("mine"), pen("theirs")];
    let back = history.undo(&now).unwrap();
    let (from, to) = back.ink_change.clone().unwrap();
    let undone = rebase_ink(&now, &from, &to);
    assert_eq!(undone, vec![pen("a"), pen("theirs")]);
    // And back again.
    let again = history.redo(&undone).unwrap();
    let (from, to) = again.ink_change.unwrap();
    assert_eq!(
        rebase_ink(&undone, &from, &to),
        vec![pen("a"), pen("theirs"), pen("mine")]
    );

    let moved = InkStroke {
        points: vec![9.0, 9.0],
        ..pen("a")
    };
    let (changed, gone) = ink_diff(&[pen("a"), pen("b")], &[moved.clone(), pen("c")]);
    assert_eq!(changed, vec![moved, pen("c")]);
    assert_eq!(gone, vec!["b".to_owned()]);
    // A local board's steps carry none.
    history.commit(Some(Vec::new()), Change::default());
    assert_eq!(history.undo(&[]).unwrap().ink_change, None);
}

#[test]
fn a_change_that_changed_nothing_is_not_kept() {
    let mut history = BoardHistory::default();
    let mut same = Change::default();
    same.shape(Some(shape("a", 0.0)), Some(shape("a", 0.0)));
    history.commit(None, same);
    assert!(!history.can_undo());
    // Nor one that put a thing back as it was.
    let mut there_and_back = Change::default();
    there_and_back
        .shape(Some(shape("a", 0.0)), Some(shape("a", 50.0)))
        .shape(Some(shape("a", 50.0)), Some(shape("a", 0.0)));
    history.commit(None, there_and_back);
    assert!(!history.can_undo());
}

// ---- each kind of thing (BOARD-191) ---------------------------------------------------

#[test]
fn board_191_notes_added_written_recoloured_moved_resized_and_deleted() {
    round_trip(|b| b.notes.push(note("n3", 600.0, "")));
    round_trip(|b| note_mut(b, "n1").text = "hello world".into());
    round_trip(|b| note_mut(b, "n1").color = nodus_domain::FolderColor::Pink);
    round_trip(|b| (note_mut(b, "n1").x, note_mut(b, "n1").y) = (90.0, 40.0));
    round_trip(|b| (note_mut(b, "n1").w, note_mut(b, "n1").h) = (Some(300.0), Some(260.0)));
    round_trip(|b| b.notes.retain(|n| n.id == "n2"));
}

#[test]
fn board_191_cards_moved_resized_archived_renamed_and_framed() {
    round_trip(|b| (node_mut(b, "s1").x, node_mut(b, "s1").y) = (120.0, 80.0));
    round_trip(|b| {
        let n = node_mut(b, "s1");
        (n.expanded, n.w, n.h) = (Some(true), Some(800.0), Some(500.0));
    });
    round_trip(|b| node_mut(b, "s1").title = Some("Search".into()));
    round_trip(|b| node_mut(b, "s1").section_id = Some("f1".into()));
    // Archived: it goes to the stack, out of its frame (BOARD-110); ⌘Z
    // restores it where it was (BOARD-194).
    let mut history = BoardHistory::default();
    let mut b = board();
    node_mut(&mut b, "s1").section_id = Some("f1".into());
    let start = b.clone();
    gesture(&mut history, &mut b, |b| {
        let n = node_mut(b, "s1");
        (n.x, n.y, n.archived, n.archived_at, n.section_id) = (-500.0, 0.0, true, Some(5.0), None);
    });
    undo(&mut history, &mut b);
    let n = &b.cards[0].node;
    assert_eq!(
        (n.x, n.y, n.archived, n.section_id.as_deref()),
        (0.0, 0.0, false, Some("f1"))
    );
    assert_eq!(sorted(b.clone()), sorted(start));
    redo(&mut history, &mut b);
    assert!(b.cards[0].node.archived);
}

#[test]
fn board_191_views_moved_resized_renamed_and_deleted() {
    round_trip(|b| b.views[0].x = 300.0);
    round_trip(|b| (b.views[0].w, b.views[0].h) = (Some(640.0), Some(480.0)));
    round_trip(|b| b.views[0].title = "Sales by week".into());
    // Deleted, with its brain's card: the view comes back (BOARD-194).
    round_trip(|b| b.views.clear());
}

#[test]
fn board_191_doc_cards_moved_resized_and_removed() {
    round_trip(|b| (b.docs[0].x, b.docs[0].y) = (500.0, 20.0));
    round_trip(|b| (b.docs[0].w, b.docs[0].h) = (Some(700.0), Some(600.0)));
    // Removed: it comes back with its comments.
    let mut history = BoardHistory::default();
    let mut b = board();
    gesture(&mut history, &mut b, |b| b.docs.clear());
    undo(&mut history, &mut b);
    assert_eq!(b.docs, vec![doc("d1", 0.0)]);
    assert_eq!(b.docs[0].comment_count(), 1);
}

#[test]
fn board_191_pictures_added_moved_resized_and_deleted() {
    let picture = || BoardShape {
        image: Some("p.png".into()),
        kind: ShapeKind::Image,
        ..shape("pic", 0.0)
    };
    round_trip(|b| b.shapes.push(picture()));
    let mut history = BoardHistory::default();
    let mut b = board();
    b.shapes.push(picture());
    let start = b.clone();
    gesture(&mut history, &mut b, |b| b.shapes[1].x = 200.0);
    gesture(&mut history, &mut b, |b| {
        (b.shapes[1].w, b.shapes[1].h) = (300.0, 200.0);
    });
    gesture(&mut history, &mut b, |b| b.shapes.retain(|s| s.id != "pic"));
    let done = b.clone();
    for _ in 0..3 {
        undo(&mut history, &mut b);
    }
    assert_eq!(sorted(b.clone()), sorted(start));
    for _ in 0..3 {
        redo(&mut history, &mut b);
    }
    assert_eq!(sorted(b), sorted(done));
}

#[test]
fn board_191_frames_made_renamed_resized_recoloured_and_removed() {
    round_trip(|b| b.sections.push(frame("f2", 900.0)));
    round_trip(|b| b.sections[0].name = "Search".into());
    round_trip(|b| (b.sections[0].w, b.sections[0].h) = (Some(800.0), Some(600.0)));
    round_trip(|b| b.sections[0].color = nodus_domain::FolderColor::Red);
    round_trip(|b| b.sections.clear());
}

#[test]
fn board_191_a_frame_moves_back_with_what_it_took_along() {
    round_trip(|b| {
        b.sections[0].x += 100.0;
        node_mut(b, "s1").x += 100.0;
        note_mut(b, "n1").x += 100.0;
        b.views[0].x += 100.0;
        b.shapes[0].x += 100.0;
        b.docs[0].x += 100.0;
    });
}

#[test]
fn board_191_groups_made_and_taken_apart() {
    round_trip(|b| b.groups.push(group("g1", &["s1", "n1"])));
    let mut history = BoardHistory::default();
    let mut b = board();
    b.groups.push(group("g1", &["s1", "n1"]));
    let start = b.clone();
    // ⌘G of a thing already grouped takes it from its group (GROUP-030),
    // which, left with one, goes.
    gesture(&mut history, &mut b, |b| {
        b.groups = vec![group("g2", &["n1", "v1"])];
    });
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start.clone()));
    // ⇧⌘G.
    gesture(&mut history, &mut b, |b| b.groups.clear());
    undo(&mut history, &mut b);
    assert_eq!(sorted(b), sorted(start));
}

#[test]
fn board_191_loose_tickets_tiles_goals_rails_consultants_and_the_archive_moved() {
    round_trip(|b| (b.tickets[0].x, b.tickets[0].y) = (Some(300.0), Some(950.0)));
    round_trip(|b| b.tiles[0].x = 300.0);
    round_trip(|b| b.goals[0].y = 300.0);
    round_trip(|b| (b.rails[0].x, b.rails[0].w) = (40.0, 800.0));
    round_trip(|b| b.rails[0].name = "Shipping".into());
    round_trip(|b| b.consultants[0].x = 300.0);
    round_trip(|b| b.archive.y = 200.0);
}

#[test]
fn board_191_what_isnt_a_step() {
    let mut b = board();
    let before = b.clone();
    // A session started, or one that left the board.
    b.cards.push(from(card("s3", 900.0)));
    b.cards.retain(|c| c.node.session_id != "s2");
    // A card expanded, or opened (this person's own, SRV-164).
    node_mut(&mut b, "s1").expanded = Some(true);
    // A view made, a doc put up, a doc opened.
    b.views.push(view("v2", 900.0));
    b.docs.push(doc("d2", 900.0));
    b.docs[0].expanded = Some(true);
    // A ticket onto a rail, or off one; a rail's ticket.
    b.tickets[0].rail = "r1".into();
    b.tickets[1].rail = String::new();
    b.tickets[1].x = Some(5.0);
    // A tile run, a goal checked in, a rail working.
    b.tiles[0].handled = Some(3.0);
    b.goals[0].check_ins = 2;
    b.rails[0].pace = 3;
    // The ink: the ink tools keep their own.
    b.ink.push(pen("p"));
    assert_eq!(Change::between(&before, &b), Change::default());
}

// ---- buttons (BTN-026) ---------------------------------------------------------------

#[test]
fn btn_026_a_deleted_button_comes_back_with_its_place_prompt_and_schedule() {
    let mut history = BoardHistory::default();
    let mut b = board();
    // It was moved, ran, and is glued to a note.
    gesture(&mut history, &mut b, |b| (b.tiles[0].x, b.tiles[0].y) = (640.0, 120.0));
    b.tiles[0].last = Some(from(
        json!({ "sessionId": "run", "at": 5, "doneAt": 9, "message": "3 PRs wait" }),
    ));
    b.groups = vec![group("g", &["n1", "tile"])];
    let start = b.clone();
    // ⌫ on the selected pill: one step, which the window makes as the core
    // does, the group going with the button.
    history.begin();
    let delete = Change::buttons_deleted(&b, &["tile".to_owned()]);
    assert_eq!(delete.buttons.len(), 1);
    assert_eq!(delete.groups, vec![(Some(group("g", &["n1", "tile"])), None)]);
    history.commit(None, delete.clone());
    history.end();
    apply(&mut b, &delete);
    assert!(b.tiles.is_empty() && b.project.actions.as_ref().is_none_or(Vec::is_empty));
    assert!(b.groups.is_empty());
    let gone = b.clone();
    // ⌘Z brings it back where it was, with its prompt, schedule and last
    // run, and into its group.
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start.clone()), "⌘Z");
    let back = Button::of(&b, "tile").expect("the button is back");
    assert_eq!((back.tile.x, back.tile.y), (640.0, 120.0));
    assert_eq!(back.action.prompt, "Sum up the open PRs");
    assert_eq!(back.action.schedule, action("tile").schedule);
    assert_eq!(back.tile.last, start.tiles[0].last);
    // ⇧⌘Z deletes it again; ⌘Z again, and then its move back too.
    redo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(gone));
    undo(&mut history, &mut b);
    undo(&mut history, &mut b);
    assert_eq!((b.tiles[0].x, b.tiles[0].y), (0.0, 0.0));
    // What `actions:save` is sent to bring it back: the action, with its
    // place as `tile`.
    let raw = back.raw();
    assert_eq!(raw["prompt"], "Sum up the open PRs");
    assert_eq!(raw["tile"]["x"], 640.0);
    assert_eq!(raw["tile"]["last"]["message"], "3 PRs wait");
}

#[test]
fn btn_026_btn_033_a_new_button_goes_again_with_undo() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    let new = Button {
        action: action("new"),
        tile: tile("new", 900.0),
    };
    let mut made = Change::default();
    made.button(None, Some(new.clone()));
    history.commit(None, made.clone());
    apply(&mut b, &made);
    let done = b.clone();
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start), "⌘Z takes it away");
    redo(&mut history, &mut b);
    assert_eq!(sorted(b), sorted(done), "⇧⌘Z brings it back");
    // A snapshot of the board doesn't make a button's step: it's committed
    // as it's made or deleted.
    let mut after = board();
    after.project.actions = None;
    after.tiles.clear();
    assert!(Change::between(&board(), &after).buttons.is_empty());
}

// ---- one gesture, one step (BOARD-192, BOARD-195) -------------------------------------

#[test]
fn board_192_a_drag_of_several_things_is_one_step() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    gesture(&mut history, &mut b, |b| {
        node_mut(b, "s1").x = 50.0;
        node_mut(b, "s2").x = 450.0;
        note_mut(b, "n1").x = 50.0;
        b.views[0].x = 50.0;
        b.shapes[0].x = 50.0;
        b.docs[0].x = 50.0;
        b.tickets[0].x = Some(50.0);
        b.tiles[0].x = 50.0;
        b.rails[0].x = 50.0;
        // FRAME-016: the frame it was let go in grows round it.
        b.sections[0].w = Some(600.0);
    });
    let done = b.clone();
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start));
    assert!(!history.can_undo());
    redo(&mut history, &mut b);
    assert_eq!(sorted(b), sorted(done));
}

#[test]
fn board_195_a_batch_is_one_step() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    history.begin();
    gesture(&mut history, &mut b, |b| note_mut(b, "n1").x = 200.0);
    // The shapes keep their own changes, which join the batch too.
    let mut moved = Change::default();
    moved.shape(Some(b.shapes[0].clone()), Some(shape("a", 70.0)));
    b.shapes[0].x = 70.0;
    history.commit(None, moved);
    // Batches nest: the outermost makes the step.
    history.begin();
    gesture(&mut history, &mut b, |b| note_mut(b, "n1").text = "moved".into());
    gesture(&mut history, &mut b, |b| b.views.clear());
    history.end();
    assert!(history.in_batch());
    assert!(!history.can_undo(), "not in the history until it ends");
    history.end();
    assert!(!history.in_batch());
    let done = b.clone();
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start));
    assert!(!history.can_undo());
    redo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(done));
    // A batch that changed nothing leaves no step, and an end with none
    // open does nothing.
    history.begin();
    history.end();
    history.end();
    assert!(history.can_undo());
    undo(&mut history, &mut b);
    assert!(!history.can_undo());
}

#[test]
fn board_195_a_batch_keeps_the_size_limit_and_clears_the_redo_list() {
    let mut history = BoardHistory::default();
    let mut b = board();
    for i in 0..HISTORY + 5 {
        gesture(&mut history, &mut b, |b| note_mut(b, "n1").x = i as f64 + 1.0);
    }
    assert_eq!(history.past.len(), HISTORY);
    undo(&mut history, &mut b);
    assert!(history.can_redo());
    history.begin();
    gesture(&mut history, &mut b, |b| note_mut(b, "n2").x = 7.0);
    assert!(history.can_redo(), "not until the batch ends");
    history.end();
    assert!(!history.can_redo());
    assert_eq!(history.past.len(), HISTORY);
}

// ---- what others changed meanwhile stays (BOARD-193) ----------------------------------

#[test]
fn board_193_what_a_session_changed_meanwhile_is_left_alone() {
    let mut history = BoardHistory::default();
    let mut b = board();
    // I move a note and a card, and recolour a frame.
    gesture(&mut history, &mut b, |b| {
        note_mut(b, "n1").x = 200.0;
        node_mut(b, "s1").x = 200.0;
        b.sections[0].color = nodus_domain::FolderColor::Red;
    });
    // Meanwhile a session writes in the note, moves the other note,
    // renames the frame, archives a card it was told to, and deletes the
    // view (the board loads again with it all).
    note_mut(&mut b, "n1").text = "from Claude".into();
    note_mut(&mut b, "n2").x = 999.0;
    b.sections[0].name = "Named".into();
    node_mut(&mut b, "s2").archived = true;
    b.views.clear();
    undo(&mut history, &mut b);
    let n1 = b.notes.iter().find(|n| n.id == "n1").unwrap();
    assert_eq!((n1.x, n1.text.as_str()), (0.0, "from Claude"));
    assert_eq!(b.notes.iter().find(|n| n.id == "n2").unwrap().x, 999.0);
    assert_eq!(b.cards[0].node.x, 0.0);
    assert!(b.cards[1].node.archived);
    assert_eq!(b.sections[0].color, nodus_domain::FolderColor::Blue);
    assert_eq!(b.sections[0].name, "Named");
    assert!(b.views.is_empty());
    redo(&mut history, &mut b);
    let n1 = b.notes.iter().find(|n| n.id == "n1").unwrap();
    assert_eq!((n1.x, n1.text.as_str()), (200.0, "from Claude"));
    assert_eq!(b.sections[0].color, nodus_domain::FolderColor::Red);
    assert_eq!(b.sections[0].name, "Named");
}

#[test]
fn board_193_a_thing_gone_meanwhile_stays_gone() {
    let mut history = BoardHistory::default();
    let mut b = board();
    gesture(&mut history, &mut b, |b| note_mut(b, "n1").x = 200.0);
    // Someone else on the server board deletes it.
    b.notes.retain(|n| n.id != "n1");
    let step = history.undo(&b.ink).unwrap();
    assert!(step.change.onto(&b).is_empty());
    // A thing taken off comes back as it was, though.
    let mut history = BoardHistory::default();
    let mut b = board();
    gesture(&mut history, &mut b, |b| b.notes.retain(|n| n.id != "n1"));
    undo(&mut history, &mut b);
    assert_eq!(b.notes.iter().find(|n| n.id == "n1"), Some(&note("n1", 0.0, "hello")));
}

#[test]
fn board_193_rebase_changes_only_what_changed() {
    let mut now = note("n", 5.0, "theirs");
    now.color = nodus_domain::FolderColor::Pink;
    let from = note("n", 0.0, "");
    let to = BoardNote {
        w: Some(300.0),
        ..note("n", 0.0, "")
    };
    let out = rebase(&now, &from, &to);
    assert_eq!((out.x, out.text.as_str(), out.w), (5.0, "theirs", Some(300.0)));
    assert_eq!(out.color, nodus_domain::FolderColor::Pink);
    // A field the change took away goes.
    let back = rebase(&out, &to, &from);
    assert_eq!(back.w, None);
    assert_eq!(back.text, "theirs");
}

/// BOARD-192
#[test]
fn board_192_what_is_written_in_a_thing_while_it_is_written_in_is_one_step() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    let write = |history: &mut BoardHistory, b: &mut BoardSnapshot, f: &dyn Fn(&mut BoardSnapshot)| {
        let before = b.clone();
        f(b);
        history.commit_to("n3", Change::between(&before, b));
    };
    // A note peeled, then written in, saved as it's typed.
    write(&mut history, &mut b, &|b| b.notes.push(note("n3", 600.0, "")));
    write(&mut history, &mut b, &|b| note_mut(b, "n3").text = "Bu".into());
    write(&mut history, &mut b, &|b| note_mut(b, "n3").text = "Buy milk".into());
    history.seal();
    let written = b.clone();
    // Writing in it again later is another step.
    write(&mut history, &mut b, &|b| {
        note_mut(b, "n3").text = "Buy oat milk".into();
    });
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(written.clone()));
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start.clone()));
    assert!(!history.can_undo());
    // Something else in between ends it too.
    let mut history = BoardHistory::default();
    let mut b = board();
    write(&mut history, &mut b, &|b| b.notes.push(note("n3", 600.0, "")));
    gesture(&mut history, &mut b, |b| note_mut(b, "n1").x = 50.0);
    write(&mut history, &mut b, &|b| note_mut(b, "n3").text = "Hi".into());
    assert_eq!(history.past.len(), 3);
    // In a batch, the writes join it, and those after it ends join its step.
    let mut history = BoardHistory::default();
    let mut b = board();
    history.begin();
    gesture(&mut history, &mut b, |b| b.sections.push(frame("f2", 900.0)));
    let before = b.clone();
    b.sections[1].name = "N".into();
    history.commit_to("f2", Change::between(&before, &b));
    history.end();
    let before = b.clone();
    b.sections[1].name = "Name".into();
    history.commit_to("f2", Change::between(&before, &b));
    assert_eq!(history.past.len(), 1);
    undo(&mut history, &mut b);
    assert_eq!(sorted(b), sorted(board()));
}

// ---- a session's board tools (BOARD-196, BOARD-197) -----------------------------------

/// What a session's board tool changed, as the window takes it in: the
/// board before and after, into the session's turn.
fn tool(history: &mut BoardHistory, session: &str, b: &mut BoardSnapshot, f: impl FnOnce(&mut BoardSnapshot)) {
    let before = b.clone();
    f(b);
    history.commit_turn(session, Change::between(&before, b));
}

#[test]
fn board_196_a_tools_change_is_read_off_the_stored_board_and_goes_as_json() {
    let mut before = BoardState::default();
    before.notes.insert("n1".into(), note("n1", 0.0, "hello"));
    before.notes.insert("n2".into(), note("n2", 300.0, ""));
    before.shapes.insert("a".into(), shape("a", 0.0));
    before.views.insert("v1".into(), view("v1", 0.0));
    before.nodes.insert("s1".into(), from(card("s1", 0.0)));
    let mut after = before.clone();
    after.notes.get_mut("n1").unwrap().x = 500.0;
    after.notes.get_mut("n2").unwrap().color = nodus_domain::FolderColor::Green;
    after.shapes.get_mut("a").unwrap().color = InkColor::Green;
    after.views.shift_remove("v1");
    after.nodes.get_mut("s1").unwrap().archived = true;
    // A card coming or going isn't kept, as a view's brain going with it.
    after.nodes.insert("brain".into(), from(card("brain", 0.0)));
    let change = Change::between_states(&before, &after);
    assert_eq!(change.notes.len(), 2);
    assert_eq!(change.shapes.len(), 1);
    assert_eq!(change.views, vec![(Some(view("v1", 0.0)), None)]);
    assert_eq!(change.cards.len(), 1);
    let mut touched = change.touched();
    touched.sort();
    assert_eq!(touched, ["a", "n1", "n2", "s1"]);
    // ev:board-tool-change carries it as JSON, and it comes back the same.
    let json = serde_json::to_value(&change).unwrap();
    assert_eq!(serde_json::from_value::<Change>(json).unwrap(), change);
    assert_eq!(serde_json::from_value::<Change>(json!({})).unwrap(), Change::default());
}

#[test]
fn board_197_a_turns_changes_are_one_step_whatever_the_user_did_meanwhile() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    gesture(&mut history, &mut b, |b| note_mut(b, "n1").text = "mine".into());
    let mine = b.clone();
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n2").x = 900.0);
    gesture(&mut history, &mut b, |b| node_mut(b, "s2").x = 50.0);
    tool(&mut history, "s1", &mut b, |b| {
        note_mut(b, "n2").color = nodus_domain::FolderColor::Green;
        b.shapes[0].color = InkColor::Green;
    });
    // Another session's turn is its own step.
    tool(&mut history, "s2", &mut b, |b| b.shapes[0].x = 77.0);
    assert_eq!(history.past.len(), 4);
    // ⌘Z: s2's, then the user's card move, then all of s1's turn at once.
    undo(&mut history, &mut b);
    assert_eq!(b.shapes[0].x, 0.0);
    assert_eq!(b.shapes[0].color, InkColor::Green);
    undo(&mut history, &mut b);
    assert_eq!(node_mut(&mut b, "s2").x, 400.0);
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(mine));
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start));
    assert!(!history.can_undo());
}

#[test]
fn board_197_a_turn_ends_and_what_is_taken_back_isnt_joined() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 100.0);
    history.end_turn("s1");
    let first = b.clone();
    // The next turn is a new step.
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 200.0);
    assert_eq!(history.past.len(), 2);
    // Taken back while the turn goes on, its later changes are a new step.
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(first.clone()));
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n2").x = 50.0);
    assert_eq!(history.past.len(), 2);
    assert!(!history.can_redo(), "a new step clears the redo list");
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(first));
    undo(&mut history, &mut b);
    assert_eq!(sorted(b.clone()), sorted(start));
    // A turn's changes never join a batch the user has open.
    let mut history = BoardHistory::default();
    let mut b = board();
    history.begin();
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 100.0);
    assert!(history.can_undo());
    history.end();
    assert_eq!(history.past.len(), 1);
    // One that puts things back as they were leaves nothing to take back.
    let mut history = BoardHistory::default();
    let mut b = board();
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 100.0);
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 0.0);
    assert!(!history.can_undo());
    // A cleared history forgets the turns going on.
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 100.0);
    history.clear();
    tool(&mut history, "s1", &mut b, |b| note_mut(b, "n1").x = 300.0);
    assert_eq!(history.past.len(), 1);
}

#[test]
fn ask_088_an_asks_turn_is_taken_back_wherever_it_is_in_the_history() {
    let mut history = BoardHistory::default();
    let mut b = board();
    let start = b.clone();
    tool(&mut history, "ask", &mut b, |b| {
        note_mut(b, "n1").x = 500.0;
        note_mut(b, "n1").color = nodus_domain::FolderColor::Green;
    });
    let mark = history.turn_of("ask").expect("its turn changed something");
    history.end_turn("ask");
    assert_eq!(history.turn_of("ask"), None);
    assert_eq!(history.turn_change(mark).map(|c| c.notes.len()), Some(1));
    // The user moves a card meanwhile: their step stays.
    gesture(&mut history, &mut b, |b| node_mut(b, "s2").x = 50.0);
    let version = history.version();
    let step = history.take_back(mark).expect("a step to take back");
    assert!(history.version() > version, "an ask's pill goes then (ASK-087)");
    let back = step.change.onto(&b);
    apply(&mut b, &back);
    assert_eq!(
        note_mut(&mut b, "n1").clone(),
        note_mut(&mut start.clone(), "n1").clone()
    );
    assert_eq!(node_mut(&mut b, "s2").x, 50.0);
    assert_eq!(history.turn_change(mark), None);
    assert_eq!(history.past.len(), 1, "the user's step is left");
    assert!(history.take_back(mark).is_none(), "once");
    // ⌘Z took it back already: nothing to take back, and ⇧⌘Z can't make
    // it again.
    tool(&mut history, "ask2", &mut b, |b| note_mut(b, "n2").x = 900.0);
    let mark = history.turn_of("ask2").expect("its turn changed something");
    undo(&mut history, &mut b);
    assert!(history.take_back(mark).is_none());
    assert!(!history.can_redo());
    // Taken back while its turn goes on, its later changes make a new step.
    tool(&mut history, "ask3", &mut b, |b| note_mut(b, "n2").x = 10.0);
    let mark = history.turn_of("ask3").expect("its turn changed something");
    let step = history.take_back(mark).expect("a step to take back");
    let back = step.change.onto(&b);
    apply(&mut b, &back);
    tool(&mut history, "ask3", &mut b, |b| note_mut(b, "n2").x = 20.0);
    assert_ne!(history.turn_of("ask3"), Some(mark));
    assert_eq!(history.past.len(), 2);
}

#[test]
fn ask_085_rails_a_tool_moved_are_in_its_change() {
    let mut before = BoardState::default();
    before.rails.insert("r1".into(), rail("r1", 0.0));
    let mut after = before.clone();
    after.rails.get_mut("r1").unwrap().x = 400.0;
    let change = Change::between_states(&before, &after);
    assert_eq!(change.rails.len(), 1);
    assert_eq!(change.touched(), ["r1"]);
}
