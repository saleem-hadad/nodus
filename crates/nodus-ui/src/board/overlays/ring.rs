//! The ring (spec 11 RING): a second's press on the empty board opens a pie
//! of things to make there, around the pointer. A flick toward one and
//! letting go makes it; let go in the middle, the ring stays for a click, and
//! dragged well past it, it closes. One wedge speaks instead: the board
//! listens on the spot (RING-010, `spot`) until a press on it lets go.
//!
//! The hold is timed by the frames that draw its arc, so nothing here runs
//! between frames.

use std::time::{Duration, Instant};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, PathBuilder,
    Pixels, Point as GPoint, Rgba, Styled, Window, canvas, div, point, px,
};
use nodus_board::geometry::Point;
use nodus_board::ink_draw::size_at;
use nodus_domain::{Rect, SessionKind, ShapeKind};
use nodus_voice::controller::Phase;

use super::icons::{OvIcon, ov_icon};
use crate::board::canvas::{BoardCanvas, Gesture};
use crate::board::hud::rgba_mix;
use crate::board::shapes;
use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::tween::enter;
use crate::theme::tokens::{DUR_FAST, TEXT_SM};
use crate::theme::{self, motion};
use crate::usage::{Feature, Kind, Via};

/// RING-001: how long a press holds still before the ring opens: long
/// enough that a press to select or drag never does.
pub(crate) const HOLD: Duration = Duration::from_millis(1000);
/// RING-001: the hold's arc only shows after this, so a click never shows it.
const ARC_AFTER: Duration = Duration::from_millis(90);
/// RING-002: the pie's radii, in pixels: it doesn't scale with the zoom.
pub(crate) const OUTER: f32 = 78.;
pub(crate) const INNER: f32 = 28.;
/// RING-004: a flick counts once the pointer is this far from the middle.
const DEAD: f32 = 20.;
/// RING-005: held this far from the middle, 40px past the pie, the press has
/// left the ring and it closes.
const AWAY: f32 = OUTER + 40.;

/// What the ring makes (RING-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Make {
    Session,
    Terminal,
    Note,
    /// BTN-030: the field that makes a button, on the spot.
    Button,
    Shape,
    Text,
    Frame,
    /// RING-010: nothing made: the board listens on the spot.
    Mic,
}

impl Make {
    /// 29 USAGE-090: the wedge, as `ring_pick` counts it.
    pub(crate) fn kind(self) -> Kind {
        match self {
            Make::Session => Kind::Session,
            Make::Terminal => Kind::Terminal,
            Make::Note => Kind::Note,
            Make::Button => Kind::Button,
            Make::Shape => Kind::Shape,
            Make::Text => Kind::Text,
            Make::Frame => Kind::Frame,
            Make::Mic => Kind::Mic,
        }
    }
}

/// RING-003, RING-010: the wedges, clockwise from the top.
pub(crate) const MAKES: [(Make, &str); 8] = [
    (Make::Session, "Session"),
    (Make::Terminal, "Terminal"),
    (Make::Note, "Note"),
    (Make::Button, "Button"),
    (Make::Shape, "Shape"),
    (Make::Text, "Text"),
    (Make::Frame, "Frame"),
    (Make::Mic, "Speak here"),
];

/// RING-004: the wedge a point `dx, dy` pixels from the middle points at;
/// none in the middle. Each wedge owns its share of the turn, the first
/// centred straight up.
pub(crate) fn wedge_at(dx: f32, dy: f32) -> Option<usize> {
    if dx.hypot(dy) < DEAD {
        return None;
    }
    let n = MAKES.len() as i32;
    let step = 360.0 / n as f32;
    let clockwise_from_up = dy.atan2(dx).to_degrees() + 90.0;
    Some((clockwise_from_up / step).round() as i32).map(|i| i.rem_euclid(n) as usize)
}

