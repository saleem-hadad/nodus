//! What `create_rail` does on a board (RAIL-151), added after 1.0.41: a
//! rail made as New › Rail makes one (RAIL-002, RAIL-012), with the name,
//! job, processor and pace a session gives it and arrows to rails already
//! there, beside the session's card, near a point or inside a frame. A
//! brain, when it's asked for, is the core's to start, as `Give it a brain`
//! starts one (RAIL-120).
//!
//! As the drawing tools do, it checks everything it's given before it
//! changes anything, so a call that fails leaves the board as it was.

use nodus_domain::js::{self, trim};
use nodus_domain::{BoardLink, BoardRail, InkColor, LinkEnd, RailProcessor, Rect, Transfer};
use nodus_store::BoardState;
use serde_json::{Map, Value};

use super::order::Tickets;
use super::tools::{rail_json, rail_named, rails_of};
use super::{PACE_RANGE, SIZE, put_rail, rail_obstacles, rail_rects, room_for_a_rail};
use crate::board::Board;
use crate::frames::{FRAME_MAX, board_frames, grown_to_hold, spot_in_section};
use crate::geometry::{Point, dock_rect, find_free_spot};
use crate::notes::obstacles;
use crate::shapes::{MAX_LINKS, holds, new_id, place_beside_session, save_links};

const AT: &str =
    "at must be {\"x\": …, \"y\": …} in board coordinates as list_board gives them, or a frame’s id from list_board";
const AFTER: &str = "after must be a list of the rails its arrows lead to, each a rail’s name from list_rails or {\"rail\": …, \"transfer\": \"move\" or \"copy\"}";
const PROCESSOR: &str = "processor must be fresh (a fresh session for each ticket), session (one session takes them in turn) or none (no session: tickets pass straight on)";

/// What `create_rail` made: what it answers, the rail's id, and whether
/// it's to have a brain, which the core starts (RAIL-120).
#[derive(Debug)]
pub struct MadeRail {
    pub answer: Value,
    pub rail_id: String,
    pub brain: bool,
}

/// Where the call puts the rail: near a point, or inside a frame.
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
        Some(Value::String(id)) if holds(board, id) || id == "self" => Err(format!(
            "at: “{id}” isn’t a frame; at takes a frame’s id from list_board, or {{\"x\": …, \"y\": …}}"
        )),
        Some(Value::String(id)) if !id.is_empty() => Err(format!(
            "at: there’s no frame with the id “{id}” on this board; list_board lists the frames"
        )),
        Some(_) => Err(AT.into()),
    }
}

/// The name a call gives, trimmed: there, a string, at most 60 units, and
/// no other rail's on the board (case aside), so it names one rail to the
/// other rail tools.
fn name(board: &BoardState, args: &Value) -> Result<String, String> {
    let name = match args.get("name") {
        Some(Value::String(name)) => trim(name).to_owned(),
        None | Some(Value::Null) => String::new(),
        Some(_) => return Err("name must be a string".into()),
    };
    if name.is_empty() {
        return Err("name is required: a word or two for what the rail does, such as Review".into());
    }
    if js::utf16_len(&name) > BoardRail::NAME_MAX {
        return Err(format!("name is too long: at most {} characters", BoardRail::NAME_MAX));
    }
    let lower = name.to_lowercase();
    if let Some(taken) = board.rails.values().find(|r| trim(&r.name).to_lowercase() == lower) {
        return Err(format!(
            "There’s a rail called “{}” on this board already. Give this one another name, or use that one.",
            taken.name
        ));
    }
    Ok(name)
}

fn job(args: &Value) -> Result<Option<String>, String> {
    match args.get("job") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(job)) => {
            let job = trim(job);
            if js::utf16_len(job) > BoardRail::JOB_MAX {
                return Err(format!("job is too long: at most {} characters", BoardRail::JOB_MAX));
            }
            Ok(Some(job.to_owned()).filter(|j| !j.is_empty()))
        }
        Some(_) => Err("job must be a string: what the rail does with each ticket".into()),
    }
}

