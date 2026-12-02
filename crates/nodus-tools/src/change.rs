//! What `change_board` does on a board (TOOL-122 to TOOL-126), added after
//! 1.0.46 for selection asks (feedback #22): a list of changes to what's
//! already there, named by the ids list_board gives. Things are moved to a
//! point or by an offset, resized, lined up, recoloured, restyled, linked
//! and unlinked, glued and unglued, put in a frame, or taken off the board,
//! cards into the archive.
//!
//! As the other drawing tools do, it checks everything before the board
//! changes: the changes are made in order on a copy of the board, which is
//! kept only when every one of them could be made. The views it deletes are
//! taken off afterwards by the views (VIEW-117), and the handler stops the
//! archived cards' sessions and the removed docs' Claudes.

use nodus_board::Effects;
use nodus_board::archive::archive_node;
use nodus_board::docs::{DocPatch, patch_doc, remove_docs};
use nodus_board::drawing::Change;
use nodus_board::frames::{
    board_frames, clamp_frame, grow_frame, holds_centre, prune_groups, remove_groups, save_groups, slot_in_frame,
};
use nodus_board::geometry::{GAP, PartialSize, Size, clamp_view_size, is_expanded};
use nodus_board::shapes::{
    LINK_MAX_LABEL, clean_link, clean_shape, holds, item_rect, new_id, prune_links, remove_links, save_links,
};
use nodus_board::{clamp_note_size, clamp_size};
use nodus_domain::{
    BoardDoc, BoardGroup, BoardLink, BoardRail, CreatedBy, FolderColor, InkColor, LinkLabel, LinkStyle, Rect,
    SessionKind, SessionStatus, ShapeStyle, js,
};
use nodus_store::BoardState;
use serde_json::{Map, Value, json};

use crate::drawing::{either, end_on, new_kind, number, object, shape_style, side, string};
use crate::frames::{carried, frames, move_by, things, with_glued};

/// What a change does, by its `do` (TOOL-122).
pub(crate) const DOES: [&str; 11] = [
    "move", "resize", "line_up", "color", "restyle", "link", "unlink", "group", "ungroup", "frame", "remove",
];

/// How `line_up` lines things up (TOOL-123).
pub(crate) const LINES: [&str; 3] = ["row", "column", "grid"];

/// The most changes one call makes, and the most ids one change names.
const MAX_CHANGES: usize = 200;
const MAX_IDS: usize = 500;
/// The widest gap `line_up` leaves, in board units.
const MAX_GAP: f64 = 2000.0;
/// What names the calling session's own card.
const SELF: &str = "self";
const SHAPE_COLORS: &str = "graphite, red, orange, green, blue or purple";

/// What an id names, as change_board takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Card,
    Note,
    View,
    Shape,
    Doc,
    Frame,
    Rail,
    Link,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Card => "a card",
            Kind::Note => "a note",
            Kind::View => "a view",
            Kind::Shape => "a shape",
            Kind::Doc => "a doc",
            Kind::Frame => "a frame",
            Kind::Rail => "a rail",
            Kind::Link => "a link",
        }
    }
}

/// What change_board did: its answer, and what's left to do once the board
/// is saved.
#[derive(Debug, Default)]
pub(crate) struct Changed {
    pub answer: Value,
    /// Views to delete, as their menu's Delete does (VIEW-117).
    pub views: Vec<String>,
    /// Doc cards taken off, whose Claudes stop (DOC-027).
    pub docs: Vec<BoardDoc>,
    /// Sessions archived, which stop (SESS-094).
    pub stop: Vec<String>,
}

