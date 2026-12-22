//! The macOS-style context menu (`ContextMenu.tsx`, `ContextMenu.css`;
//! UI-158…UI-167), its palette of tiles (UI-341, UI-342) and its rows
//! that open more beside them (a pill's `Copy to`, 31 BTN-045). One window
//! has at most one open, in the [`MenuLayer`], drawn above everything (z 1000).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Anchor, AnyElement, App, Bounds, Context, Div, ElementId, Entity, FocusHandle, Font, FontWeight,
    InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, TextRun, Window, anchored, canvas, deferred, div, point, px,
};

use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::presence::{self, Leaving, inert};
use crate::components::tween::enter;
use crate::theme::tokens::*;
use crate::theme::{self, fonts, motion};

pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;
pub type Custom = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// One row of a menu.
#[derive(Clone)]
pub enum MenuItem {
    Separator,
    Item {
        label: SharedString,
        icon: Option<Icon>,
        /// Right-aligned, e.g. a shortcut like `⌘O`.
        hint: Option<SharedString>,
        danger: bool,
        disabled: bool,
        on_select: Action,
    },
    /// A row drawn as given (the colour swatches).
    Custom(Custom),
    /// A palette of tiles in as many columns as keep its rows full, each
    /// an icon over its name (UI-341).
    Tiles(Vec<Tile>),
    /// The palette's foot line (UI-341): the lit tile's name, what it
    /// makes and its hint, or these words while none is lit.
    Foot(SharedString),
    /// A row whose rows open beside it while the pointer is on it, and stay
    /// while the pointer goes over to them (31 BTN-045's `Copy to`). It's
    /// off with none. Its rows are plain rows and separators.
    Submenu {
        label: SharedString,
        icon: Option<Icon>,
        items: Vec<MenuItem>,
    },
}

/// One of a menu's tiles (UI-341).
#[derive(Clone)]
pub struct Tile {
    pub label: SharedString,
    pub icon: Icon,
    /// What it makes, said on the foot line while it's lit.
    pub line: SharedString,
    /// Right-aligned on the foot line while it's lit, as a row's hint is.
    pub hint: Option<SharedString>,
    pub on_select: Action,
}

impl Tile {
    pub fn new(
        label: impl Into<SharedString>,
        icon: Icon,
        line: impl Into<SharedString>,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon,
            line: line.into(),
            hint: None,
            on_select: Rc::new(on_select),
        }
    }

    pub fn hint(mut self, text: impl Into<SharedString>) -> Self {
        self.hint = Some(text.into());
        self
    }
}

/// A tile's size, and the room between tiles (UI-341).
const TILE_W: f32 = 86.;
const TILE_H: f32 = 60.;
const TILE_GAP: f32 = 2.;
/// The foot line's height under its hairline, and its words' inset (UI-341).
const FOOT_H: f32 = 28.;
const FOOT_X: f32 = 8.;

/// UI-341: the columns `n` tiles are drawn in, so their rows stay full:
/// one row of up to four, else two rows, the second one short by one when
/// `n` is odd.
pub fn columns(n: usize) -> usize {
    if n <= 4 { n.max(1) } else { n.div_ceil(2) }
}

/// UI-341, UI-342: where tile `i` of `n` is drawn across, in half tiles
/// from the left edge of the full rows: a short last row is centred, so
/// its tiles sit between theirs.
fn across(i: usize, n: usize) -> usize {
    let cols = columns(n);
    let in_row = (n - i / cols * cols).min(cols);
    2 * (i % cols) + (cols - in_row)
}

impl MenuItem {
    pub fn item(
        label: impl Into<SharedString>,
        icon: Icon,
        on_select: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self::Item {
            label: label.into(),
            icon: Some(icon),
            hint: None,
            danger: false,
            disabled: false,
            on_select: Rc::new(on_select),
        }
    }

    pub fn hint(mut self, text: impl Into<SharedString>) -> Self {
        if let Self::Item { hint, .. } = &mut self {
            *hint = Some(text.into());
        }
        self
    }

