//! Making things from an edge (spec 14, SHAPE-060…SHAPE-066): with the
//! pointer over a card, note, view or shape, a dot shows out from each side.
//! A click on one puts a linked copy of a shape beside it, or for anything
//! else opens a menu of shapes; a drag from one draws a link, which holds
//! what it's let go on, or puts a new shape there. ⌥ and an arrow key do a
//! click's work for the one thing selected.

use nodus_board::geometry::Point;
use nodus_board::routes::{End, Side, route_as};
use nodus_board::shapes::{place_at, place_beside};
use nodus_domain::{BoardLink, BoardShape, LinkRoute, Rect};

use super::*;
use crate::board::cards::anim;
use crate::board::scene::NodeKind;
use crate::board::shapes::default_size;
use crate::components::tween::{Mix as _, transition};
use crate::theme::tokens::DUR_MED;

/// How far out from a side its dot sits, its radius, and how near a press
/// must come to take it, in screen px.
const DOT_OUT_PX: f64 = 14.0;
const DOT_R_PX: f32 = 5.0;
const DOT_HIT_PX: f64 = 11.0;
/// How much bigger the dot under the pointer is, in screen px.
const DOT_HOT_GROW_PX: f32 = 2.5;
/// A dot's opacity while the pointer isn't on it; the one it's on is full.
const DOT_REST_ALPHA: f32 = 0.45;
/// How far from a thing the pointer can go and keep its dots, in screen px.
const HOVER_PAD_PX: f64 = 34.0;
/// A thing shows no dots while it's narrower or shorter than this on screen.
const MIN_ON_SCREEN_PX: f64 = 36.0;
/// The shape menu: its buttons, gap and padding, and its caption, in px.
const MENU_BUTTON: f32 = 30.0;
const MENU_GAP: f32 = 2.0;
const MENU_PAD: f32 = 5.0;
const MENU_CAPTION: f32 = 18.0;
/// The prompt bar's row at the canvas's foot, which pop-ups keep clear of.
pub(crate) const BAR_ROW: f32 = 96.0;

/// Where the shape menu was asked for: a side of the thing, or the point
/// a link from it was let go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MenuPlace {
    Side(Side),
    At(Pt),
}

/// SHAPE-063: the menu of shapes out for a card, note or view.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapeMenu {
    pub from: String,
    pub place: MenuPlace,
    /// The kind under the pointer, which the preview shows.
    pub hover: Option<ShapeKind>,
}

/// What the dots and the preview paint this frame, in board units.
pub(crate) struct EdgePaint {
    pub dots: Vec<EdgeDot>,
    /// Where a new shape would go, and the line to it.
    pub preview: Option<(ShapeKind, Rect, Vec<Point>)>,
}

/// A dot as it's painted this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EdgeDot {
    /// Its middle, in board units.
    pub at: Pt,
    /// How far it has risen to the one under the pointer: 0 at rest, 1 on it.
    pub hot: f32,
    /// How far its thing's dots have faded in: 0 gone, 1 shown.
    pub shown: f32,
}

/// The things whose dots show or are still fading out, each with its box
/// as it last was, where a thing no longer on the board fades out.
#[derive(Default)]
struct EdgeFades(Vec<(String, Rect)>);

/// A side as the arrow keys name it.
pub(crate) fn side_for_key(key: &str) -> Option<Side> {
    match key {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        "up" => Some(Side::Top),
        "down" => Some(Side::Bottom),
        _ => None,
    }
}

impl BoardCanvas {
    /// The thing whose dots show, and its box, while they can be used: the
    /// pointer tool out, nothing under way, its words not being written.
    pub(crate) fn edge_dots(&self) -> Option<(String, Rect)> {
        let ink = &self.overlays.ink;
        if ink.tool != InkTool::Select || ink.gesture.is_some() || ink.menu.is_some() || self.read_only() {
            return None;
        }
        let id = ink.edge.clone()?;
        // Not while words are being written anywhere.
        if self.renaming.is_some() || !matches!(self.gesture, crate::board::canvas::Gesture::Idle) {
            return None;
        }
        let r = self.attach_rect(&id)?;
        // Too small on screen to tell its dots apart.
        if r.w.min(r.h) * self.viewport.zoom < MIN_ON_SCREEN_PX {
            return None;
        }
        Some((id, r))
    }

