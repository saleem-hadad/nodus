//! Buttons' places (BTN-001): one on the board for each of the project's
//! actions, kept in `tiles` as scheduled actions' tiles were (spec 20). Its
//! runs come out beside it, and the last one's result stays on it.

use nodus_domain::{BoardNode, BoardTile, Event, Project, ProjectAction, Rect, TileRun};
use nodus_store::BoardState;
use serde_json::Map;

use crate::board::Board;
use crate::geometry::{GAP, Point, Size, card_size, dock_rect, find_free_spot, find_spot_beside, intersects};
use crate::notes::{obstacles, obstacles_but_buttons};

/// BTN-004: the column a button with no place goes in: this far right of
/// the dock, its spots this far apart, each this clear of other things.
const COLUMN_X: f64 = 32.0;
const COLUMN_STEP: f64 = 44.0;
const COLUMN_MARGIN: f64 = 16.0;
/// What the column's step leaves between two pills, which other buttons
/// keep clear by, so pills stack a step apart.
const BUTTON_MARGIN: f64 = COLUMN_STEP - nodus_domain::PILL_H;

/// The project's actions that have a schedule.
pub fn scheduled(project: &Project) -> impl Iterator<Item = &ProjectAction> {
    project.actions.iter().flatten().filter(|a| a.schedule.is_some())
}

/// BTN-004: where a button made any way but on the spot goes, beside the
/// note pad: the first free spot in a column whose top is the dock's top,
/// 32 units right of it, stepping 44 units down. Free is 16 units clear of
/// the board's cards, notes, views, shapes, frames and rails (and docs,
/// loose tickets and consultants), and clear of other buttons by the 12
/// the step leaves.
pub fn place_tile(board: &BoardState, size: Size) -> Point {
    let mut things = obstacles_but_buttons(board, None);
    things.extend(crate::frames::board_frames(board).into_iter().map(|(_, r)| r));
    let buttons: Vec<Rect> = board.tiles.values().map(BoardTile::rect).collect();
    let dock = dock_rect(board.archive);
    let x = dock.x + dock.w + COLUMN_X;
    let free = |y: &f64| {
        let r = Rect {
            x,
            y: *y,
            w: size.w,
            h: size.h,
        };
        !things.iter().any(|t| intersects(r, *t, COLUMN_MARGIN))
            && !buttons.iter().any(|b| intersects(r, *b, BUTTON_MARGIN))
    };
    // Each thing is in the way of a run of spots, so one is free by the
    // time the column has passed them all.
    let below = things
        .iter()
        .chain(&buttons)
        .map(|t| t.y + t.h + COLUMN_MARGIN)
        .fold(dock.y, f64::max);
    let spots = ((below - dock.y) / COLUMN_STEP).ceil() as usize;
    let y = (0..=spots).map(|i| dock.y + COLUMN_STEP * i as f64).find(free);
    Point {
        x,
        y: y.unwrap_or(dock.y + COLUMN_STEP * spots as f64),
    }
}

