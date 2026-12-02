//! The bar over the one selected shape or link (spec 14, SHAPE-070…SHAPE-074,
//! LINK-030…LINK-034): a shape's kind, colour, fill and edge, words' size
//! and weight; a link's route, ends, line, colour and labels. Each change is
//! one step ⌘Z takes back.

use nodus_board::geometry::Point;
use nodus_domain::{BoardLink, BoardShape, LinkHead, LinkRoute, ShapeEdge, ShapeFill, TextSize};

use super::*;
use crate::board::scene::{FlowNode, NodeKind};
use crate::board::shapes;

/// A button's side, the gap between them, a separator's width and the
/// bar's padding, in px.
const BUTTON: f32 = 28.0;
const GAP: f32 = 2.0;
const SEP: f32 = 9.0;
const PAD: f32 = 4.0;
/// A button with a chevron is this much wider.
const CHEVRON: f32 = 12.0;
/// How far the bar keeps from what it's over, in px.
const CLEAR: f32 = 12.0;

/// A text size's button: its id, its letter, the size, and what it sets.
type SizeButton = (&'static str, &'static str, TextSize, fn(&mut BoardShape));
/// A route's button: its id, its name, the route, its icon, and what it sets.
type RouteButton = (&'static str, &'static str, LinkRoute, OvIcon, fn(&mut BoardLink));
/// What a pop-out's pick does to the board.
type CanvasAct = dyn Fn(&mut BoardCanvas, &mut Context<'_, BoardCanvas>);

/// The bar's pop-out under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BarPop {
    Kind,
    Color,
    Style,
    Start,
    End,
}

/// What the bar is over.
enum Target {
    Shape(BoardShape),
    Link(BoardLink, Vec<Point>),
}

/// One thing on the bar.
enum Item {
    Button {
        id: &'static str,
        title: String,
        on: bool,
        chevron: bool,
        icon: Glyph,
        act: Act,
    },
    Sep,
}

/// What a button shows.
#[derive(Clone)]
enum Glyph {
    Icon(OvIcon, bool),
    Swatch(Rgba, Rgba),
    Text(&'static str),
    /// ASK-033: Claude's ✦.
    Spark,
}

/// What a button does.
#[derive(Clone)]
enum Act {
    Pop(BarPop),
    Shape(fn(&mut BoardShape)),
    Link(fn(&mut BoardLink)),
    Label,
    /// ASK-033: the bar becomes the selection bar's field.
    Ask,
}

impl Item {
    fn width(&self) -> f32 {
        match self {
            Item::Sep => SEP,
            Item::Button { chevron, .. } => BUTTON + if *chevron { CHEVRON } else { 0.0 },
        }
    }
}

fn head_icon(head: LinkHead) -> OvIcon {
    match head {
        LinkHead::None => OvIcon::HeadNone,
        LinkHead::Arrow => OvIcon::HeadArrow,
        LinkHead::Open => OvIcon::HeadOpen,
        LinkHead::Dot => OvIcon::HeadDot,
        LinkHead::Bar => OvIcon::HeadBar,
    }
}

fn head_name(head: LinkHead) -> &'static str {
    match head {
        LinkHead::None => "None",
        LinkHead::Arrow => "Arrow",
        LinkHead::Open => "Open arrow",
        LinkHead::Dot => "Dot",
        LinkHead::Bar => "Bar",
    }
}

impl BoardCanvas {
    /// The one shape selected with nothing else, or the selected link,
    /// while the bar can show: the pointer tool out, nothing under way.
    fn bar_target(&self) -> Option<Target> {
        let ink = &self.overlays.ink;
        if ink.tool != InkTool::Select
            || ink.gesture.is_some()
            || ink.menu.is_some()
            || ink.selected.is_some()
            || self.read_only()
            || !matches!(self.gesture, crate::board::canvas::Gesture::Idle)
        {
            return None;
        }
        if let Some(link) = ink.link.as_deref().and_then(|id| self.link(id)) {
            let line = self.link_line(link)?;
            return Some(Target::Link(link.clone(), line));
        }
        let mut selected = self.nodes.iter().filter(|n| n.selected && !n.hidden);
        let one = selected.next()?;
        if selected.next().is_some() || !matches!(one.kind, NodeKind::Shape { .. }) {
            return None;
        }
        let shape = self.shape(&one.id)?;
        // ASK-033: its ✦ turned it into the selection bar's field.
        if self.overlays.ask.shape.as_ref() == Some(&shape.id) {
            return None;
        }
        shape.kind.has_text().then(|| Target::Shape(shape.clone()))
    }