    /// A side's dot, in board units.
    fn dot_at(&self, r: Rect, side: Side) -> Pt {
        let m = side.middle(r);
        let (nx, ny) = side.normal();
        let out = DOT_OUT_PX / self.viewport.zoom;
        [m.x + nx * out, m.y + ny * out]
    }

    /// The dot under a board point.
    pub(crate) fn edge_dot_at(&self, p: Pt) -> Option<Side> {
        let (_, r) = self.edge_dots()?;
        let tol = DOT_HIT_PX / self.viewport.zoom;
        Side::ALL
            .into_iter()
            .map(|s| (s, distance(self.dot_at(r, s), p)))
            .filter(|(_, d)| *d <= tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(s, _)| s)
    }

    /// SHAPE-060: which thing's dots show with the pointer at `p`: the one
    /// under it, else the one whose dots it's near.
    pub(crate) fn ink_edge_hover(&mut self, p: Pt, on_board: bool) -> bool {
        let pad = HOVER_PAD_PX / self.viewport.zoom;
        let near =
            |r: Rect| p[0] >= r.x - pad && p[0] <= r.x + r.w + pad && p[1] >= r.y - pad && p[1] <= r.y + r.h + pad;
        let next = if on_board && self.overlays.ink.tool == InkTool::Select {
            let keep = self
                .overlays
                .ink
                .edge
                .as_deref()
                .filter(|id| self.attach_rect(id).is_some_and(near))
                .map(str::to_owned);
            self.attachable_at(Point { x: p[0], y: p[1] }, None)
                .filter(|id| !self.has_no_dots(id))
                .or(keep)
                .or_else(|| {
                    super::super::super::scene::paint_order(&self.nodes)
                        .into_iter()
                        .rev()
                        .map(|i| &self.nodes[i])
                        .find(|n| !self.has_no_dots(&n.id) && self.attach_rect(&n.id).is_some_and(near))
                        .map(|n| n.id.clone())
                })
        } else {
            None
        };
        let dot = if next.is_some() { self.edge_dot_at(p) } else { None };
        let changed = next != self.overlays.ink.edge || dot != self.overlays.ink.edge_dot;
        self.overlays.ink.edge = next;
        self.overlays.ink.edge_dot = if self.overlays.ink.edge.is_some() {
            self.edge_dot_at(p)
        } else {
            None
        };
        changed
    }

    /// Frames, tiles and goals show no dots; nor do rails, whose ports
    /// draw their links (RAIL-024), nor loose tickets, which links don't
    /// hold yet (TICKET-030).
    fn has_no_dots(&self, id: &str) -> bool {
        self.node(id).is_some_and(|n| {
            matches!(
                n.kind,
                NodeKind::Section { .. }
                    | NodeKind::Tile { .. }
                    | NodeKind::Goal { .. }
                    | NodeKind::Rail { .. }
                    | NodeKind::Ticket { .. }
            )
        })
    }

    /// What a new shape made from `from` is like: a copy of a shape (its
    /// kind, size, colour and style, without its words), or none for
    /// anything else, which asks with the menu.
    fn copy_of(&self, from: &str) -> Option<BoardShape> {
        let s = self.shape(from)?;
        Some(BoardShape {
            text: String::new(),
            image: None,
            by: None,
            ..s.clone()
        })
    }

    /// A shape of `kind`, at its usual size, in the shapes' colour.
    fn fresh(&self, kind: ShapeKind) -> BoardShape {
        let (w, h) = default_size(kind);
        BoardShape {
            id: String::new(),
            kind,
            x: 0.0,
            y: 0.0,
            w,
            h,
            color: self.overlays.ink.shape_color(),
            text: String::new(),
            image: None,
            by: None,
            created_at: 0.0,
            style: Default::default(),
            extra: serde_json::Map::new(),
        }
    }

    /// What the shapes made from an edge keep clear of: what's drawn.
    fn edge_obstacles(&self, except: &str) -> Vec<Rect> {
        self.nodes
            .iter()
            .filter(|n| !n.hidden && n.id != except && !matches!(n.kind, NodeKind::Section { .. }))
            .map(crate::board::scene::FlowNode::rect)
            .collect()
    }