    pub fn danger(mut self) -> Self {
        if let Self::Item { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }

    /// A row that opens `items` beside it (off when there are none).
    pub fn submenu(label: impl Into<SharedString>, icon: Icon, items: Vec<MenuItem>) -> Self {
        Self::Submenu {
            label: label.into(),
            icon: Some(icon),
            items,
        }
    }

    /// Shown, but off: it can't be picked.
    pub fn disabled(mut self) -> Self {
        if let Self::Item { disabled, .. } = &mut self {
            *disabled = true;
        }
        self
    }
}

/// An open menu.
#[derive(Clone)]
pub struct Menu {
    /// Window coordinates: the menu's top-left, or with `align_right` its top-right.
    pub at: Point<Pixels>,
    pub align_right: bool,
    pub items: Vec<MenuItem>,
    /// The button that opened it: presses on it are left to it (UI-161).
    pub anchor: Option<Bounds<Pixels>>,
    /// Told whenever the menu closes, however it closes.
    pub on_close: Option<Action>,
    /// Bumped per opening, so each one animates in.
    pub serial: u64,
}

impl Menu {
    pub fn at(at: Point<Pixels>, items: Vec<MenuItem>) -> Self {
        Self {
            at,
            align_right: false,
            items,
            anchor: None,
            on_close: None,
            serial: 0,
        }
    }

    /// UI-342: a menu with tiles takes the arrow keys and Return.
    fn takes_keys(&self) -> bool {
        self.items.iter().any(|item| matches!(item, MenuItem::Tiles(_)))
    }
}

/// One of a menu's choices, a row or a tile, in the order they're drawn:
/// its line and where it's drawn across, in half tiles (a row's is 0), for
/// the arrow keys, and what it does (none when it's disabled).
struct Spot {
    line: usize,
    col: usize,
    pick: Option<Action>,
}

fn spots(items: &[MenuItem]) -> Vec<Spot> {
    let mut spots = Vec::new();
    let mut line = 0;
    for item in items {
        match item {
            MenuItem::Item {
                disabled, on_select, ..
            } => {
                spots.push(Spot {
                    line,
                    col: 0,
                    pick: (!disabled).then(|| on_select.clone()),
                });
                line += 1;
            }
            MenuItem::Tiles(tiles) => {
                let cols = columns(tiles.len());
                spots.extend(tiles.iter().enumerate().map(|(i, tile)| Spot {
                    line: line + i / cols,
                    col: across(i, tiles.len()),
                    pick: Some(tile.on_select.clone()),
                }));
                line += tiles.len().div_ceil(cols);
            }
            // Its rows are the pointer's; the keys pass over it.
            MenuItem::Submenu { .. } => {
                spots.push(Spot {
                    line,
                    col: 0,
                    pick: None,
                });
                line += 1;
            }
            MenuItem::Separator | MenuItem::Custom(_) | MenuItem::Foot(_) => {}
        }
    }
    spots
}

/// UI-341: the tile choice `hot` is, counting as [`spots`] does.
fn lit_tile(items: &[MenuItem], hot: Option<usize>) -> Option<&Tile> {
    let hot = hot?;
    let mut choice = 0;
    for item in items {
        match item {
            MenuItem::Tiles(tiles) => {
                if let Some(tile) = hot.checked_sub(choice).and_then(|i| tiles.get(i)) {
                    return Some(tile);
                }
                choice += tiles.len();
            }
            MenuItem::Item { .. } | MenuItem::Submenu { .. } => choice += 1,
            MenuItem::Separator | MenuItem::Custom(_) | MenuItem::Foot(_) => {}
        }
    }
    None
}

/// UI-342: where an arrow key moves the lit choice from `from`. ← and →
/// move along its line, ↑ and ↓ to the one drawn nearest across on the line
/// before or after (the left one of two as near); with none lit, ↑ lights
/// the last and the others the first. It stays put at an edge.
fn step(spots: &[Spot], from: Option<usize>, key: &str) -> Option<usize> {
    let open = |i: &usize| spots[*i].pick.is_some();
    let Some(at) = from.filter(|&i| i < spots.len()) else {
        return if key == "up" {
            (0..spots.len()).rev().find(open)
        } else {
            (0..spots.len()).find(open)
        };
    };
    let (line, col) = (spots[at].line, spots[at].col);
    let nearest = |l: usize| {
        (0..spots.len())
            .filter(|i| spots[*i].line == l && open(i))
            .min_by_key(|i| spots[*i].col.abs_diff(col))
    };
    let last_line = spots.last().map_or(0, |s| s.line);
    let moved = match key {
        "left" => (0..at).rev().find(|i| spots[*i].line == line && open(i)),
        "right" => (at + 1..spots.len()).find(|i| spots[*i].line == line && open(i)),
        "up" => (0..line).rev().find_map(nearest),
        "down" => (line + 1..=last_line).find_map(nearest),
        _ => None,
    };
    Some(moved.unwrap_or(at))
}

/// Whether a context menu is open: tooltips stay away meanwhile, as an
/// HTML menu covered whatever had one in 0.9.4.
#[derive(Default, Clone, Copy)]
pub struct MenuOpen(pub bool);

impl gpui::Global for MenuOpen {}

/// The window's menu, if one is open.
#[derive(Default)]
pub struct MenuLayer {
    pub menu: Option<Menu>,
    /// The menu last closed, fading out with the choice it had lit
    /// (MOTION-011).
    leaving: Option<Leaving<(Menu, Option<usize>)>>,
    serial: u64,
    /// The open menu's choice under the pointer or the arrow keys (UI-163),
    /// counted over its rows and tiles as [`spots`] lists them.
    hot: Option<usize>,
    /// The keyboard a menu with tiles takes while it's open (UI-342).
    focus: Option<FocusHandle>,
    /// What had the keyboard before, given back when the menu closes (none
    /// when nothing had it); unset while no menu has taken it.
    gave: Option<Option<FocusHandle>>,
    /// The submenu row (by its choice, as `hot` counts) whose rows show
    /// beside it, and the one of those under the pointer.
    sub: Option<usize>,
    sub_hot: Option<usize>,
    /// Where each submenu row was last drawn, by its choice, and where its
    /// open rows are: a press there isn't a press outside the menu.
    sub_rows: Rc<RefCell<HashMap<usize, Bounds<Pixels>>>>,
    sub_panel: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl MenuLayer {
    pub fn open(&mut self, mut menu: Menu, cx: &mut Context<'_, Self>) {
        self.serial += 1;
        menu.serial = self.serial;
        self.menu = Some(menu);
        self.hot = None;
        self.shut_sub();
        cx.set_global(MenuOpen(true));
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.menu.is_some()
    }

    /// UI-342: a menu with tiles takes the keyboard from whatever has it
    /// (a text field's bindings would get the arrow keys first) until it
    /// closes. Other menus leave it where it is.
    pub fn take_keyboard(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.menu.as_ref().is_some_and(Menu::takes_keys) {
            return;
        }
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        if self.gave.is_none() {
            self.gave = Some(window.focused(cx));
        }
        window.focus(&focus, cx);
    }

    /// Closes the menu and tells its owner. MOTION-011: it fades out where
    /// it was, as it faded in, without taking presses meanwhile.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        // UI-342: the keyboard goes back, unless something took it meanwhile.
        if let Some(gave) = self.gave.take()
            && self.focus.as_ref().is_some_and(|f| f.is_focused(window))
        {
            match gave {
                Some(before) => window.focus(&before, cx),
                None => window.blur(cx),
            }
        }
        self.shut_sub();
        if let Some(menu) = self.menu.take() {
            cx.set_global(MenuOpen(false));
            cx.notify();
            self.leaving = presence::leave(
                (
                    Menu {
                        on_close: None,
                        ..menu.clone()
                    },
                    self.hot.take(),
                ),
                cx,
            );
            if let Some(on_close) = menu.on_close {
                on_close(window, cx);
            }
        }
    }