/// RING-004, RING-005: the wedge the pointer `dx, dy` from the middle picks
/// out. Held, a flick counts past the pie; let go, only over it.
fn hot_at(dx: f32, dy: f32, held: bool) -> Option<usize> {
    if held || dx.hypot(dy) <= OUTER {
        wedge_at(dx, dy)
    } else {
        None
    }
}

/// RING-005: the press that opened the ring went [`AWAY`] from it.
fn left_at(dx: f32, dy: f32, held: bool) -> bool {
    held && dx.hypot(dy) > AWAY
}

/// A press on the empty board that may become the ring (RING-001).
pub(crate) struct Hold {
    /// Where it was pressed, in window pixels.
    pub at: GPoint<Pixels>,
    pub since: Instant,
}

/// The open ring.
pub(crate) struct Ring {
    /// Its middle, in window pixels, and the board point what it makes
    /// lands on.
    pub at: GPoint<Pixels>,
    pub spot: Point,
    /// The wedge the pointer points at.
    pub hot: Option<usize>,
    /// The press that opened it is still down: letting go picks (RING-004).
    pub held: bool,
    /// RING-006: a frame can't be made inside a frame.
    pub no_frame: bool,
    /// Tells one ring's entrance from the last one's.
    pub key: usize,
}

/// The ring's state on the canvas, per board mount.
#[derive(Default)]
pub(crate) struct RingState {
    pub hold: Option<Hold>,
    pub open: Option<Ring>,
    /// RING-010: Speak here was picked on this spot: the board starts
    /// listening there on the next frame, which has the window its mic needs.
    pub listen: Option<Point>,
    /// How many rings this mount has opened.
    pub key: usize,
}

impl BoardCanvas {
    /// RING-001: a plain press on the empty board starts the hold; a ring
    /// opens if it stays within 4px until [`HOLD`] has passed. RING-011:
    /// while the board listens, any press on it is instead the one whose let
    /// go sends what was heard.
    pub(crate) fn ring_arm(&mut self, at: GPoint<Pixels>, plain: bool, cx: &mut Context<'_, Self>) {
        self.overlays.ring.hold = None;
        if self.listening(cx) {
            self.gesture = Gesture::Talk;
            return;
        }
        if !plain || self.read_only() || self.in_dock(self.to_flow(at)) {
            return;
        }
        self.overlays.ring.hold = Some(Hold {
            at,
            since: Instant::now(),
        });
        cx.notify();
    }

    /// RING-011: the board's mic is opening or hearing what's said.
    fn listening(&self, cx: &Context<'_, Self>) -> bool {
        self.overlays.ring.listen.is_some()
            || self
                .overlays
                .voice
                .as_ref()
                .is_some_and(|mic| matches!(mic.read(cx).phase(), Phase::Opening | Phase::Recording))
    }

    /// The press moved, or ended, before the ring opened.
    pub(crate) fn ring_disarm(&mut self) {
        self.overlays.ring.hold = None;
    }

    /// The hold went by: the ring opens where it was pressed.
    fn ring_open(&mut self, at: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let spot = self.to_flow(at);
        self.overlays.ring.key += 1;
        self.overlays.ring.open = Some(Ring {
            at,
            spot,
            hot: None,
            held: true,
            no_frame: self.in_section(spot),
            key: self.overlays.ring.key,
        });
        self.gesture = Gesture::Ring;
        self.close_menu(cx);
        cx.notify();
    }

    /// RING-004, RING-005: the pointer over the open ring. Held, it picks
    /// out the wedge it flicks toward, and dragged [`AWAY`] the ring closes
    /// there and then: letting go after makes nothing.
    pub(crate) fn ring_move(&mut self, pointer: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let Some(ring) = self.overlays.ring.open.as_mut() else {
            return;
        };
        let (dx, dy) = (f32::from(pointer.x - ring.at.x), f32::from(pointer.y - ring.at.y));
        if left_at(dx, dy, ring.held) {
            self.ring_close(cx);
            return;
        }
        let hot = hot_at(dx, dy, ring.held);
        if hot != ring.hot {
            ring.hot = hot;
            cx.notify();
        }
    }