/// BTN-001, SCHED-024: a place for each of the project's actions and none
/// for an action that's gone. A scheduled action's place has its schedule
/// handled, a new one's up to now so nothing due before it runs; another's
/// has none, so removing a schedule keeps the place. Each is sized as its
/// pill (BTN-006). A new place for `at`'s action goes there, or the nearest
/// free spot to it (SCHED-048); the others line up beside the note pad in
/// the actions' order (BTN-004). Whether anything changed.
pub fn sync(board: &mut BoardState, project: &Project, now: f64, at: Option<(&str, f64, f64)>) -> bool {
    let actions: Vec<&ProjectAction> = project.actions.iter().flatten().collect();
    let before = board.tiles.values().count();
    board.tiles.retain(|t| actions.iter().any(|a| a.id == t.id));
    let mut changed = board.tiles.values().count() != before;
    // GROUP-032: a button that went leaves its group (BTN-025).
    if changed {
        crate::frames::prune_groups(board);
    }
    for action in actions {
        let id = action.id.as_str();
        let scheduled = action.schedule.is_some();
        if board.tiles.contains_key(id) {
            if let Some(tile) = board.tiles.get_mut(id) {
                if tile.handled.is_some() != scheduled {
                    tile.handled = scheduled.then_some(now);
                    changed = true;
                }
                changed |= tile.fit(&action.name);
            }
            continue;
        }
        let mut tile = BoardTile {
            id: id.to_owned(),
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            handled: scheduled.then_some(now),
            last: None,
            created_at: now,
            extra: Map::new(),
        };
        tile.fit(&action.name);
        let size = Size { w: tile.w, h: tile.h };
        let spot = match at {
            Some((wanted, x, y)) if wanted == id && x.is_finite() && y.is_finite() => find_free_spot(
                Point {
                    x: nodus_domain::js::round(x),
                    y: nodus_domain::js::round(y),
                },
                &obstacles(board, None),
                Some(dock_rect(board.archive)),
                size,
            ),
            _ => place_tile(board, size),
        };
        (tile.x, tile.y) = (spot.x, spot.y);
        board.tiles.insert(id.to_owned(), tile);
        changed = true;
    }
    changed
}

/// SCHED-026: where a run of a tile's action goes: beside its tile, clear of
/// the board's things.
pub fn run_spot(board: &BoardState, tile: &BoardTile, node: &BoardNode) -> Point {
    let obstacles = obstacles(board, None);
    find_spot_beside(
        tile.rect(),
        card_size(Some(node)),
        &obstacles,
        Some(dock_rect(board.archive)),
        GAP,
    )
}

/// SCHED-020: a scheduled button's schedule is handled up to `due`, if it
/// wasn't already further.
fn handle(tile: &mut BoardTile, due: f64) {
    tile.handled = Some(tile.handled.map_or(due, |h| h.max(due)));
}

/// A scheduled action as the core's ticker sees it: its project, the action,
/// its tile and whether a run of it is on the board now.
#[derive(Debug, Clone)]
pub struct Scheduled {
    pub project_id: String,
    pub action: ProjectAction,
    pub tile: BoardTile,
    pub running: bool,
}

impl Board {
    /// BTN-001: brings the project's places in line with its actions, after
    /// one is saved, removed or copied in, and tells the window when that
    /// changed them. A new place for `at`'s action goes there (SCHED-048).
    pub fn sync_tiles(&self, project_id: &str, at: Option<(&str, f64, f64)>) {
        let Ok(project) = self.project(project_id) else {
            return;
        };
        let now = self.now();
        let changed = self
            .store
            .update(|state| sync(state.board_mut(project_id), &project, now, at));
        if changed {
            self.events.emit(Event::BoardChanged {
                project_id: project_id.to_owned(),
            });
        }
    }

    /// SCHED-020: a schedule that was changed, or resumed, is handled up to
    /// now. A place without a schedule stays without (BTN-001).
    pub fn reset_tile(&self, project_id: &str, action_id: &str) {
        let now = self.now();
        self.store.update(|state| {
            let tile = state.board_mut(project_id).tiles.get_mut(action_id);
            if let Some(handled) = tile.and_then(|t| t.handled.as_mut()) {
                *handled = now;
            }
        });
    }

    /// BTN-026: a button ⌘Z brought back gets its place as it was: where it
    /// was, its last run and when it was made. Its schedule, when it has
    /// one, is handled from now, as a new one's is.
    pub fn put_back_tile(&self, project_id: &str, back: &BoardTile) {
        if !back.x.is_finite() || !back.y.is_finite() {
            return;
        }
        let changed = self.store.update(|state| {
            let name = state
                .project(project_id)
                .ok()
                .and_then(|p| crate::runs::find_action(p, &back.id))
                .map(|a| a.name.clone());
            let Some(tile) = state.board_mut(project_id).tiles.get_mut(&back.id) else {
                return false;
            };
            tile.x = nodus_domain::js::round(back.x);
            tile.y = nodus_domain::js::round(back.y);
            tile.last.clone_from(&back.last);
            tile.created_at = back.created_at;
            if let Some(name) = name {
                tile.fit(&name);
            }
            true
        });
        if changed {
            self.events.emit(Event::BoardChanged {
                project_id: project_id.to_owned(),
            });
        }
    }