    /// UI-342: the arrow keys move between the open menu's tiles and rows
    /// and Return picks the one they're on (closes, then runs it), when the
    /// menu has tiles. Whether it took the key.
    pub fn take_key(menus: &Entity<Self>, key: &str, window: &mut Window, cx: &mut App) -> bool {
        let layer = menus.read(cx);
        let Some(menu) = layer.menu.as_ref().filter(|m| m.takes_keys()) else {
            return false;
        };
        let (spots, hot) = (spots(&menu.items), layer.hot);
        match key {
            "enter" => {
                if let Some(pick) = hot.and_then(|i| spots.get(i)).and_then(|s| s.pick.clone()) {
                    menus.update(cx, |m, cx| m.close(window, cx));
                    pick(window, cx);
                }
                true
            }
            "up" | "down" | "left" | "right" => {
                let next = step(&spots, hot, key);
                menus.update(cx, |m, cx| {
                    m.hot = next;
                    cx.notify();
                });
                true
            }
            _ => false,
        }
    }

    /// The pointer coming onto choice `i` of menu `serial`, or leaving it.
    /// Coming onto another row puts an open submenu away.
    fn hover(&mut self, serial: u64, i: usize, on: bool, cx: &mut Context<'_, Self>) {
        if self.menu.as_ref().is_none_or(|m| m.serial != serial) {
            return;
        }
        if on {
            self.hot = Some(i);
            if self.sub != Some(i) {
                self.shut_sub();
            }
        } else if self.hot == Some(i) {
            self.hot = None;
        }
        cx.notify();
    }