    /// RING-004, RING-005: the press that opened the ring let go. Over a
    /// wedge, that's made; in the middle, the ring stays for a click.
    pub(crate) fn ring_let_go(&mut self, cx: &mut Context<'_, Self>) {
        let Some(ring) = self.overlays.ring.open.as_mut() else {
            return;
        };
        ring.held = false;
        if let Some(i) = ring.hot {
            self.ring_pick(i, cx);
        }
        cx.notify();
    }

    /// RING-005: a press while the ring stays open: on a wedge, that's made;
    /// anywhere else, the ring closes.
    fn ring_press(&mut self, at: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let Some(ring) = self.overlays.ring.open.as_ref() else {
            return;
        };
        let (dx, dy) = (f32::from(at.x - ring.at.x), f32::from(at.y - ring.at.y));
        match hot_at(dx, dy, false) {
            Some(i) => self.ring_pick(i, cx),
            None => {
                self.ring_close(cx);
            }
        }
    }

    /// RING-005: a press outside the open ring closes it, and goes on to
    /// what's there (capture phase). Still held, it closed once dragged
    /// [`AWAY`] (`ring_move`).
    pub(crate) fn ring_press_outside(&mut self, at: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let Some(ring) = self.overlays.ring.open.as_ref() else {
            return;
        };
        let (dx, dy) = (f32::from(at.x - ring.at.x), f32::from(at.y - ring.at.y));
        if !ring.held && dx.hypot(dy) > OUTER {
            self.ring_close(cx);
        }
    }

    /// RING-007: Esc closes the ring, or stops a hold from opening one.
    /// False when there was nothing to close.
    pub(crate) fn ring_close(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let had = self.overlays.ring.open.take().is_some() || self.overlays.ring.hold.take().is_some();
        if self.gesture == Gesture::Ring {
            self.gesture = Gesture::Idle;
        }
        if had {
            cx.notify();
        }
        had
    }

    /// The window lost the press (a blur, a context menu): the ring goes,
    /// and what was being said is sent as if the press sending it let go.
    pub(crate) fn ring_drop(&mut self, cx: &mut Context<'_, Self>) {
        self.ring_close(cx);
        if self.gesture == Gesture::Talk {
            self.gesture = Gesture::Idle;
            self.voice_let_go(cx);
        }
    }

    /// RING-003: makes the wedge's thing with its top left, or its middle,
    /// where the ring was opened, as the right-click menu's "New … here" and
    /// the dock's tools do. RING-010: Speak here listens there instead.
    /// Counted by the wedge, as is what it makes (29 USAGE-090).
    fn ring_pick(&mut self, i: usize, cx: &mut Context<'_, Self>) {
        let Some(ring) = self.overlays.ring.open.take() else {
            return;
        };
        if self.gesture == Gesture::Ring {
            self.gesture = Gesture::Idle;
        }
        let p = ring.spot;
        let scale = size_at(self.viewport.zoom);
        let make = MAKES[i].0;
        if !(make == Make::Frame && ring.no_frame) {
            self.used(Feature::RingPick, Via::Ring, Some(make.kind()), cx);
        }
        match make {
            Make::Session => self.create_session_centred(p, SessionKind::Claude, Via::Ring, cx),
            Make::Terminal => self.create_session_centred(p, SessionKind::Terminal, Via::Ring, cx),
            Make::Note => self.create_note_at(p, Via::Ring, cx),
            // BTN-030: the field opens there, as the board menu's does.
            Make::Button => self.open_button_field(p, Via::Ring, cx),
            // SHAPE-002: the kind last picked, at its usual size, centred.
            Make::Shape => {
                let kind = self.overlays.ink.shape_kind();
                let (w, h) = shapes::default_size(kind);
                let (w, h) = (w * scale, h * scale);
                let rect = Rect {
                    x: p.x - w / 2.0,
                    y: p.y - h / 2.0,
                    w,
                    h,
                };
                self.add_shape(kind, rect, Via::Ring, cx);
            }
            // SHAPE-004: words, the line centred on the spot.
            Make::Text => {
                let (w, h) = shapes::default_size(ShapeKind::Text);
                let (w, h) = (w * scale, h * scale);
                let rect = Rect {
                    x: p.x,
                    y: p.y - h / 2.0,
                    w,
                    h,
                };
                self.add_shape(ShapeKind::Text, rect, Via::Ring, cx);
            }
            Make::Frame if !ring.no_frame => self.create_section_at(p, Via::Ring, cx),
            Make::Frame => {}
            Make::Mic => self.overlays.ring.listen = Some(p),
        }
        cx.notify();
    }