    /// A shape changed, as one step.
    pub(crate) fn restyle_shape(&mut self, id: &str, f: impl FnOnce(&mut BoardShape), cx: &mut Context<'_, Self>) {
        let Some(before) = self.shape(id).cloned() else { return };
        let mut after = before.clone();
        f(&mut after);
        after.style = after.style.normalized();
        if after == before {
            return;
        }
        let mut change = nodus_board::drawing::Change::default();
        change.shape(Some(before), Some(after));
        self.commit_change(change, cx);
    }

    /// LINK-032: a new label on the selected link, where there's room
    /// along it, open for writing.
    fn add_label(&mut self, link: &BoardLink, window: &mut Window, cx: &mut Context<'_, Self>) {
        let taken: Vec<f64> = link.labels().iter().map(|l| l.at).collect();
        let at = [0.5, 0.3, 0.7, 0.2, 0.8]
            .into_iter()
            .max_by(|a, b| {
                let room = |c: f64| taken.iter().map(|t| (t - c).abs()).fold(1.0, f64::min);
                room(*a).total_cmp(&room(*b))
            })
            .unwrap_or(0.5);
        self.ink_open_link_label(link.id.clone(), None, at, window, cx);
    }

    fn bar_items(&self, target: &Target, t: &Tokens) -> Vec<Item> {
        let pop = self.overlays.ink.bar_pop;
        let button = |id, title: &str, on, chevron, icon, act| Item::Button {
            id,
            title: title.to_owned(),
            on,
            chevron,
            icon,
            act,
        };
        match target {
            Target::Shape(s) => {
                let mut items = Vec::new();
                if s.kind.is_body() {
                    items.push(button(
                        "bar-kind",
                        "Shape",
                        pop == Some(BarPop::Kind),
                        true,
                        Glyph::Icon(dock::shape_icon(s.kind), false),
                        Act::Pop(BarPop::Kind),
                    ));
                }
                let (fill, edge, _) = shape_tone(t, s.color);
                items.push(button(
                    "bar-color",
                    "Colour",
                    pop == Some(BarPop::Color),
                    true,
                    Glyph::Swatch(fill, edge),
                    Act::Pop(BarPop::Color),
                ));
                if s.kind.is_body() {
                    items.push(button(
                        "bar-style",
                        "Fill and edge",
                        pop == Some(BarPop::Style),
                        true,
                        Glyph::Icon(OvIcon::SquareDashed, false),
                        Act::Pop(BarPop::Style),
                    ));
                }
                items.push(Item::Sep);
                let size = s.style.text_size();
                let sizes: [SizeButton; 3] = [
                    ("bar-s", "S", TextSize::Small, |s| {
                        s.style.text_size = Some(TextSize::Small);
                    }),
                    ("bar-m", "M", TextSize::Medium, |s| {
                        s.style.text_size = Some(TextSize::Medium);
                    }),
                    ("bar-l", "L", TextSize::Large, |s| {
                        s.style.text_size = Some(TextSize::Large);
                    }),
                ];
                for (id, name, value, f) in sizes {
                    items.push(button(
                        id,
                        "Text size",
                        size == value,
                        false,
                        Glyph::Text(name),
                        Act::Shape(f),
                    ));
                }
                items.push(Item::Sep);
                items.push(button(
                    "bar-bold",
                    "Bold",
                    s.style.bold(),
                    false,
                    Glyph::Icon(OvIcon::Bold, false),
                    Act::Shape(|s| s.style.bold = Some(!s.style.bold())),
                ));
                // ASK-033: last, Claude's ✦ asks about it.
                items.push(Item::Sep);
                items.push(button(
                    "bar-ask",
                    "Ask Claude (/)",
                    false,
                    false,
                    Glyph::Spark,
                    Act::Ask,
                ));
                items
            }
            Target::Link(l, _) => {
                let route = l.route();
                let routes: [RouteButton; 3] = [
                    ("bar-curved", "Curved", LinkRoute::Curved, OvIcon::LinkCurved, |l| {
                        l.style.route = None;
                    }),
                    ("bar-elbow", "Right angles", LinkRoute::Elbow, OvIcon::LinkElbow, |l| {
                        l.style.route = Some(LinkRoute::Elbow);
                    }),
                    (
                        "bar-straight",
                        "Straight",
                        LinkRoute::Straight,
                        OvIcon::LinkStraight,
                        |l| {
                            l.style.route = Some(LinkRoute::Straight);
                        },
                    ),
                ];
                let mut items: Vec<Item> = routes
                    .into_iter()
                    .map(|(id, name, r, icon, f)| {
                        button(id, name, route == r, false, Glyph::Icon(icon, false), Act::Link(f))
                    })
                    .collect();
                items.push(Item::Sep);
                items.push(button(
                    "bar-start",
                    "Start",
                    pop == Some(BarPop::Start),
                    true,
                    Glyph::Icon(head_icon(l.start_head()), true),
                    Act::Pop(BarPop::Start),
                ));
                items.push(button(
                    "bar-end",
                    "End",
                    pop == Some(BarPop::End),
                    true,
                    Glyph::Icon(head_icon(l.end_head()), false),
                    Act::Pop(BarPop::End),
                ));
                items.push(Item::Sep);
                items.push(button(
                    "bar-solid",
                    "Solid",
                    !l.style.dashed,
                    false,
                    Glyph::Icon(OvIcon::HeadNone, false),
                    Act::Link(|l| l.style.dashed = false),
                ));
                items.push(button(
                    "bar-dashed",
                    "Dashed",
                    l.style.dashed,
                    false,
                    Glyph::Icon(OvIcon::LineDashed, false),
                    Act::Link(|l| l.style.dashed = true),
                ));
                items.push(Item::Sep);
                let (_, edge, _) = shape_tone(t, l.color);
                items.push(button(
                    "bar-link-color",
                    "Colour",
                    pop == Some(BarPop::Color),
                    true,
                    Glyph::Swatch(link_rgba(t, l.color), edge),
                    Act::Pop(BarPop::Color),
                ));
                items.push(Item::Sep);
                items.push(button(
                    "bar-label",
                    "Add a label",
                    false,
                    false,
                    Glyph::Icon(OvIcon::LabelChip, false),
                    Act::Label,
                ));
                items
            }
        }
    }

