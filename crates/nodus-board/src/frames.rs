//! Frames and groups (spec 17), added after 1.0.14.
//!
//! A frame is a named box on the board, stored as a section: what lies in it
//! (the centre inside) moves with it, and it keeps its size as they move,
//! growing only round one let go of partly past its edges (FRAME-016). A
//! group glues things together so they're selected and moved as one; it
//! isn't drawn. What the window sends is checked here before it's kept.

use nodus_domain::js;
use nodus_domain::{BoardGroup, BoardSection, FolderColor, Rect, SessionCard, SessionStatus};
use nodus_store::BoardState;
use serde_json::{Map, Value};

use crate::geometry::{
    CARD_H, CARD_W, EXPANDED_W, GAP, NEW_CARD_H, Point, Size, card_size, dock_rect, find_free_spot, intersects,
};
use crate::notes::obstacles;
use crate::shapes::holds;

/// What a group can hold: anything on the board but a rail (RAIL-020),
/// and a button's pill, which links don't hold (BTN-025).
fn groupable(board: &BoardState, id: &str) -> bool {
    (holds(board, id) || board.tiles.contains_key(id)) && !board.rails.contains_key(id)
}

/// A frame's header strip, its handle, and the room left round what it holds.
pub const FRAME_HEADER_H: f64 = 44.0;
pub const FRAME_PAD: f64 = 24.0;
/// The smallest and largest a frame is.
pub const FRAME_MIN_W: f64 = 200.0;
pub const FRAME_MIN_H: f64 = 120.0;
pub const FRAME_MAX: f64 = 40_000.0;
/// How many things a group holds at most, and groups a board keeps.
pub const GROUP_MAX_MEMBERS: usize = 2000;
pub const MAX_GROUPS: usize = 2000;

/// The longest id kept, as shapes'.
const MAX_ID: usize = 64;

fn id_ok(id: &str) -> bool {
    !id.is_empty() && js::utf16_len(id) <= MAX_ID
}

/// `frameAround`: the frame around `rects`, or an empty one-card frame at
/// `corner` (BOARD-081).
pub fn frame_around(corner: Point, rects: &[Rect]) -> Rect {
    if rects.is_empty() {
        return Rect {
            x: corner.x,
            y: corner.y,
            w: FRAME_PAD * 2.0 + CARD_W,
            h: FRAME_HEADER_H + CARD_H + FRAME_PAD,
        };
    }
    let x = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
    let y = rects.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
    let right = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
    let bottom = rects.iter().map(|r| r.y + r.h).fold(f64::NEG_INFINITY, f64::max);
    Rect {
        x: x - FRAME_PAD,
        y: y - FRAME_HEADER_H,
        w: right - x + FRAME_PAD * 2.0,
        h: bottom - y + FRAME_HEADER_H + FRAME_PAD,
    }
}

/// FRAME-002, FRAME-003: where a frame is. One saved before frames had a
/// size is drawn round `members`, the cards that name it in `sectionId`, as
/// sections were.
pub fn frame_rect(section: &BoardSection, members: &[Rect]) -> Rect {
    match (section.w, section.h) {
        (Some(w), Some(h)) => Rect {
            x: section.x,
            y: section.y,
            w,
            h,
        },
        _ => frame_around(
            Point {
                x: section.x,
                y: section.y,
            },
            members,
        ),
    }
}

/// FRAME-010: whether something at `r` is in a frame at `frame`: its centre
/// is, edges counting.
pub fn holds_centre(frame: Rect, r: Rect) -> bool {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    cx >= frame.x && cx <= frame.x + frame.w && cy >= frame.y && cy <= frame.y + frame.h
}

/// A frame (stored as a section) with its box and the active cards in it.
#[derive(Debug, Clone, PartialEq)]
pub struct SectionView {
    pub section: BoardSection,
    pub frame: Rect,
    /// Indices into the board's cards: the active ones whose centre is in it.
    pub members: Vec<usize>,
}

