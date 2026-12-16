//! What the drawing tools do on a board, added after 0.9.4: `list_board`
//! shows what's on it and where, and the links touching the session's card;
//! `draw_on_board` puts up shapes and the links between things;
//! `update_drawing` changes shapes and links and moves cards, notes and
//! views; `erase_from_board` takes shapes and links away (TOOL-101 to
//! TOOL-110). Since 1.0.17 a session also puts up pictures and draws ink:
//! circles, underlines, arrows, boxes, words and free strokes (TOOL-112,
//! TOOL-113), and list_board lists the ink. After 1.0.37 shapes come in
//! more kinds and styles, and links run curved, at right angles or
//! straight, with heads at either end and several labels (TOOL-115).
//!
//! The functions work on a board in hand, and check everything they're given
//! before they change anything, so a call that fails leaves the board as it
//! was. The handlers hold the store (`Store::update`) and tell the window.

use std::collections::HashMap;

use nodus_board::cards::SessionListItem;
use nodus_board::geometry::{Point, Size, note_size, view_size};
use nodus_board::ink::{INK_MAX_POINTS, INK_MAX_STROKES, INK_MAX_TEXT, add_ink, clean_ink, remove_ink};
use nodus_board::ink_draw::{fallback_width, r1, stroke_box};
use nodus_board::pictures::fitted;
use nodus_board::shapes::{
    LINK_MAX_LABEL, LINK_MAX_LABELS, MAX_LINKS, MAX_SHAPES, SHAPE_MAX, SHAPE_MIN, clean_link, clean_shape, drawn_size,
    holds, item_rect, new_id, place_drawing, remove_links, remove_shapes, save_links, save_shapes,
};
use nodus_domain::{
    BoardLink, BoardShape, CreatedBy, DocFace, INK_BY, InkColor, InkKind, InkStroke, LinkEnd, LinkHead, LinkLabel,
    LinkRoute, LinkStyle, ProjectAction, Rect, ShapeEdge, ShapeFill, ShapeKind, ShapeStyle, TextSize, js,
};
use nodus_store::BoardState;
use serde_json::{Map, Value, json};

/// The kinds a session can draw: all of them, a picture from a file
/// (TOOL-112), and after 1.0.37 a database, an input/output and a hexagon
/// (TOOL-115).
pub(crate) const DRAWN_KINDS: [ShapeKind; 8] = [
    ShapeKind::Rect,
    ShapeKind::Ellipse,
    ShapeKind::Diamond,
    ShapeKind::Cylinder,
    ShapeKind::Parallelogram,
    ShapeKind::Hexagon,
    ShapeKind::Text,
    ShapeKind::Image,
];

/// The ink marks a session draws (TOOL-113): a free stroke, an arrow, a
/// box, words, and a circle around or a line under things.
pub(crate) const MARKS: [&str; 6] = ["pen", "arrow", "rect", "text", "circle", "underline"];

/// What a link's end names to mean the calling session's own card.
const SELF: &str = "self";
/// Space between the shapes laid out in a row, with room for an arrow.
const ROW_GAP: f64 = 64.0;
/// How much of a note's text list_board shows.
const NOTE_PREVIEW: usize = 200;
/// How much of a note's first line names it in a link.
const NAME_CHARS: usize = 60;

const KINDS: &str = "rect, ellipse, diamond, cylinder, parallelogram, hexagon, text or image";
/// How many ink strokes list_board lists, the newest.
const INK_LISTED: usize = 300;
/// How far a mark keeps from what it goes around or under.
const MARK_GAP: f64 = 14.0;
const COLORS: &str = "graphite, red, orange, green, blue or purple";

// ---------------------------------------------------------------------------
// Reading what Claude sent

/// A list argument: none when it's left out (or null), an error when it
/// isn't a list.
fn list<'a>(args: &'a Value, key: &str) -> Result<&'a [Value], String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(format!("{key} must be a list")),
    }
}

pub(crate) fn number(item: &Value, key: &str, at: &str) -> Result<Option<f64>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{at}: {key} must be a number")),
    }
}

pub(crate) fn string<'a>(item: &'a Value, key: &str, at: &str) -> Result<Option<&'a str>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(format!("{at}: {key} must be a string")),
    }
}

fn color(item: &Value, at: &str) -> Result<Option<InkColor>, String> {
    match string(item, "color", at)? {
        None => Ok(None),
        Some(name) => InkColor::parse(name)
            .map(Some)
            .ok_or_else(|| format!("{at}: color must be {COLORS}")),
    }
}

pub(crate) fn object<'a>(item: &'a Value, at: &str) -> Result<&'a Map<String, Value>, String> {
    item.as_object().ok_or_else(|| format!("{at} must be an object"))
}

pub(crate) fn flag(item: &Value, key: &str, at: &str) -> Result<Option<bool>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(format!("{at}: {key} must be true or false")),
    }
}

/// `a, b or c`.
pub(crate) fn either(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        Some((last, _)) => (*last).to_owned(),
        None => String::new(),
    }
}

/// One of a set of values, by its name: none when it's left out, an error
/// naming them all when it's another.
fn choice<T: Copy>(
    item: &Value,
    key: &str,
    at: &str,
    all: &[T],
    name: fn(T) -> &'static str,
) -> Result<Option<T>, String> {
    let Some(given) = string(item, key, at)? else {
        return Ok(None);
    };
    all.iter()
        .copied()
        .find(|v| name(*v) == given)
        .map(Some)
        .ok_or_else(|| {
            let names: Vec<&str> = all.iter().map(|v| name(*v)).collect();
            format!("{at}: {key} must be {}", either(&names))
        })
}

/// The kinds drawn as an outline with words in it, for errors.
fn body_kinds() -> String {
    let names: Vec<&str> = ShapeKind::BODIES.iter().map(|k| k.as_str()).collect();
    either(&names)
}

/// A shape's fill, edge and words as given (TOOL-115), each none when it's
/// left out, checked against what a shape of `kind` has: words on their own
/// have no fill or edge, and a picture none of them.
pub(crate) fn shape_style(item: &Value, kind: ShapeKind, at: &str) -> Result<ShapeStyle, String> {
    let style = ShapeStyle {
        fill: choice(item, "fill", at, ShapeFill::ALL, ShapeFill::as_str)?,
        edge: choice(item, "edge", at, ShapeEdge::ALL, ShapeEdge::as_str)?,
        text_size: choice(item, "text_size", at, TextSize::ALL, TextSize::as_str)?,
        bold: flag(item, "bold", at)?,
    };
    let given = [
        ("fill", style.fill.is_some()),
        ("edge", style.edge.is_some()),
        ("text_size", style.text_size.is_some()),
        ("bold", style.bold.is_some()),
    ];
    let (what, keys) = match kind {
        ShapeKind::Image => ("a picture", &given[..]),
        ShapeKind::Text => ("a text shape", &given[..2]),
        _ => return Ok(style),
    };
    match keys.iter().find(|(_, given)| *given) {
        Some((key, _)) => Err(format!("{at}: {what} takes no {key}")),
        None => Ok(style),
    }
}

/// A link's route, heads and line as given (TOOL-115), set on `style`
/// where given; whether any was.
fn link_look(item: &Value, at: &str, style: &mut LinkStyle) -> Result<bool, String> {
    let route = choice(item, "route", at, LinkRoute::ALL, LinkRoute::as_str)?;
    let start = choice(item, "start", at, LinkHead::ALL, LinkHead::as_str)?;
    let end = choice(item, "end", at, LinkHead::ALL, LinkHead::as_str)?;
    let dashed = flag(item, "dashed", at)?;
    style.route = route.or(style.route);
    style.start_head = start.or(style.start_head);
    style.end_head = end.or(style.end_head);
    style.dashed = dashed.unwrap_or(style.dashed);
    Ok(route.is_some() || start.is_some() || end.is_some() || dashed.is_some())
}