    /// The pointer resting on submenu row `i` of menu `serial` opens its rows.
    fn open_sub(&mut self, serial: u64, i: usize, cx: &mut Context<'_, Self>) {
        if self.menu.as_ref().is_none_or(|m| m.serial != serial) || self.sub == Some(i) {
            return;
        }
        self.sub = Some(i);
        self.sub_hot = None;
        cx.notify();
    }

    /// The pointer coming onto row `j` of the open submenu, or leaving it.
    fn hover_sub(&mut self, j: usize, on: bool, cx: &mut Context<'_, Self>) {
        if on {
            self.sub_hot = Some(j);
        } else if self.sub_hot == Some(j) {
            self.sub_hot = None;
        }
        cx.notify();
    }

    fn shut_sub(&mut self) {
        self.sub = None;
        self.sub_hot = None;
        self.sub_panel.set(None);
    }
}

impl Render for MenuLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let leaving = presence::step(&mut self.leaving, window).map(|l| (l.what.clone(), l.shown()));
        let mut layers = Vec::new();
        if let Some(((menu, hot), shown)) = leaving {
            layers.push(self.render_menu(&menu, hot, shown, false, window, cx));
        }
        if let Some(menu) = self.menu.clone() {
            // UI-167: fades in over 90ms --ease-out.
            let opacity = enter(
                window,
                cx,
                ("ctx-menu-in", menu.serial as usize),
                Duration::from_millis(90),
                motion::ease_out,
            );
            layers.push(self.render_menu(&menu, self.hot, opacity, true, window, cx));
        }
        div().children(layers)
    }
}