/// Every frame with its box and the active cards in it, oldest first
/// (FRAME-002, FRAME-003, FRAME-010), as the Mac's board and the phone's
/// draw them (27 MOB-209). One saved before frames had a size is drawn
/// round the cards that name it, as sections were (BOARD-081).
pub fn section_views(sections: &[BoardSection], cards: &[SessionCard]) -> Vec<SectionView> {
    let card_rect = |c: &SessionCard| {
        let size = card_size(Some(&c.node));
        Rect {
            x: c.node.x,
            y: c.node.y,
            w: size.w,
            h: size.h,
        }
    };
    sections
        .iter()
        .map(|section| {
            let named: Vec<Rect> = cards
                .iter()
                .filter(|c| !c.node.archived && c.node.section_id.as_deref() == Some(section.id.as_str()))
                .map(card_rect)
                .collect();
            let frame = frame_rect(section, &named);
            let members = cards
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.node.archived && holds_centre(frame, card_rect(c)))
                .map(|(i, _)| i)
                .collect();
            SectionView {
                frame,
                section: section.clone(),
                members,
            }
        })
        .collect()
}

/// `sectionStatus` (BOARD-083): a frame's mark, waiting before working,
/// from the cards in it; none while none of them works or waits.
pub fn section_status<'a>(members: impl IntoIterator<Item = &'a SessionCard> + Clone) -> Option<SessionStatus> {
    if members.clone().into_iter().any(|c| c.status == SessionStatus::Waiting) {
        Some(SessionStatus::Waiting)
    } else if members.into_iter().any(|c| c.status == SessionStatus::Working) {
        Some(SessionStatus::Working)
    } else {
        None
    }
}

/// The frames on a stored board, with where each is, oldest first.
pub fn board_frames(board: &BoardState) -> Vec<(&BoardSection, Rect)> {
    let mut sections: Vec<&BoardSection> = board.sections.values().collect();
    sections.sort_by(|a, b| {
        a.created_at
            .partial_cmp(&b.created_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    sections
        .into_iter()
        .map(|s| {
            let members: Vec<Rect> = board
                .nodes
                .values()
                .filter(|n| !n.archived && n.section_id.as_deref() == Some(s.id.as_str()))
                .map(|n| {
                    let size = card_size(Some(n));
                    Rect {
                        x: n.x,
                        y: n.y,
                        w: size.w,
                        h: size.h,
                    }
                })
                .collect();
            (s, frame_rect(s, &members))
        })
        .collect()
}

/// The frame something at `r` is in: the smallest that holds its centre.
pub fn frame_holding<'a>(frames: &[(&'a BoardSection, Rect)], r: Rect) -> Option<&'a BoardSection> {
    frames
        .iter()
        .filter(|(_, f)| holds_centre(*f, r))
        .min_by(|a, b| {
            (a.1.w * a.1.h)
                .partial_cmp(&(b.1.w * b.1.h))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(s, _)| *s)
}

/// A frame's size, kept within bounds; none for one that isn't a number.
pub fn clamp_frame(w: f64, h: f64) -> Option<(f64, f64)> {
    (w.is_finite() && h.is_finite()).then(|| {
        (
            js::round(w.clamp(FRAME_MIN_W, FRAME_MAX)),
            js::round(h.clamp(FRAME_MIN_H, FRAME_MAX)),
        )
    })
}

/// FRAME-005: a new empty frame holds one new session's card.
pub const NEW_FRAME_SIZE: Size = Size {
    w: EXPANDED_W + 2.0 * FRAME_PAD,
    h: NEW_CARD_H + FRAME_HEADER_H + FRAME_PAD,
};
/// Framing tidies things at most this many to a row.
const GROUP_MAX_COLS: f64 = 4.0;

/// FRAME-021: a new frame's colour: the first folder colour no frame has
/// yet, else the next round the list.
pub fn next_frame_color(used: &[FolderColor]) -> FolderColor {
    let distinct_count = FolderColor::ALL.iter().filter(|c| used.contains(c)).count();
    FolderColor::ALL
        .iter()
        .copied()
        .find(|c| !used.contains(c))
        .unwrap_or(FolderColor::ALL[distinct_count % FolderColor::ALL.len()])
}