/// A link's labels as given (TOOL-115): `label` first, then `labels`, each
/// `{text, at?}` with `at` 0–1 of the way along it from its start; those
/// without `at` are spread evenly along it. None when neither is given.
fn link_labels(item: &Value, at: &str) -> Result<Option<Vec<LinkLabel>>, String> {
    let label = string(item, "label", at)?;
    let more = match item.get("labels") {
        None | Some(Value::Null) => None,
        Some(Value::Array(labels)) => Some(labels),
        Some(_) => return Err(format!("{at}: labels must be a list of {{\"text\": …, \"at\": …}}")),
    };
    if label.is_none() && more.is_none() {
        return Ok(None);
    }
    let mut labels: Vec<(String, Option<f64>)> = Vec::new();
    if let Some(text) = label.map(js::trim).filter(|t| !t.is_empty()) {
        labels.push((text.to_owned(), None));
    }
    for (j, label) in more.into_iter().flatten().enumerate() {
        let at = format!("{at}: labels[{j}]");
        object(label, &at)?;
        let text = string(label, "text", &at)?.map(js::trim).unwrap_or_default();
        if text.is_empty() {
            return Err(format!("{at} needs some text"));
        }
        let along = number(label, "at", &at)?;
        if along.is_some_and(|a| !(0.0..=1.0).contains(&a)) {
            return Err(format!("{at}: at must be between 0 and 1"));
        }
        labels.push((text.to_owned(), along));
    }
    if labels.len() > LINK_MAX_LABELS {
        return Err(format!("{at}: a link holds at most {LINK_MAX_LABELS} labels"));
    }
    let count = labels.len() as f64;
    Ok(Some(
        labels
            .into_iter()
            .enumerate()
            .map(|(i, (text, along))| LinkLabel {
                text,
                at: along.unwrap_or((i as f64 + 1.0) / (count + 1.0)),
            })
            .collect(),
    ))
}

/// A shape's side, kept within what the board keeps.
pub(crate) fn side(n: f64) -> f64 {
    js::round(n.clamp(SHAPE_MIN, SHAPE_MAX))
}

/// The words a shape of `kind` holds, checked: words on their own need some.
fn shape_text(kind: ShapeKind, text: &str, at: &str) -> Result<String, String> {
    let blank = js::trim(text).is_empty();
    match kind {
        ShapeKind::Text if blank => Err(format!("{at}: a text shape needs some text")),
        ShapeKind::Image if !text.is_empty() => Err(format!("{at}: a picture has no text")),
        _ => Ok(text.to_owned()),
    }
}

/// `{x, y, w, h}`, rounded, for Claude to read.
pub(crate) fn put_box(item: &mut Value, rect: Rect) {
    item["x"] = json!(js::round(rect.x));
    item["y"] = json!(js::round(rect.y));
    item["w"] = json!(js::round(rect.w));
    item["h"] = json!(js::round(rect.h));
}

fn sized(x: f64, y: f64, size: Size) -> Rect {
    Rect {
        x,
        y,
        w: size.w,
        h: size.h,
    }
}