impl MenuLayer {
    /// A menu `opacity` of the way in; `live` while it's open, else leaving
    /// and inert (MOTION-011).
    fn render_menu(
        &mut self,
        menu: &Menu,
        hot: Option<usize>,
        opacity: f32,
        live: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let t = theme::tokens(cx);
        let this = cx.entity();
        let anchor = menu.anchor;
        let serial = menu.serial;
        // Counts the rows and tiles, as `spots` does.
        let mut choice = 0;
        let mut rows: Vec<AnyElement> = Vec::new();
        // The open submenu's rows.
        let mut sub = None;
        // UI-341: what the foot line tells of.
        let lit = lit_tile(&menu.items, hot);
        for (i, item) in menu.items.iter().enumerate() {
            rows.push(match item {
                MenuItem::Separator => div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(t.separator).into_any_element(),
                MenuItem::Custom(render) => render(window, cx),
                MenuItem::Tiles(tiles) => {
                    let first = choice;
                    choice += tiles.len();
                    tile_grid(tiles, first, hot, serial, &this, &t)
                }
                MenuItem::Foot(rest) => foot(rest, lit, foot_width(&menu.items, rest, window), &t),
                MenuItem::Item {
                    label,
                    icon: item_icon,
                    hint,
                    danger,
                    disabled,
                    on_select,
                } => {
                    let me = choice;
                    choice += 1;
                    let on_select = on_select.clone();
                    let (layer, hover) = (this.clone(), this.clone());
                    let look = RowLook {
                        label: label.clone(),
                        icon: *item_icon,
                        hint: hint.clone(),
                        danger: *danger,
                        disabled: *disabled,
                        on: hot == Some(me) && !disabled,
                        more: false,
                    };
                    row(("ctx-item", i).into(), look, &t)
                        .when(!disabled, |d| {
                            d.on_hover(move |h, _, cx| hover.update(cx, |l, cx| l.hover(serial, me, *h, cx)))
                                // UI-162: closes, then runs the item.
                                .on_click(move |_, window, cx| {
                                    layer.update(cx, |l, cx| l.close(window, cx));
                                    on_select(window, cx);
                                })
                        })
                        .into_any_element()
                }
                MenuItem::Submenu {
                    label,
                    icon: item_icon,
                    items,
                } => {
                    let me = choice;
                    choice += 1;
                    let disabled = items.is_empty();
                    let open = live && self.sub == Some(me) && !disabled;
                    if open {
                        sub = Some(items.clone());
                    }
                    let (hover, press) = (this.clone(), this.clone());
                    let rows = self.sub_rows.clone();
                    let look = RowLook {
                        label: label.clone(),
                        icon: *item_icon,
                        hint: None,
                        danger: false,
                        disabled,
                        // Lit while its rows show, as macOS keeps it.
                        on: (hot == Some(me) || open) && !disabled,
                        more: true,
                    };
                    row(("ctx-item", i).into(), look, &t)
                        .relative()
                        .when(!disabled, |d| {
                            d.on_hover(move |h, _, cx| {
                                hover.update(cx, |l, cx| {
                                    l.hover(serial, me, *h, cx);
                                    if *h {
                                        l.open_sub(serial, me, cx);
                                    }
                                });
                            })
                            .on_click(move |_, _, cx| press.update(cx, |l, cx| l.open_sub(serial, me, cx)))
                        })
                        .child(
                            canvas(
                                move |bounds, _, _| {
                                    rows.borrow_mut().insert(me, bounds);
                                },
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .into_any_element()
                }
            });
        }
        let layer = this.clone();
        let close_out = this.clone();
        let sub_panel = self.sub_panel.clone();
        // UI-342: where the keyboard is while a menu with tiles is open.
        let keyboard = self.focus.clone().filter(|_| live && menu.takes_keys());

        let panel = div()
            .id(if live { "ctx-menu" } else { "ctx-menu-leaving" })
            .when_some(keyboard, |d, focus| d.track_focus(&focus))
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(200.))
            .p(px(5.))
            .rounded(RADIUS_MD)
            .map(|d| frosted(d, t.menu_surface, 30., 1.8))
            .shadow(t.lg())
            .text_size(TEXT_MD)
            .font_weight(FontWeight::NORMAL)
            .scale(0.98 + 0.02 * opacity)
            .group_opacity(opacity)
            .when(live, |d| {
                // UI-166: no other menu over a menu.
                d.on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    // UI-160: a press anywhere else closes it; a press on the
                    // button that opened it is left to that button (UI-161).
                    .on_mouse_down_out(move |e, window, cx| {
                        if anchor.is_some_and(|a| a.contains(&e.position))
                            || sub_panel.get().is_some_and(|b| b.contains(&e.position))
                        {
                            return;
                        }
                        close_out.update(cx, |l, cx| l.close(window, cx));
                    })
            })
            .children(rows);
        let _ = layer;
        let panel = if live {
            panel.into_any_element()
        } else {
            inert(panel).into_any_element()
        };

        let sub = sub.and_then(|items| self.render_sub(items, cx));
        let menu = deferred(
            anchored()
                .position(menu.at)
                .anchor(if menu.align_right {
                    Anchor::TopRight
                } else {
                    Anchor::TopLeft
                })
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(1000);
        div().child(menu).children(sub).into_any_element()
    }

    /// The open submenu's rows, beside its row: its first row level with
    /// it. A row picked closes the whole menu, then runs.
    fn render_sub(&mut self, items: Vec<MenuItem>, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let row_at = self.sub.and_then(|i| self.sub_rows.borrow().get(&i).copied())?;
        let t = theme::tokens(cx);
        let this = cx.entity();
        let mut j = 0;
        let mut rows: Vec<AnyElement> = Vec::new();
        for (k, item) in items.into_iter().enumerate() {
            match item {
                MenuItem::Separator => {
                    rows.push(div().h(px(1.)).mx(px(8.)).my(px(4.)).bg(t.separator).into_any_element());
                }
                MenuItem::Item {
                    label,
                    icon: item_icon,
                    hint,
                    danger,
                    disabled,
                    on_select,
                } => {
                    let me = j;
                    j += 1;
                    let (layer, hover) = (this.clone(), this.clone());
                    let look = RowLook {
                        label,
                        icon: item_icon,
                        hint,
                        danger,
                        disabled,
                        on: self.sub_hot == Some(me) && !disabled,
                        more: false,
                    };
                    rows.push(
                        row(("ctx-sub-item", k).into(), look, &t)
                            .when(!disabled, |d| {
                                d.on_hover(move |h, _, cx| hover.update(cx, |l, cx| l.hover_sub(me, *h, cx)))
                                    // UI-162: closes, then runs the item.
                                    .on_click(move |_, window, cx| {
                                        layer.update(cx, |l, cx| l.close(window, cx));
                                        on_select(window, cx);
                                    })
                            })
                            .into_any_element(),
                    );
                }
                MenuItem::Custom(_) | MenuItem::Tiles(_) | MenuItem::Foot(_) | MenuItem::Submenu { .. } => {}
            }
        }
        let measured = self.sub_panel.clone();
        let panel = div()
            .id("ctx-sub-menu")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(200.))
            .p(px(5.))
            .rounded(RADIUS_MD)
            .map(|d| frosted(d, t.menu_surface, 30., 1.8))
            .shadow(t.lg())
            .text_size(TEXT_MD)
            .font_weight(FontWeight::NORMAL)
            .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .children(rows)
            .child(
                canvas(move |bounds, _, _| measured.set(Some(bounds)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        // Its 5 px padding puts its first row level with the submenu row.
        let at = point(row_at.right() + px(5.), row_at.top() - px(5.));
        Some(
            deferred(anchored().position(at).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1001)
                .into_any_element(),
        )
    }
}

/// How a row looks (UI-159): its icon, label and hint; red when `danger`,
/// faded when `disabled`, lit while `on`, and a chevron when it opens more.
struct RowLook {
    label: SharedString,
    icon: Option<Icon>,
    hint: Option<SharedString>,
    danger: bool,
    disabled: bool,
    on: bool,
    more: bool,
}

/// A row of a menu or a submenu, as [`RowLook`] says; the caller adds what
/// the pointer does to it.
fn row(id: ElementId, look: RowLook, t: &Tokens) -> Stateful<Div> {
    let color = if look.on {
        t.text_on_accent
    } else if look.danger {
        t.status_waiting
    } else {
        t.text_primary
    };
    let hint_color = if look.on {
        Rgba8::with_alpha(color, 0.8)
    } else {
        t.text_tertiary
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .h(px(26.))
        .pl(px(6.))
        .pr(px(if look.more { 6. } else { 10. }))
        .rounded(px(5.))
        .text_color(color)
        .when(look.on, |d| d.bg(t.accent))
        .when(look.disabled, |d| d.opacity(0.4))
        .child(
            div()
                .flex()
                .justify_center()
                .w(px(16.))
                .flex_none()
                .opacity(0.85)
                .when_some(look.icon, |d, i| d.child(icon(i, 14., 2., color))),
        )
        .child(div().flex_1().child(look.label))
        .when_some(look.hint, |d, hint| {
            d.child(div().text_size(TEXT_SM).text_color(hint_color).child(hint))
        })
        .when(look.more, |d| {
            d.child(
                div()
                    .flex_none()
                    .opacity(0.7)
                    .child(icon(Icon::ChevronRight, 12., 2., hint_color)),
            )
        })
}

/// UI-341: a palette's tiles in [`columns`], a short last row centred,
/// the first of them choice `first`. Each is its icon over its name; the
/// lit one has the hover fill, its icon in the accent.
fn tile_grid(
    tiles: &[Tile],
    first: usize,
    hot: Option<usize>,
    serial: u64,
    layer: &Entity<MenuLayer>,
    t: &Tokens,
) -> AnyElement {
    let cols = columns(tiles.len());
    let lines = tiles.chunks(cols).enumerate().map(|(line, row)| {
        div()
            .flex()
            .gap(px(TILE_GAP))
            .children(row.iter().enumerate().map(|(col, tile)| {
                let me = first + line * cols + col;
                let on = hot == Some(me);
                let (hover, pick, on_select) = (layer.clone(), layer.clone(), tile.on_select.clone());
                div()
                    .id(("ctx-tile", me))
                    .flex()
                    .flex_col()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .w(px(TILE_W))
                    .h(px(TILE_H))
                    .rounded(px(6.))
                    .text_size(TEXT_SM)
                    .text_color(t.text_primary)
                    .when(on, |d| d.bg(t.bg_hover))
                    .on_hover(move |h, _, cx| hover.update(cx, |l, cx| l.hover(serial, me, *h, cx)))
                    // UI-162: closes, then runs the tile.
                    .on_click(move |_, window, cx| {
                        pick.update(cx, |l, cx| l.close(window, cx));
                        on_select(window, cx);
                    })
                    .child(icon(tile.icon, 20., 2., if on { t.accent } else { t.text_secondary }))
                    .child(div().whitespace_nowrap().child(tile.label.clone()))
            }))
    });
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(TILE_GAP))
        .children(lines)
        .into_any_element()
}

/// UI-341: the line under a palette, a hairline above it. While a tile is
/// lit it's the tile's name, then what it makes, and its hint at the right;
/// else `rest`. It's at least `width` wide whatever it says, so the menu
/// keeps its size.
fn foot(rest: &SharedString, lit: Option<&Tile>, width: Pixels, t: &Tokens) -> AnyElement {
    let line = div()
        .flex()
        .items_center()
        .gap(px(5.))
        .min_w(width)
        .h(px(FOOT_H))
        .px(px(FOOT_X))
        .text_size(TEXT_SM)
        .whitespace_nowrap();
    let line = match lit {
        None => line.child(div().text_color(t.text_tertiary).child(rest.clone())),
        Some(tile) => line
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_primary)
                    .child(tile.label.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(t.text_tertiary)
                    .child(format!("· {}", tile.line)),
            )
            .when_some(tile.hint.clone(), |d, hint| {
                d.child(
                    div()
                        .flex_none()
                        .pl(px(8.))
                        .text_size(TEXT_XS)
                        .text_color(t.text_tertiary)
                        .child(hint),
                )
            }),
    };
    div()
        .flex()
        .flex_col()
        .mt(px(4.))
        .child(div().h(px(1.)).mx(px(FOOT_X)).bg(t.separator))
        .child(line)
        .into_any_element()
}

/// UI-341: how wide the foot line is: room for the widest thing it says,
/// over every tile in `items` and `rest`, so nothing on it is cut.
fn foot_width(items: &[MenuItem], rest: &str, window: &Window) -> Pixels {
    let measure = |text: &str, size: Pixels, weight: FontWeight| {
        let run = TextRun {
            len: text.len(),
            font: Font {
                weight,
                ..gpui::font(fonts::UI)
            },
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(SharedString::from(text.to_owned()), size, &[run], None);
        f32::from(line.width)
    };
    let widest = items
        .iter()
        .filter_map(|item| match item {
            MenuItem::Tiles(tiles) => Some(tiles),
            _ => None,
        })
        .flatten()
        .map(|tile| {
            measure(&tile.label, TEXT_SM, FontWeight::MEDIUM)
                + 5.
                + measure(&format!("· {}", tile.line), TEXT_SM, FontWeight::NORMAL)
                + tile
                    .hint
                    .as_ref()
                    .map_or(0., |hint| 8. + measure(hint, TEXT_XS, FontWeight::NORMAL))
        })
        .fold(measure(rest, TEXT_SM, FontWeight::NORMAL), f32::max);
    px((widest + 2. * FOOT_X).ceil() + 1.)
}

/// Colour helpers for rows.
struct Rgba8;

impl Rgba8 {
    fn with_alpha(c: gpui::Rgba, share: f32) -> gpui::Rgba {
        gpui::Rgba { a: c.a * share, ..c }
    }
}

/// How tall a menu is drawn: its 5 px padding, 26 a row, 9 a separator,
/// a palette's rows of tiles 2 apart, and 33 its foot line with its
/// hairline (rows drawn as given aren't counted).
pub fn menu_height(items: &[MenuItem]) -> f32 {
    10.0 + items
        .iter()
        .map(|item| match item {
            MenuItem::Item { .. } | MenuItem::Submenu { .. } => 26.0,
            MenuItem::Separator => 9.0,
            MenuItem::Tiles(tiles) => {
                let lines = tiles.len().div_ceil(columns(tiles.len())) as f32;
                lines * TILE_H + (lines - 1.0).max(0.0) * TILE_GAP
            }
            MenuItem::Foot(_) => 4.0 + 1.0 + FOOT_H,
            MenuItem::Custom(_) => 0.0,
        })
        .sum::<f32>()
}

/// Where a menu dropped from a button goes: right-aligned 4px below it.
pub fn below_right(bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(bounds.right(), bounds.bottom() + px(4.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(label: &str) -> Tile {
        Tile::new(label.to_owned(), Icon::Plus, "", |_, _| {})
    }

    fn row(label: &str) -> MenuItem {
        MenuItem::item(label.to_owned(), Icon::Plus, |_, _| {})
    }

    /// A palette of `n` tiles, then Add from GitHub under a separator, and
    /// the foot line.
    fn palette(n: usize) -> Vec<MenuItem> {
        vec![
            MenuItem::Tiles((0..n).map(|i| tile(&i.to_string())).collect()),
            MenuItem::Separator,
            row("Add from GitHub"),
            MenuItem::Foot("Add to the board".into()),
        ]
    }

    fn places(items: &[MenuItem]) -> Vec<(usize, usize)> {
        spots(items).iter().map(|s| (s.line, s.col)).collect()
    }

    // UI-341
    #[test]
    fn columns_keep_the_rows_full() {
        let counts: Vec<usize> = [8, 7, 6, 5, 4, 3, 2, 1].map(columns).to_vec();
        assert_eq!(counts, [4, 4, 3, 3, 4, 3, 2, 1]);
    }

    // UI-341, UI-342
    #[test]
    fn spots_say_where_tiles_are_drawn() {
        // 4 × 2, then the row.
        assert_eq!(
            places(&palette(8)),
            [(0, 0), (0, 2), (0, 4), (0, 6), (1, 0), (1, 2), (1, 4), (1, 6), (2, 0)]
        );
        // 3 + 2: the short row centred, its tiles between the full row's.
        assert_eq!(places(&palette(5)), [(0, 0), (0, 2), (0, 4), (1, 1), (1, 3), (2, 0)]);
        // 4 + 3.
        assert_eq!(
            places(&palette(7)),
            [(0, 0), (0, 2), (0, 4), (0, 6), (1, 1), (1, 3), (1, 5), (2, 0)]
        );
        // One row of four.
        assert_eq!(places(&palette(4)), [(0, 0), (0, 2), (0, 4), (0, 6), (1, 0)]);
    }

    // UI-342
    #[test]
    fn arrows_start_at_an_end() {
        let s = spots(&palette(8));
        assert_eq!(step(&s, None, "down"), Some(0));
        assert_eq!(step(&s, None, "right"), Some(0));
        assert_eq!(step(&s, None, "up"), Some(8));
        assert_eq!(step(&[], None, "down"), None);
    }

    // UI-342
    #[test]
    fn arrows_move_over_four_columns() {
        let s = spots(&palette(8));
        assert_eq!(step(&s, Some(0), "right"), Some(1));
        assert_eq!(step(&s, Some(3), "left"), Some(2));
        // Down keeps the column, then reaches the row under the tiles.
        assert_eq!(step(&s, Some(2), "down"), Some(6));
        assert_eq!(step(&s, Some(6), "down"), Some(8));
        assert_eq!(step(&s, Some(8), "up"), Some(4));
        assert_eq!(step(&s, Some(7), "up"), Some(3));
    }

    // UI-342
    #[test]
    fn arrows_move_over_a_centred_short_row() {
        // 0 1 2
        //  3 4
        // Add from GitHub (5)
        let s = spots(&palette(5));
        assert_eq!(step(&s, Some(3), "right"), Some(4));
        assert_eq!(step(&s, Some(4), "left"), Some(3));
        // Down to the nearest drawn, the left one of two as near.
        assert_eq!(step(&s, Some(0), "down"), Some(3));
        assert_eq!(step(&s, Some(1), "down"), Some(3));
        assert_eq!(step(&s, Some(2), "down"), Some(4));
        assert_eq!(step(&s, Some(3), "up"), Some(0));
        assert_eq!(step(&s, Some(4), "up"), Some(1));
        // The short row is the last: down reaches the row, and up from it
        // comes back to the short row.
        assert_eq!(step(&s, Some(4), "down"), Some(5));
        assert_eq!(step(&s, Some(5), "up"), Some(3));
        // 3 × 2 keeps its columns.
        let s = spots(&palette(6));
        assert_eq!(step(&s, Some(1), "down"), Some(4));
        assert_eq!(step(&s, Some(5), "up"), Some(2));
    }

    // UI-342
    #[test]
    fn arrows_stay_put_at_an_edge() {
        let s = spots(&palette(5));
        assert_eq!(step(&s, Some(0), "up"), Some(0));
        assert_eq!(step(&s, Some(0), "left"), Some(0));
        assert_eq!(step(&s, Some(2), "right"), Some(2));
        assert_eq!(step(&s, Some(4), "right"), Some(4));
        assert_eq!(step(&s, Some(5), "down"), Some(5));
    }

    // UI-342
    #[test]
    fn arrows_skip_disabled_rows() {
        let mut off = row("off");
        if let MenuItem::Item { disabled, .. } = &mut off {
            *disabled = true;
        }
        let s = spots(&[MenuItem::Tiles(vec![tile("a"), tile("b")]), off, row("on")]);
        assert!(s[2].pick.is_none());
        assert_eq!(step(&s, Some(1), "down"), Some(3));
        assert_eq!(step(&s, Some(3), "up"), Some(0));
    }

    // UI-341
    #[test]
    fn the_foot_line_tells_of_the_lit_tile_only() {
        let items = palette(5);
        let lit = |hot| lit_tile(&items, hot).map(|t| t.label.to_string());
        assert_eq!(lit(None), None);
        assert_eq!(lit(Some(0)), Some("0".to_owned()));
        assert_eq!(lit(Some(4)), Some("4".to_owned()));
        // Add from GitHub: the foot line rests.
        assert_eq!(lit(Some(5)), None);
    }

    // UI-341
    #[test]
    fn a_palettes_height_counts_its_rows_and_foot() {
        // Padding, two rows of tiles, the separator, the row, the foot.
        assert_eq!(menu_height(&palette(8)), 10.0 + 122.0 + 9.0 + 26.0 + 33.0);
        assert_eq!(menu_height(&palette(4)), 10.0 + 60.0 + 9.0 + 26.0 + 33.0);
    }
}