/// What `name` names on the board: `self` (the caller's card), or the id of
/// a card, note, view, shape, doc, frame, rail or link from list_board.
fn thing(board: &BoardState, self_id: &str, name: &str, at: &str) -> Result<(String, Kind), String> {
    let id = if name == SELF { self_id } else { name };
    if board.sections.contains_key(id) {
        return Ok((id.to_owned(), Kind::Frame));
    }
    if board.links.contains_key(id) {
        return Ok((id.to_owned(), Kind::Link));
    }
    if item_rect(board, id).is_some() {
        let kind = if board.nodes.contains_key(id) {
            Kind::Card
        } else if board.notes.contains_key(id) {
            Kind::Note
        } else if board.views.contains_key(id) {
            Kind::View
        } else if board.rails.contains_key(id) {
            Kind::Rail
        } else if board.docs.contains_key(id) {
            Kind::Doc
        } else {
            Kind::Shape
        };
        return Ok((id.to_owned(), kind));
    }
    if name == SELF {
        return Err(format!("{at}: this session has no card on the board"));
    }
    if board.ink.iter().flatten().any(|s| s.id == id) {
        return Err(format!(
            "{at}: “{id}” is ink, which change_board doesn’t change; erase_from_board takes it off"
        ));
    }
    if holds(board, id) {
        return Err(format!(
            "{at}: “{id}” isn’t drawn on the board right now (an archived card, an action run or a note stuck to a card can’t be changed)"
        ));
    }
    Err(format!(
        "{at}: there’s nothing with the id “{id}” on this board; list_board lists what’s there"
    ))
}

/// A change's `ids`, each once and checked, at least `min` of them.
fn ids(board: &BoardState, self_id: &str, item: &Value, at: &str, min: usize) -> Result<Vec<(String, Kind)>, String> {
    let items = match item.get("ids") {
        Some(Value::Array(items)) if !items.is_empty() => items,
        None | Some(Value::Null | Value::Array(_)) => {
            return Err(format!(
                "{at}: ids is required: the ids from list_board of what to change"
            ));
        }
        Some(_) => return Err(format!("{at}: ids must be a list of ids from list_board")),
    };
    if items.len() > MAX_IDS {
        return Err(format!("{at}: ids can name at most {MAX_IDS} things"));
    }
    let mut out: Vec<(String, Kind)> = Vec::new();
    for (j, name) in items.iter().enumerate() {
        let Some(name) = name.as_str().filter(|s| !s.is_empty()) else {
            return Err(format!("{at}: ids[{j}] must be an id from list_board, or “self”"));
        };
        let named = thing(board, self_id, name, at)?;
        if !out.iter().any(|(id, _)| *id == named.0) {
            out.push(named);
        }
    }
    if out.len() < min {
        return Err(format!("{at}: this needs at least {min} different things in ids"));
    }
    Ok(out)
}

/// Refuses the first of `named` that's one of `kinds`, saying why.
fn refuse(named: &[(String, Kind)], kinds: &[Kind], why: &str, at: &str) -> Result<(), String> {
    match named.iter().find(|(_, k)| kinds.contains(k)) {
        Some((id, kind)) => Err(format!("{at}: “{id}” is {}, {why}", kind.name())),
        None => Ok(()),
    }
}

/// Where something is drawn: a frame as the board draws it, else as
/// [`item_rect`] has it.
fn rect_of(board: &BoardState, id: &str) -> Option<Rect> {
    if board.sections.contains_key(id) {
        return board_frames(board)
            .into_iter()
            .find(|(s, _)| s.id == id)
            .map(|(_, r)| r);
    }
    item_rect(board, id)
}

/// The box round `rects`.
fn bounds(rects: &[Rect]) -> Rect {
    let x = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
    let y = rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
    let right = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
    let bottom = rects.iter().map(|r| r.y + r.h).fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x,
        y,
        w: right - x,
        h: bottom - y,
    }
}

/// What goes along when `ids` move, as when they're dragged: what's glued
/// to them (GROUP-010), and what the frames among them hold, with the frames
/// wholly inside and what's glued to those (FRAME-012), rails included
/// (FRAME-010).
fn moving(board: &BoardState, ids: &[String]) -> Vec<String> {
    let (all_things, all_frames) = (things(board), frames(board));
    let rails: Vec<(String, Rect)> = board
        .rails
        .values()
        .filter_map(|r| Some((r.id.clone(), item_rect(board, &r.id)?)))
        .collect();
    let mut out = with_glued(board, ids);
    let mut i = 0;
    while i < out.len() {
        if let Some((id, frame)) = all_frames.iter().find(|(f, _)| *f == out[i]) {
            let rails_in = rails
                .iter()
                .filter(|(_, r)| holds_centre(*frame, *r))
                .map(|(id, _)| id.clone());
            for held in carried(board, id, *frame, &all_things, &all_frames)
                .into_iter()
                .chain(rails_in)
            {
                if !out.contains(&held) {
                    out.push(held);
                }
            }
        }
        i += 1;
    }
    out
}

