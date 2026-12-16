//! Buttons' pills on the canvas (spec 31): pressing one, its menu, opening
//! its last run, pausing and taking off its schedule, moving it, and
//! deleting it and bringing it back (BTN-020…BTN-027).

use gpui::{Context, WeakEntity};
use nodus_board::drawing::Change;
use nodus_domain::{BoardTile, ProjectAction};
use serde_json::Value;

use super::canvas::BoardCanvas;
use super::scene::NodeKind;
use crate::components::context_menu::MenuItem;
use crate::components::icon::Icon;
use crate::usage::Via;
use nodus_board::geometry::Point;

/// 29 USAGE-135: where a new automation's dialog was opened from, by where
/// its tile goes: the board menu's spot, or none from the New grid.
pub fn automation_via(tile_at: Option<(f64, f64)>) -> Via {
    if tile_at.is_some() { Via::Menu } else { Via::Grid }
}

/// BTN-020: what letting go of a press on a pill, within the drag
/// tolerance, does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PillPress {
    /// It runs, its run beside it (BTN-021).
    Run,
    /// Its run on the board is shown.
    Show(String),
    /// Nothing more: ⇧- or ⌘-click only adds it to the selection or takes
    /// it out; and a read-only member can't press it (BTN-060).
    Nothing,
}

/// BTN-020: a click on a pill (`adds` with ⇧ or ⌘ held) with `run`, its
/// run on the board if one is.
pub(crate) fn pill_press(adds: bool, read_only: bool, run: Option<String>) -> PillPress {
    match run {
        _ if adds => PillPress::Nothing,
        Some(run) => PillPress::Show(run),
        None if read_only => PillPress::Nothing,
        None => PillPress::Run,
    }
}

/// BTN-027: the question `Delete…` asks.
fn delete_question(action: &ProjectAction) -> (String, String) {
    (
        format!("Delete “{}”?", action.name),
        "The button and its prompt are deleted. A run already going keeps going.".to_owned(),
    )
}