    /// `board:move-tile`: a pill dragged to a new spot (BTN-025).
    pub fn move_tile(&self, project_id: &str, id: &str, x: f64, y: f64) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.store.update(|state| {
            if let Some(tile) = state.board_mut(project_id).tiles.get_mut(id) {
                tile.x = nodus_domain::js::round(x);
                tile.y = nodus_domain::js::round(y);
            }
        });
    }

    /// SCHED-023: a run of a button started, by a press or its schedule. A
    /// scheduled one hands the schedule on to the time it ran for. Its pill
    /// loses its last-run line while it runs (BTN-006).
    pub fn tile_started(&self, project_id: &str, action_id: &str, run: TileRun) {
        let changed = self.store.update(|state| {
            let name = state
                .project(project_id)
                .ok()
                .and_then(|p| crate::runs::find_action(p, action_id))
                .map(|a| a.name.clone());
            let Some(tile) = state.board_mut(project_id).tiles.get_mut(action_id) else {
                return false;
            };
            if let Some(due) = run.due {
                handle(tile, due);
            }
            tile.last = Some(run);
            if let Some(name) = name {
                tile.fit(&name);
            }
            true
        });
        if changed {
            self.events.emit(Event::BoardChanged {
                project_id: project_id.to_owned(),
            });
        }
    }

    /// SCHED-020: a time came while a run was still going; it's skipped.
    pub fn tile_skipped(&self, project_id: &str, action_id: &str, due: f64) {
        self.store.update(|state| {
            if let Some(tile) = state.board_mut(project_id).tiles.get_mut(action_id) {
                handle(tile, due);
            }
        });
    }

    /// SCHED-036: the user looked at a tile's result.
    pub fn see_tile(&self, project_id: &str, id: &str) {
        let changed = self.store.update(|state| {
            let last = state
                .board_mut(project_id)
                .tiles
                .get_mut(id)
                .and_then(|t| t.last.as_mut())
                .filter(|l| l.seen.is_none() && l.done_at.is_some());
            last.map(|l| l.seen = Some(true)).is_some()
        });
        if changed {
            self.events.emit(Event::BoardChanged {
                project_id: project_id.to_owned(),
            });
        }
    }

    /// Every local project's scheduled actions, for the core's ticker
    /// (SCHED-020). Archived projects' don't run.
    pub fn scheduled(&self) -> Vec<Scheduled> {
        self.store.read(|state| {
            let mut out = Vec::new();
            for project in state.projects.iter().filter(|p| p.archived != Some(true)) {
                let Some(board) = state.board(&project.id) else {
                    continue;
                };
                for action in scheduled(project) {
                    let Some(tile) = board.tiles.get(&action.id) else {
                        continue;
                    };
                    // A run left from before a restart that isn't live doesn't count.
                    let running = board.nodes.values().any(|n| {
                        !n.archived
                            && n.run_of.as_deref() == Some(action.id.as_str())
                            && self.sessions.is_live(&n.session_id)
                    });
                    out.push(Scheduled {
                        project_id: project.id.clone(),
                        action: action.clone(),
                        tile: tile.clone(),
                        running,
                    });
                }
            }
            out
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::ActionSchedule;
    use serde_json::json;

    fn project(actions: &[serde_json::Value]) -> Project {
        serde_json::from_value(json!({
            "id": "p", "name": "p", "repoPath": "/r", "color": "blue", "createdAt": 0, "actions": actions
        }))
        .unwrap()
    }

    fn action(id: &str, scheduled: bool) -> serde_json::Value {
        let mut a = json!({ "id": id, "name": id, "icon": "zap", "description": "", "prompt": "p", "createdAt": 1 });
        if scheduled {
            a["schedule"] = json!({ "days": [1, 2, 3, 4, 5], "at": "09:00" });
        }
        a
    }

    fn spots(board: &BoardState) -> Vec<(&str, f64, f64)> {
        board.tiles.values().map(|t| (t.id.as_str(), t.x, t.y)).collect()
    }

    #[test]
    fn keeps_a_place_for_each_action() {
        // BTN-001
        let mut board = BoardState::default();
        let p = project(&[action("a", true), action("b", false), action("c", true)]);
        assert!(sync(&mut board, &p, 50.0, None));
        let ids: Vec<&str> = board.tiles.values().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert!(board.tiles.values().all(|t| t.created_at == 50.0));
        // Only a scheduled one's schedule is handled.
        let handled: Vec<Option<f64>> = board.tiles.values().map(|t| t.handled).collect();
        assert_eq!(handled, [Some(50.0), None, Some(50.0)]);
        // No two sit on each other.
        let rects: Vec<Rect> = board.tiles.values().map(BoardTile::rect).collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!intersects(*a, *b, 0.0), "{a:?} {b:?}");
            }
        }
        // Unchanged: nothing to do.
        assert!(!sync(&mut board, &p, 60.0, None));
        // A schedule taken off keeps the place, without `handled`; one put on
        // is handled from now.
        let p = project(&[action("a", false), action("b", true), action("c", true)]);
        assert!(sync(&mut board, &p, 70.0, None));
        let handled: Vec<(&str, Option<f64>)> = board.tiles.values().map(|t| (t.id.as_str(), t.handled)).collect();
        assert_eq!(handled, [("a", None), ("b", Some(70.0)), ("c", Some(50.0))]);
        let raw = serde_json::to_value(board.tiles.get("a").unwrap()).unwrap();
        assert!(raw.get("handled").is_none(), "{raw}");
        // An action that's gone takes its place.
        let p = project(&[action("b", true), action("c", true)]);
        assert!(sync(&mut board, &p, 80.0, None));
        let ids: Vec<&str> = board.tiles.values().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["b", "c"]);
        let schedule: ActionSchedule = serde_json::from_value(json!({ "at": "09:00" })).unwrap();
        assert_eq!(schedule.days, Vec::<u8>::new());
    }

    #[test]
    fn lines_up_new_buttons_beside_the_note_pad() {
        // BTN-004: a column 32 right of the dock, from its top, 44 apart, in
        // the actions' order.
        let mut board = BoardState::default();
        let dock = dock_rect(board.archive);
        let x = dock.x + dock.w + 32.0;
        let p = project(&[action("a", false), action("b", false), action("c", true)]);
        sync(&mut board, &p, 1.0, None);
        assert_eq!(
            spots(&board),
            [("a", x, dock.y), ("b", x, dock.y + 44.0), ("c", x, dock.y + 88.0)]
        );
        // One moved away leaves its spot free for the next.
        board.tiles.get_mut("a").unwrap().x = 3000.0;
        let p = project(&[
            action("a", false),
            action("b", false),
            action("c", true),
            action("d", false),
        ]);
        sync(&mut board, &p, 2.0, None);
        assert_eq!(
            (board.tiles.get("d").unwrap().x, board.tiles.get("d").unwrap().y),
            (x, dock.y)
        );
        // A spot 16 or less from something else is taken: a note just under
        // the column's next spot pushes the button past it.
        board.notes.insert(
            "n".into(),
            serde_json::from_value(json!({
                "id": "n", "text": "", "color": "yellow", "x": x, "y": dock.y + 132.0 + 32.0 + 10.0, "createdAt": 0
            }))
            .unwrap(),
        );
        let note = crate::geometry::note_size(board.notes.get("n").unwrap());
        let p = project(&[
            action("a", false),
            action("b", false),
            action("c", true),
            action("d", false),
            action("e", false),
        ]);
        sync(&mut board, &p, 3.0, None);
        let e = board.tiles.get("e").unwrap().rect();
        assert_eq!(e.x, x);
        assert!(e.y >= dock.y + 132.0 + 32.0 + 10.0 + note.h + 16.0, "{e:?}");
        assert_eq!((e.y - dock.y) % 44.0, 0.0, "{e:?}");
    }

    #[test]
    fn sizes_a_place_as_its_pill() {
        // BTN-006
        let mut board = BoardState::default();
        let named = |name: &str| {
            let mut a = action("a", false);
            a["name"] = json!(name);
            project(&[a])
        };
        sync(&mut board, &named("Tidy"), 1.0, None);
        let r = board.tiles.get("a").unwrap().rect();
        assert_eq!((r.w, r.h), (96.0, 32.0));
        // Renamed: it grows with its name, up to 240.
        assert!(sync(&mut board, &named("Sum up the open PRs"), 2.0, None));
        let r = board.tiles.get("a").unwrap().rect();
        assert_eq!((r.w, r.h), (19.0 * 7.5 + 44.0, 32.0));
        sync(&mut board, &named(&"x".repeat(40)), 3.0, None);
        assert_eq!(board.tiles.get("a").unwrap().rect().w, 240.0);
        // A last run that ended gives it its line: 52 tall, as wide as the
        // line up to 280.
        let tile = board.tiles.get_mut("a").unwrap();
        tile.last = Some(TileRun {
            session_id: "s".into(),
            at: 1.0,
            due: None,
            late: None,
            done_at: Some(2.0),
            message: Some("Three PRs need a review; two are waiting on CI.".into()),
            seen: None,
        });
        assert!(tile.fit("Tidy up"));
        assert_eq!((tile.rect().w, tile.rect().h), (280.0, 52.0));
        // A place saved before pills had a size counts as the smallest pill.
        let old: BoardTile = serde_json::from_value(json!({ "id": "o", "x": 1, "y": 2, "createdAt": 0 })).unwrap();
        assert_eq!((old.rect().w, old.rect().h, old.handled), (96.0, 32.0, None));
    }

    #[test]
    fn puts_a_new_tile_where_it_was_asked_for() {
        // SCHED-048
        let mut board = BoardState::default();
        let p = project(&[action("a", true), action("b", true)]);
        assert!(sync(&mut board, &p, 1.0, Some(("b", 2000.4, -120.6))));
        let b = board.tiles.get("b").unwrap();
        assert_eq!((b.x, b.y), (2000.0, -121.0));
        // Only a new one: an existing tile stays put.
        let p = project(&[action("a", true), action("b", true), action("c", true)]);
        sync(&mut board, &p, 2.0, Some(("b", 0.0, 0.0)));
        assert_eq!(
            (board.tiles.get("b").unwrap().x, board.tiles.get("b").unwrap().y),
            (2000.0, -121.0)
        );
        // A spot that's taken (on the dock here): the nearest free one.
        let p = project(&[
            action("a", true),
            action("b", true),
            action("c", true),
            action("d", true),
        ]);
        sync(&mut board, &p, 3.0, Some(("d", 0.0, 0.0)));
        let d = board.tiles.get("d").unwrap().rect();
        assert!(!intersects(d, dock_rect(board.archive), 0.0), "{d:?}");
    }

    #[test]
    fn puts_a_run_beside_its_tile() {
        let mut board = BoardState::default();
        sync(&mut board, &project(&[action("a", true)]), 1.0, None);
        let tile = board.tiles.get("a").unwrap().clone();
        let node: BoardNode = serde_json::from_value(json!({
            "sessionId": "s", "x": 0, "y": 0, "createdAt": 0, "archived": false
        }))
        .unwrap();
        let at = run_spot(&board, &tile, &node);
        let size = card_size(Some(&node));
        let run = Rect {
            x: at.x,
            y: at.y,
            w: size.w,
            h: size.h,
        };
        assert!(!intersects(run, tile.rect(), 0.0));
        let gap = (run.x - (tile.x + tile.rect().w))
            .abs()
            .min((tile.x - (run.x + run.w)).abs());
        assert!(gap <= 2.0 * GAP + 1.0, "beside it: {run:?} {tile:?}");
    }
}