    /// SHAPE-061: a click on a dot, or ⌥ and an arrow key.
    pub(crate) fn edge_add(&mut self, from: &str, side: Side, cx: &mut Context<'_, Self>) {
        let Some(r) = self.attach_rect(from) else { return };
        match self.copy_of(from) {
            Some(like) => {
                let at = place_beside(r, side, like.w, like.h, &self.edge_obstacles(from));
                self.add_linked_shape(from, like, at, cx);
            }
            None => self.open_shape_menu(from, MenuPlace::Side(side), cx),
        }
    }

    /// SHAPE-062: a link from a dot let go on nothing.
    pub(crate) fn edge_drop(&mut self, from: &str, at: Pt, cx: &mut Context<'_, Self>) {
        let Some(r) = self.attach_rect(from) else { return };
        match self.copy_of(from) {
            Some(like) => {
                let rect = place_at(r, Point { x: at[0], y: at[1] }, like.w, like.h);
                self.add_linked_shape(from, like, rect, cx);
            }
            None => self.open_shape_menu(from, MenuPlace::At(at), cx),
        }
    }

    /// A new shape like `like` at `rect`, linked from `from`, as one change;
    /// selected, its words open for writing (the field takes the keyboard).
    /// Counted as a shape from an edge (29 USAGE-092).
    fn add_linked_shape(&mut self, from: &str, like: BoardShape, rect: Rect, cx: &mut Context<'_, Self>) {
        self.used(Feature::ShapeAdd, Via::Edge, None, cx);
        let now = crate::parity::now_ms(cx);
        let shape = BoardShape {
            id: uuid::Uuid::new_v4().to_string(),
            x: js::round(rect.x),
            y: js::round(rect.y),
            created_at: now,
            ..like
        };
        let link = BoardLink {
            id: uuid::Uuid::new_v4().to_string(),
            from: LinkEnd::on(from),
            to: LinkEnd::on(shape.id.clone()),
            color: self.overlays.ink.shape_color(),
            label: String::new(),
            by: None,
            transfer: None,
            created_at: now,
            style: Default::default(),
            extra: serde_json::Map::new(),
        };
        let id = shape.id.clone();
        let mut change = nodus_board::drawing::Change::default();
        change.shape(None, Some(shape));
        change.link(None, Some(link));
        self.commit_change(change, cx);
        self.overlays.ink.link = None;
        self.overlays.ink.selected = None;
        for n in &mut self.nodes {
            n.selected = n.id == id;
        }
        self.selection_rect = false;
        self.sync_selection(cx);
        self.set_renaming(Some(id), cx);
        cx.notify();
    }

    fn open_shape_menu(&mut self, from: &str, place: MenuPlace, cx: &mut Context<'_, Self>) {
        self.overlays.ink.menu = Some(ShapeMenu {
            from: from.to_owned(),
            place,
            hover: None,
        });
        self.overlays.ink.edge_dot = None;
        cx.notify();
    }

    /// SHAPE-063: a kind picked in the menu.
    pub(crate) fn pick_menu_shape(&mut self, kind: ShapeKind, cx: &mut Context<'_, Self>) {
        let Some(menu) = self.overlays.ink.menu.take() else {
            return;
        };
        let Some(r) = self.attach_rect(&menu.from) else { return };
        let like = self.fresh(kind);
        let rect = match menu.place {
            MenuPlace::Side(side) => place_beside(r, side, like.w, like.h, &self.edge_obstacles(&menu.from)),
            MenuPlace::At(p) => place_at(r, Point { x: p[0], y: p[1] }, like.w, like.h),
        };
        self.add_linked_shape(&menu.from, like, rect, cx);
    }