/// A string a change needs.
fn needed<'a>(item: &'a Value, key: &str, at: &str, what: &str) -> Result<&'a str, String> {
    string(item, key, at)?
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{at}: {key} is required: {what}"))
}

/// TOOL-123 `move`: to a point (the box round them all at `x`, `y`), or by
/// an offset, with what goes along.
fn move_things(board: &mut BoardState, named: &[(String, Kind)], item: &Value, at: &str) -> Result<(), String> {
    refuse(named, &[Kind::Link], "which moves with what it joins", at)?;
    let (x, y) = (number(item, "x", at)?, number(item, "y", at)?);
    let (dx, dy) = (number(item, "dx", at)?, number(item, "dy", at)?);
    let to = x.is_some() || y.is_some();
    let by = dx.is_some() || dy.is_some();
    if to && by {
        return Err(format!(
            "{at}: give x and y to move to a point, or dx and dy to move by an offset, not both"
        ));
    }
    if !to && !by {
        return Err(format!(
            "{at}: give x and y (where their top left goes) or dx and dy (how far to move them)"
        ));
    }
    let ids: Vec<String> = named.iter().map(|(id, _)| id.clone()).collect();
    let rects: Vec<Rect> = ids.iter().filter_map(|id| rect_of(board, id)).collect();
    let box_ = bounds(&rects);
    let (mx, my) = if to {
        (x.map_or(0.0, |x| x - box_.x), y.map_or(0.0, |y| y - box_.y))
    } else {
        (dx.unwrap_or(0.0), dy.unwrap_or(0.0))
    };
    for id in moving(board, &ids) {
        move_by(board, &id, mx, my);
    }
    Ok(())
}

/// TOOL-123 `resize`: each to `w` by `h`, kept within its kind's bounds.
fn resize(board: &mut BoardState, named: &[(String, Kind)], item: &Value, at: &str) -> Result<(), String> {
    refuse(named, &[Kind::Link], "which has no size", at)?;
    let (w, h) = (number(item, "w", at)?, number(item, "h", at)?);
    if w.is_none() && h.is_none() {
        return Err(format!("{at}: give w, h or both"));
    }
    for (id, kind) in named {
        match kind {
            Kind::Shape => {
                let mut shape = board.shapes.get(id).cloned().expect("named");
                shape.w = w.map_or(shape.w, side);
                shape.h = h.map_or(shape.h, side);
                if clean_shape(&shape).is_none() {
                    return Err(format!("{at}: “{id}” can’t be that size"));
                }
                board.shapes.insert(id.clone(), shape);
            }
            Kind::Note => {
                let note = board.notes.get_mut(id).expect("named");
                note.w = w.map(clamp_note_size).or(note.w);
                note.h = h.map(clamp_note_size).or(note.h);
            }
            Kind::View => {
                let size = clamp_view_size(PartialSize { w, h });
                let view = board.views.get_mut(id).expect("named");
                view.w = size.w.or(view.w);
                view.h = size.h.or(view.h);
            }
            Kind::Card => {
                let node = board.nodes.get_mut(id).expect("named");
                if !is_expanded(Some(node)) {
                    return Err(format!(
                        "{at}: “{id}” is a folded card, which is always the same size; a card is resized only while it’s opened out on the board"
                    ));
                }
                node.w = w.map(clamp_size).or(node.w);
                node.h = h.map(clamp_size).or(node.h);
            }
            Kind::Doc => {
                let doc = board.docs.get_mut(id).expect("named");
                if !doc.is_open() {
                    return Err(format!(
                        "{at}: “{id}” is a folded doc, which is always the same size; a doc is resized only while it’s open on the board"
                    ));
                }
                patch_doc(
                    doc,
                    &DocPatch {
                        w,
                        h,
                        ..DocPatch::default()
                    },
                );
            }
            Kind::Frame => {
                let r = rect_of(board, id).expect("named");
                let size = clamp_frame(w.unwrap_or(r.w), h.unwrap_or(r.h));
                let frame = board.sections.get_mut(id).expect("named");
                if let Some((fw, fh)) = size {
                    (frame.x, frame.y) = (r.x, r.y);
                    (frame.w, frame.h) = (Some(fw), Some(fh));
                }
            }
            Kind::Rail => {
                let rail = board.rails.get_mut(id).expect("named");
                let clamp = |n: f64, min: f64| js::round(n.clamp(min, BoardRail::MAX_SIDE));
                rail.w = w.map_or(rail.w, |w| clamp(w, BoardRail::MIN_W));
                rail.h = h.map_or(rail.h, |h| clamp(h, BoardRail::MIN_H));
            }
            Kind::Link => unreachable!("refused above"),
        }
    }
    Ok(())
}