/// Oldest first; stable, as Array.prototype.sort is.
fn oldest_first<T>(items: &mut [&T], created_at: impl Fn(&T) -> f64) {
    items.sort_by(|a, b| {
        created_at(a)
            .partial_cmp(&created_at(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

fn center(rect: Rect) -> Point {
    Point {
        x: rect.x + rect.w / 2.0,
        y: rect.y + rect.h / 2.0,
    }
}

/// A link's end on something drawn on the board, at its middle for now.
pub(crate) fn end_on(id: &str, rect: Rect) -> LinkEnd {
    let Point { x, y } = center(rect);
    LinkEnd {
        node: Some(id.to_owned()),
        x,
        y,
    }
}

/// What a link's end names on the board: `"self"` for the calling session's
/// card, or the id of a card, note, view or shape that's drawn there.
pub(crate) fn board_end(board: &BoardState, self_id: &str, name: &str, at: &str) -> Result<(String, Rect), String> {
    let id = if name == SELF { self_id } else { name };
    if let Some(rect) = item_rect(board, id) {
        return Ok((id.to_owned(), rect));
    }
    if name == SELF {
        return Err(format!("{at}: this session has no card on the board to link"));
    }
    if holds(board, id) {
        return Err(format!(
            "{at}: “{id}” isn’t drawn on the board right now (an archived card, an action run or a note stuck to a card can’t be linked)"
        ));
    }
    Err(format!(
        "{at}: “{id}” isn’t a key from shapes or the id of anything on this board; list_board lists what’s there"
    ))
}

// ---------------------------------------------------------------------------
// list_board

/// What names the things on the board that aren't named in it: the cards'
/// titles as list_sessions has them, and the docs' titles, read from their
/// files (DOC-011).
struct Names<'a> {
    cards: HashMap<&'a str, &'a SessionListItem>,
    docs: &'a HashMap<String, DocFace>,
}

impl Names<'_> {
    /// A doc's title, or its file's name before its file is read.
    fn doc_title(&self, id: &str, path: &str) -> String {
        self.docs
            .get(id)
            .map_or_else(|| nodus_domain::file_stem(path), |face| face.title.clone())
    }

    /// A doc's role, from its file or else its path (DOC-010).
    fn doc_role(&self, id: &str, path: &str) -> nodus_domain::DocRole {
        self.docs
            .get(id)
            .map_or_else(|| nodus_domain::doc::role(path, ""), |face| face.role)
    }
}

/// Calls a thing on the board by what it is and what it says: a card by its
/// title, a note by its first line, a view or a doc by its title, a shape by
/// its words.
fn name_of(board: &BoardState, id: &str, names: &Names<'_>) -> (&'static str, String) {
    if board.nodes.contains_key(id) {
        let title = names.cards.get(id).map_or("New session", |c| c.title.as_str());
        return ("card", title.to_owned());
    }
    if let Some(note) = board.notes.get(id) {
        let first = note
            .text
            .lines()
            .map(js::trim)
            .find(|l| !l.is_empty())
            .unwrap_or_default();
        return ("note", clip(first, NAME_CHARS));
    }
    if let Some(view) = board.views.get(id) {
        let title = if view.title.is_empty() {
            "A view"
        } else {
            view.title.as_str()
        };
        return ("view", title.to_owned());
    }
    if let Some(rail) = board.rails.get(id) {
        return ("rail", rail.name.clone());
    }
    // DOC-134
    if let Some(doc) = board.docs.get(id) {
        return ("doc", names.doc_title(id, &doc.path));
    }
    let shape = board.shapes.get(id);
    let words = shape.map(|s| js::trim(&s.text)).filter(|t| !t.is_empty());
    match (shape, words) {
        (_, Some(words)) => ("shape", clip(words, NAME_CHARS)),
        (Some(s), None) => ("shape", s.kind.as_str().to_owned()),
        (None, None) => ("shape", String::new()),
    }
}

/// `text`, cut to `max` UTF-16 units with an ellipsis when it's longer.
fn clip(text: &str, max: usize) -> String {
    if js::utf16_len(text) <= max {
        return text.to_owned();
    }
    format!("{}…", js::trim_end(&js::slice_utf16(text, 0, max)))
}

fn describe_end(board: &BoardState, end: &LinkEnd, names: &Names<'_>) -> Value {
    match end.node.as_deref() {
        Some(id) => {
            let (kind, name) = name_of(board, id, names);
            json!({ "id": id, "kind": kind, "name": name })
        }
        None => json!({ "x": js::round(end.x), "y": js::round(end.y) }),
    }
}

/// One line on a link to or from the calling session's card: `→ card “Fix
/// cart rounding” (label: blocks)` for one it starts, `←` for one it ends.
fn link_line(board: &BoardState, link: &BoardLink, self_id: &str, names: &Names<'_>) -> String {
    let (arrow, other) = if link.from.node.as_deref() == Some(self_id) {
        ("→", &link.to)
    } else {
        ("←", &link.from)
    };
    let what = match other.node.as_deref() {
        Some(id) => {
            let (kind, name) = name_of(board, id, names);
            format!("{kind} “{name}”")
        }
        None => format!("a loose end at ({}, {})", js::round(other.x), js::round(other.y)),
    };
    match link.labels().first() {
        Some(first) => format!("{arrow} {what} (label: {})", first.text),
        None => format!("{arrow} {what}"),
    }
}

/// Whether a link is drawn: each end loose, or on something drawn on the board.
fn drawn(board: &BoardState, link: &BoardLink) -> bool {
    [&link.from, &link.to]
        .iter()
        .all(|end| end.node.as_deref().is_none_or(|id| item_rect(board, id).is_some()))
}

/// Everything drawn on the board, with each thing's box, and what the
/// calling session's card is linked to and from, in words (TOOL-102).
/// `cards` are the board's active cards as `list_sessions` would list them,
/// `docs` what the docs' files say, by doc id (DOC-134), and `actions` the
/// project's buttons (31 BTN-050).
pub(crate) fn list_board(
    board: &BoardState,
    self_id: &str,
    cards: &[SessionListItem],
    docs: &HashMap<String, DocFace>,
    actions: &[ProjectAction],
) -> Value {
    let names = Names {
        cards: cards.iter().map(|c| (c.id.as_str(), c)).collect(),
        docs,
    };
    let card_items: Vec<Value> = cards
        .iter()
        .filter_map(|c| {
            let rect = item_rect(board, &c.id)?;
            let mut item = json!({ "id": c.id, "title": c.title, "status": c.status });
            put_box(&mut item, rect);
            if c.id == self_id {
                item["this_session"] = Value::Bool(true);
            }
            Some(item)
        })
        .collect();

    let mut notes: Vec<_> = board
        .notes
        .values()
        .filter(|n| item_rect(board, &n.id).is_some())
        .collect();
    oldest_first(&mut notes, |n| n.created_at);
    let note_items: Vec<Value> = notes
        .into_iter()
        .map(|n| {
            let mut item = json!({ "id": n.id, "text": clip(&n.text, NOTE_PREVIEW), "color": n.color });
            put_box(&mut item, sized(n.x, n.y, note_size(n)));
            item
        })
        .collect();

    let mut views: Vec<_> = board.views.values().collect();
    oldest_first(&mut views, |v| v.created_at);
    let view_items: Vec<Value> = views
        .into_iter()
        .map(|v| {
            let mut item = json!({ "id": v.id, "title": v.title });
            put_box(&mut item, sized(v.x, v.y, view_size(v)));
            // VIEW-172: how many tickets it holds, when it holds any.
            let holds = nodus_board::rails::held::holds(board, &v.id);
            if holds > 0 {
                item["tickets"] = json!(holds);
            }
            item
        })
        .collect();

    let shape_items: Vec<Value> = board
        .shapes
        .values()
        .map(|s| {
            let mut item = json!({ "id": s.id, "kind": s.kind });
            if !s.text.is_empty() {
                item["text"] = json!(s.text);
            }
            item["color"] = json!(s.color);
            // TOOL-115: how it looks, where that isn't the usual.
            let style = s.style.normalized();
            if let Some(fill) = style.fill {
                item["fill"] = json!(fill);
            }
            if let Some(edge) = style.edge {
                item["edge"] = json!(edge);
            }
            if let Some(size) = style.text_size {
                item["text_size"] = json!(size);
            }
            if let Some(bold) = style.bold {
                item["bold"] = json!(bold);
            }
            put_box(&mut item, s.rect());
            if s.by.as_deref() == Some(self_id) {
                item["yours"] = Value::Bool(true);
            }
            item
        })
        .collect();

    let links: Vec<&BoardLink> = board.links.values().filter(|l| drawn(board, l)).collect();
    let link_items: Vec<Value> = links
        .iter()
        .map(|l| {
            let mut item = json!({
                "id": l.id,
                "from": describe_end(board, &l.from, &names),
                "to": describe_end(board, &l.to, &names),
            });
            // TOOL-115: the first label, and all of them when there are more.
            let labels = l.labels();
            if let Some(first) = labels.first() {
                item["label"] = json!(first.text);
            }
            if labels.len() > 1 {
                item["labels"] = json!(labels);
            }
            item["color"] = json!(l.color);
            if l.route() != LinkRoute::Curved {
                item["route"] = json!(l.route());
            }
            if l.start_head() != LinkHead::None {
                item["start"] = json!(l.start_head());
            }
            if l.end_head() != LinkHead::Arrow {
                item["end"] = json!(l.end_head());
            }
            if l.style.dashed {
                item["dashed"] = Value::Bool(true);
            }
            if l.by.as_deref() == Some(self_id) {
                item["yours"] = Value::Bool(true);
            }
            item
        })
        .collect();
    let mine: Vec<String> = links
        .iter()
        .filter(|l| l.touches(self_id))
        .map(|l| link_line(board, l, self_id, &names))
        .collect();

    let mut listed = json!({
        "linked_to_this_session": mine,
        "cards": card_items,
        "notes": note_items,
        "views": view_items,
        "shapes": shape_items,
        "links": link_items,
    });
    // RAIL-135: rails, with how many tickets each has, when there are any.
    let rail_items: Vec<Value> = nodus_board::rails::rail_rects(board)
        .into_iter()
        .map(|(rail, r)| {
            let mut item = json!({ "id": rail.id, "name": rail.name });
            put_box(&mut item, r);
            item["tickets"] = json!(board.tickets.values().filter(|t| t.rail == rail.id).count());
            item
        })
        .collect();
    if !rail_items.is_empty() {
        listed["rails"] = Value::Array(rail_items);
    }
    // BTN-050: buttons with a place, in the project's order, when there
    // are any: each one's pill as the core reckons it (BTN-006), and its
    // schedule said back (SCHED-006).
    let button_items: Vec<Value> = actions
        .iter()
        .filter_map(|a| {
            let tile = board.tiles.get(&a.id)?;
            let mut item = json!({ "id": a.id, "name": a.name });
            put_box(&mut item, tile.rect());
            if let Some(schedule) = &a.schedule {
                item["schedule"] = json!(nodus_actions::schedule::describe(schedule));
                if schedule.paused == Some(true) {
                    item["paused"] = Value::Bool(true);
                }
            }
            Some(item)
        })
        .collect();
    if !button_items.is_empty() {
        listed["buttons"] = Value::Array(button_items);
    }
    // DOC-134: docs, oldest first, when there are any, each with its box as
    // drawn and how many comment threads it has.
    let mut doc_list: Vec<_> = board.docs.values().collect();
    oldest_first(&mut doc_list, |d| d.created_at);
    let doc_items: Vec<Value> = doc_list
        .into_iter()
        .filter_map(|d| {
            let rect = item_rect(board, &d.id)?;
            let mut item = json!({
                "id": d.id,
                "path": d.path,
                "title": names.doc_title(&d.id, &d.path),
                "role": names.doc_role(&d.id, &d.path),
            });
            put_box(&mut item, rect);
            item["comments"] = json!(d.comment_count());
            if d.from.as_deref() == Some(self_id) {
                item["yours"] = Value::Bool(true);
            }
            Some(item)
        })
        .collect();
    if !doc_items.is_empty() {
        listed["docs"] = Value::Array(doc_items);
    }
    // FRAME-040, GROUP-040: frames and groups, when there are any.
    let frame_items: Vec<Value> = nodus_board::frames::board_frames(board)
        .into_iter()
        .map(|(s, r)| {
            let mut item = json!({ "id": s.id, "name": s.name });
            put_box(&mut item, r);
            item
        })
        .collect();
    if !frame_items.is_empty() {
        listed["frames"] = Value::Array(frame_items);
    }
    let groups: Vec<Value> = board.groups.values().map(|g| json!(g.members)).collect();
    if !groups.is_empty() {
        listed["groups"] = Value::Array(groups);
    }
    // TOOL-113: the ink, newest last, when there is some.
    let ink = board.ink.as_deref().unwrap_or_default();
    if !ink.is_empty() {
        let things = drawn_things(&listed);
        let skipped = ink.len().saturating_sub(INK_LISTED);
        listed["ink"] = Value::Array(
            ink[skipped..]
                .iter()
                .map(|s| list_stroke(board, s, self_id, &things, &names))
                .collect(),
        );
        if skipped > 0 {
            listed["ink_not_listed"] = json!(skipped);
        }
    }
    listed
}

/// The cards, notes, views, shapes and docs listed, by id and box, for what
/// ink points at or goes around.
fn drawn_things(listed: &Value) -> Vec<(String, Rect)> {
    ["cards", "notes", "views", "shapes", "docs"]
        .iter()
        .filter_map(|key| listed[*key].as_array())
        .flatten()
        .filter_map(|item| {
            let n = |k: &str| item.get(k).and_then(Value::as_f64);
            Some((
                item.get("id")?.as_str()?.to_owned(),
                Rect {
                    x: n("x")?,
                    y: n("y")?,
                    w: n("w")?,
                    h: n("h")?,
                },
            ))
        })
        .collect()
}

/// An ink stroke as list_board gives it: its kind, colour and box, a
/// label's words, what an arrow points from and to, and what a stroke
/// goes around.
fn list_stroke(
    board: &BoardState,
    stroke: &InkStroke,
    self_id: &str,
    things: &[(String, Rect)],
    names: &Names<'_>,
) -> Value {
    let b = stroke_box(stroke, &fallback_width);
    let r = Rect {
        x: b.x,
        y: b.y,
        w: b.w,
        h: b.h,
    };
    let mut item = json!({ "id": stroke.id, "kind": stroke.kind, "color": stroke.color });
    put_box(&mut item, r);
    let name = |id: &str| {
        let (kind, name) = name_of(board, id, names);
        json!({ "id": id, "kind": kind, "name": name })
    };
    match stroke.kind {
        InkKind::Text => item["text"] = json!(stroke.text.as_deref().unwrap_or_default()),
        InkKind::Arrow if stroke.points.len() == 4 => {
            // What's under each end, the smallest thing there, within reach.
            let under = |x: f64, y: f64| {
                things
                    .iter()
                    .filter(|(_, t)| {
                        x >= t.x - 24.0 && x <= t.x + t.w + 24.0 && y >= t.y - 24.0 && y <= t.y + t.h + 24.0
                    })
                    .min_by(|a, b| (a.1.w * a.1.h).total_cmp(&(b.1.w * b.1.h)))
                    .map_or_else(|| json!({ "x": js::round(x), "y": js::round(y) }), |(id, _)| name(id))
            };
            let p = &stroke.points;
            item["from"] = under(p[0], p[1]);
            item["to"] = under(p[2], p[3]);
        }
        _ => {
            // What it goes around: the smaller things with their middles inside it.
            let around: Vec<Value> = things
                .iter()
                .filter(|(_, t)| {
                    let (cx, cy) = (t.x + t.w / 2.0, t.y + t.h / 2.0);
                    t.w * t.h < r.w * r.h && cx >= r.x && cx <= r.x + r.w && cy >= r.y && cy <= r.y + r.h
                })
                .take(8)
                .map(|(id, _)| name(id))
                .collect();
            if !around.is_empty() {
                item["around"] = Value::Array(around);
            }
        }
    }
    if stroke.by() == Some(self_id) {
        item["yours"] = Value::Bool(true);
    }
    item
}

// ---------------------------------------------------------------------------
// draw_on_board

/// A shape asked for, checked, before it has a place on the board.
struct Planned {
    /// Its key, or its place in the list when it has none.
    name: String,
    kind: ShapeKind,
    text: String,
    color: InkColor,
    /// Where it goes in the drawing, when Claude said.
    at: Option<Point>,
    size: Size,
    /// A picture's file, copied in.
    image: Option<String>,
    style: ShapeStyle,
}

/// A picture file copied into the board's pictures for a shape in a
/// draw_on_board call (TOOL-112): its name there, and its size in pixels.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Picture {
    pub name: String,
    pub size: Option<(u32, u32)>,
}

fn plan_shape(
    item: &Value,
    index: usize,
    names: &mut Vec<String>,
    pictures: &HashMap<usize, Picture>,
) -> Result<Planned, String> {
    let at = format!("shapes[{index}]");
    object(item, &at)?;
    let Some(kind) = string(item, "kind", &at)?.and_then(ShapeKind::parse) else {
        return Err(format!("{at}: kind must be {KINDS}"));
    };
    let picture = match kind {
        ShapeKind::Image => Some(
            pictures
                .get(&index)
                .ok_or_else(|| format!("{at}: a picture needs path, its file’s absolute path"))?,
        ),
        _ => None,
    };
    let name = match string(item, "key", &at)?.map(js::trim) {
        None => index.to_string(),
        Some("") => return Err(format!("{at}: key can’t be blank")),
        Some(SELF) => {
            return Err(format!(
                "{at}: “self” means this session’s card; give the shape another key"
            ));
        }
        Some(key) => key.to_owned(),
    };
    if names.contains(&name) {
        return Err(format!(
            "{at}: another shape goes by “{name}”; give each shape its own key"
        ));
    }
    names.push(name.clone());
    let text = shape_text(kind, string(item, "text", &at)?.unwrap_or_default(), &at)?;
    let color = color(item, &at)?.unwrap_or(InkColor::Graphite);
    let style = shape_style(item, kind, &at)?;
    let (x, y) = (number(item, "x", &at)?, number(item, "y", &at)?);
    let at_point = match (x, y) {
        (Some(x), Some(y)) => Some(Point { x, y }),
        (None, None) => None,
        _ => return Err(format!("{at}: give both x and y, or neither to put it in the row")),
    };
    let (w, h) = (number(item, "w", &at)?, number(item, "h", &at)?);
    let size = match picture {
        // At its own proportions: its size brought within 480, or the
        // width or height given, the other to match.
        Some(picture) => {
            let (fit_w, fit_h) = fitted(picture.size, 1.0);
            let ratio = fit_h / fit_w;
            let (w, h) = match (w, h) {
                (Some(w), Some(h)) => (w, h),
                (Some(w), None) => (w, w * ratio),
                (None, Some(h)) => (h / ratio, h),
                (None, None) => (fit_w, fit_h),
            };
            Size { w: side(w), h: side(h) }
        }
        None => {
            let default = drawn_size(kind);
            Size {
                w: side(w.unwrap_or(default.w)),
                h: side(h.unwrap_or(default.h)),
            }
        }
    };
    Ok(Planned {
        name,
        kind,
        text,
        color,
        at: at_point,
        size,
        image: picture.map(|p| p.name.clone()),
        style,
    })
}

/// Where each shape goes in the drawing: where Claude said, or else in a row
/// from left to right, lined up on their middles, under the ones it placed.
fn lay_out(shapes: &[Planned]) -> Vec<Rect> {
    let placed: Vec<Rect> = shapes
        .iter()
        .filter_map(|s| s.at.map(|p| sized(p.x, p.y, s.size)))
        .collect();
    let (mut x, row_y) = if placed.is_empty() {
        (0.0, 0.0)
    } else {
        let left = placed.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
        let bottom = placed.iter().map(|r| r.y + r.h).fold(f64::NEG_INFINITY, f64::max);
        (left, bottom + ROW_GAP)
    };
    let row_h = shapes
        .iter()
        .filter(|s| s.at.is_none())
        .map(|s| s.size.h)
        .fold(0.0, f64::max);
    shapes
        .iter()
        .map(|s| {
            if let Some(p) = s.at {
                return sized(p.x, p.y, s.size);
            }
            let rect = sized(x, row_y + js::round((row_h - s.size.h) / 2.0), s.size);
            x += s.size.w + ROW_GAP;
            rect
        })
        .collect()
}

/// The box around them all.
fn bounds(rects: &[Rect]) -> Rect {
    let left = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
    let top = rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
    let right = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
    let bottom = rects.iter().map(|r| r.y + r.h).fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: left,
        y: top,
        w: right - left,
        h: bottom - top,
    }
}

fn at_point(args: &Value) -> Result<Option<Point>, String> {
    let bad = || "at must be {\"x\": …, \"y\": …}, in board coordinates as list_board gives them".to_owned();
    match args.get("at") {
        None | Some(Value::Null) => Ok(None),
        Some(at @ Value::Object(_)) => {
            let n = |key: &str| at.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
            match (n("x"), n("y")) {
                (Some(x), Some(y)) => Ok(Some(Point { x, y })),
                _ => Err(bad()),
            }
        }
        Some(_) => Err(bad()),
    }
}

/// Draws shapes and links for the session `by`, and returns their ids: the
/// shapes' by key (or by their place in the list), the links' in order, and
/// the box the drawing took on the board (TOOL-103 to TOOL-106).
pub(crate) fn draw(
    board: &mut BoardState,
    by: &str,
    starter: Option<&str>,
    args: &Value,
    now: f64,
    pictures: &HashMap<usize, Picture>,
) -> Result<Value, String> {
    let (shape_args, link_args, ink_args) = (list(args, "shapes")?, list(args, "links")?, list(args, "ink")?);
    if shape_args.is_empty() && link_args.is_empty() && ink_args.is_empty() {
        return Err("Nothing to draw: give shapes, links or ink".into());
    }
    let at = at_point(args)?;
    let mut names = Vec::new();
    let planned = shape_args
        .iter()
        .enumerate()
        .map(|(i, item)| plan_shape(item, i, &mut names, pictures))
        .collect::<Result<Vec<_>, _>>()?;
    let count = board.shapes.values().count();
    if count + planned.len() > MAX_SHAPES {
        return Err(format!("The board keeps at most {MAX_SHAPES} shapes, and has {count}"));
    }
    let count = board.links.values().count();
    if count + link_args.len() > MAX_LINKS {
        return Err(format!("The board keeps at most {MAX_LINKS} links, and has {count}"));
    }
    let count = board.ink.as_ref().map_or(0, Vec::len);
    if count + ink_args.len() > INK_MAX_STROKES {
        return Err(format!(
            "The board keeps at most {INK_MAX_STROKES} ink strokes, and has {count}"
        ));
    }

    // Where the drawing goes: at the point given, or beside the session's card.
    let rects = lay_out(&planned);
    let area = (!rects.is_empty()).then(|| bounds(&rects));
    let offset = match (at, area) {
        (Some(at), _) => at,
        (None, Some(area)) => {
            let spot = place_drawing(board, by, Size { w: area.w, h: area.h });
            Point {
                x: spot.x - area.x,
                y: spot.y - area.y,
            }
        }
        (None, None) => Point { x: 0.0, y: 0.0 },
    };
    let mut shapes = Vec::new();
    let mut ids: HashMap<String, (String, Rect)> = HashMap::new();
    let mut out_shapes = Map::new();
    for (i, (plan, rect)) in planned.iter().zip(&rects).enumerate() {
        let shape = BoardShape {
            id: new_id(),
            kind: plan.kind,
            x: js::round(rect.x + offset.x),
            y: js::round(rect.y + offset.y),
            w: rect.w,
            h: rect.h,
            color: plan.color,
            text: plan.text.clone(),
            image: plan.image.clone(),
            by: Some(by.to_owned()),
            created_at: now,
            style: plan.style,
            extra: Map::new(),
        };
        if clean_shape(&shape).is_none() {
            return Err(format!(
                "shapes[{i}] can’t go there; give it a place nearer the rest of the board"
            ));
        }
        ids.insert(plan.name.clone(), (shape.id.clone(), shape.rect()));
        out_shapes.insert(plan.name.clone(), json!(shape.id));
        shapes.push(shape);
    }

    let mut links = Vec::new();
    for (i, item) in link_args.iter().enumerate() {
        let at = format!("links[{i}]");
        object(item, &at)?;
        let end = |key: &str| -> Result<(String, Rect), String> {
            let Some(name) = string(item, key, &at)?.filter(|s| !s.is_empty()) else {
                return Err(format!(
                    "{at}: {key} must be a key from shapes, the id of something on the board, or “self”"
                ));
            };
            match ids.get(name) {
                Some(new) => Ok(new.clone()),
                None => board_end(board, by, name, &at),
            }
        };
        let (from, to) = (end("from")?, end("to")?);
        if from.0 == to.0 {
            return Err(format!("{at}: a link needs two different ends"));
        }
        let color = color(item, &at)?.unwrap_or(InkColor::Graphite);
        let labels = link_labels(item, &at)?.unwrap_or_default();
        let mut style = LinkStyle::default();
        link_look(item, &at, &mut style)?;
        let link = BoardLink {
            id: new_id(),
            from: end_on(&from.0, from.1),
            to: end_on(&to.0, to.1),
            color,
            label: String::new(),
            by: Some(by.to_owned()),
            transfer: None,
            created_at: now,
            style,
            extra: Map::new(),
        }
        .with_labels(labels);
        if clean_link(&link).is_none() {
            return Err(format!("{at} can’t be drawn"));
        }
        links.push(link);
    }

    let mut strokes = Vec::new();
    for (i, item) in ink_args.iter().enumerate() {
        strokes.push(plan_mark(board, by, item, i, &ids)?);
    }

    save_shapes(board, &shapes, now);
    save_links(board, &links, now);
    if !strokes.is_empty() {
        add_ink(board, &json!(strokes));
    }
    // SRV-183: on a server, they're the session's starter's.
    if starter.is_some() {
        for stroke in board.ink.iter_mut().flatten() {
            if strokes.iter().any(|s| s.id == stroke.id) {
                stroke.set_created_by(starter);
            }
        }
        for shape in &shapes {
            if let Some(saved) = board.shapes.get_mut(&shape.id) {
                saved.set_created_by(starter);
            }
        }
        for link in &links {
            if let Some(saved) = board.links.get_mut(&link.id) {
                saved.set_created_by(starter);
            }
        }
    }
    let mut out = json!({
        "shapes": out_shapes,
        "links": links.iter().map(|l| l.id.as_str()).collect::<Vec<_>>(),
    });
    if !strokes.is_empty() {
        out["ink"] = json!(strokes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>());
    }
    if let Some(area) = area {
        let mut placed = json!({});
        put_box(
            &mut placed,
            Rect {
                x: area.x + offset.x,
                y: area.y + offset.y,
                ..area
            },
        );
        out["area"] = placed;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Ink marks (TOOL-113)

/// What a mark points at, goes around or sits beside: a shape key from this
/// call, "self", or the id of something on the board (ink and frames too).
fn mark_target(
    board: &BoardState,
    self_id: &str,
    name: &str,
    keys: &HashMap<String, (String, Rect)>,
    at: &str,
) -> Result<Rect, String> {
    if let Some((_, rect)) = keys.get(name) {
        return Ok(*rect);
    }
    let id = if name == SELF { self_id } else { name };
    if let Some(rect) = crate::look::box_of(board, id) {
        return Ok(rect);
    }
    if name == SELF {
        return Err(format!("{at}: this session has no card on the board"));
    }
    Err(format!(
        "{at}: “{name}” isn’t a key from shapes or the id of anything drawn on this board; list_board lists what’s there"
    ))
}

/// The box around everything `key` names: one target or a list of them.
fn mark_targets(
    board: &BoardState,
    self_id: &str,
    item: &Value,
    key: &str,
    keys: &HashMap<String, (String, Rect)>,
    at: &str,
) -> Result<Rect, String> {
    let names: Vec<&str> = match item.get(key) {
        Some(Value::String(name)) => vec![name.as_str()],
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if names.is_empty() {
        return Err(format!(
            "{at}: {key} must be what it marks: an id from list_board, a key from shapes, \"self\", or a list of them"
        ));
    }
    let rects = names
        .into_iter()
        .map(|name| mark_target(board, self_id, name, keys, at))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(bounds(&rects))
}

/// A point given as `{"x", "y"}` or `[x, y]`.
fn point_of(value: &Value) -> Option<Point> {
    let (x, y) = match value {
        Value::Array(pair) if pair.len() == 2 => (pair[0].as_f64()?, pair[1].as_f64()?),
        Value::Object(_) => (value.get("x")?.as_f64()?, value.get("y")?.as_f64()?),
        _ => return None,
    };
    (x.is_finite() && y.is_finite()).then_some(Point { x, y })
}

/// One end of an arrow mark: a point, or what it points from or to.
enum Tip {
    Point(Point),
    Box(Rect),
}

/// A hand-drawn loop around a box: an ellipse a little wider than it, a
/// touch uneven, its end running past its start.
fn circle_around(r: Rect, gap: f64) -> Vec<f64> {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (rx, ry) = (r.w / 2.0 * 1.12 + gap, r.h / 2.0 * 1.12 + gap);
    let steps = 48;
    let start = -std::f64::consts::FRAC_PI_2 - 0.4;
    let sweep = std::f64::consts::TAU + 0.55;
    (0..=steps)
        .flat_map(|i| {
            let t = start + sweep * f64::from(i) / f64::from(steps);
            let wobble = 1.0 + 0.025 * (2.7 * t + 0.6).sin() + 0.04 * f64::from(i) / f64::from(steps);
            [r1(cx + rx * wobble * t.cos()), r1(cy + ry * wobble * t.sin())]
        })
        .collect()
}

/// An ink mark from draw_on_board's `ink` (TOOL-113), checked, as a stroke
/// the session `by` drew. Positions are board coordinates.
fn plan_mark(
    board: &BoardState,
    by: &str,
    item: &Value,
    index: usize,
    keys: &HashMap<String, (String, Rect)>,
) -> Result<InkStroke, String> {
    let at = format!("ink[{index}]");
    object(item, &at)?;
    let marks = MARKS.join(", ");
    let Some(mark) = string(item, "kind", &at)?.filter(|k| MARKS.contains(k)) else {
        return Err(format!("{at}: kind must be {marks}"));
    };
    let color = color(item, &at)?.unwrap_or(InkColor::Graphite);
    let size = match number(item, "size", &at)? {
        None => 1.0,
        Some(size) if (0.5..=4.0).contains(&size) => js::round(size * 100.0) / 100.0,
        Some(_) => return Err(format!("{at}: size must be between 0.5 and 4")),
    };
    let gap = MARK_GAP + 2.0 * size;
    let mut text = None;
    let (kind, points) = match mark {
        "pen" => {
            let points: Vec<Point> = match item.get("points") {
                Some(Value::Array(points)) => points.iter().map(point_of).collect::<Option<_>>().unwrap_or_default(),
                _ => Vec::new(),
            };
            if points.len() < 2 || points.len() > INK_MAX_POINTS {
                return Err(format!(
                    "{at}: a pen stroke needs points, 2 to {INK_MAX_POINTS} of them, each [x, y] in board coordinates"
                ));
            }
            (InkKind::Pen, points.iter().flat_map(|p| [r1(p.x), r1(p.y)]).collect())
        }
        "arrow" => {
            let tip = |key: &str| -> Result<Tip, String> {
                match item.get(key) {
                    Some(Value::String(name)) => mark_target(board, by, name, keys, &at).map(Tip::Box),
                    Some(value) => point_of(value).map(Tip::Point).ok_or_else(|| {
                        format!("{at}: {key} must be an id from list_board, a key from shapes, \"self\", or a point {{\"x\", \"y\"}}")
                    }),
                    None => Err(format!("{at}: an arrow needs from and to")),
                }
            };
            let (from, to) = (tip("from")?, tip("to")?);
            let middle = |tip: &Tip| match tip {
                Tip::Point(p) => (p.x, p.y),
                Tip::Box(r) => (r.x + r.w / 2.0, r.y + r.h / 2.0),
            };
            let (fm, tm) = (middle(&from), middle(&to));
            // From the edge of what it points from to just short of what it points at.
            let end = |tip: &Tip, toward: (f64, f64)| match tip {
                Tip::Point(p) => (p.x, p.y),
                Tip::Box(r) => {
                    let (x, y) = crate::look::edge_toward(*r, toward);
                    let (dx, dy) = (toward.0 - x, toward.1 - y);
                    let len = dx.hypot(dy).max(1.0);
                    let step = (gap * 0.6).min(len / 3.0);
                    (x + dx / len * step, y + dy / len * step)
                }
            };
            let (a, b) = (end(&from, tm), end(&to, fm));
            if (a.0 - b.0).hypot(a.1 - b.1) < 8.0 {
                return Err(format!("{at}: the arrow’s ends are too close together to draw"));
            }
            (InkKind::Arrow, vec![r1(a.0), r1(a.1), r1(b.0), r1(b.1)])
        }
        "rect" => {
            let r = mark_targets(board, by, item, "around", keys, &at)?;
            let pad = gap * 0.7;
            (
                InkKind::Rect,
                vec![r1(r.x - pad), r1(r.y - pad), r1(r.x + r.w + pad), r1(r.y + r.h + pad)],
            )
        }
        "circle" => {
            let r = mark_targets(board, by, item, "around", keys, &at)?;
            (InkKind::Pen, circle_around(r, gap))
        }
        "underline" => {
            let r = mark_targets(board, by, item, "under", keys, &at)?;
            let y = r.y + r.h + gap * 0.6;
            let (x0, x1) = (r.x, r.x + r.w);
            (
                InkKind::Pen,
                vec![r1(x0), r1(y), r1((x0 + x1) / 2.0), r1(y + 3.0), r1(x1), r1(y - 1.0)],
            )
        }
        _ => {
            let words = string(item, "text", &at)?.map(js::trim).unwrap_or_default();
            if words.is_empty() {
                return Err(format!("{at}: a text mark needs some text"));
            }
            text = Some(js::slice_utf16(words, 0, INK_MAX_TEXT));
            let (x, y) = (number(item, "x", &at)?, number(item, "y", &at)?);
            let spot = match (x, y, item.get("beside")) {
                (Some(x), Some(y), _) => Point { x, y },
                (None, None, Some(Value::String(name))) => {
                    let r = mark_target(board, by, name, keys, &at)?;
                    Point {
                        x: r.x + r.w + gap,
                        y: r.y,
                    }
                }
                _ => return Err(format!("{at}: a text mark needs x and y, or beside")),
            };
            (InkKind::Text, vec![r1(spot.x), r1(spot.y)])
        }
    };
    let mut stroke = json!({ "id": new_id(), "kind": kind, "color": color, "points": points, "size": size });
    if let Some(text) = text {
        stroke["text"] = json!(text);
    }
    stroke[INK_BY] = json!(by);
    clean_ink(&json!([stroke]))
        .pop()
        .ok_or_else(|| format!("{at} can’t be drawn"))
}

// ---------------------------------------------------------------------------
// update_drawing

/// What an item in update_drawing changes.
enum Change {
    Shape(BoardShape),
    /// A card, note, view or doc, moved.
    Move {
        what: Moved,
        id: String,
        x: Option<f64>,
        y: Option<f64>,
    },
}

#[derive(Clone, Copy)]
enum Moved {
    Card,
    Note,
    View,
    Doc,
}

/// What a card, note, view or doc can't be given in update_drawing, which only moves it.
fn only_moves(item: &Value, what: &str, id: &str, elsewhere: &str, at: &str) -> Result<(), String> {
    match ["w", "h", "text", "color", "kind", "fill", "edge", "text_size", "bold"]
        .iter()
        .find(|k| item.get(**k).is_some_and(|v| !v.is_null()))
    {
        Some(key) => Err(format!(
            "{at}: “{id}” is {what}, which update_drawing only moves, so it takes x and y but not {key}{elsewhere}"
        )),
        None => Ok(()),
    }
}

/// The kind a shape changes to in update_drawing (TOOL-115): one outline
/// for another. Words on their own and pictures keep theirs.
pub(crate) fn new_kind(from: ShapeKind, name: &str, at: &str) -> Result<ShapeKind, String> {
    let to = ShapeKind::parse(name);
    if to == Some(from) {
        return Ok(from);
    }
    let what = match from {
        ShapeKind::Text => "a text shape",
        ShapeKind::Image => "a picture",
        _ => {
            return to
                .filter(|k| k.is_body())
                .ok_or_else(|| format!("{at}: kind must be {}", body_kinds()));
        }
    };
    Err(format!("{at}: {what}’s kind can’t change; erase it and draw another"))
}

fn plan_item(board: &BoardState, item: &Value, index: usize, pending: &[BoardShape]) -> Result<Change, String> {
    let at = format!("items[{index}]");
    object(item, &at)?;
    let Some(id) = string(item, "id", &at)?.filter(|s| !s.is_empty()) else {
        return Err(format!("{at}: id is required"));
    };
    let (x, y) = (number(item, "x", &at)?, number(item, "y", &at)?);
    // The latest change to it in this call, so a shape given twice gets both.
    let shape = pending
        .iter()
        .rev()
        .find(|s| s.id == id)
        .or_else(|| board.shapes.get(id));
    if let Some(stored) = shape {
        let (w, h) = (number(item, "w", &at)?, number(item, "h", &at)?);
        let text = string(item, "text", &at)?;
        let color = color(item, &at)?;
        let kind = match string(item, "kind", &at)? {
            Some(name) => Some(new_kind(stored.kind, name, &at)?),
            None => None,
        };
        let style = shape_style(item, kind.unwrap_or(stored.kind), &at)?;
        if [x, y, w, h].iter().all(Option::is_none)
            && text.is_none()
            && color.is_none()
            && kind.is_none()
            && style == ShapeStyle::default()
        {
            return Err(format!(
                "{at}: nothing to change; give x, y, w, h, text, color, kind, fill, edge, text_size or bold"
            ));
        }
        let mut shape = stored.clone();
        shape.x = x.map_or(shape.x, js::round);
        shape.y = y.map_or(shape.y, js::round);
        shape.w = w.map_or(shape.w, side);
        shape.h = h.map_or(shape.h, side);
        shape.kind = kind.unwrap_or(shape.kind);
        if let Some(text) = text {
            shape.text = shape_text(shape.kind, text, &at)?;
        }
        shape.color = color.unwrap_or(shape.color);
        shape.style = ShapeStyle {
            fill: style.fill.or(shape.style.fill),
            edge: style.edge.or(shape.style.edge),
            text_size: style.text_size.or(shape.style.text_size),
            bold: style.bold.or(shape.style.bold),
        };
        if clean_shape(&shape).is_none() {
            return Err(format!("{at}: “{id}” can’t go there"));
        }
        return Ok(Change::Shape(shape));
    }
    if board.links.get(id).is_some() {
        return Err(format!("{at}: “{id}” is a link; change it under links"));
    }
    if board.ink.iter().flatten().any(|s| s.id == id) {
        return Err(format!(
            "{at}: “{id}” is ink, which update_drawing doesn’t change; erase it and draw it again"
        ));
    }
    let what = if board.nodes.contains_key(id) {
        Some((Moved::Card, "a card", ""))
    } else if board.notes.contains_key(id) {
        Some((Moved::Note, "a note", "; update_note changes its text and colour"))
    } else if board.views.contains_key(id) {
        Some((Moved::View, "a view", "; update_view changes its size and title"))
    } else if board.docs.contains_key(id) {
        // DOC-134
        Some((Moved::Doc, "a doc", ""))
    } else {
        None
    };
    let Some((moved, name, elsewhere)) = what else {
        return Err(format!(
            "{at}: there’s nothing with the id “{id}” on this board; list_board lists what’s there"
        ));
    };
    if item_rect(board, id).is_none() {
        return Err(format!(
            "{at}: “{id}” isn’t drawn on the board right now, so it can’t be moved"
        ));
    }
    only_moves(item, name, id, elsewhere, &at)?;
    if x.is_none() && y.is_none() {
        return Err(format!("{at}: nothing to change; give x, y or both"));
    }
    Ok(Change::Move {
        what: moved,
        id: id.to_owned(),
        x,
        y,
    })
}

fn plan_link(
    board: &BoardState,
    self_id: &str,
    item: &Value,
    index: usize,
    pending: &[BoardLink],
) -> Result<BoardLink, String> {
    let at = format!("links[{index}]");
    object(item, &at)?;
    let Some(id) = string(item, "id", &at)?.filter(|s| !s.is_empty()) else {
        return Err(format!("{at}: id is required"));
    };
    let stored = pending
        .iter()
        .rev()
        .find(|l| l.id == id)
        .or_else(|| board.links.get(id));
    let Some(stored) = stored else {
        return Err(format!(
            "{at}: there’s no link with the id “{id}” on this board; list_board lists them"
        ));
    };
    let mut link = stored.clone();
    let label = string(item, "label", &at)?;
    let labels = match item.get("labels") {
        None | Some(Value::Null) => None,
        Some(_) => link_labels(item, &at)?,
    };
    let color = color(item, &at)?;
    let restyled = link_look(item, &at, &mut link.style)?;
    let end = |key: &str| -> Result<Option<LinkEnd>, String> {
        match string(item, key, &at)? {
            None => Ok(None),
            Some("") => Err(format!("{at}: {key} can’t be blank")),
            Some(name) => board_end(board, self_id, name, &at).map(|(id, rect)| Some(end_on(&id, rect))),
        }
    };
    let (from, to) = (end("from")?, end("to")?);
    if label.is_none() && labels.is_none() && color.is_none() && from.is_none() && to.is_none() && !restyled {
        return Err(format!(
            "{at}: nothing to change; give label, labels, color, from, to, route, start, end or dashed"
        ));
    }
    match (labels, label) {
        // TOOL-115: labels replace them all, label first when it's given too.
        (Some(labels), _) => link = link.with_labels(labels),
        // The first label alone, the others kept.
        (None, Some(label)) => {
            let text = js::slice_utf16(js::trim(label), 0, LINK_MAX_LABEL);
            let mut labels = link.labels();
            match labels.first_mut() {
                Some(_) if text.is_empty() => {
                    labels.remove(0);
                }
                Some(first) => first.text = text,
                None => labels.push(LinkLabel { text, at: 0.5 }),
            }
            link = link.with_labels(labels);
        }
        (None, None) => {}
    }
    link.color = color.unwrap_or(link.color);
    link.from = from.unwrap_or(link.from);
    link.to = to.unwrap_or(link.to);
    if link.from.node.is_some() && link.from.node == link.to.node {
        return Err(format!("{at}: a link needs two different ends"));
    }
    if clean_link(&link).is_none() {
        return Err(format!("{at}: “{id}” can’t be drawn that way"));
    }
    Ok(link)
}

/// Changes shapes and links, and moves cards, notes and views, as a card
/// dragged on the board moves: nothing else about them changes (TOOL-107,
/// TOOL-108). Returns the ids it changed, in order.
pub(crate) fn update(board: &mut BoardState, self_id: &str, args: &Value, now: f64) -> Result<Value, String> {
    let (item_args, link_args) = (list(args, "items")?, list(args, "links")?);
    if item_args.is_empty() && link_args.is_empty() {
        return Err("Nothing to change: give items, links or both".into());
    }
    let mut shapes: Vec<BoardShape> = Vec::new();
    let mut moves = Vec::new();
    let mut updated: Vec<String> = Vec::new();
    for (i, item) in item_args.iter().enumerate() {
        match plan_item(board, item, i, &shapes)? {
            Change::Shape(shape) => {
                updated.push(shape.id.clone());
                shapes.push(shape);
            }
            Change::Move { what, id, x, y } => {
                updated.push(id.clone());
                moves.push((what, id, x, y));
            }
        }
    }
    let mut links: Vec<BoardLink> = Vec::new();
    for (i, item) in link_args.iter().enumerate() {
        let link = plan_link(board, self_id, item, i, &links)?;
        updated.push(link.id.clone());
        links.push(link);
    }

    // Everything checked: now change the board.
    save_shapes(board, &shapes, now);
    for (what, id, x, y) in moves {
        match what {
            // As board:save-nodes moves a card (SESS-092).
            Moved::Card => {
                if let Some(node) = board.nodes.get_mut(&id) {
                    node.x = x.unwrap_or(node.x);
                    node.y = y.unwrap_or(node.y);
                }
            }
            // As board:save-note and views:save do (SESS-103, VIEW-116).
            Moved::Note => {
                if let Some(note) = board.notes.get_mut(&id) {
                    note.x = x.map_or(note.x, js::round);
                    note.y = y.map_or(note.y, js::round);
                }
            }
            Moved::View => {
                if let Some(view) = board.views.get_mut(&id) {
                    view.x = x.map_or(view.x, js::round);
                    view.y = y.map_or(view.y, js::round);
                }
            }
            // As docs:change does (DOC-004).
            Moved::Doc => {
                if let Some(doc) = board.docs.get_mut(&id) {
                    doc.x = x.map_or(doc.x, js::round);
                    doc.y = y.map_or(doc.y, js::round);
                }
            }
        }
    }
    save_links(board, &links, now);
    let mut seen = Vec::new();
    updated.retain(|id| {
        let first = !seen.contains(id);
        seen.push(id.clone());
        first
    });
    Ok(json!({ "updated": updated }))
}

// ---------------------------------------------------------------------------
// erase_from_board

/// Takes shapes and links off the board, a shape's links with it; cards,
/// notes and views stay (TOOL-109). Returns what went and what was skipped.
pub(crate) fn erase(board: &mut BoardState, args: &Value) -> Result<Value, String> {
    let ids: Vec<&str> = match args.get("ids") {
        Some(Value::Array(ids)) => ids.iter().filter_map(Value::as_str).collect(),
        _ => return Err("ids must be a list of the ids of shapes, links and ink, from list_board".into()),
    };
    if ids.is_empty() {
        return Err("Nothing to erase: give the ids of shapes, links and ink, from list_board".into());
    }
    let mut shapes: Vec<String> = Vec::new();
    let mut links: Vec<String> = Vec::new();
    let mut ink: Vec<String> = Vec::new();
    let mut skipped = Vec::new();
    for id in ids {
        if shapes.iter().chain(&links).chain(&ink).any(|done| done == id) {
            continue;
        }
        if board.ink.iter().flatten().any(|s| s.id == id) {
            ink.push(id.to_owned());
            continue;
        }
        if board.shapes.get(id).is_some() {
            shapes.push(id.to_owned());
            continue;
        }
        if board.links.get(id).is_some() {
            links.push(id.to_owned());
            continue;
        }
        let reason = if board.nodes.contains_key(id) {
            "it is a card; only shapes, links and ink can be erased"
        } else if board.notes.contains_key(id) {
            "it is a note; only shapes, links and ink can be erased"
        } else if board.views.contains_key(id) {
            "it is a view; only shapes, links and ink can be erased"
        } else if board.docs.contains_key(id) {
            "it is a doc; only shapes, links and ink can be erased"
        } else {
            "not on the board"
        };
        skipped.push(json!({ "id": id, "reason": reason }));
    }
    // A shape's links go with it.
    let held: Vec<String> = board
        .links
        .values()
        .filter(|l| !links.contains(&l.id) && shapes.iter().any(|s| l.touches(s)))
        .map(|l| l.id.clone())
        .collect();
    links.extend(held);
    remove_links(board, &links);
    remove_shapes(board, &shapes);
    remove_ink(board, &ink);
    let erased: Vec<&String> = shapes.iter().chain(&links).chain(&ink).collect();
    Ok(json!({ "erased": erased, "skipped": skipped }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planned(name: &str, at: Option<(f64, f64)>, w: f64, h: f64) -> Planned {
        Planned {
            name: name.into(),
            kind: ShapeKind::Rect,
            text: String::new(),
            color: InkColor::Graphite,
            at: at.map(|(x, y)| Point { x, y }),
            size: Size { w, h },
            image: None,
            style: ShapeStyle::default(),
        }
    }

    #[test]
    fn lays_shapes_without_a_place_out_in_a_row_under_the_placed_ones() {
        let rects = lay_out(&[
            planned("a", None, 180.0, 90.0),
            planned("b", Some((40.0, 0.0)), 100.0, 100.0),
            planned("c", None, 64.0, 64.0),
        ]);
        let boxes: Vec<(f64, f64)> = rects.iter().map(|r| (r.x, r.y)).collect();
        // The row starts at the placed shape's left, ROW_GAP under it, and
        // lines its shapes up on their middles.
        assert_eq!(boxes, [(40.0, 164.0), (40.0, 0.0), (40.0 + 180.0 + ROW_GAP, 177.0)]);
        let alone = lay_out(&[planned("a", None, 180.0, 90.0), planned("b", None, 160.0, 110.0)]);
        assert_eq!(
            (alone[0].x, alone[0].y, alone[1].x, alone[1].y),
            (0.0, 10.0, 244.0, 0.0)
        );
    }

    #[test]
    fn clips_long_text_with_an_ellipsis() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("abcdefghij klm", 11), "abcdefghij…");
        assert_eq!(clip(&"😀".repeat(5), 4), "😀😀…");
    }
}