fn processor(args: &Value) -> Result<RailProcessor, String> {
    match args.get("processor") {
        None | Some(Value::Null) => Ok(RailProcessor::Fresh),
        Some(v) => v
            .as_str()
            .map(trim)
            .and_then(RailProcessor::parse)
            .ok_or_else(|| PROCESSOR.to_owned()),
    }
}

fn pace(args: &Value) -> Result<u32, String> {
    match args.get("pace") {
        None | Some(Value::Null) => Ok(BoardRail::PACE),
        Some(v) => v
            .as_f64()
            .filter(|p| p.fract() == 0.0 && (1.0..=f64::from(BoardRail::MAX_PACE)).contains(p))
            .map(|p| p as u32)
            .ok_or_else(|| PACE_RANGE.to_owned()),
    }
}

fn brain(args: &Value) -> Result<bool, String> {
    match args.get("brain") {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(brain)) => Ok(*brain),
        Some(_) => Err("brain must be true or false".into()),
    }
}

/// A transfer by its name, or by the word its chip shows (RAIL-102).
fn transfer_named(word: &str) -> Option<Transfer> {
    match word.to_lowercase().as_str() {
        "move" | "moves" => Some(Transfer::Move),
        "copy" | "copies" => Some(Transfer::Copy),
        _ => None,
    }
}

/// `after`'s rails, by id, each once, with the transfer asked for (none
/// leaves it to RAIL-101: `move`, as a new arrow is).
fn after(board: &BoardState, args: &Value) -> Result<Vec<(String, Option<Transfer>)>, String> {
    let items = match args.get("after") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(AFTER.into()),
    };
    let rails = rails_of(board);
    let mut out: Vec<(String, Option<Transfer>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let at = format!("after[{i}]");
        let (asked, transfer) = match item {
            Value::String(asked) => (asked.as_str(), None),
            Value::Object(arrow) => {
                let asked = arrow.get("rail").and_then(Value::as_str).unwrap_or_default();
                let transfer = match arrow.get("transfer") {
                    None | Some(Value::Null) => None,
                    Some(t) => Some(
                        t.as_str()
                            .map(trim)
                            .and_then(transfer_named)
                            .ok_or_else(|| format!("{at}: transfer must be move or copy"))?,
                    ),
                };
                (asked, transfer)
            }
            _ => return Err(AFTER.into()),
        };
        let asked = trim(asked);
        if asked.is_empty() {
            return Err(format!("{at}: rail is required: a rail’s name from list_rails"));
        }
        let Some(rail) = rail_named(&rails, asked) else {
            return Err(if rails.is_empty() {
                format!(
                    "{at}: there’s no rail called “{asked}”. This board has no other rails yet, so leave after out."
                )
            } else {
                let names: Vec<&str> = rails.iter().map(|r| r.name.as_str()).collect();
                format!(
                    "{at}: there’s no rail called “{asked}”. Its rails: {}.",
                    names.join(", ")
                )
            });
        };
        if !out.iter().any(|(id, _)| *id == rail.id) {
            out.push((rail.id.clone(), transfer));
        }
    }
    Ok(out)
}

fn wholly_in(outer: Rect, r: Rect) -> bool {
    r.x >= outer.x && r.y >= outer.y && r.x + r.w <= outer.x + outer.w && r.y + r.h <= outer.y + outer.h
}

/// A link's end held by `id`, at the middle of its box, as the drawing
/// tools put one.
fn end_on(id: &str, r: Rect) -> LinkEnd {
    LinkEnd {
        node: Some(id.to_owned()),
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }
}

