//! Drawing what's asked on the spot (BUBBLE-030, BUBBLE-043): the markers
//! that wait on their spots while Claude decides, and the mic's pill while it
//! listens.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement, Rgba,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use nodus_voice::controller::Phase;

use super::super::spinner;
use crate::board::canvas::BoardCanvas;
use crate::board::hud::rgba_mix;
use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::components::tween::enter;
use crate::theme::tokens::{DUR_FAST, TEXT_SM, Tokens};
use crate::theme::{self, motion};
use crate::voice::{NoticeAnchor, Z, voice_notice, voice_status};

/// How wide a marker's words get.
const MARKER_W: f32 = 240.;

impl BoardCanvas {
    /// Everything asked on the spot: the markers waiting on Claude, and the
    /// mic's pill.
    pub fn render_spot(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let mut out = self.render_asking(window, cx);
        out.extend(self.render_voice(window, cx));
        out
    }

    /// A board point on the canvas, in pixels.
    fn on_canvas(&self, p: nodus_board::geometry::Point) -> (f32, f32) {
        let vp = self.viewport;
        ((vp.x + p.x * vp.zoom) as f32, (vp.y + p.y * vp.zoom) as f32)
    }

    /// BUBBLE-030: each ask waiting on Claude, as a dot on its spot and a
    /// spinner beside the first line of what was asked.
    fn render_asking(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let t = theme::tokens(cx);
        let asks: Vec<(usize, (f32, f32), String)> = self
            .overlays
            .asking
            .iter()
            .map(|a| (a.id, self.on_canvas(a.at), a.text.clone()))
            .collect();
        let mut out = Vec::new();
        for (id, (sx, sy), text) in asks {
            let rise = enter(window, cx, ("bubble-asking-in", id), DUR_FAST, motion::ease_out);
            let first_line = text.lines().next().unwrap_or_default().to_owned();
            out.push(spot_dot(sx, sy, t.accent, rise));
            out.push(
                pill(&t, sx, sy, rise)
                    .id(("bubble-asking", id))
                    .max_w(px(MARKER_W))
                    .child(spinner("bubble-asking-spin", 12., 2., t.text_secondary, cx))
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().child(first_line))
                    .into_any_element(),
            );
        }
        out
    }

    /// BUBBLE-043: while the board listens or writes down, a pill on its
    /// spot with the clock and meter (or the spinner), and its notice under
    /// it when something went wrong.
    fn render_voice(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let (Some(mic), Some(at)) = (self.overlays.voice.clone(), self.overlays.voice_at) else {
            return Vec::new();
        };
        let t = theme::tokens(cx);
        let (sx, sy) = self.on_canvas(at);
        let phase = mic.read(cx).phase();
        let mut out = Vec::new();
        if phase != Phase::Idle {
            let recording = phase == Phase::Recording;
            let rise = enter(window, cx, "bubble-voice-in", DUR_FAST, motion::ease_out);
            let status = voice_status("bubble-voice-status", &mic, false, Z(1.), window, cx);
            let hint = match phase {
                Phase::Recording => Some("Let go to send"),
                Phase::Opening => Some("Opening the mic…"),
                _ => None,
            };
            let cancel = mic.clone();
            let dot = if recording { t.status_waiting } else { t.accent };
            out.push(spot_dot(sx, sy, dot, rise));
            out.push(
                pill(&t, sx, sy, rise)
                    .id("bubble-voice")
                    .children(status)
                    .when_some(hint, |d, hint| d.child(div().text_color(t.text_tertiary).child(hint)))
                    .when(phase != Phase::Transcribing, |d| {
                        d.child(
                            div()
                                .id("bubble-voice-cancel")
                                .flex_none()
                                .size(px(20.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(t.bg_hover))
                                .cursor(CursorStyle::Arrow)
                                .tooltip(native_tooltip("Cancel (Esc)".into()))
                                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                    cx.stop_propagation();
                                    window.prevent_default();
                                })
                                .on_click(move |_, _, cx| cancel.read(cx).cancel())
                                .child(icon(Icon::X, 11., 2.4, t.text_tertiary)),
                        )
                    })
                    .into_any_element(),
            );
        }
        if let Some(notice) = voice_notice("bubble-voice-notice", &mic, NoticeAnchor::SessionMic, Z(1.), window, cx) {
            out.push(
                div()
                    .absolute()
                    .left(px(sx + 10.))
                    .top(px(sy + 20.))
                    .occlude()
                    .child(notice)
                    .into_any_element(),
            );
        }
        out
    }
}

/// A dot on a spot: 8px, with a 3px ring of its colour at 25%.
fn spot_dot(sx: f32, sy: f32, color: Rgba, rise: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(sx - 4.))
        .top(px(sy - 4.))
        .size(px(8.))
        .rounded_full()
        .bg(color)
        .shadow(vec![theme::tokens::ring(3., rgba_mix(color, 0.25))])
        .opacity(rise)
        .into_any_element()
}

/// A small frosted pill just right of a spot, level with it.
fn pill(t: &Tokens, sx: f32, sy: f32, rise: f32) -> gpui::Div {
    div()
        .absolute()
        .left(px(sx + 12. + 4. * (1. - rise)))
        .top(px(sy - 14.))
        .h(px(28.))
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .rounded(px(14.))
        .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.92), 24., 1.8))
        .shadow(t.md())
        .text_size(TEXT_SM)
        .text_color(t.text_secondary)
        .whitespace_nowrap()
        .opacity(rise)
        .occlude()
}