/// TOOL-123 `line_up`: in the order given, in a row (tops lined up), a
/// column (left edges lined up) or a grid of `columns`, `gap` apart, from
/// `x`, `y` or the top left of the box round them. A grid's columns are as
/// wide as their widest, its rows as tall as their tallest. A frame takes
/// what it holds along.
fn line_up(board: &mut BoardState, named: &[(String, Kind)], item: &Value, at: &str) -> Result<(), String> {
    refuse(named, &[Kind::Link], "which moves with what it joins", at)?;
    let shape = match string(item, "as", at)? {
        None => "row",
        Some(given) if LINES.contains(&given) => given,
        Some(_) => return Err(format!("{at}: as must be {}", either(&LINES))),
    };
    let gap = number(item, "gap", at)?.unwrap_or(GAP);
    if !(0.0..=MAX_GAP).contains(&gap) {
        return Err(format!("{at}: gap must be between 0 and {MAX_GAP}"));
    }
    let n = named.len();
    let columns = match (shape, number(item, "columns", at)?) {
        ("row", _) => n,
        ("column", _) => 1,
        (_, Some(c)) if c >= 1.0 && c.fract() == 0.0 => (c as usize).min(n),
        (_, Some(_)) => return Err(format!("{at}: columns must be a whole number, 1 or more")),
        (_, None) => (n as f64).sqrt().ceil() as usize,
    };
    let rects: Vec<Rect> = named.iter().filter_map(|(id, _)| rect_of(board, id)).collect();
    let start = bounds(&rects);
    let (x0, y0) = (
        number(item, "x", at)?.unwrap_or(start.x),
        number(item, "y", at)?.unwrap_or(start.y),
    );
    let rows = n.div_ceil(columns);
    let widths: Vec<f64> = (0..columns)
        .map(|c| rects.iter().skip(c).step_by(columns).map(|r| r.w).fold(0.0, f64::max))
        .collect();
    let heights: Vec<f64> = (0..rows)
        .map(|r| {
            rects
                .iter()
                .skip(r * columns)
                .take(columns)
                .map(|r| r.h)
                .fold(0.0, f64::max)
        })
        .collect();
    for (i, ((id, kind), r)) in named.iter().zip(&rects).enumerate() {
        let (col, row) = (i % columns, i / columns);
        let x = x0 + widths[..col].iter().map(|w| w + gap).sum::<f64>();
        let y = y0 + heights[..row].iter().map(|h| h + gap).sum::<f64>();
        let along = if *kind == Kind::Frame {
            moving(board, std::slice::from_ref(id))
        } else {
            vec![id.clone()]
        };
        for moved in along {
            move_by(board, &moved, x - r.x, y - r.y);
        }
    }
    Ok(())
}

