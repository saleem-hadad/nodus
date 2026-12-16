//! Buttons' pills on the canvas (spec 31): pressing one, its menu, opening
//! its last run, pausing and taking off its schedule, moving it, copying it
//! to another project, and deleting it and bringing it back (BTN-020…BTN-027,
//! BTN-045, BTN-060); and the button dialog its `Edit…` opens (BTN-040).

use std::rc::Rc;

use gpui::{AnyElement, App, AppContext as _, Context, IntoElement, WeakEntity, Window};
use nodus_board::drawing::Change;
use nodus_domain::{BoardTile, Project, ProjectAction, ProjectGroup};
use serde_json::Value;

use super::canvas::BoardCanvas;
use super::scene::NodeKind;
use crate::actions::dialog::{ActionDialogView, OnClose};
use crate::components::context_menu::MenuItem;
use crate::components::icon::Icon;
use crate::usage::Via;
use nodus_board::geometry::Point;

/// What the button dialog is asked to open as (BTN-040, SCHED-045). The
/// canvas makes the dialog when it next draws, as that needs the window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DialogAsk {
    /// A pill's `Edit…` (BTN-027): the button dialog on its review step.
    Edit(String),
    /// `New` › `Automation…`, or `New automation here…` with where on the board.
    NewAutomation(Option<(f64, f64)>),
}

/// BTN-027: a row of a pill's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PillItem {
    Run,
    ShowRun,
    OpenLastRun,
    Separator,
    Edit,
    PauseSchedule,
    ResumeSchedule,
    RemoveSchedule,
    /// `Copy to`, off when there's no other project (BTN-045).
    CopyTo {
        off: bool,
    },
    Delete,
}

/// What a pill's menu goes by.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PillMenu {
    /// The board can't be changed from here (SRV-028, BTN-060).
    pub read_only: bool,
    /// A run of it is on the board.
    pub running: bool,
    /// It has a last run to open.
    pub last: bool,
    /// `Some(paused)` for a scheduled button.
    pub schedule: Option<bool>,
    /// There are other projects to copy it to (BTN-045).
    pub others: bool,
}

/// BTN-027, BTN-045, BTN-060: a pill's menu, in order. A read-only board's
/// offers only `Open last run`, which is its run on the board while one is
/// (a tile's `last` is the run it started).
pub(crate) fn pill_menu(m: PillMenu) -> Vec<PillItem> {
    use PillItem::*;
    if m.read_only {
        return if m.last { vec![OpenLastRun] } else { Vec::new() };
    }
    let mut items = vec![if m.running { ShowRun } else { Run }];
    if m.last {
        items.push(OpenLastRun);
    }
    items.extend([Separator, Edit]);
    match m.schedule {
        Some(true) => items.extend([ResumeSchedule, RemoveSchedule]),
        Some(false) => items.extend([PauseSchedule, RemoveSchedule]),
        None => {}
    }
    items.extend([CopyTo { off: !m.others }, Separator, Delete]);
    items
}

/// BTN-045: the projects a button of `from` can be copied to, by id and
/// name, in the projects grid's order (ungrouped, then each group's): the
/// others in the same place as it, this Mac's (`server` none) or that
/// server's. Archived ones aren't offered.
pub(crate) fn copy_targets(
    projects: &[Project],
    groups: &[ProjectGroup],
    from: &str,
    server: Option<&str>,
) -> Vec<(String, String)> {
    let mates: Vec<Project> = crate::state::sort_projects(projects)
        .into_iter()
        .filter(|p| p.id != from && p.archived != Some(true) && p.server.as_deref() == server)
        .collect();
    let (ungrouped, by_group) = crate::state::group_projects(&mates, groups);
    ungrouped
        .into_iter()
        .chain(by_group.into_iter().flat_map(|(_, members)| members))
        .map(|p| (p.id, p.name))
        .collect()
}