fn rect_at(p: Point, size: Size) -> Rect {
    Rect {
        x: p.x,
        y: p.y,
        w: size.w,
        h: size.h,
    }
}

/// FRAME-020: the frame for a new frame round `items` (each by id, where it
/// is), and where each one goes when they had to be tidied: when the frame
/// round them would cross something else (`others`) or come near a `zone`,
/// they're packed in rows, in reading order, at the nearest free spot. A
/// row holds up to four, as `layoutGroup` laid cards out (BOARD-088).
pub fn layout_frame(items: &[(String, Rect)], others: &[Rect], zones: &[Rect]) -> (Rect, Vec<(String, Point)>) {
    let rects: Vec<Rect> = items.iter().map(|(_, r)| *r).collect();
    let around = frame_around(Point { x: 0.0, y: 0.0 }, &rects);
    let clear =
        !others.iter().any(|o| intersects(*o, around, 0.0)) && !zones.iter().any(|z| intersects(*z, around, GAP));
    if clear || items.is_empty() {
        return (around, Vec::new());
    }
    let n = items.len() as f64;
    let cols = GROUP_MAX_COLS.min(n.sqrt().ceil()) as usize;
    let tallest = rects.iter().map(|r| r.h).fold(f64::NEG_INFINITY, f64::max);
    // Reading order: rows top to bottom, then left to right (a stable sort).
    let row = |r: &Rect| js::round(r.y / (tallest + GAP));
    let mut sorted: Vec<&(String, Rect)> = items.iter().collect();
    sorted.sort_by(|(_, a), (_, b)| {
        let d = row(a) - row(b);
        let d = if d != 0.0 { d } else { a.x - b.x };
        d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
    });
    // Each row as wide as its things and as tall as its tallest.
    let mut offsets: Vec<(String, Point)> = Vec::new();
    let (mut y, mut width) = (0.0f64, 0.0f64);
    for chunk in sorted.chunks(cols) {
        let mut x = 0.0;
        for (id, r) in chunk {
            offsets.push((id.clone(), Point { x, y }));
            x += r.w + GAP;
        }
        width = width.max(x - GAP);
        y += chunk.iter().map(|(_, r)| r.h).fold(0.0, f64::max) + GAP;
    }
    let size = Size {
        w: FRAME_PAD * 2.0 + width,
        h: FRAME_HEADER_H + (y - GAP) + FRAME_PAD,
    };
    let mut obstacles = others.to_vec();
    obstacles.extend_from_slice(zones);
    let corner = find_free_spot(
        Point {
            x: around.x,
            y: around.y,
        },
        &obstacles,
        None,
        size,
    );
    let positions = offsets
        .into_iter()
        .map(|(id, o)| {
            (
                id,
                Point {
                    x: js::round(corner.x + FRAME_PAD + o.x),
                    y: js::round(corner.y + FRAME_HEADER_H + o.y),
                },
            )
        })
        .collect();
    (
        Rect {
            x: corner.x,
            y: corner.y,
            w: size.w,
            h: size.h,
        },
        positions,
    )
}

/// `spotInSection` (BOARD-097, FRAME-024): where something of `size` goes in
/// a frame: the first free slot of a grid from its top-left corner, rows on
/// past its bottom when it's full (the frame then grows to hold it). Free
/// is as `findFreeSpot` has it, so a card started there stays there.
pub fn spot_in_section(frame: Rect, obstacles: &[Rect], avoid: Option<Rect>, size: Size) -> Point {
    let step_x = size.w + GAP;
    let step_y = size.h + GAP;
    let cols = 1f64.max(((frame.w - FRAME_PAD * 2.0 + GAP) / step_x).floor()) as usize;
    let at = |row: usize, col: usize| Point {
        x: frame.x + FRAME_PAD + col as f64 * step_x,
        y: frame.y + FRAME_HEADER_H + row as f64 * step_y,
    };
    let blocked = |p: Point| {
        let r = rect_at(p, size);
        avoid.is_some_and(|a| intersects(r, a, GAP)) || obstacles.iter().any(|o| intersects(r, *o, GAP / 2.0))
    };
    (0..40)
        .flat_map(|row| (0..cols).map(move |col| (row, col)))
        .map(|(row, col)| at(row, col))
        .find(|p| !blocked(*p))
        .unwrap_or_else(|| at(40, 0))
}