    // ---- drawing --------------------------------------------------------------------------

    /// The hold's arc, then the ring: over the cards, the ink, the dock and
    /// the bar, as the asks on the spot are (BUBBLE-008).
    pub(crate) fn render_ring(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let t = theme::tokens(cx);
        let origin = self.bounds.origin;
        let local = |p: GPoint<Pixels>| (f32::from(p.x - origin.x), f32::from(p.y - origin.y));

        // RING-001: the hold fills an arc around the pointer, then opens.
        if let Some(hold) = &self.overlays.ring.hold {
            let (at, held) = (hold.at, hold.since.elapsed());
            if !matches!(self.gesture, Gesture::PanePress { .. }) {
                self.overlays.ring.hold = None;
            } else if held >= HOLD {
                self.overlays.ring.hold = None;
                self.ring_open(at, cx);
            } else {
                window.request_animation_frame();
                if held > ARC_AFTER {
                    let share = (held - ARC_AFTER).as_secs_f32() / (HOLD - ARC_AFTER).as_secs_f32();
                    out.push(arc(local(at), 12., share, t.accent));
                }
            }
        }

        // RING-010: Speak here was picked: the board listens on its spot.
        if let Some(spot) = self.overlays.ring.listen.take() {
            self.voice_hold(spot, window, cx);
        }

        let Some(ring) = &self.overlays.ring.open else {
            return out;
        };
        let (cx0, cy0) = local(ring.at);
        let rise = enter(window, cx, ("ring-in", ring.key), DUR_FAST, motion::ease_out);
        let hot = ring.hot;
        let no_frame = ring.no_frame;
        let (fill, line) = (t.bg_selected, t.separator);
        // RING-006: a wedge that makes nothing here doesn't light up.
        let lit = hot.filter(|&i| !(MAKES[i].0 == Make::Frame && no_frame));
        let pie = canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = point(bounds.origin.x + px(OUTER), bounds.origin.y + px(OUTER));
                if let Some(i) = lit
                    && let Some(path) = wedge(c, i)
                {
                    window.paint_path(path, fill);
                }
                for i in 0..MAKES.len() {
                    let a = angle(i) + step() / 2.;
                    let mut b = PathBuilder::stroke(px(1.));
                    b.move_to(on(c, a, INNER));
                    b.line_to(on(c, a, OUTER - 1.));
                    if let Ok(path) = b.build() {
                        window.paint_path(path, line);
                    }
                }
                if let Some(path) = circle(c, INNER) {
                    window.paint_path(path, line);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let icons = MAKES.iter().enumerate().map(|(i, (make, _))| {
            let mid = (INNER + OUTER) / 2.;
            let a = angle(i).to_radians();
            let (x, y) = (OUTER + mid * a.cos(), OUTER + mid * a.sin());
            let off = *make == Make::Frame && no_frame;
            let color = if hot == Some(i) && !off {
                t.accent
            } else if off {
                rgba_mix(t.text_tertiary, 0.5)
            } else {
                t.text_secondary
            };
            div()
                .absolute()
                .left(px(x - 8.))
                .top(px(y - 8.))
                .size(px(16.))
                .child(make_icon(*make, color))
        });

        out.push(
            div()
                .id(("board-ring", ring.key))
                .absolute()
                .left(px(cx0 - OUTER))
                .top(px(cy0 - OUTER))
                .size(px(2. * OUTER))
                .rounded_full()
                .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
                .shadow(t.lg())
                .opacity(rise)
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, e: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.ring_press(e.position, cx);
                    }),
                )
                .child(pie)
                .children(icons)
                .into_any_element(),
        );

        // RING-003: the name of the wedge pointed at, under the pie.
        if let Some(i) = hot {
            let (make, name) = MAKES[i];
            let name = if make == Make::Frame && no_frame {
                "Frame (not inside a frame)"
            } else {
                name
            };
            out.push(
                div()
                    .absolute()
                    .left(px(cx0 - 100.))
                    .top(px(cy0 + OUTER + 8.))
                    .w(px(200.))
                    .flex()
                    .justify_center()
                    .opacity(rise)
                    .child(
                        div()
                            .px(px(8.))
                            .h(px(20.))
                            .flex()
                            .items_center()
                            .rounded(px(10.))
                            .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
                            .shadow(t.md())
                            .text_size(TEXT_SM)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(t.text_primary)
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .into_any_element(),
            );
        }
        out
    }
}