/// BTN-045: the toast once a button is copied.
fn copied_toast(name: &str, project: &str) -> String {
    format!("Copied “{name}” to {project}")
}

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
                    self.run_action(action.id, action.name, Via::Button, cx);
                }
            }
            PillPress::Show(run) => self.show_run(&run, cx),
            PillPress::Nothing => {}
        }
    }

    /// BTN-027: a pill's menu ([`pill_menu`]). A read-only board's has only
    /// `Open last run` (BTN-060).
    pub(crate) fn tile_menu(&self, tile: &BoardTile, me: &WeakEntity<BoardCanvas>, cx: &App) -> Vec<MenuItem> {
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
        let id = tile.id.clone();
        let run = self.tile_run(&id);
        let targets = self.copy_targets(cx);
        let menu = PillMenu {
            read_only: self.read_only(),
            running: run.is_some(),
            last: tile.last.as_ref().is_some_and(|l| !l.session_id.is_empty()),
            schedule: action.schedule.as_ref().map(|s| s.paused == Some(true)),
            others: !targets.is_empty(),
        };
        pill_menu(menu)
            .into_iter()
            .map(|row| {
                let id = id.clone();
                match row {
                    PillItem::Run => {
                        let name = action.name.clone();
                        item(
                            "Run",
                            Icon::Play,
                            Box::new(move |c, cx| c.run_action(id.clone(), name.clone(), Via::Menu, cx)),
                        )
                    }
                    PillItem::ShowRun => {
                        let run = run.clone().unwrap_or_default();
                        item("Show run", Icon::Eye, Box::new(move |c, cx| c.show_run(&run, cx)))
                    }
                    PillItem::OpenLastRun => item(
                        "Open last run",
                        Icon::ExternalLink,
                        Box::new(move |c, cx| c.open_tile(&id, cx)),
                    ),
                    PillItem::Separator => MenuItem::Separator,
                    PillItem::Edit => item(
                        "Edit…",
                        Icon::PencilLine,
                        Box::new(move |c, cx| c.edit_tile_action(&id, cx)),
                    ),
                    PillItem::PauseSchedule => item(
                        "Pause schedule",
                        Icon::Square,
                        Box::new(move |c, cx| c.set_schedule(&id, Some(true), cx)),
                    ),
                    PillItem::ResumeSchedule => item(
                        "Resume schedule",
                        Icon::Play,
                        Box::new(move |c, cx| c.set_schedule(&id, Some(false), cx)),
                    ),
                    PillItem::RemoveSchedule => item(
                        "Remove schedule",
                        Icon::Trash2,
                        Box::new(move |c, cx| c.set_schedule(&id, None, cx)),
                    )
                    .danger(),
                    // BTN-045: a submenu of the other projects.
                    PillItem::CopyTo { .. } => {
                        let rows = targets
                            .iter()
                            .map(|(to, name)| {
                                let (id, to, name) = (id.clone(), to.clone(), name.clone());
                                let me = me.clone();
                                MenuItem::Item {
                                    label: name.clone().into(),
                                    icon: None,
                                    hint: None,
                                    danger: false,
                                    disabled: false,
                                    on_select: Rc::new(move |_, cx| {
                                        if let Some(canvas) = me.upgrade() {
                                            canvas.update(cx, |c, cx| c.copy_tile(&id, &to, &name, cx));
                                        }
                                    }),
                                }
                            })
                            .collect();
                        MenuItem::submenu("Copy to", Icon::Copy, rows)
                    }
                    PillItem::Delete => item(
                        "Delete…",
                        Icon::Trash2,
                        Box::new(move |c, cx| c.ask_delete_tile(&id, cx)),
                    )
                    .danger(),
                }
            })
            .collect()
    }

    /// BTN-045: the projects this board's buttons can be copied to, by id
    /// and name ([`copy_targets`]).
    pub(crate) fn copy_targets(&self, cx: &App) -> Vec<(String, String)> {
        let s = self.state.read(cx);
        let server = self.board.as_ref().and_then(|b| b.project.server.as_deref());
        copy_targets(&s.projects, &s.groups, &self.project_id, server)
    }

    /// BTN-045: `Copy to` › a project (`actions:copy`): the copy goes beside
    /// that board's note pad, and the toast says so.
    fn copy_tile(&mut self, id: &str, to: &str, to_name: &str, cx: &mut Context<'_, Self>) {
        let Some(action) = self.tile_action(id) else { return };
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let (project_id, id, to) = (self.project_id.clone(), id.to_owned(), to.to_owned());
        let toast = copied_toast(&action.name, to_name);
        let state = self.state.clone();
        cx.spawn(async move |this, cx| {
            let copy = {
                let to = to.clone();
                crate::board::on_core(&rt, async move { nodus.actions().copy(&project_id, &id, &to).await }).await
            };
            let _ = this.update(cx, |c, cx| match copy {
                Ok(copy) => {
                    // The grid's copy of that project has it too.
                    state.update(cx, |s, cx| {
                        if let Some(p) = s.projects.iter_mut().find(|p| p.id == to) {
                            p.actions.get_or_insert_with(Vec::new).push(copy);
                        }
                        cx.notify();
                    });
                    c.show_toast(toast, cx);
                }
                Err(err) => c.show_toast(err.ipc_message(), cx),
            });
        })
        .detach();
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

    /// BTN-027, BTN-040: `Edit…` opens the button dialog on its review step.
    fn edit_tile_action(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        self.dialog_ask = Some(DialogAsk::Edit(id.to_owned()));
        cx.notify();
    }

    /// BTN-040, SCHED-045: the button dialog over the board, made from what
    /// was asked for (it needs the window), then drawn until it closes.
    pub(crate) fn render_button_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        if let Some(ask) = self.dialog_ask.take() {
            let made = match ask {
                DialogAsk::Edit(id) => self.tile_action(&id).map(|action| (Some(action), false, None)),
                DialogAsk::NewAutomation(at) => Some((None, true, at)),
            };
            if let Some((action, automation, tile_at)) = made {
                let me = cx.entity().downgrade();
                let on_close: OnClose = Rc::new(move |_, cx| {
                    if let Some(canvas) = me.upgrade() {
                        canvas.update(cx, BoardCanvas::close_button_dialog);
                    }
                });
                let (state, project) = (self.state.clone(), self.project_id.clone());
                self.button_dialog = Some(cx.new(|cx| {
                    ActionDialogView::new(state, project, action, automation, tile_at, on_close, window, cx)
                }));
            }
        }
        self.button_dialog.clone().map(IntoElement::into_any_element)
    }

    /// The button dialog closed (ACT-079), or saved.
    fn close_button_dialog(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(dialog) = self.button_dialog.take() {
            dialog.update(cx, ActionDialogView::closed);
        }
        cx.notify();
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
                Ok(lists) => state.update(cx, |s, cx| s.set_actions(lists, cx)),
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
        self.dialog_ask = Some(DialogAsk::NewAutomation(at));
        cx.notify();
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

    #[test]
    fn btn_027_the_menu_in_order() {
        use PillItem::*;
        let menu = |m: PillMenu| pill_menu(m);
        let plain = PillMenu {
            others: true,
            ..PillMenu::default()
        };
        assert_eq!(
            menu(plain),
            [Run, Separator, Edit, CopyTo { off: false }, Separator, Delete]
        );
        // Its run on the board, and a last run to open.
        assert_eq!(
            menu(PillMenu {
                running: true,
                last: true,
                ..plain
            }),
            [
                ShowRun,
                OpenLastRun,
                Separator,
                Edit,
                CopyTo { off: false },
                Separator,
                Delete
            ]
        );
        // A scheduled button's schedule rows come after Edit…
        assert_eq!(
            menu(PillMenu {
                schedule: Some(false),
                ..plain
            }),
            [
                Run,
                Separator,
                Edit,
                PauseSchedule,
                RemoveSchedule,
                CopyTo { off: false },
                Separator,
                Delete
            ]
        );
        assert_eq!(
            menu(PillMenu {
                schedule: Some(true),
                ..plain
            })[3],
            ResumeSchedule
        );
        // BTN-045: with no other project, Copy to is off.
        assert!(menu(PillMenu::default()).contains(&CopyTo { off: true }));
    }

    #[test]
    fn btn_060_a_read_only_pill_offers_only_its_last_run() {
        use PillItem::*;
        let read_only = PillMenu {
            read_only: true,
            running: true,
            last: true,
            schedule: Some(false),
            others: true,
        };
        assert_eq!(pill_menu(read_only), [OpenLastRun]);
        // Before its first run there's nothing to open, so no menu.
        assert!(
            pill_menu(PillMenu {
                last: false,
                ..read_only
            })
            .is_empty()
        );
        // And a press on it doesn't run it.
        assert_eq!(pill_press(false, true, None), PillPress::Nothing);
    }

    #[test]
    fn btn_045_copies_to_the_other_projects_in_the_grids_order() {
        let project = |id: &str, created: f64, extra: Value| -> Project {
            let mut v = serde_json::json!({
                "id": id, "name": format!("{id} name"), "repoPath": format!("/r/{id}"),
                "color": "blue", "createdAt": created,
            });
            v.as_object_mut()
                .unwrap()
                .extend(extra.as_object().cloned().unwrap_or_default());
            serde_json::from_value(v).unwrap()
        };
        let none = Value::Null;
        let projects = vec![
            project("shop", 1.0, none.clone()),
            project("docs", 2.0, none.clone()),
            project("api", 3.0, serde_json::json!({ "groupId": "g" })),
            project("old", 4.0, serde_json::json!({ "archived": true })),
            project("blog", 5.0, none.clone()),
            project("team-a", 6.0, serde_json::json!({ "server": "srv" })),
            project("team-b", 7.0, serde_json::json!({ "server": "srv" })),
        ];
        let groups: Vec<ProjectGroup> =
            vec![serde_json::from_value(serde_json::json!({ "id": "g", "name": "G", "createdAt": 0 })).unwrap()];
        let ids = |from: &str, server: Option<&str>| -> Vec<String> {
            copy_targets(&projects, &groups, from, server)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        };
        // On a Mac's board: this Mac's others, newest first, the group's
        // after; not archived ones, nor a server's.
        assert_eq!(ids("shop", None), ["blog", "docs", "api"]);
        // On a server's board: the others on that server.
        assert_eq!(ids("team-a", Some("srv")), ["team-b"]);
        assert_eq!(
            copy_targets(&projects, &groups, "team-a", Some("srv"))[0].1,
            "team-b name"
        );
        // None left: Copy to is off.
        assert!(ids("team-a", Some("other")).is_empty());
        assert_eq!(copied_toast("PR sweep", "docs-site"), "Copied “PR sweep” to docs-site");
    }
}