/// FRAME-024: a frame grown, keeping its corner, to hold `r` put in it at
/// a spot from [`spot_in_section`], with room at its sides and bottom.
pub fn grown_to_hold(frame: Rect, r: Rect) -> Rect {
    Rect {
        w: frame.w.max(r.x - frame.x + r.w + FRAME_PAD),
        h: frame.h.max(r.y - frame.y + r.h + FRAME_PAD),
        ..frame
    }
}

/// FRAME-016: a frame grown round `r`, something let go of in it. Each side
/// `r` crosses goes out to leave [`FRAME_PAD`] round it, and the top to
/// leave the header above it, `r` over the header counting as past the top.
/// The sides it doesn't cross stay put, so a frame holding all of `r` stays
/// as it was. Never past [`FRAME_MAX`].
pub fn grown_round(frame: Rect, r: Rect) -> Rect {
    let (right, bottom) = (frame.x + frame.w, frame.y + frame.h);
    let x = if r.x < frame.x { r.x - FRAME_PAD } else { frame.x };
    let y = if r.y < frame.y + FRAME_HEADER_H {
        r.y - FRAME_HEADER_H
    } else {
        frame.y
    };
    let right = if r.x + r.w > right {
        r.x + r.w + FRAME_PAD
    } else {
        right
    };
    let bottom = if r.y + r.h > bottom {
        r.y + r.h + FRAME_PAD
    } else {
        bottom
    };
    Rect {
        x,
        y,
        w: (right - x).min(FRAME_MAX),
        h: (bottom - y).min(FRAME_MAX),
    }
}

/// FRAME-016: the frames `frames` (id, box) that grow round things let go
/// of, each `(judged, rect)`: a thing is in the smallest frame `judged`'s
/// centre is in as the frames were (FRAME-010), which grows round `rect`
/// ([`grown_round`]). A frame that grows out of the smallest one it was
/// wholly inside grows that one round its new box in turn. Each frame that
/// changed, with its new box rounded, in `frames`' order.
pub fn grow_frames(frames: &[(String, Rect)], things: &[(Rect, Rect)]) -> Vec<(String, Rect)> {
    let area = |r: Rect| r.w * r.h;
    let smallest = |skip: Option<usize>, fits: &dyn Fn(Rect) -> bool| {
        frames
            .iter()
            .enumerate()
            .filter(|&(i, (_, f))| Some(i) != skip && fits(*f))
            .min_by(|a, b| area(a.1.1).total_cmp(&area(b.1.1)))
            .map(|(i, _)| i)
    };
    let mut boxes: Vec<Rect> = frames.iter().map(|(_, f)| *f).collect();
    for &(judged, r) in things {
        if let Some(i) = smallest(None, &|f| holds_centre(f, judged)) {
            boxes[i] = grown_round(boxes[i], r);
        }
    }
    // Smallest first, so a frame has grown round the ones inside it before
    // its own turn.
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|&a, &b| area(frames[a].1).total_cmp(&area(frames[b].1)));
    for i in order {
        let was = frames[i].1;
        if boxes[i] == was {
            continue;
        }
        if let Some(p) = smallest(Some(i), &|f| wholly_in(f, was))
            && !wholly_in(boxes[p], boxes[i])
        {
            boxes[p] = grown_round(boxes[p], boxes[i]);
        }
    }
    frames
        .iter()
        .zip(boxes)
        .filter(|((_, was), b)| b != was)
        .map(|((id, _), b)| {
            let b = Rect {
                x: js::round(b.x),
                y: js::round(b.y),
                w: js::round(b.w),
                h: js::round(b.h),
            };
            (id.clone(), b)
        })
        .collect()
}

const AT: &str =
    "at must be {\"x\": …, \"y\": …} in board coordinates as list_board gives them, or a frame’s id from list_board";

