//! What `create_frame` does on a board (TOOL-116, FRAME-041), added after
//! 1.0.41: a named frame round things already there, as Put in a frame
//! makes one (FRAME-020), or an empty one beside the session's card, at a
//! point or inside another frame.
//!
//! As the drawing tools do, it checks everything it's given before it
//! changes anything, so a call that fails leaves the board as it was.

use std::collections::HashMap;

use nodus_board::frames::{
    FRAME_MAX, NEW_FRAME_SIZE, board_frames, clamp_frame, grown_to_hold, holds_centre, layout_frame, next_frame_color,
    spot_in_section,
};
use nodus_board::geometry::{Point, Size, dock_rect};
use nodus_board::shapes::{drawing_obstacles, holds, item_rect, new_id, place_beside_session};
use nodus_domain::{BoardSection, FolderColor, Rect, js};
use nodus_store::BoardState;
use serde_json::{Map, Value, json};

use crate::drawing::put_box;

/// What `around` names to mean the calling session's own card.
const SELF: &str = "self";
/// The longest name a session gives a frame, in UTF-16 units.
const NAME_MAX: usize = 80;
const AT: &str =
    "at must be {\"x\": …, \"y\": …} in board coordinates as list_board gives them, or a frame’s id from list_board";

/// Where something a frame can hold is: an active card, a free note, a
/// view, a shape or a doc, drawn (GROUP-002, DOC-023). A rail isn't put in
/// frames (RAIL-020).
pub(crate) fn frameable(board: &BoardState, id: &str) -> Option<Rect> {
    if board.rails.contains_key(id) {
        return None;
    }
    item_rect(board, id)
}

/// Everything on the board a frame can hold, by id, where it is.
pub(crate) fn things(board: &BoardState) -> Vec<(String, Rect)> {
    let ids = board
        .nodes
        .keys()
        .chain(board.notes.keys())
        .chain(board.views.keys())
        .chain(board.shapes.values().map(|s| &s.id))
        .chain(board.docs.values().map(|d| &d.id));
    ids.filter_map(|id| Some((id.clone(), frameable(board, id)?))).collect()
}

/// The frames on the board, by id, where each is.
pub(crate) fn frames(board: &BoardState) -> Vec<(String, Rect)> {
    board_frames(board)
        .into_iter()
        .map(|(s, r)| (s.id.clone(), r))
        .collect()
}

/// GROUP-010: `ids` and whatever drawn is glued to any of them, each once.
pub(crate) fn with_glued(board: &BoardState, ids: &[String]) -> Vec<String> {
    let mut out = ids.to_vec();
    for id in ids {
        for group in board.groups.values().filter(|g| g.members.contains(id)) {
            for member in &group.members {
                if !out.contains(member) && frameable(board, member).is_some() {
                    out.push(member.clone());
                }
            }
        }
    }
    out
}

fn wholly_in(outer: Rect, r: Rect) -> bool {
    r.x >= outer.x && r.y >= outer.y && r.x + r.w <= outer.x + outer.w && r.y + r.h <= outer.y + outer.h
}

/// FRAME-012: what the frame `id` at `frame` takes along when it moves:
/// what has its centre in it, the frames wholly inside it, and whatever is
/// glued to those.
pub(crate) fn carried(
    board: &BoardState,
    id: &str,
    frame: Rect,
    things: &[(String, Rect)],
    frames: &[(String, Rect)],
) -> Vec<String> {
    let inside: Vec<String> = things
        .iter()
        .filter(|(_, r)| holds_centre(frame, *r))
        .chain(frames.iter().filter(|(f, r)| f != id && wholly_in(frame, *r)))
        .map(|(id, _)| id.clone())
        .collect();
    with_glued(board, &inside)
}

/// Moves a card, note, view, shape, doc, frame or rail by (`dx`, `dy`), as
/// dragging it would save it.
pub(crate) fn move_by(board: &mut BoardState, id: &str, dx: f64, dy: f64) {
    let to = |x: f64, y: f64| (js::round(x + dx), js::round(y + dy));
    if let Some(n) = board.nodes.get_mut(id) {
        (n.x, n.y) = to(n.x, n.y);
    } else if let Some(n) = board.notes.get_mut(id) {
        (n.x, n.y) = to(n.x, n.y);
    } else if let Some(v) = board.views.get_mut(id) {
        (v.x, v.y) = to(v.x, v.y);
    } else if let Some(s) = board.shapes.get_mut(id) {
        (s.x, s.y) = to(s.x, s.y);
    } else if let Some(d) = board.docs.get_mut(id) {
        (d.x, d.y) = to(d.x, d.y);
    } else if let Some(s) = board.sections.get_mut(id) {
        (s.x, s.y) = to(s.x, s.y);
    } else if let Some(r) = board.rails.get_mut(id) {
        (r.x, r.y) = to(r.x, r.y);
    }
}