/// A wedge's share of the turn, in degrees.
fn step() -> f32 {
    360. / MAKES.len() as f32
}

/// The middle of wedge `i`, in degrees clockwise from the x axis.
fn angle(i: usize) -> f32 {
    -90. + i as f32 * step()
}

/// The point `r` pixels from `c` at `deg` degrees.
fn on(c: GPoint<Pixels>, deg: f32, r: f32) -> GPoint<Pixels> {
    let a = deg.to_radians();
    point(c.x + px(r * a.cos()), c.y + px(r * a.sin()))
}

/// Wedge `i` of the pie around `c`, filled.
fn wedge(c: GPoint<Pixels>, i: usize) -> Option<gpui::Path<Pixels>> {
    let (a0, a1) = (angle(i) - step() / 2., angle(i) + step() / 2.);
    let mut b = PathBuilder::fill();
    b.move_to(on(c, a0, OUTER));
    b.arc_to(point(px(OUTER), px(OUTER)), px(0.), false, true, on(c, a1, OUTER));
    b.line_to(on(c, a1, INNER));
    b.arc_to(point(px(INNER), px(INNER)), px(0.), false, false, on(c, a0, INNER));
    b.close();
    b.build().ok()
}

/// A 1px circle of radius `r` around `c`.
fn circle(c: GPoint<Pixels>, r: f32) -> Option<gpui::Path<Pixels>> {
    let mut b = PathBuilder::stroke(px(1.));
    b.move_to(on(c, -90., r));
    b.arc_to(point(px(r), px(r)), px(0.), false, true, on(c, 90., r));
    b.arc_to(point(px(r), px(r)), px(0.), false, true, on(c, 270., r));
    b.build().ok()
}

/// A 2px arc of radius `r` around `(x, y)` (in its parent), `share` of the
/// way round clockwise from the top.
fn arc((x, y): (f32, f32), r: f32, share: f32, color: Rgba) -> AnyElement {
    let share = share.clamp(0., 1.);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            if share <= 0. {
                return;
            }
            let c = point(bounds.origin.x + px(r + 1.), bounds.origin.y + px(r + 1.));
            let mut b = PathBuilder::stroke(px(2.));
            b.move_to(on(c, -90., r));
            if share >= 0.999 {
                b.arc_to(point(px(r), px(r)), px(0.), false, true, on(c, 90., r));
                b.arc_to(point(px(r), px(r)), px(0.), false, true, on(c, 270., r));
            } else {
                let end = -90. + 360. * share;
                b.arc_to(point(px(r), px(r)), px(0.), share > 0.5, true, on(c, end, r));
            }
            if let Ok(path) = b.build() {
                window.paint_path(path, color);
            }
        },
    )
    .absolute()
    .left(px(x - r - 1.))
    .top(px(y - r - 1.))
    .size(px(2. * r + 2.))
    .into_any_element()
}