/// Where a board tool puts what it makes when its `at` says (RAIL-151,
/// TOOL-117): near a point, or inside a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum At {
    Point(Point),
    Frame(String),
}

/// A board tool's `at`: `{x, y}` in board coordinates as list_board gives
/// them, or a frame's id from list_board; none when it's left out.
pub fn tool_at(board: &BoardState, args: &Value) -> Result<Option<At>, String> {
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
        Some(Value::String(id)) if holds(board, id) || id == "self" => Err(format!(
            "at: “{id}” isn’t a frame; at takes a frame’s id from list_board, or {{\"x\": …, \"y\": …}}"
        )),
        Some(Value::String(id)) if !id.is_empty() => Err(format!(
            "at: there’s no frame with the id “{id}” on this board; list_board lists the frames"
        )),
        Some(_) => Err(AT.into()),
    }
}

fn wholly_in(outer: Rect, r: Rect) -> bool {
    r.x >= outer.x && r.y >= outer.y && r.x + r.w <= outer.x + outer.w && r.y + r.h <= outer.y + outer.h
}

/// FRAME-024 for a board tool's `at`: the first free slot for something of
/// `size` inside the frame `id`, clear of what's on the board and of the
/// frames inside it (those round it aren't in the way), and the frame grown
/// to hold it when it must grow. `what` is what goes in, for the error when
/// it can't grow enough: `a rail`.
pub fn slot_in_frame(board: &BoardState, id: &str, size: Size, what: &str) -> Result<(Point, Option<Rect>), String> {
    let frames = board_frames(board);
    let Some(outer) = frames.iter().find(|(s, _)| s.id == id).map(|(_, r)| *r) else {
        return Err(format!("at: there’s no frame with the id “{id}” on this board"));
    };
    let mut around = obstacles(board, None);
    around.extend(board.goals.values().map(nodus_domain::BoardGoal::rect));
    around.extend(
        frames
            .iter()
            .filter(|(s, r)| s.id != id && wholly_in(outer, *r))
            .map(|(_, r)| *r),
    );
    let spot = spot_in_section(outer, &around, Some(dock_rect(board.archive)), size);
    let grown = grown_to_hold(
        outer,
        Rect {
            x: spot.x,
            y: spot.y,
            w: size.w,
            h: size.h,
        },
    );
    if grown.w > FRAME_MAX || grown.h > FRAME_MAX {
        return Err(format!("at: the frame “{id}” has no room left for {what}"));
    }
    Ok((spot, (grown != outer).then_some(grown)))
}

/// Where a board tool puts something of `size` that sits on the board as a
/// card does (TOOL-117, RAIL-152): beside the caller's card, near a point,
/// or in a frame's first free slot, clear of what a coordinator's session
/// keeps clear of (COORD-051) and of goals; and the frame grown to hold it.
/// `what` is what goes in, as [`slot_in_frame`] says it.
pub fn place_by_tool(
    board: &BoardState,
    by: &str,
    at: Option<&At>,
    size: Size,
    what: &str,
) -> Result<(Point, Option<(String, Rect)>), String> {
    let mut around = obstacles(board, None);
    around.extend(board.goals.values().map(nodus_domain::BoardGoal::rect));
    match at {
        None => Ok((crate::shapes::place_beside_session(board, by, size, &around), None)),
        Some(At::Point(p)) => {
            let near = Point {
                x: js::round(p.x),
                y: js::round(p.y),
            };
            Ok((
                find_free_spot(near, &around, Some(dock_rect(board.archive)), size),
                None,
            ))
        }
        Some(At::Frame(id)) => {
            let (spot, grown) = slot_in_frame(board, id, size, what)?;
            Ok((spot, grown.map(|grown| (id.clone(), grown))))
        }
    }
}

/// A frame grown by [`slot_in_frame`], as the board keeps it.
pub fn grow_frame(board: &mut BoardState, id: &str, grown: Rect) {
    if let Some(s) = board.sections.get_mut(id) {
        (s.x, s.y) = (grown.x, grown.y);
        s.w = Some(js::round(grown.w));
        s.h = Some(js::round(grown.h));
    }
}