fn number(args: &Value, key: &str) -> Result<Option<f64>, String> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite())
            .map(Some)
            .ok_or_else(|| format!("{key} must be a number")),
    }
}

/// Where an empty frame goes: a point, or inside a frame, by its id.
enum At {
    Point(Point),
    Frame(String),
}

fn at(board: &BoardState, args: &Value) -> Result<Option<At>, String> {
    match args.get("at") {
        None | Some(Value::Null) => Ok(None),
        Some(at @ Value::Object(_)) => {
            let n = |key: &str| at.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
            match (n("x"), n("y")) {
                (Some(x), Some(y)) => Ok(Some(At::Point(Point { x, y }))),
                _ => Err(AT.into()),
            }
        }
        Some(Value::String(id)) if board.sections.contains_key(id.as_str()) => Ok(Some(At::Frame(id.clone()))),
        Some(Value::String(id)) if holds(board, id) || id == SELF => Err(format!(
            "at: “{id}” isn’t a frame; at takes a frame’s id from list_board, or {{\"x\": …, \"y\": …}}"
        )),
        Some(Value::String(id)) if !id.is_empty() => Err(format!(
            "at: there’s no frame with the id “{id}” on this board; list_board lists the frames"
        )),
        Some(_) => Err(AT.into()),
    }
}

/// `around`'s ids, checked, each once: "self" is the caller's card.
fn around(board: &BoardState, self_id: &str, args: &Value) -> Result<Vec<String>, String> {
    let items = match args.get("around") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("around must be a list of ids from list_board".into()),
    };
    let mut ids: Vec<String> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = format!("around[{i}]");
        let Some(name) = item.as_str().filter(|s| !s.is_empty()) else {
            return Err(format!("{at} must be an id from list_board, or “self”"));
        };
        let id = if name == SELF { self_id } else { name };
        let framed = board.sections.contains_key(id) || frameable(board, id).is_some();
        if !framed {
            let why = if name == SELF {
                "this session has no card on the board to frame".to_owned()
            } else if board.rails.contains_key(id) {
                format!("“{id}” is a rail, which can’t go in a frame")
            } else if board.links.contains_key(id) {
                format!("“{id}” is a link, which can’t go in a frame; frame what it joins")
            } else if board.ink.iter().flatten().any(|s| s.id == id) {
                format!("“{id}” is ink, which can’t go in a frame")
            } else if holds(board, id) {
                format!(
                    "“{id}” isn’t drawn on the board right now (an archived card, an action run or a note stuck to a card can’t go in a frame)"
                )
            } else {
                format!("there’s nothing with the id “{id}” on this board; list_board lists what’s there")
            };
            return Err(format!("{at}: {why}"));
        }
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_owned());
        }
    }
    Ok(ids)
}