    /// Where the bar goes on the board's canvas, in px: above the shape,
    /// else under it; over a link's middle, else under, else beside it;
    /// clear of the things on the board where it can be.
    fn bar_origin(&self, target: &Target, w: f32, h: f32) -> (f32, f32) {
        let vp = self.viewport;
        let (cw, ch) = self.canvas_size();
        let (cw, ch) = (cw as f32, ch as f32);
        let screen = |r: nodus_domain::Rect| {
            (
                (vp.x + r.x * vp.zoom) as f32,
                (vp.y + r.y * vp.zoom) as f32,
                (r.w * vp.zoom) as f32,
                (r.h * vp.zoom) as f32,
            )
        };
        let spots: Vec<(f32, f32)> = match target {
            Target::Shape(s) => {
                let r = self.node(&s.id).map_or(s.rect(), FlowNode::rect);
                let (x, y, rw, rh) = screen(r);
                vec![
                    (x + rw / 2.0 - w / 2.0, y - h - CLEAR),
                    (x + rw / 2.0 - w / 2.0, y + rh + CLEAR),
                ]
            }
            Target::Link(l, line) => {
                let m = shapes::at(line, 0.5);
                let (mx, my) = ((vp.x + m.x * vp.zoom) as f32, (vp.y + m.y * vp.zoom) as f32);
                // What the link and its ends take up, for when its middle
                // has no room: above all of it, or under it.
                let mut ys: Vec<f32> = line.iter().map(|p| (vp.y + p.y * vp.zoom) as f32).collect();
                for end in [&l.from, &l.to] {
                    if let Some(r) = end.node.as_deref().and_then(|id| self.attach_rect(id)) {
                        let (_, y, _, rh) = screen(r);
                        ys.extend([y, y + rh]);
                    }
                }
                let top = ys.iter().copied().fold(f32::INFINITY, f32::min);
                let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                vec![
                    (mx - w / 2.0, my - h - 18.0),
                    (mx - w / 2.0, my + 18.0),
                    (mx + 22.0, my - h / 2.0),
                    (mx - 22.0 - w, my - h / 2.0),
                    (mx - w / 2.0, top - h - CLEAR),
                    (mx - w / 2.0, bottom + CLEAR),
                ]
            }
        };
        let boxes: Vec<(f32, f32, f32, f32)> = self
            .nodes
            .iter()
            .filter(|n| !n.hidden && !matches!(n.kind, NodeKind::Section { .. }))
            .map(|n| screen(n.rect()))
            .collect();
        let fit = |(x, y): (f32, f32)| {
            (
                x.clamp(8.0, (cw - w - 8.0).max(8.0)),
                y.clamp(8.0, (ch - h - edges::BAR_ROW).max(8.0)),
            )
        };
        spots
            .iter()
            .map(|&s| fit(s))
            .find(|&(x, y)| {
                !boxes
                    .iter()
                    .any(|&(bx, by, bw, bh)| x < bx + bw && bx < x + w && y < by + bh && by < y + h)
            })
            .unwrap_or_else(|| fit(spots[0]))
    }