/// TOOL-124 `color`: notes and frames in a folder colour, shapes and links
/// in the shapes' own palette (SHAPE-017).
fn recolor(board: &mut BoardState, named: &[(String, Kind)], item: &Value, at: &str) -> Result<(), String> {
    let name = needed(item, "color", at, "the colour to give them")?;
    let names: Vec<&str> = FolderColor::ALL.iter().map(|c| c.as_str()).collect();
    let Some(folder) = FolderColor::parse(name) else {
        return Err(format!("{at}: color must be {}", either(&names)));
    };
    refuse(
        named,
        &[Kind::Card, Kind::View, Kind::Doc, Kind::Rail],
        "which has no colour of its own; color takes notes, shapes, links and frames",
        at,
    )?;
    for (id, kind) in named {
        let ink = || {
            InkColor::parse(name).ok_or_else(|| {
                format!(
                    "{at}: “{id}” is {}, whose colours are {SHAPE_COLORS} (pink and yellow are for notes and frames)",
                    kind.name()
                )
            })
        };
        match kind {
            Kind::Note => board.notes.get_mut(id).expect("named").color = folder,
            Kind::Frame => board.sections.get_mut(id).expect("named").color = folder,
            Kind::Shape => {
                let color = ink()?;
                board.shapes.get_mut(id).expect("named").color = color;
            }
            Kind::Link => {
                let color = ink()?;
                board.links.get_mut(id).expect("named").color = color;
            }
            _ => unreachable!("refused above"),
        }
    }
    Ok(())
}

/// TOOL-124 `restyle`: shapes' kind, fill, edge, size of words and weight,
/// as update_drawing changes them (TOOL-115).
fn restyle(board: &mut BoardState, named: &[(String, Kind)], item: &Value, at: &str) -> Result<(), String> {
    if let Some((id, kind)) = named.iter().find(|(_, k)| *k != Kind::Shape) {
        return Err(format!("{at}: “{id}” is {}; restyle takes shapes", kind.name()));
    }
    let kind_name = string(item, "kind", at)?;
    for (id, _) in named {
        let mut shape = board.shapes.get(id).cloned().expect("named");
        let kind = kind_name.map(|name| new_kind(shape.kind, name, at)).transpose()?;
        let style = shape_style(item, kind.unwrap_or(shape.kind), at)?;
        if kind.is_none() && style == ShapeStyle::default() {
            return Err(format!(
                "{at}: nothing to change; give kind, fill, edge, text_size or bold"
            ));
        }
        shape.kind = kind.unwrap_or(shape.kind);
        shape.style = ShapeStyle {
            fill: style.fill.or(shape.style.fill),
            edge: style.edge.or(shape.style.edge),
            text_size: style.text_size.or(shape.style.text_size),
            bold: style.bold.or(shape.style.bold),
        };
        if clean_shape(&shape).is_none() {
            return Err(format!("{at}: “{id}” can’t look that way"));
        }
        board.shapes.insert(id.clone(), shape);
    }
    Ok(())
}

/// TOOL-125 `link`: an arrow from `from` to `to`, as draw_on_board draws
/// one between things already there (TOOL-105), with `label`.
fn link(
    board: &mut BoardState,
    self_id: &str,
    starter: Option<&str>,
    item: &Value,
    at: &str,
    now: f64,
) -> Result<(), String> {
    let end = |key: &str| -> Result<(String, Rect), String> {
        let name = needed(
            item,
            key,
            at,
            "the id from list_board of what the arrow joins, or “self”",
        )?;
        let (id, kind) = thing(board, self_id, name, at)?;
        if matches!(kind, Kind::Frame | Kind::Link) {
            return Err(format!("{at}: “{id}” is {}, which links can’t join", kind.name()));
        }
        Ok((id.clone(), item_rect(board, &id).expect("drawn")))
    };
    let (from, to) = (end("from")?, end("to")?);
    if from.0 == to.0 {
        return Err(format!("{at}: a link needs two different ends"));
    }
    let color = match string(item, "color", at)? {
        None => InkColor::Graphite,
        Some(name) => InkColor::parse(name).ok_or_else(|| format!("{at}: a link’s color must be {SHAPE_COLORS}"))?,
    };
    let label = string(item, "label", at)?
        .map(|l| js::slice_utf16(js::trim(l), 0, LINK_MAX_LABEL))
        .filter(|l| !l.is_empty());
    let link = BoardLink {
        id: new_id(),
        from: end_on(&from.0, from.1),
        to: end_on(&to.0, to.1),
        color,
        label: String::new(),
        by: Some(self_id.to_owned()),
        transfer: None,
        created_at: now,
        style: LinkStyle::default(),
        extra: Map::new(),
    }
    .with_labels(label.map(|text| LinkLabel { text, at: 0.5 }).into_iter().collect());
    if clean_link(&link).is_none() {
        return Err(format!("{at}: that link can’t be drawn"));
    }
    save_links(board, std::slice::from_ref(&link), now);
    // SRV-183: on a server, it's the session's starter's.
    if let Some(saved) = board.links.get_mut(&link.id).filter(|_| starter.is_some()) {
        saved.set_created_by(starter);
    }
    Ok(())
}