/// Makes a frame for the session `self_id`, `args` as Claude gave them,
/// and returns its id and box, what it holds and what was moved.
pub(crate) fn create(board: &mut BoardState, self_id: &str, args: &Value, now: f64) -> Result<Value, String> {
    let name = match args.get("name") {
        Some(Value::String(name)) => js::trim(name).to_owned(),
        None | Some(Value::Null) => String::new(),
        Some(_) => return Err("name must be a string".into()),
    };
    if name.is_empty() {
        return Err("name is required: a few words for what the frame holds".into());
    }
    if js::utf16_len(&name) > NAME_MAX {
        return Err(format!("name is too long: at most {NAME_MAX} characters"));
    }
    let color = match args.get("color") {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_str().and_then(FolderColor::parse).ok_or_else(|| {
            let names: Vec<&str> = FolderColor::ALL.iter().map(|c| c.as_str()).collect();
            let (last, rest) = names.split_last().expect("colours");
            format!("color must be {} or {last}", rest.join(", "))
        })?),
    };
    let ids = around(board, self_id, args)?;
    let at = at(board, args)?;
    let (w, h) = (number(args, "w")?, number(args, "h")?);
    let frames = frames(board);
    let used: Vec<FolderColor> = board.sections.values().map(|s| s.color).collect();
    let color = color.unwrap_or_else(|| next_frame_color(&used));
    let mut out = Map::new();
    let section = if ids.is_empty() {
        let (w, h) = clamp_frame(w.unwrap_or(NEW_FRAME_SIZE.w), h.unwrap_or(NEW_FRAME_SIZE.h)).expect("finite");
        let size = Size { w, h };
        let corner = match at {
            Some(At::Point(p)) => p,
            Some(At::Frame(id)) => {
                let Some(&(_, outer)) = frames.iter().find(|(f, _)| *f == id) else {
                    return Err(format!("at: there’s no frame with the id “{id}” on this board"));
                };
                // FRAME-024: the first free slot inside it, which it grows
                // to hold; the frames round it aren't in the way.
                let mut obstacles: Vec<Rect> = things(board).into_iter().map(|(_, r)| r).collect();
                obstacles.extend(
                    frames
                        .iter()
                        .filter(|(f, r)| *f != id && !wholly_in(*r, outer))
                        .map(|(_, r)| *r),
                );
                let spot = spot_in_section(outer, &obstacles, Some(dock_rect(board.archive)), size);
                let grown = grown_to_hold(
                    outer,
                    Rect {
                        x: spot.x,
                        y: spot.y,
                        w,
                        h,
                    },
                );
                if grown.w > FRAME_MAX || grown.h > FRAME_MAX {
                    return Err(format!("at: the frame “{id}” has no room left for another"));
                }
                if let Some(s) = board.sections.get_mut(&id).filter(|_| grown != outer) {
                    (s.x, s.y) = (grown.x, grown.y);
                    s.w = Some(js::round(grown.w));
                    s.h = Some(js::round(grown.h));
                    out.insert("grew".into(), json!(id));
                }
                spot
            }
            // Beside the caller's card, as a drawing goes, clear of the
            // frames there too.
            None => {
                let mut obstacles = drawing_obstacles(board);
                obstacles.extend(frames.iter().map(|(_, r)| *r));
                place_beside_session(board, self_id, size, &obstacles)
            }
        };
        BoardSection {
            id: new_id(),
            name,
            color,
            x: js::round(corner.x),
            y: js::round(corner.y),
            w: Some(w),
            h: Some(h),
            created_at: now,
            extra: Map::new(),
        }
    } else {
        if at.is_some() || w.is_some() || h.is_some() {
            return Err(
                "A frame round things fits them where they are, so it takes no at, w or h; leave around out for an empty frame"
                    .into(),
            );
        }
        let ids = with_glued(board, &ids);
        let things = things(board);
        let rect_of = |id: &str| things.iter().chain(&frames).find(|(t, _)| t == id).map(|(_, r)| *r);
        // A frame being framed takes along what's in it (FRAME-012), the
        // biggest first, so what's in it isn't laid out on its own too.
        let mut framed: Vec<(String, Rect)> = frames.iter().filter(|(f, _)| ids.contains(f)).cloned().collect();
        framed.sort_by(|(_, a), (_, b)| {
            (b.w * b.h)
                .partial_cmp(&(a.w * a.h))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut riders: HashMap<String, Vec<String>> = HashMap::new();
        let mut riding: Vec<String> = Vec::new();
        for (id, r) in &framed {
            if riding.contains(id) {
                continue;
            }
            let along: Vec<String> = carried(board, id, *r, &things, &frames)
                .into_iter()
                .filter(|t| !riding.contains(t))
                .collect();
            riding.extend(along.iter().cloned());
            riders.insert(id.clone(), along);
        }
        let items: Vec<(String, Rect)> = ids
            .iter()
            .filter(|id| !riding.contains(id))
            .filter_map(|id| Some((id.clone(), rect_of(id)?)))
            .collect();
        let inside = |id: &String| ids.contains(id) || riding.contains(id);
        let others: Vec<Rect> = things.iter().filter(|(t, _)| !inside(t)).map(|(_, r)| *r).collect();
        let mut zones = vec![dock_rect(board.archive)];
        zones.extend(frames.iter().filter(|(f, _)| !inside(f)).map(|(_, r)| *r));
        let (frame, positions) = layout_frame(&items, &others, &zones);
        if frame.w > FRAME_MAX || frame.h > FRAME_MAX {
            return Err(format!(
                "around: a frame round all of them would be over {FRAME_MAX} units across; frame fewer"
            ));
        }
        // Everything checked: tidy them as Put in a frame does (FRAME-020).
        let mut moved: Vec<String> = Vec::new();
        for (id, p) in &positions {
            let Some(r) = rect_of(id) else { continue };
            let (dx, dy) = (p.x - r.x, p.y - r.y);
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            for along in std::iter::once(id).chain(riders.get(id).into_iter().flatten()) {
                move_by(board, along, dx, dy);
                moved.push(along.clone());
            }
        }
        out.insert("holds".into(), json!(ids));
        if !moved.is_empty() {
            out.insert("moved".into(), json!(moved));
        }
        let (w, h) = clamp_frame(frame.w, frame.h).expect("finite");
        BoardSection {
            id: new_id(),
            name,
            color,
            x: js::round(frame.x),
            y: js::round(frame.y),
            w: Some(w),
            h: Some(h),
            created_at: now,
            extra: Map::new(),
        }
    };
    let mut answer = json!({ "frame_id": section.id });
    put_box(
        &mut answer,
        Rect {
            x: section.x,
            y: section.y,
            w: section.w.unwrap_or_default(),
            h: section.h.unwrap_or_default(),
        },
    );
    for (key, value) in out {
        answer[key] = value;
    }
    board.sections.insert(section.id.clone(), section);
    Ok(answer)
}