/// Each wedge's icon: the right-click menu's, the dock's for words, and
/// the mic for Speak here.
fn make_icon(make: Make, color: Rgba) -> AnyElement {
    match make {
        Make::Session => icon(Icon::Plus, 16., 2., color).into_any_element(),
        Make::Terminal => icon(Icon::SquareTerminal, 16., 2., color).into_any_element(),
        Make::Note => icon(Icon::StickyNote, 16., 2., color).into_any_element(),
        Make::Button => icon(Icon::Zap, 16., 2., color).into_any_element(),
        Make::Shape => ov_icon(OvIcon::Square, 16., 2., color).into_any_element(),
        Make::Text => ov_icon(OvIcon::Type, 16., 2., color).into_any_element(),
        Make::Frame => icon(Icon::Frame, 16., 2., color).into_any_element(),
        Make::Mic => icon(Icon::Mic, 16., 2., color).into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `r` pixels from the middle, `deg` degrees clockwise from straight up.
    fn from_up(deg: f32, r: f32) -> (f32, f32) {
        let a = (deg - 90.).to_radians();
        (r * a.cos(), r * a.sin())
    }

    #[test]
    fn a_flick_picks_the_wedge_it_points_at() {
        // Straight up is the first, then clockwise every eighth of a turn.
        assert_eq!(wedge_at(0., -40.), Some(0));
        let at = |deg: f32| {
            let (dx, dy) = from_up(deg, 40.);
            wedge_at(dx, dy)
        };
        for i in 0..MAKES.len() {
            assert_eq!(at(i as f32 * 360. / 8.), Some(i));
        }
        // Each owns 360/16 = 22.5° either side of its middle.
        assert_eq!(at(22.), Some(0));
        assert_eq!(at(23.), Some(1));
        assert_eq!(at(-22.), Some(0));
        assert_eq!(at(338.), Some(0));
        assert_eq!(at(337.), Some(7));
    }

    #[test]
    fn the_middle_picks_nothing() {
        assert_eq!(wedge_at(0., 0.), None);
        assert_eq!(wedge_at(DEAD - 1., 0.), None);
        assert_eq!(wedge_at(0., -DEAD), Some(0));
    }

    #[test]
    fn the_wedges_are_the_seven_things_to_make_and_speak_here() {
        let names: Vec<&str> = MAKES.iter().map(|(_, n)| *n).collect();
        assert_eq!(
            names,
            [
                "Session",
                "Terminal",
                "Note",
                "Button",
                "Shape",
                "Text",
                "Frame",
                "Speak here"
            ]
        );
        // BTN-030: the Button wedge comes after Note.
        assert_eq!(MAKES[3].0, Make::Button);
        // The mic is a wedge, last, just left of straight up.
        assert_eq!(MAKES[7].0, Make::Mic);
        let (dx, dy) = from_up(-40., 50.);
        assert_eq!(wedge_at(dx, dy), Some(7));
    }

    #[test]
    fn held_a_flick_counts_past_the_pie_but_let_go_only_over_it() {
        let (dx, dy) = from_up(0., OUTER + 20.);
        assert_eq!(hot_at(dx, dy, true), Some(0));
        assert_eq!(hot_at(dx, dy, false), None);
        let (dx, dy) = from_up(0., OUTER - 1.);
        assert_eq!(hot_at(dx, dy, false), Some(0));
    }

    #[test]
    fn held_well_past_the_pie_the_press_has_left_the_ring() {
        for deg in [0., 90., 200., 300.] {
            let (dx, dy) = from_up(deg, AWAY + 1.);
            assert!(left_at(dx, dy, true), "{deg}°");
            // Let go, the ring stays for a click wherever the pointer goes.
            assert!(!left_at(dx, dy, false), "{deg}°");
            let (dx, dy) = from_up(deg, OUTER + 20.);
            assert!(!left_at(dx, dy, true), "{deg}°");
        }
    }
}