/// The group worth keeping, cleaned up: each member once, two or more of
/// them; none when it's malformed.
pub fn clean_group(group: &BoardGroup) -> Option<BoardGroup> {
    if !id_ok(&group.id) {
        return None;
    }
    let mut members: Vec<String> = Vec::new();
    for m in &group.members {
        if id_ok(m) && !members.contains(m) && members.len() < GROUP_MAX_MEMBERS {
            members.push(m.clone());
        }
    }
    (members.len() >= 2).then(|| BoardGroup {
        id: group.id.clone(),
        members,
        created_at: group.created_at,
        extra: Map::new(),
    })
}

/// GROUP-030: keeps these groups, new or changed. A thing is in one group
/// at most, so the last one saved with it takes it from any other; members
/// that aren't on the board are left out.
pub fn save_groups(board: &mut BoardState, groups: &[BoardGroup], now: f64) {
    for group in groups {
        let Some(mut clean) = clean_group(group) else {
            continue;
        };
        clean.members.retain(|m| groupable(board, m));
        if clean.members.len() < 2 {
            continue;
        }
        match board.groups.get(&clean.id) {
            Some(stored) => {
                clean.created_at = stored.created_at;
                clean.extra.clone_from(&stored.extra);
            }
            None => {
                if board.groups.values().count() >= MAX_GROUPS {
                    continue;
                }
                if !clean.created_at.is_finite() || clean.created_at <= 0.0 {
                    clean.created_at = now;
                }
            }
        }
        for other in board.groups.values_mut() {
            if other.id != clean.id {
                other.members.retain(|m| !clean.members.contains(m));
            }
        }
        board.groups.insert(clean.id.clone(), clean);
    }
    prune_groups(board);
}

/// GROUP-031: takes groups off the board; what was in them stays.
pub fn remove_groups(board: &mut BoardState, ids: &[String]) {
    for id in ids {
        board.groups.shift_remove(id);
    }
}