/// RAIL-151 `create_rail` on a board, for the session `self_id`: the rail,
/// its arrows, and its answer, the rail as `list_rails` gives it.
fn create(board: &mut BoardState, self_id: &str, args: &Value, now: f64) -> Result<MadeRail, String> {
    let name = name(board, args)?;
    let (job, processor, pace, brain) = (job(args)?, processor(args)?, pace(args)?, brain(args)?);
    let after = after(board, args)?;
    let at = at(board, args)?;
    room_for_a_rail(board).map_err(|err| err.to_string())?;
    if board.links.values().count() + after.len() > MAX_LINKS {
        return Err("This board holds as many links as it can, so the rail can’t have arrows; leave after out".into());
    }
    let dock = dock_rect(board.archive);
    let mut grows = None;
    let spot = match at {
        // Beside the caller's card, clear of what New › Rail keeps clear of.
        None => place_beside_session(board, self_id, SIZE, &rail_obstacles(board)),
        // RAIL-012: the nearest free spot to it, as New rail here does.
        Some(At::Point(p)) => find_free_spot(
            Point {
                x: js::round(p.x),
                y: js::round(p.y),
            },
            &rail_obstacles(board),
            Some(dock),
            SIZE,
        ),
        Some(At::Frame(id)) => {
            let frames = board_frames(board);
            let Some(outer) = frames.iter().find(|(s, _)| s.id == id).map(|(_, r)| *r) else {
                return Err(format!("at: there’s no frame with the id “{id}” on this board"));
            };
            // FRAME-024: the first free slot inside it, which it grows to
            // hold; the frames inside it are in the way, those round it not.
            let mut around = obstacles(board, None);
            around.extend(board.goals.values().map(nodus_domain::BoardGoal::rect));
            around.extend(
                frames
                    .iter()
                    .filter(|(s, r)| s.id != id && wholly_in(outer, *r))
                    .map(|(_, r)| *r),
            );
            let spot = spot_in_section(outer, &around, Some(dock), SIZE);
            let grown = grown_to_hold(
                outer,
                Rect {
                    x: spot.x,
                    y: spot.y,
                    w: SIZE.w,
                    h: SIZE.h,
                },
            );
            if grown.w > FRAME_MAX || grown.h > FRAME_MAX {
                return Err(format!("at: the frame “{id}” has no room left for a rail"));
            }
            if grown != outer {
                grows = Some((id, grown));
            }
            spot
        }
    };
    let targets: Vec<(String, Rect)> = rail_rects(board)
        .into_iter()
        .filter(|(r, _)| after.iter().any(|(id, _)| *id == r.id))
        .map(|(r, rect)| (r.id.clone(), rect))
        .collect();

    // Everything checked: the frame grows, and the rail goes up.
    if let Some((id, grown)) = grows
        && let Some(s) = board.sections.get_mut(&id)
    {
        (s.x, s.y) = (grown.x, grown.y);
        s.w = Some(js::round(grown.w));
        s.h = Some(js::round(grown.h));
    }
    let made = put_rail(board, &name, spot, now);
    let rail = board.rails.get_mut(&made.id).expect("just put up");
    rail.job = job;
    rail.processor = processor;
    rail.pace = pace;
    let rail = rail.clone();
    let links: Vec<BoardLink> = after
        .iter()
        .filter_map(|(to, transfer)| {
            let (_, rect) = targets.iter().find(|(id, _)| id == to)?;
            Some(BoardLink {
                id: new_id(),
                from: end_on(&rail.id, rail.rect()),
                to: end_on(to, *rect),
                color: InkColor::Graphite,
                label: String::new(),
                by: Some(self_id.to_owned()),
                transfer: *transfer,
                created_at: now,
                style: Default::default(),
                extra: Map::new(),
            })
        })
        .collect();
    // RAIL-101: their transfers are settled as any rail's links are.
    save_links(board, &links, now);
    let tickets = Tickets::new(board.tickets.values());
    let mut answer = rail_json(board, &rail, &tickets);
    if let Some(fields) = answer.as_object_mut() {
        fields.remove("tickets");
    }
    Ok(MadeRail {
        answer,
        rail_id: rail.id,
        brain,
    })
}

impl Board {
    /// RAIL-151 `create_rail`: a rail on the session's board, made as New ›
    /// Rail makes one, with its arrows; the core then starts its brain
    /// when it's to have one (`MadeRail::brain`).
    pub fn create_rail_from(&self, project_id: &str, self_id: &str, args: &Value) -> Result<MadeRail, String> {
        let now = self.now();
        let made = self
            .store
            .update(|state| create(state.board_mut(project_id), self_id, args, now))?;
        self.rails_changed(project_id);
        Ok(made)
    }
}