    pub(crate) fn close_shape_menu(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let open = self.overlays.ink.menu.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Where a new shape would go now, if one would: the dot under the
    /// pointer, or the menu's place for the kind under the pointer.
    fn edge_preview(&self) -> Option<(String, ShapeKind, Rect)> {
        let ink = &self.overlays.ink;
        if let Some(menu) = &ink.menu {
            let r = self.attach_rect(&menu.from)?;
            let like = self.fresh(menu.hover.unwrap_or(ShapeKind::Rect));
            let rect = match menu.place {
                MenuPlace::Side(side) => place_beside(r, side, like.w, like.h, &self.edge_obstacles(&menu.from)),
                MenuPlace::At(p) => place_at(r, Point { x: p[0], y: p[1] }, like.w, like.h),
            };
            return Some((menu.from.clone(), like.kind, rect));
        }
        let (id, r) = self.edge_dots()?;
        let side = ink.edge_dot?;
        let like = self.copy_of(&id).unwrap_or_else(|| self.fresh(ShapeKind::Rect));
        let rect = place_beside(r, side, like.w, like.h, &self.edge_obstacles(&id));
        Some((id, like.kind, rect))
    }

    /// The dots and the preview to paint this frame. A thing's dots fade in
    /// as they come and out as they go, following it while it moves, and
    /// the dot under the pointer glides up to its full size and opacity.
    pub(crate) fn edge_paint(&self, window: &mut Window, cx: &mut App) -> EdgePaint {
        let live = self.edge_dots();
        let fades = window.use_keyed_state("edge-dots", cx, |_, _| EdgeFades::default());
        let things = fades.update(cx, |f, _| {
            if let Some((id, r)) = &live {
                f.0.retain(|(i, _)| i != id);
                f.0.push((id.clone(), *r));
            }
            f.0.clone()
        });
        let mut dots = Vec::new();
        let mut gone = Vec::new();
        for (id, last) in things {
            let on = live.as_ref().is_some_and(|(l, _)| *l == id);
            let shown = enter(window, cx, anim::key(&id, "edge-dots-in"), DUR_MED, motion::ease_out)
                * transition(
                    window,
                    cx,
                    anim::key(&id, "edge-dots-out"),
                    if on { 1.0f32 } else { 0.0 },
                    DUR_MED,
                    motion::ease_out,
                );
            if !on && shown <= 0.0 {
                gone.push(id);
                continue;
            }
            let r = self.attach_rect(&id).unwrap_or(last);
            for (i, side) in Side::ALL.into_iter().enumerate() {
                let hot = on && self.overlays.ink.edge_dot == Some(side);
                let hot = transition(
                    window,
                    cx,
                    anim::key_n(&id, "edge-dot-hot", i),
                    if hot { 1.0f32 } else { 0.0 },
                    DUR_FAST,
                    motion::ease_out,
                );
                dots.push(EdgeDot {
                    at: self.dot_at(r, side),
                    hot,
                    shown,
                });
            }
        }
        if !gone.is_empty() {
            fades.update(cx, |f, _| f.0.retain(|(id, _)| !gone.contains(id)));
        }
        let preview = self.edge_preview().and_then(|(from, kind, rect)| {
            let src = self.attach_rect(&from)?;
            let line = route_as(LinkRoute::Curved, End::Node(src), End::Node(rect));
            Some((kind, rect, line))
        });
        EdgePaint { dots, preview }
    }

    /// The menu's top left on the board's canvas, in px: beside where the
    /// shape would go, clear of it.
    fn menu_origin(&self) -> Option<(f32, f32)> {
        let menu = self.overlays.ink.menu.as_ref()?;
        let r = self.attach_rect(&menu.from)?;
        let like = self.fresh(ShapeKind::Rect);
        let (rect, side) = match menu.place {
            MenuPlace::Side(side) => (
                place_beside(r, side, like.w, like.h, &self.edge_obstacles(&menu.from)),
                side,
            ),
            MenuPlace::At(p) => {
                let at = Point { x: p[0], y: p[1] };
                (place_at(r, at, like.w, like.h), nodus_board::routes::facing(r, at))
            }
        };
        let vp = self.viewport;
        let (w, h) = menu_size();
        let (x, y) = ((vp.x + rect.x * vp.zoom) as f32, (vp.y + rect.y * vp.zoom) as f32);
        let (rw, rh) = ((rect.w * vp.zoom) as f32, (rect.h * vp.zoom) as f32);
        let below = (x + rw / 2.0 - w / 2.0, y + rh + 10.0);
        let above = (x + rw / 2.0 - w / 2.0, y - h - 10.0);
        let right = (x + rw + 10.0, y + rh / 2.0 - h / 2.0);
        let left = (x - w - 10.0, y + rh / 2.0 - h / 2.0);
        let spots = match side {
            Side::Left | Side::Right => [below, above, right, left],
            Side::Bottom | Side::Top => [right, left, below, above],
        };
        // On the canvas, clear of the prompt bar's row at its foot, and of
        // where the shape would go.
        let (cw, ch) = self.canvas_size();
        let (cw, ch) = (cw as f32, ch as f32);
        let fits = |(sx, sy): (f32, f32)| sx >= 8.0 && sy >= 8.0 && sx + w <= cw - 8.0 && sy + h <= ch - BAR_ROW;
        let fit = |(sx, sy): (f32, f32)| {
            (
                sx.clamp(8.0, (cw - w - 8.0).max(8.0)),
                sy.clamp(8.0, (ch - h - BAR_ROW).max(8.0)),
            )
        };
        Some(spots.into_iter().find(|&s| fits(s)).unwrap_or_else(|| fit(spots[0])))
    }

    /// SHAPE-063: the menu of shapes, a frosted panel like the dock's
    /// pickers: six kinds in two rows, the one under the pointer named.
    pub(crate) fn render_shape_menu(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let menu = self.overlays.ink.menu.clone()?;
        let (x, y) = self.menu_origin()?;
        let t = theme::tokens(cx);
        let me = cx.entity().downgrade();
        let buttons: Vec<AnyElement> = SHAPE_KINDS
            .iter()
            .map(|&(kind, name)| {
                let me = me.clone();
                let hover_me = me.clone();
                div()
                    .id(("shape-menu-kind", kind as usize))
                    .on_hover(move |on, _, cx| {
                        if let Some(c) = hover_me.upgrade() {
                            c.update(cx, |c, cx| {
                                if let Some(m) = &mut c.overlays.ink.menu {
                                    let next = if *on {
                                        Some(kind)
                                    } else {
                                        m.hover.filter(|k| *k != kind)
                                    };
                                    if m.hover != next {
                                        m.hover = next;
                                        cx.notify();
                                    }
                                }
                            });
                        }
                    })
                    .child(dock::tool_button(
                        ("shape-menu", kind as usize),
                        &t,
                        false,
                        false,
                        name.to_owned(),
                        move |el, fg| {
                            el.size(px(MENU_BUTTON))
                                .child(ov_icon(dock::shape_icon(kind), 16., 1.8, fg))
                        },
                        move |_, cx| {
                            if let Some(c) = me.upgrade() {
                                c.update(cx, |c, cx| c.pick_menu_shape(kind, cx));
                            }
                        },
                        window,
                        cx,
                    ))
                    .into_any_element()
            })
            .collect();
        let caption = menu.hover.map_or("Add a shape", dock::shape_name);
        let rise = enter(window, cx, "shape-menu-in", DUR_FAST, motion::ease_out);
        let (w, _) = menu_size();
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(w))
                .occlude()
                .p(px(MENU_PAD))
                .rounded(px(12.))
                .map(|d| frosted(d, crate::board::hud::rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
                .shadow(t.lg())
                .group_opacity(rise)
                .translate(px(0.), px(4. * (1. - rise)))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(div().flex().flex_wrap().gap(px(MENU_GAP)).children(buttons))
                .child(
                    div()
                        .h(px(MENU_CAPTION))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .text_color(t.text_tertiary)
                        .child(caption),
                )
                .into_any_element(),
        )
    }
}

/// The menu's size, in px.
fn menu_size() -> (f32, f32) {
    (
        3.0 * MENU_BUTTON + 2.0 * MENU_GAP + 2.0 * MENU_PAD,
        2.0 * MENU_BUTTON + MENU_GAP + MENU_CAPTION + 2.0 * MENU_PAD,
    )
}

/// Paints the dots and the preview.
pub(crate) fn paint_edges(
    edges: &EdgePaint,
    zoom: f64,
    accent: Rgba,
    fill: Rgba,
    at: &dyn Fn(Pt) -> GPoint<Pixels>,
    window: &mut Window,
) {
    if let Some((kind, rect, line)) = &edges.preview {
        let mut faint = accent;
        faint.a *= 0.6;
        let width = (1.5_f64) as f32;
        let dashed = |pts: &[Point], window: &mut Window| {
            let options = StrokeOptions::default()
                .with_line_width(width)
                .with_line_cap(LineCap::Round)
                .with_line_join(LineJoin::Round);
            let mut path = PathBuilder::stroke(px(width))
                .with_style(PathStyle::Stroke(options))
                .dash_array(&[px(5.0), px(4.0)]);
            let mut it = pts.iter();
            if let Some(first) = it.next() {
                path.move_to(at([first.x, first.y]));
                for q in it {
                    path.line_to(at([q.x, q.y]));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, faint);
            }
        };
        let (outline, lid) = nodus_board::shapes::outline(*kind, *rect);
        dashed(&outline, window);
        if let Some(lid) = lid {
            dashed(&lid, window);
        }
        dashed(line, window);
        let _ = zoom;
    }
    for d in &edges.dots {
        let (r, ring, inside) = dot_look(d, accent, fill);
        if ring.a <= 0.0 {
            continue;
        }
        let c = at(d.at);
        let r = px(r);
        let b = Bounds::new(point(c.x - r, c.y - r), gpui::size(r * 2.0, r * 2.0));
        window.paint_quad(
            gpui::fill(b, inside)
                .corner_radii(r)
                .border_widths(px(1.5))
                .border_color(ring),
        );
    }
}

/// A dot's radius in px, its ring's colour and its inside's: a ring at
/// rest, filling with the accent as it grows to the one under the pointer,
/// faint until then, and fading with its thing's dots.
fn dot_look(d: &EdgeDot, accent: Rgba, fill: Rgba) -> (f32, Rgba, Rgba) {
    let alpha = DOT_REST_ALPHA.mix(1.0, d.hot) * d.shown;
    let mut ring = accent;
    ring.a *= alpha;
    let mut inside = fill.mix(accent, d.hot);
    inside.a *= alpha;
    (DOT_R_PX + DOT_HOT_GROW_PX * d.hot, ring, inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_sides_for_the_arrow_keys() {
        assert_eq!(side_for_key("left"), Some(Side::Left));
        assert_eq!(side_for_key("down"), Some(Side::Bottom));
        assert_eq!(side_for_key("a"), None);
    }

    #[test]
    fn sizes_the_menu_for_two_rows_of_three() {
        let (w, h) = menu_size();
        assert_eq!((w, h), (104.0, 90.0));
    }

    const ACCENT: Rgba = Rgba {
        r: 0.2,
        g: 0.4,
        b: 1.0,
        a: 1.0,
    };
    const FILL: Rgba = Rgba {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    const REST: EdgeDot = EdgeDot {
        at: [0.0, 0.0],
        hot: 0.0,
        shown: 1.0,
    };

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn dots_rest_faint_and_the_one_under_the_pointer_is_full() {
        let (r, ring, inside) = dot_look(&REST, ACCENT, FILL);
        assert_eq!(r, DOT_R_PX);
        assert!(near(ring.a, DOT_REST_ALPHA) && DOT_REST_ALPHA < 1.0);
        assert!(near(inside.r, FILL.r) && near(inside.a, DOT_REST_ALPHA));

        let (r, ring, inside) = dot_look(&EdgeDot { hot: 1.0, ..REST }, ACCENT, FILL);
        assert_eq!(r, DOT_R_PX + DOT_HOT_GROW_PX);
        assert!(near(ring.a, 1.0));
        assert!(near(inside.r, ACCENT.r) && near(inside.g, ACCENT.g) && near(inside.a, 1.0));
    }

    #[test]
    fn a_dot_rising_sits_between_rest_and_full() {
        let (r, ring, inside) = dot_look(&EdgeDot { hot: 0.5, ..REST }, ACCENT, FILL);
        assert!(r > DOT_R_PX && r < DOT_R_PX + DOT_HOT_GROW_PX);
        assert!(ring.a > DOT_REST_ALPHA && ring.a < 1.0);
        assert!(inside.r < FILL.r && inside.r > ACCENT.r);
    }

    #[test]
    fn dots_fade_with_their_thing() {
        let (_, ring, inside) = dot_look(&EdgeDot { shown: 0.0, ..REST }, ACCENT, FILL);
        assert_eq!((ring.a, inside.a), (0.0, 0.0));
        let (_, ring, _) = dot_look(
            &EdgeDot {
                hot: 1.0,
                shown: 0.5,
                ..REST
            },
            ACCENT,
            FILL,
        );
        assert!(near(ring.a, 0.5));
    }
}