    /// SHAPE-070, LINK-030: the bar, and its pop-out under the button that
    /// opened it.
    pub(crate) fn render_shape_bar(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let target = self.bar_target()?;
        let t = theme::tokens(cx);
        let items = self.bar_items(&target, &t);
        let w = items.iter().map(Item::width).sum::<f32>() + GAP * (items.len().saturating_sub(1)) as f32 + 2.0 * PAD;
        let h = BUTTON + 2.0 * PAD;
        let (x, y) = self.bar_origin(&target, w, h);
        let me = cx.entity().downgrade();
        let id = match &target {
            Target::Shape(s) => s.id.clone(),
            Target::Link(l, _) => l.id.clone(),
        };
        let mut pop_x = None;
        let mut left = PAD;
        let mut row = Vec::new();
        for item in items {
            let width = item.width();
            match item {
                Item::Sep => row.push(
                    div()
                        .w(px(SEP))
                        .h(px(16.))
                        .flex()
                        .justify_center()
                        .child(div().w(px(1.)).h_full().bg(t.separator))
                        .into_any_element(),
                ),
                Item::Button {
                    id: key,
                    title,
                    on,
                    chevron,
                    icon,
                    act,
                } => {
                    if let Act::Pop(p) = act
                        && self.overlays.ink.bar_pop == Some(p)
                    {
                        pop_x = Some(left);
                    }
                    let me = me.clone();
                    let target_id = id.clone();
                    let swatch_ring = t.border;
                    row.push(dock::tool_button(
                        key,
                        &t,
                        on,
                        false,
                        title,
                        move |el, fg| {
                            let el = el.w(px(width)).gap(px(2.));
                            let el = match icon {
                                Glyph::Icon(i, flip) => {
                                    let svg = ov_icon(i, 16., 1.8, fg);
                                    el.child(if flip {
                                        svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                                            std::f32::consts::PI,
                                        )))
                                    } else {
                                        svg
                                    })
                                }
                                Glyph::Swatch(fill, edge) => el.child(
                                    div()
                                        .size(px(14.))
                                        .rounded_full()
                                        .bg(fill)
                                        .border(px(2.))
                                        .border_color(if fill == edge { swatch_ring } else { edge }),
                                ),
                                Glyph::Text(s) => el.text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(s),
                                Glyph::Spark => el.child(theme::ai::sparkle(15., 2., theme::ai::SPARKLE, 0.)),
                            };
                            if chevron {
                                el.child(crate::components::icon::icon(Icon::ChevronDown, 10., 2., fg))
                            } else {
                                el
                            }
                        },
                        move |window, cx| {
                            let Some(c) = me.upgrade() else { return };
                            let act = act.clone();
                            let target_id = target_id.clone();
                            c.update(cx, |c, cx| {
                                match act {
                                    Act::Pop(p) => {
                                        c.overlays.ink.bar_pop = (c.overlays.ink.bar_pop != Some(p)).then_some(p);
                                    }
                                    Act::Shape(f) => {
                                        c.overlays.ink.bar_pop = None;
                                        c.restyle_shape(&target_id, f, cx);
                                    }
                                    Act::Link(f) => {
                                        c.overlays.ink.bar_pop = None;
                                        c.restyle_link(&target_id, f, cx);
                                    }
                                    Act::Label => {
                                        c.overlays.ink.bar_pop = None;
                                        if let Some(l) = c.link(&target_id).cloned() {
                                            c.add_label(&l, window, cx);
                                        }
                                    }
                                    Act::Ask => c.ask_about_shape(&target_id, cx),
                                }
                                cx.notify();
                            });
                        },
                        window,
                        cx,
                    ));
                }
            }
            left += width + GAP;
        }
        let pop = pop_x.and_then(|px_| self.render_bar_pop(&target, &t, px_, h, window, cx));
        let rise = enter(window, cx, "shape-bar-in", DUR_FAST, motion::ease_out);
        Some(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .child(
                    div()
                        .occlude()
                        .h(px(h))
                        .w(px(w))
                        .px(px(PAD))
                        .flex()
                        .items_center()
                        .gap(px(GAP))
                        .rounded(px(10.))
                        .map(|d| frosted(d, crate::board::hud::rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
                        .shadow(t.lg())
                        .group_opacity(rise)
                        .translate(px(0.), px(3. * (1. - rise)))
                        .on_mouse_down(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .children(row),
                )
                .children(pop)
                .into_any_element(),
        )
    }

    /// The pop-out: kinds, colours, fill and edge, or ends.
    fn render_bar_pop(
        &mut self,
        target: &Target,
        t: &Tokens,
        x: f32,
        bar_h: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let pop = self.overlays.ink.bar_pop?;
        let me = cx.entity().downgrade();
        let id = match target {
            Target::Shape(s) => s.id.clone(),
            Target::Link(l, _) => l.id.clone(),
        };
        let pick = |key: (&'static str, usize),
                    title: String,
                    on: bool,
                    glyph: Glyph,
                    act: Box<CanvasAct>,
                    window: &mut Window,
                    cx: &mut Context<'_, Self>| {
            let me = me.clone();
            let act: Rc<CanvasAct> = act.into();
            dock::tool_button(
                key,
                t,
                on,
                false,
                title,
                move |el, fg| match glyph {
                    Glyph::Icon(i, flip) => {
                        let svg = ov_icon(i, 16., 1.8, fg);
                        el.child(if flip {
                            svg.with_transformation(gpui::Transformation::rotate(gpui::radians(std::f32::consts::PI)))
                        } else {
                            svg
                        })
                    }
                    Glyph::Swatch(fill, edge) => el.child(
                        div()
                            .size(px(16.))
                            .rounded_full()
                            .bg(fill)
                            .border(px(2.))
                            .border_color(edge),
                    ),
                    Glyph::Text(s) => el.w_auto().px(px(8.)).text_size(px(12.)).child(s),
                    Glyph::Spark => el,
                },
                move |_, cx| {
                    let act = act.clone();
                    if let Some(c) = me.upgrade() {
                        c.update(cx, |c, cx| {
                            c.overlays.ink.bar_pop = None;
                            act(c, cx);
                            cx.notify();
                        });
                    }
                },
                window,
                cx,
            )
        };
        let content: AnyElement = match (pop, target) {
            (BarPop::Kind, Target::Shape(s)) => div()
                .flex()
                .gap(px(GAP))
                .children(ShapeKind::BODIES.iter().map(|&kind| {
                    let id = id.clone();
                    pick(
                        ("bar-pop-kind", kind as usize),
                        dock::shape_name(kind).to_owned(),
                        s.kind == kind,
                        Glyph::Icon(dock::shape_icon(kind), false),
                        Box::new(move |c, cx| c.restyle_shape(&id, |s| s.kind = kind, cx)),
                        window,
                        cx,
                    )
                }))
                .into_any_element(),
            (BarPop::Color, _) => {
                let current = match target {
                    Target::Shape(s) => s.color,
                    Target::Link(l, _) => l.color,
                };
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(InkColor::ALL.iter().map(|&color| {
                        let (fill, edge, _) = shape_tone(t, color);
                        pick(
                            ("bar-pop-color", color as usize),
                            color_name(color).to_owned(),
                            current == color,
                            Glyph::Swatch(fill, edge),
                            Box::new(move |c, cx| c.ink_pick_color(color, cx)),
                            window,
                            cx,
                        )
                    }))
                    .into_any_element()
            }
            (BarPop::Style, Target::Shape(s)) => {
                let fills: [(ShapeFill, &'static str); 2] = [(ShapeFill::Soft, "Soft"), (ShapeFill::None, "None")];
                let edges: [(ShapeEdge, &'static str); 3] = [
                    (ShapeEdge::Solid, "Solid"),
                    (ShapeEdge::Dashed, "Dashed"),
                    (ShapeEdge::None, "None"),
                ];
                let caption = |text: &'static str| {
                    div()
                        .w(px(34.))
                        .pl(px(4.))
                        .text_size(px(11.))
                        .text_color(t.text_tertiary)
                        .child(text)
                };
                let fill_row: Vec<AnyElement> = fills
                    .into_iter()
                    .map(|(f, name)| {
                        let id = id.clone();
                        pick(
                            ("bar-pop-fill", f as usize),
                            format!("Fill: {name}"),
                            s.style.fill() == f,
                            Glyph::Text(name),
                            Box::new(move |c, cx| c.restyle_shape(&id, |s| s.style.fill = Some(f), cx)),
                            window,
                            cx,
                        )
                    })
                    .collect();
                let edge_row: Vec<AnyElement> = edges
                    .into_iter()
                    .map(|(e, name)| {
                        let id = id.clone();
                        pick(
                            ("bar-pop-edge", e as usize),
                            format!("Edge: {name}"),
                            s.style.edge() == e,
                            Glyph::Text(name),
                            Box::new(move |c, cx| c.restyle_shape(&id, |s| s.style.edge = Some(e), cx)),
                            window,
                            cx,
                        )
                    })
                    .collect();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(GAP))
                            .child(caption("Fill"))
                            .children(fill_row),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(GAP))
                            .child(caption("Edge"))
                            .children(edge_row),
                    )
                    .into_any_element()
            }
            (BarPop::Start | BarPop::End, Target::Link(l, _)) => {
                let start = pop == BarPop::Start;
                let current = if start { l.start_head() } else { l.end_head() };
                div()
                    .flex()
                    .gap(px(GAP))
                    .children(LinkHead::ALL.iter().map(|&head| {
                        let id = id.clone();
                        pick(
                            ("bar-pop-head", head as usize),
                            head_name(head).to_owned(),
                            current == head,
                            Glyph::Icon(head_icon(head), start),
                            Box::new(move |c, cx| {
                                c.restyle_link(
                                    &id,
                                    |l| {
                                        if start {
                                            l.style.start_head = Some(head);
                                        } else {
                                            l.style.end_head = Some(head);
                                        }
                                    },
                                    cx,
                                );
                            }),
                            window,
                            cx,
                        )
                    }))
                    .into_any_element()
            }
            _ => return None,
        };
        Some(
            div()
                .absolute()
                .left(px(x - PAD))
                .top(px(bar_h + 6.))
                .occlude()
                .p(px(PAD))
                .rounded(px(10.))
                .map(|d| frosted(d, crate::board::hud::rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
                .shadow(t.lg())
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .child(content)
                .into_any_element(),
        )
    }
}