/// What a menu row does to the canvas.
type Command = Box<dyn Fn(&mut BoardCanvas, &mut Context<'_, BoardCanvas>)>;

impl BoardCanvas {
    /// A button's action, from the board's project.
    pub(crate) fn tile_action(&self, id: &str) -> Option<ProjectAction> {
        let board = self.board.as_ref()?;
        board.project.actions.iter().flatten().find(|a| a.id == id).cloned()
    }

    /// The live run of a button, if one is on the board.
    pub(crate) fn tile_run(&self, id: &str) -> Option<String> {
        let source = self.source.as_ref()?;
        source
            .cards
            .iter()
            .find(|c| !c.node.archived && c.node.run_of.as_deref() == Some(id))
            .map(|c| c.node.session_id.clone())
    }

    /// BTN-020: a click on a pill presses its button: it runs, or shows its
    /// run when one is on the board. One being started isn't started again
    /// (`run_action`).
    pub(crate) fn press_tile(&mut self, id: &str, adds: bool, cx: &mut Context<'_, Self>) {
        self.close_menu(cx);
        match pill_press(adds, self.read_only(), self.tile_run(id)) {
            PillPress::Run => {
                if let Some(action) = self.tile_action(id) {
                    self.run_action(action.id, action.name, Some(Via::Button), cx);
                }
            }
            PillPress::Show(run) => self.show_run(&run, cx),
            PillPress::Nothing => {}
        }
    }

    /// BTN-027: a pill's menu. A read-only board's has only what opens a
    /// run (BTN-060).
    pub(crate) fn tile_menu(&self, tile: &BoardTile, me: &WeakEntity<BoardCanvas>) -> Vec<MenuItem> {
        let item = |label: &'static str, icon: Icon, run: Command| {
            let me = me.clone();
            MenuItem::item(label, icon, move |_, cx| {
                if let Some(canvas) = me.upgrade() {
                    canvas.update(cx, |c, cx| run(c, cx));
                }
            })
        };
        let Some(action) = self.tile_action(&tile.id) else {
            return Vec::new();
        };
        let read_only = self.read_only();
        let id = tile.id.clone();
        let mut items = Vec::new();
        match self.tile_run(&id) {
            Some(run) => items.push(item("Show run", Icon::Eye, Box::new(move |c, cx| c.show_run(&run, cx)))),
            None if read_only => {}
            None => {
                let (id, name) = (id.clone(), action.name.clone());
                items.push(item(
                    "Run",
                    Icon::Play,
                    Box::new(move |c, cx| c.run_action(id.clone(), name.clone(), Some(Via::Menu), cx)),
                ));
            }
        }
        if tile.last.as_ref().is_some_and(|l| !l.session_id.is_empty()) {
            let id = id.clone();
            items.push(item(
                "Open last run",
                Icon::ExternalLink,
                Box::new(move |c, cx| c.open_tile(&id, cx)),
            ));
        }
        if read_only {
            return items;
        }
        items.push(MenuItem::Separator);
        {
            let id = id.clone();
            items.push(item(
                "Edit…",
                Icon::PencilLine,
                Box::new(move |c, cx| c.edit_tile_action(&id, cx)),
            ));
        }
        if let Some(schedule) = &action.schedule {
            let paused = schedule.paused == Some(true);
            let (label, icon) = if paused {
                ("Resume schedule", Icon::Play)
            } else {
                ("Pause schedule", Icon::Square)
            };
            let resume = id.clone();
            items.push(item(
                label,
                icon,
                Box::new(move |c, cx| c.set_schedule(&resume, Some(!paused), cx)),
            ));
            let remove = id.clone();
            items.push(
                item(
                    "Remove schedule",
                    Icon::Trash2,
                    Box::new(move |c, cx| c.set_schedule(&remove, None, cx)),
                )
                .danger(),
            );
        }
        items.push(MenuItem::Separator);
        items.push(
            item(
                "Delete…",
                Icon::Trash2,
                Box::new(move |c, cx| c.ask_delete_tile(&id, cx)),
            )
            .danger(),
        );
        items
    }

    /// BTN-023, SCHED-036: a button's last run: its card while it's on the
    /// board, else its transcript in the preview; it's read then.
    pub(crate) fn open_tile(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        let Some(board) = self.board.as_ref() else { return };
        let Some(tile) = board.tiles.iter().find(|t| t.id == id) else {
            return;
        };
        let session = tile.last.as_ref().map(|l| l.session_id.clone()).unwrap_or_default();
        if tile
            .last
            .as_ref()
            .is_some_and(|l| l.done_at.is_some() && l.seen.is_none())
        {
            let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
            let (project_id, id) = (self.project_id.clone(), id.to_owned());
            self.state.update(cx, |s, cx| {
                if let Some(last) = s
                    .board
                    .as_mut()
                    .and_then(|b| b.tiles.iter_mut().find(|t| t.id == id))
                    .and_then(|t| t.last.as_mut())
                {
                    last.seen = Some(true);
                }
                cx.notify();
            });
            cx.spawn(async move |_, _| {
                crate::board::on_core(&rt, async move { nodus.board().see_tile(&project_id, &id).await }).await;
            })
            .detach();
        }
        if let Some(run) = self.tile_run(id) {
            self.show_run(&run, cx);
        } else if !session.is_empty() {
            crate::terminal::actions::open_preview(&self.state, &session, None, cx);
        }
    }

    /// A button's run, live on the board: shown as a click on its card shows it.
    fn show_run(&mut self, session_id: &str, cx: &mut Context<'_, Self>) {
        self.open_card(session_id, cx);
    }

    /// BTN-022: whether the pill of the button a run `session_id` was of is
    /// on screen, where its last words land.
    pub(crate) fn pill_in_view(&self, session_id: &str) -> bool {
        let Some(board) = self.board.as_ref() else {
            return false;
        };
        let view = self.visible_rect();
        board
            .tiles
            .iter()
            .filter(|t| t.last.as_ref().is_some_and(|l| l.session_id == session_id))
            .filter_map(|t| self.node(&t.id).filter(|n| !n.hidden))
            .any(|n| super::render::overlaps(n.rect(), view))
    }

    /// BTN-027, BTN-040: `Edit…` opens the button dialog on its review step,
    /// which the rail owns for now.
    fn edit_tile_action(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        self.state.update(cx, |s, cx| {
            s.action_request = Some(crate::state::ActionRequest::EditButton(id.to_owned()));
            cx.notify();
        });
    }

    /// BTN-027: pauses or resumes a button's schedule (`Some(paused)`), or
    /// takes it off (`None`), which keeps the button and its place.
    fn set_schedule(&mut self, id: &str, paused: Option<bool>, cx: &mut Context<'_, Self>) {
        let Some(action) = self.tile_action(id) else { return };
        let Ok(mut raw) = serde_json::to_value(&action) else {
            return;
        };
        match (paused, raw.get_mut("schedule").and_then(Value::as_object_mut)) {
            (Some(true), Some(s)) => {
                s.insert("paused".into(), Value::Bool(true));
            }
            (Some(false), Some(s)) => {
                s.shift_remove("paused");
            }
            _ => {
                if let Some(o) = raw.as_object_mut() {
                    o.shift_remove("schedule");
                }
            }
        }
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let project_id = self.project_id.clone();
        let state = self.state.clone();
        cx.spawn(async move |this, cx| {
            let saved = crate::board::on_core(&rt, async move { nodus.actions().save(&project_id, &raw).await }).await;
            let _ = this.update(cx, |c, cx| match saved {
                Ok(lists) => state.update(cx, |s, cx| crate::actions::set_actions(s, lists, cx)),
                Err(err) => c.show_toast(err.ipc_message(), cx),
            });
        })
        .detach();
    }

    /// BTN-027: `Delete…` asks first, then deletes the button as one step.
    fn ask_delete_tile(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        let Some(action) = self.tile_action(id) else { return };
        let (title, body) = delete_question(&action);
        let ask = self.confirm(title, body, "Delete", true, cx);
        let id = id.to_owned();
        cx.spawn(async move |this, cx| {
            if !ask.await.unwrap_or(false) {
                return;
            }
            let _ = this.update(cx, |c, cx| c.recorded(cx, |c, cx| c.delete_tiles(&[id], cx)));
        })
        .detach();
    }

    /// The selected pills (⌫ deletes them, BTN-027).
    pub(crate) fn selected_tiles(&self) -> Vec<String> {
        self.selected_ids(|k| matches!(k, NodeKind::Tile { .. }))
    }

    /// BTN-026, BTN-027: deletes these buttons without asking, as ⌫ does
    /// notes: off the board at once, then out of the project. The step
    /// keeps each with its prompt, schedule, place and last run, and the
    /// groups it was in, so ⌘Z brings it back ([`Change::buttons_deleted`]).
    /// A step that makes a button is `Change::button(None, Some(..))`, which
    /// ⌘Z takes off the same way.
    pub(crate) fn delete_tiles(&mut self, ids: &[String], cx: &mut Context<'_, Self>) {
        let Some(change) = self.stored(cx).map(|board| Change::buttons_deleted(board, ids)) else {
            return;
        };
        let gone: Vec<String> = change
            .buttons
            .iter()
            .filter_map(|(b, _)| b.as_ref().map(|b| b.action.id.clone()))
            .collect();
        if gone.is_empty() {
            return;
        }
        self.history.commit(None, change);
        for n in &mut self.nodes {
            if gone.contains(&n.id) {
                n.selected = false;
            }
        }
        self.state.update(cx, |s, cx| s.remove_buttons(gone, cx));
    }

    /// SCHED-032: while the board has buttons it's drawn again every 20 s,
    /// so scheduled ones' rings fill and their next run counts down
    /// (BTN-011). DOC-022: so it is while it has docs, whose `edited …`
    /// follows the clock.
    pub(crate) fn keep_tiles_ticking(&mut self, cx: &mut Context<'_, Self>) {
        let has_tiles = self
            .board
            .as_ref()
            .is_some_and(|b| !b.tiles.is_empty() || !b.docs.is_empty());
        if !has_tiles {
            self.tile_tick = None;
            return;
        }
        if self.tile_tick.is_some() {
            return;
        }
        self.tile_tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(20)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// SCHED-045, SCHED-048: the action dialog as a new automation, its tile
    /// at `at` (its top left, a tile's middle at the point) when given: the
    /// board menu's spot, or none from the New grid, which the automation
    /// counts as once it's saved (29 USAGE-135, `automation_via`).
    pub(crate) fn new_automation(&mut self, at: Option<Point>, cx: &mut Context<'_, Self>) {
        let at = at.map(|p| {
            (
                nodus_domain::js::round(p.x - BoardTile::W / 2.0),
                nodus_domain::js::round(p.y - BoardTile::H / 2.0),
            )
        });
        self.state.update(cx, |s, cx| {
            s.action_request = Some(crate::state::ActionRequest::NewAutomation(at));
            cx.notify();
        });
    }

    /// BTN-025: pills dragged to new spots, there at once, then saved.
    pub(crate) fn move_tiles(&mut self, moved: &[(String, Point)], cx: &mut Context<'_, Self>) {
        if moved.is_empty() {
            return;
        }
        let moved: Vec<(String, f64, f64)> = moved
            .iter()
            .map(|(id, p)| (id.clone(), nodus_domain::js::round(p.x), nodus_domain::js::round(p.y)))
            .collect();
        self.state.update(cx, |s, cx| {
            if let Some(board) = s.board.as_mut() {
                for (id, x, y) in &moved {
                    if let Some(tile) = board.tiles.iter_mut().find(|t| &t.id == id) {
                        (tile.x, tile.y) = (*x, *y);
                    }
                }
            }
            cx.notify();
        });
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let project_id = self.project_id.clone();
        cx.spawn(async move |_, _| {
            crate::board::on_core(&rt, async move {
                for (id, x, y) in moved {
                    nodus.board().move_tile(&project_id, &id, x, y).await;
                }
            })
            .await;
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::input::{DRAG_THRESHOLD, drags};
    use gpui::{point, px};

    #[test]
    fn btn_020_a_press_runs_a_button_and_a_drag_moves_it() {
        let start = point(px(100.), px(100.));
        // Within the drag tolerance it's still a press, which runs it…
        assert!(!drags(start, point(px(100. + DRAG_THRESHOLD), px(100.))));
        assert!(!drags(start, point(px(102.), px(102.))));
        assert_eq!(pill_press(false, false, None), PillPress::Run);
        // …or shows its run when one is on the board.
        assert_eq!(pill_press(false, false, Some("s".into())), PillPress::Show("s".into()));
        // Past it, the pill is dragged, and letting go doesn't press it.
        assert!(drags(start, point(px(105.), px(100.))));
        // ⇧- or ⌘-click only selects; a read-only member can't run it, but
        // can see its run.
        assert_eq!(pill_press(true, false, None), PillPress::Nothing);
        assert_eq!(pill_press(true, false, Some("s".into())), PillPress::Nothing);
        assert_eq!(pill_press(false, true, None), PillPress::Nothing);
        assert_eq!(pill_press(false, true, Some("s".into())), PillPress::Show("s".into()));
    }

    #[test]
    fn btn_027_delete_asks_in_buttons_words() {
        let action: ProjectAction = serde_json::from_value(serde_json::json!({
            "id": "a", "name": "PR sweep", "icon": "zap", "description": "", "prompt": "p", "createdAt": 0,
        }))
        .unwrap();
        let (title, body) = delete_question(&action);
        assert_eq!(title, "Delete “PR sweep”?");
        assert_eq!(
            body,
            "The button and its prompt are deleted. A run already going keeps going."
        );
    }
}