/// TOOL-125 `unlink`: the links in `ids`, or every link between `from`
/// and `to`, either way round.
fn unlink(board: &mut BoardState, self_id: &str, item: &Value, at: &str) -> Result<(), String> {
    let gone: Vec<String> = if item.get("ids").is_some_and(|v| !v.is_null()) {
        let named = ids(board, self_id, item, at, 1)?;
        if let Some((id, kind)) = named.iter().find(|(_, k)| *k != Kind::Link) {
            return Err(format!(
                "{at}: “{id}” is {}; unlink takes links’ ids, or from and to",
                kind.name()
            ));
        }
        named.into_iter().map(|(id, _)| id).collect()
    } else {
        let end = |key: &str| -> Result<String, String> {
            let name = needed(
                item,
                key,
                at,
                "the ids of what a link joins, or give ids, the links’ own",
            )?;
            let id = if name == SELF { self_id } else { name };
            if holds(board, id) {
                Ok(id.to_owned())
            } else {
                thing(board, self_id, name, at).map(|(id, _)| id)
            }
        };
        let (from, to) = (end("from")?, end("to")?);
        let joins = |a: &Option<String>, b: &Option<String>| {
            a.as_deref() == Some(from.as_str()) && b.as_deref() == Some(to.as_str())
        };
        let between: Vec<String> = board
            .links
            .values()
            .filter(|l| joins(&l.from.node, &l.to.node) || joins(&l.to.node, &l.from.node))
            .map(|l| l.id.clone())
            .collect();
        if between.is_empty() {
            return Err(format!("{at}: there’s no link between “{from}” and “{to}”"));
        }
        between
    };
    remove_links(board, &gone);
    Ok(())
}

/// TOOL-125 `group`: glues them, with what's glued to them already, into
/// one group, as ⌘G does (GROUP-001).
fn group(board: &mut BoardState, named: &[(String, Kind)], at: &str, now: f64) -> Result<(), String> {
    refuse(
        named,
        &[Kind::Frame, Kind::Rail, Kind::Link],
        "which can’t be glued in a group",
        at,
    )?;
    let ids: Vec<String> = named.iter().map(|(id, _)| id.clone()).collect();
    let members = with_glued(board, &ids);
    let already = board
        .groups
        .values()
        .any(|g| g.members.len() == members.len() && members.iter().all(|m| g.members.contains(m)));
    if already {
        return Ok(());
    }
    let group = BoardGroup {
        id: new_id(),
        members,
        created_at: now,
        extra: Map::new(),
    };
    save_groups(board, &[group], now);
    Ok(())
}

/// TOOL-125 `ungroup`: the groups they're in come apart, as ⇧⌘G does.
fn ungroup(board: &mut BoardState, named: &[(String, Kind)], at: &str) -> Result<(), String> {
    let groups: Vec<String> = board
        .groups
        .values()
        .filter(|g| named.iter().any(|(id, _)| g.members.contains(id)))
        .map(|g| g.id.clone())
        .collect();
    if groups.is_empty() {
        return Err(format!("{at}: none of them is glued in a group"));
    }
    remove_groups(board, &groups);
    Ok(())
}