/// GROUP-032: members that left the board go from their groups, and a group
/// left with fewer than two goes.
pub fn prune_groups(board: &mut BoardState) {
    let kept: Vec<(String, Vec<String>)> = board
        .groups
        .values()
        .map(|g| {
            (
                g.id.clone(),
                g.members.iter().filter(|m| groupable(board, m)).cloned().collect(),
            )
        })
        .collect();
    for (id, members) in kept {
        if members.len() < 2 {
            board.groups.shift_remove(&id);
        } else if let Some(g) = board.groups.get_mut(&id) {
            g.members = members;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::{BoardNote, FolderColor};

    fn note(id: &str) -> BoardNote {
        BoardNote {
            id: id.into(),
            text: String::new(),
            color: FolderColor::Yellow,
            x: 0.0,
            y: 0.0,
            w: None,
            h: None,
            session_id: None,
            from: None,
            from_project: None,
            from_title: None,
            created_at: 1.0,
            extra: Map::new(),
        }
    }

    fn board(notes: &[&str]) -> BoardState {
        let mut b = BoardState::default();
        for id in notes {
            b.notes.insert((*id).to_owned(), note(id));
        }
        b
    }

    fn group(id: &str, members: &[&str]) -> BoardGroup {
        BoardGroup {
            id: id.into(),
            members: members.iter().map(|m| (*m).to_owned()).collect(),
            created_at: 0.0,
            extra: Map::new(),
        }
    }

    fn members(b: &BoardState, id: &str) -> Option<Vec<String>> {
        b.groups.get(id).map(|g| g.members.clone())
    }

    #[test]
    fn keeps_a_group_of_two_or_more_things_on_the_board() {
        let mut b = board(&["a", "b", "c"]);
        save_groups(&mut b, &[group("g", &["a", "b", "a", "gone"])], 5.0);
        assert_eq!(members(&b, "g"), Some(vec!["a".into(), "b".into()]));
        assert_eq!(b.groups.get("g").map(|g| g.created_at), Some(5.0));
        // One thing alone isn't a group.
        save_groups(&mut b, &[group("h", &["c", "gone"])], 6.0);
        assert_eq!(members(&b, "h"), None);
    }

    #[test]
    fn takes_a_thing_from_the_group_it_was_in() {
        let mut b = board(&["a", "b", "c", "d"]);
        save_groups(&mut b, &[group("g", &["a", "b", "c"])], 1.0);
        save_groups(&mut b, &[group("h", &["c", "d"])], 2.0);
        assert_eq!(members(&b, "g"), Some(vec!["a".into(), "b".into()]));
        // A group left with one goes.
        save_groups(&mut b, &[group("i", &["b", "d"])], 3.0);
        assert_eq!(members(&b, "g"), None);
        assert_eq!(members(&b, "h"), None);
        assert_eq!(members(&b, "i"), Some(vec!["b".into(), "d".into()]));
    }

    #[test]
    fn btn_025_a_group_glues_a_button_that_links_dont_hold() {
        let mut b = board(&["a"]);
        let tile = serde_json::from_value(serde_json::json!({ "id": "btn", "x": 0, "y": 0, "createdAt": 0 })).unwrap();
        b.tiles.insert("btn".into(), tile);
        save_groups(&mut b, &[group("g", &["a", "btn"])], 1.0);
        assert_eq!(members(&b, "g"), Some(vec!["a".into(), "btn".into()]));
        assert!(!holds(&b, "btn"), "links don't hold a pill");
        // Its button deleted, it leaves the group, which goes.
        b.tiles.shift_remove("btn");
        prune_groups(&mut b);
        assert!(b.groups.is_empty());
    }

    #[test]
    fn prunes_what_left_the_board() {
        let mut b = board(&["a", "b", "c"]);
        save_groups(&mut b, &[group("g", &["a", "b", "c"])], 1.0);
        b.notes.shift_remove("c");
        prune_groups(&mut b);
        assert_eq!(members(&b, "g"), Some(vec!["a".into(), "b".into()]));
        b.notes.shift_remove("b");
        prune_groups(&mut b);
        assert!(b.groups.is_empty());
    }

    #[test]
    fn frames_keep_their_size_or_wrap_their_old_cards() {
        let mut s = BoardSection {
            id: "s".into(),
            name: String::new(),
            color: FolderColor::Blue,
            x: 10.0,
            y: 20.0,
            w: None,
            h: None,
            created_at: 0.0,
            extra: Map::new(),
        };
        let card = Rect {
            x: 100.0,
            y: 100.0,
            w: 288.0,
            h: 216.0,
        };
        assert_eq!(
            frame_rect(&s, &[card]),
            Rect {
                x: 76.0,
                y: 56.0,
                w: 336.0,
                h: 284.0
            }
        );
        assert_eq!(
            frame_rect(&s, &[]),
            Rect {
                x: 10.0,
                y: 20.0,
                w: 336.0,
                h: 284.0
            }
        );
        s.w = Some(900.0);
        s.h = Some(500.0);
        assert_eq!(
            frame_rect(&s, &[card]),
            Rect {
                x: 10.0,
                y: 20.0,
                w: 900.0,
                h: 500.0
            }
        );
        assert!(holds_centre(frame_rect(&s, &[]), card));
        assert_eq!(clamp_frame(10.0, 1e9), Some((FRAME_MIN_W, FRAME_MAX)));
        assert_eq!(clamp_frame(f64::NAN, 1.0), None);
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    const FRAME: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 800.0,
        h: 600.0,
    };

    #[test]
    fn frame_016_a_frame_grows_round_what_crosses_its_edges() {
        // All inside, clear of the header: as it was.
        assert_eq!(grown_round(FRAME, rect(100.0, 100.0, 200.0, 200.0)), FRAME);
        // Half past the right edge: that side goes out, the rest stay.
        assert_eq!(
            grown_round(FRAME, rect(700.0, 100.0, 200.0, 200.0)),
            rect(0.0, 0.0, 924.0, 600.0)
        );
        // Past the bottom.
        assert_eq!(
            grown_round(FRAME, rect(100.0, 500.0, 200.0, 200.0)),
            rect(0.0, 0.0, 800.0, 724.0)
        );
        // Past the left: the corner moves, the right edge stays.
        assert_eq!(
            grown_round(FRAME, rect(-100.0, 100.0, 200.0, 200.0)),
            rect(-124.0, 0.0, 924.0, 600.0)
        );
        // Over the header, or above the top: the header clears it.
        assert_eq!(
            grown_round(FRAME, rect(100.0, 20.0, 200.0, 200.0)),
            rect(0.0, -24.0, 800.0, 624.0)
        );
        assert_eq!(
            grown_round(FRAME, rect(100.0, -100.0, 200.0, 200.0)),
            rect(0.0, -144.0, 800.0, 744.0)
        );
        // Past a corner: both sides.
        assert_eq!(
            grown_round(FRAME, rect(700.0, 500.0, 200.0, 200.0)),
            rect(0.0, 0.0, 924.0, 724.0)
        );
        // Never past the largest frame.
        assert_eq!(grown_round(FRAME, rect(100.0, 100.0, 50_000.0, 200.0)).w, FRAME_MAX);
    }

    #[test]
    fn frame_016_only_the_frame_a_thing_lands_in_grows() {
        let frames = vec![
            ("big".to_owned(), rect(0.0, 0.0, 2000.0, 1500.0)),
            ("small".to_owned(), rect(100.0, 100.0, 800.0, 600.0)),
            ("apart".to_owned(), rect(3000.0, 0.0, 800.0, 600.0)),
        ];
        let at = |r: Rect| (r, r);
        // Wholly inside: nothing grows.
        assert!(grow_frames(&frames, &[at(rect(200.0, 200.0, 100.0, 100.0))]).is_empty());
        // Its centre outside every frame: it left, so nothing grows.
        assert!(grow_frames(&frames, &[at(rect(2400.0, 100.0, 200.0, 200.0))]).is_empty());
        // Centre in both: the smallest grows, still inside the big one.
        assert_eq!(
            grow_frames(&frames, &[at(rect(800.0, 200.0, 200.0, 100.0))]),
            [("small".to_owned(), rect(100.0, 100.0, 924.0, 600.0))]
        );
        // Two in one frame: it grows round both.
        assert_eq!(
            grow_frames(
                &frames,
                &[
                    at(rect(3700.0, 100.0, 200.0, 100.0)),
                    at(rect(3100.0, 500.0, 100.0, 200.0))
                ]
            ),
            [("apart".to_owned(), rect(3000.0, 0.0, 924.0, 724.0))]
        );
        // Judged where it was (a resize): it grows the frame it was in,
        // though its centre is now past the edge.
        assert_eq!(
            grow_frames(
                &frames,
                &[(rect(3600.0, 100.0, 100.0, 100.0), rect(3600.0, 100.0, 900.0, 100.0))]
            ),
            [("apart".to_owned(), rect(3000.0, 0.0, 1524.0, 600.0))]
        );
        // Unrounded edges are saved rounded.
        assert_eq!(
            grow_frames(&frames, &[at(rect(3699.6, 100.0, 200.0, 100.0))]),
            [("apart".to_owned(), rect(3000.0, 0.0, 924.0, 600.0))]
        );
    }

    #[test]
    fn frame_016_a_frame_grown_out_of_another_grows_that_one() {
        let frames = vec![
            ("outer".to_owned(), rect(0.0, 0.0, 1000.0, 800.0)),
            ("inner".to_owned(), rect(100.0, 100.0, 800.0, 600.0)),
        ];
        // The inner grows to 1024 across, past the outer's right edge.
        let thing = rect(800.0, 200.0, 200.0, 100.0);
        assert_eq!(
            grow_frames(&frames, &[(thing, thing)]),
            [
                ("outer".to_owned(), rect(0.0, 0.0, 1048.0, 800.0)),
                ("inner".to_owned(), rect(100.0, 100.0, 924.0, 600.0)),
            ]
        );
        // Still inside it: the outer stays.
        let thing = rect(750.0, 200.0, 200.0, 100.0);
        assert_eq!(
            grow_frames(&frames, &[(thing, thing)]),
            [("inner".to_owned(), rect(100.0, 100.0, 874.0, 600.0))]
        );
    }
}