/// TOOL-125 `frame`: each, with what goes along with it, to the frame's
/// first free slot (FRAME-024), the frame growing to hold it; one already
/// in it stays where it is.
fn into_frame(
    board: &mut BoardState,
    self_id: &str,
    named: &[(String, Kind)],
    item: &Value,
    at: &str,
) -> Result<(), String> {
    let frame = needed(item, "frame", at, "the id from list_board of the frame to put them in")?;
    let (frame, kind) = thing(board, self_id, frame, at)?;
    if kind != Kind::Frame {
        return Err(format!("{at}: “{frame}” is {}; frame takes a frame’s id", kind.name()));
    }
    refuse(named, &[Kind::Link], "which goes where what it joins goes", at)?;
    if named.iter().any(|(id, _)| *id == frame) {
        return Err(format!("{at}: “{frame}” can’t go in itself"));
    }
    for (id, _) in named {
        let outer = rect_of(board, &frame).expect("a frame");
        let r = rect_of(board, id).expect("named");
        if holds_centre(outer, r) {
            continue;
        }
        let (spot, grown) = slot_in_frame(board, &frame, Size { w: r.w, h: r.h }, "it")
            .map_err(|why| format!("{at}: {}", why.trim_start_matches("at: ")))?;
        for moved in moving(board, std::slice::from_ref(id)) {
            move_by(board, &moved, spot.x - r.x, spot.y - r.y);
        }
        if let Some(grown) = grown {
            grow_frame(board, &frame, grown);
        }
    }
    Ok(())
}

/// TOOL-126 `remove`: cards into the archive, as the board's Archive puts
/// them there (BOARD-110); notes, shapes, links, frames (what's in them
/// stays), doc cards (their files stay, DOC-027) and views (VIEW-117)
/// deleted. Rails are the user's to delete.
fn remove(
    board: &mut BoardState,
    self_id: &str,
    named: &[(String, Kind)],
    status: &dyn Fn(&str) -> SessionStatus,
    at: &str,
    now: f64,
    out: &mut Changed,
) -> Result<(), String> {
    refuse(named, &[Kind::Rail], "which only the user deletes, from its menu", at)?;
    let mut docs = Vec::new();
    for (id, kind) in named {
        match kind {
            Kind::Card => {
                let node = board.nodes.get(id).expect("named");
                if id == self_id {
                    return Err(format!("{at}: to archive this session, call archive_self"));
                }
                if node.kind == Some(SessionKind::Terminal) {
                    return Err(format!("{at}: “{id}” is a terminal, which can’t be archived"));
                }
                match status(id) {
                    SessionStatus::Working => {
                        return Err(format!(
                            "{at}: “{id}” is working; only the user archives a running session"
                        ));
                    }
                    SessionStatus::Waiting => {
                        return Err(format!(
                            "{at}: “{id}” is waiting for the user; only the user archives a running session"
                        ));
                    }
                    SessionStatus::Done => {}
                }
                let mut effects = Effects::default();
                archive_node(board, id, now, &mut effects);
                out.stop.extend(effects.stop);
            }
            Kind::Note => {
                board.notes.shift_remove(id);
            }
            Kind::Shape => {
                board.shapes.shift_remove(id);
            }
            Kind::Link => {
                board.links.shift_remove(id);
            }
            Kind::Frame => {
                board.sections.shift_remove(id);
                for node in board.nodes.values_mut() {
                    if node.section_id.as_deref() == Some(id.as_str()) {
                        node.section_id = None;
                    }
                }
            }
            Kind::Doc => docs.push(id.clone()),
            Kind::View => {
                if !out.views.contains(id) {
                    out.views.push(id.clone());
                }
            }
            Kind::Rail => unreachable!("refused above"),
        }
    }
    out.docs.extend(remove_docs(board, &docs));
    prune_links(board);
    prune_groups(board);
    Ok(())
}

/// What the call did, for Claude: the ids it changed or added, archived
/// and deleted, and the groups it made or changed, each list left out when
/// it's empty.
fn answer(change: &Change, views: &[String]) -> Value {
    let archived: Vec<String> = change
        .cards
        .iter()
        .filter_map(|edit| match edit {
            (Some(b), Some(a)) if !b.archived && a.archived => Some(a.session_id.clone()),
            _ => None,
        })
        .collect();
    let changed: Vec<String> = change
        .touched()
        .into_iter()
        .filter(|id| !archived.contains(id))
        .collect();
    fn gone<T: nodus_board::drawing::Thing>(edits: &[(Option<T>, Option<T>)], out: &mut Vec<String>) {
        out.extend(edits.iter().filter_map(|(b, a)| match (b, a) {
            (Some(b), None) => Some(b.key().to_owned()),
            _ => None,
        }));
    }
    let mut deleted = Vec::new();
    gone(&change.notes, &mut deleted);
    gone(&change.shapes, &mut deleted);
    gone(&change.links, &mut deleted);
    gone(&change.frames, &mut deleted);
    gone(&change.docs, &mut deleted);
    deleted.extend(views.iter().cloned());
    let groups: Vec<&Vec<String>> = change
        .groups
        .iter()
        .filter_map(|(_, a)| a.as_ref().map(|g| &g.members))
        .collect();
    let mut out = json!({ "changed": changed });
    if !archived.is_empty() {
        out["archived"] = json!(archived);
    }
    if !deleted.is_empty() {
        out["deleted"] = json!(deleted);
    }
    if !groups.is_empty() {
        out["groups"] = json!(groups);
    }
    out
}

/// Makes the changes `args` gives, for the session `self_id` (whose
/// starter, on a server, owns what it adds, SRV-183), or none of them.
/// `status` is a session's, which a running card's archiving waits on.
pub(crate) fn change(
    board: &mut BoardState,
    self_id: &str,
    starter: Option<&str>,
    args: &Value,
    status: &dyn Fn(&str) -> SessionStatus,
    now: f64,
) -> Result<Changed, String> {
    let items = match args.get("changes") {
        Some(Value::Array(items)) if !items.is_empty() => items,
        None | Some(Value::Null | Value::Array(_)) => {
            return Err("Nothing to change: give changes, a list of what to do to which ids from list_board".into());
        }
        Some(_) => return Err("changes must be a list".into()),
    };
    if items.len() > MAX_CHANGES {
        return Err(format!("changes can hold at most {MAX_CHANGES} changes"));
    }
    let mut copy = board.clone();
    let mut out = Changed::default();
    for (i, item) in items.iter().enumerate() {
        let at = format!("changes[{i}]");
        object(item, &at)?;
        let Some(does) = string(item, "do", &at)? else {
            return Err(format!("{at}: do is required: {}", either(&DOES)));
        };
        let b = &mut copy;
        match does {
            "link" => link(b, self_id, starter, item, &at, now)?,
            "unlink" => unlink(b, self_id, item, &at)?,
            _ if DOES.contains(&does) => {
                let named = ids(
                    b,
                    self_id,
                    item,
                    &at,
                    if matches!(does, "line_up" | "group") { 2 } else { 1 },
                )?;
                match does {
                    "move" => move_things(b, &named, item, &at)?,
                    "resize" => resize(b, &named, item, &at)?,
                    "line_up" => line_up(b, &named, item, &at)?,
                    "color" => recolor(b, &named, item, &at)?,
                    "restyle" => restyle(b, &named, item, &at)?,
                    "group" => group(b, &named, &at, now)?,
                    "ungroup" => ungroup(b, &named, &at)?,
                    "frame" => into_frame(b, self_id, &named, item, &at)?,
                    _ => remove(b, self_id, &named, status, &at, now, &mut out)?,
                }
            }
            _ => return Err(format!("{at}: do must be {}", either(&DOES))),
        }
    }
    let change = Change::between_states(board, &copy);
    *board = copy;
    out.answer = answer(&change, &out.views);
    Ok(out)
}
