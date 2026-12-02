//! The answer bubble (spec 26 ASK-053…ASK-063): beside what was picked,
//! Claude's answers to what was asked about it, with the board's thinking
//! look while it works, a reply line, `Keep as note` and `Open as session`.
//! What it does is in `board/answer.rs`.

use std::time::Duration;

use gpui::base::text::TextView;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, CursorStyle, ElementId, Entity, EntityInputHandler as _, Focusable as _,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window, div, px,
};
use nodus_board::geometry::Point;

use super::icons::{OvIcon, ov_icon};
use super::ink::edges::BAR_ROW;
use crate::board::answer::Said;
use crate::board::canvas::BoardCanvas;
use crate::board::hud::rgba_mix;
use crate::components::ambient;
use crate::components::button::button;
use crate::components::frosted::frosted;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::components::tween::enter;
use crate::theme::tokens::{DUR_MED, TEXT_SM, Tokens};
use crate::theme::{self, ai, motion};

/// The bubble's width, its padding, and the most its turns take before
/// they scroll, in px (ASK-053, ASK-059).
const WIDTH: f32 = 360.0;
const PAD: f32 = 12.0;
const MAX_TURNS: f32 = 340.0;
/// How far it keeps from what was picked, and from the canvas's edges.
const CLEAR: f32 = 12.0;
const EDGE: f32 = 8.0;
/// Its height before it was first drawn.
const FIRST_HEIGHT: f32 = 150.0;
/// ASK-057: what it says when Claude asks something only its session can
/// show, or ended a turn with no words.
const NEEDS_YOU: &str = "Claude needs you. Open it as a session to answer.";
const NOTHING: &str = "No answer.";
/// ASK-057: under the thinking when Claude hasn't been seen at work a while
/// after the question (a folder trust check its terminal shows, say).
const NOT_STARTED: &str = "Claude hasn’t started on it yet. Open it as a session to see why.";

/// ASK-053: where the bubble goes on the canvas, in px: right of what was
/// picked (`picked`: x, y, w, h in canvas px), 12px away and lined up with
/// its top; with no room there, left of it; with none there either, under
/// it, lined up with its left. Always 8px inside the canvas (`canvas`: w, h)
/// and clear of the prompt bar's row at its foot, so following pan and zoom
/// it stays in sight.
pub(crate) fn bubble_origin(picked: (f32, f32, f32, f32), w: f32, h: f32, canvas: (f32, f32)) -> (f32, f32) {
    let (px_, py, pw, ph) = picked;
    let (cw, ch) = canvas;
    let lowest = (ch - BAR_ROW - h).max(EDGE);
    let rightmost = (cw - w - EDGE).max(EDGE);
    let side_y = py.clamp(EDGE, lowest);
    let right = px_ + pw + CLEAR;
    if right >= EDGE && right <= rightmost {
        return (right, side_y);
    }
    let left = px_ - CLEAR - w;
    if left >= EDGE && left <= rightmost {
        return (left, side_y);
    }
    (px_.clamp(EDGE, rightmost), (py + ph + CLEAR).clamp(EDGE, lowest))
}

impl BoardCanvas {
    /// The reply line, made the first time a bubble is drawn and kept for
    /// the next (ASK-058).
    fn answer_field(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        if let Some(field) = &self.overlays.answer_field {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx).context_menu(false).placeholder("Reply…"));
        // The send button follows what's typed.
        cx.subscribe_in(&field, window, |_, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.overlays.answer_field = Some(field.clone());
        field
    }

    /// The reply line's keys, before its own editing (ASK-058, ASK-063):
    /// Return sends, Esc closes the bubble; nothing while an input method
    /// composes. True when the key was the bubble's.
    fn answer_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(field) = self.overlays.answer_field.clone() else {
            return false;
        };
        if field.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some() {
            return false;
        }
        let m = e.keystroke.modifiers;
        match e.keystroke.key.as_str() {
            "enter" if !m.shift && !m.platform && !m.control && !m.alt => {
                self.answer_reply(window, cx);
                true
            }
            "escape" => {
                self.close_answer(cx);
                window.focus(&self.focus, cx);
                true
            }
            _ => false,
        }
    }

    /// ASK-053…ASK-062: the bubble beside what was picked, following pan
    /// and zoom.
    pub(crate) fn render_answer_bubble(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let field = self.answer_field(window, cx);
        if self.overlays.answer.is_none() {
            // The keyboard doesn't stay with a reply line that's gone.
            if field.read(cx).focus_handle(cx).is_focused(window) {
                window.focus(&self.focus, cx);
            }
            return None;
        }
        let behind = self.behind_bubble()?;
        let busy = self.answer_busy();
        let t = theme::tokens(cx);
        let vp = self.viewport;
        let (cw, ch) = self.canvas_size();
        let b = self.overlays.answer.as_mut()?;
        if behind.status == nodus_domain::SessionStatus::Working {
            b.worked = true;
        }
        let a = b.anchor;
        let picked = (
            (vp.x + a.x * vp.zoom) as f32,
            (vp.y + a.y * vp.zoom) as f32,
            (a.w * vp.zoom) as f32,
            (a.h * vp.zoom) as f32,
        );
        let h = match b.height.get() {
            h if h > 0.0 => h,
            _ => FIRST_HEIGHT,
        };
        let (x, y) = bubble_origin(picked, WIDTH, h, (cw as f32, ch as f32));
        b.drawn_at = Some(Point {
            x: (f64::from(x) - vp.x) / vp.zoom,
            y: (f64::from(y) - vp.y) / vp.zoom,
        });
        let id = b.id;
        let turns: Vec<(String, Shown)> = crate::board::answer::bubble_turns(&b.questions, &b.answers, behind)
            .into_iter()
            .map(|(q, said)| (q.to_owned(), Shown::from(said)))
            .collect();
        // ASK-059: the newest turn kept in sight as it comes.
        let shown = turns.len() * 4 + turns.last().map_or(3, |(_, s)| s.rank());
        if shown != b.shown {
            b.shown = shown;
            b.scroll.scroll_to_bottom();
        }
        let scroll = b.scroll.clone();
        let height = b.height.clone();
        let first_words = b.first_words.clone();
        let error = b.error.clone();
        // ASK-060: an answer to keep once its turn is over.
        let has_answer = matches!(turns.last(), Some((_, Shown::Answer(_))));
        let slow = b.slow;
        let has_session = b.session_id.is_some();
        let thinking = turns.iter().any(|(_, s)| matches!(s, Shown::Thinking)) && error.is_none();
        let can_send = has_session && !busy && !super::trimmed_empty(&field.read(cx).value());

        let rise = enter(window, cx, ("answer-bubble", id as usize), DUR_MED, motion::ease_out);
        let moving = !crate::parity::frozen(cx) && !cx.reduce_motion();
        let (sweep, tw) = if moving && thinking {
            let key = |part: &str| ElementId::Name(format!("answer-{part}-{id}").into());
            let sweep = ambient::cycle(window, cx, key("sweep"), Duration::from_millis(ai::SWEEP_MS as u64));
            let twinkle = ambient::cycle(window, cx, key("twinkle"), Duration::from_millis(ai::TWINKLE_MS as u64));
            (Some(f64::from(sweep)), ai::twinkle(f64::from(twinkle)))
        } else {
            (None, 0.0)
        };
        let me = cx.entity().downgrade();

        let close = {
            let me = me.clone();
            div()
                .id("answer-close")
                .flex_none()
                .size(px(22.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor(CursorStyle::Arrow)
                .hover(|s| s.bg(t.bg_hover))
                .tooltip(native_tooltip("Close (Esc)".into()))
                .on_click(move |_, _, cx| {
                    if let Some(c) = me.upgrade() {
                        c.update(cx, |c, cx| {
                            c.close_answer(cx);
                        });
                    }
                })
                .child(icon(Icon::X, 13., 2., t.text_tertiary))
        };
        let head = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(ai::sparkle(14., 2., ai::SPARKLE, tw))
            .child(
                div()
                    .text_size(TEXT_SM)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ai::SPARKLE)
                    .child("Claude"),
            )
            .child(div().flex_1())
            .child(close);

        let count = turns.len();
        let rows: Vec<AnyElement> = turns
            .into_iter()
            .enumerate()
            .map(|(i, (question, said))| {
                let asked = div()
                    .when(i > 0, |d| d.pt(px(8.)).border_t_1().border_color(t.separator))
                    .text_size(px(12.5))
                    .line_height(px(17.))
                    .text_color(t.text_secondary)
                    .child(SharedString::from(question));
                let said = match said {
                    Shown::Thinking => {
                        let words = if i == 0 {
                            first_words.clone()
                        } else {
                            "Thinking…".to_owned()
                        };
                        let row = thinking_row(&words, sweep, tw, &t);
                        if slow {
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(row)
                                .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child(NOT_STARTED))
                                .into_any_element()
                        } else {
                            row
                        }
                    }
                    Shown::Answer(markdown) => div()
                        .w_full()
                        .text_size(px(13.5))
                        .line_height(px(20.))
                        .child(
                            TextView::markdown(SharedString::from(format!("answer-md-{id}-{i}")), markdown)
                                .shared_code_block_highlighter(crate::chat::highlighter(&t))
                                .style(crate::chat::markdown_style(&t, 1.0))
                                .selectable(true),
                        )
                        .into_any_element(),
                    Shown::NeedsYou => div()
                        .text_size(px(13.))
                        .text_color(t.status_waiting)
                        .child(NEEDS_YOU)
                        .into_any_element(),
                    Shown::Nothing => div()
                        .text_size(px(13.))
                        .text_color(t.text_tertiary)
                        .child(NOTHING)
                        .into_any_element(),
                };
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(asked)
                    .when(i + 1 < count || error.is_none(), |d| d.child(said))
                    .into_any_element()
            })
            .collect();
        let turns_el = div()
            .id("answer-turns")
            .max_h(px(MAX_TURNS))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(rows)
            .when_some(error, |d, error| {
                d.child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.status_waiting)
                        .child(SharedString::from(error)),
                )
            });

        let send = {
            let me = me.clone();
            div()
                .id("answer-send")
                .flex_none()
                .size(px(22.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(if can_send { t.accent } else { t.bg_pressed })
                .cursor(CursorStyle::Arrow)
                .tooltip(native_tooltip("Send (Return)".into()))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
                .when(can_send, |d| {
                    d.on_click(move |_, window, cx| {
                        if let Some(c) = me.upgrade() {
                            c.update(cx, |c, cx| c.answer_reply(window, cx));
                        }
                    })
                })
                .child(ov_icon(
                    OvIcon::ArrowUp,
                    12.,
                    2.4,
                    if can_send { t.text_on_accent } else { t.text_tertiary },
                ))
        };
        let reply = div()
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(5.))
            .rounded(px(9.))
            .border_1()
            .border_color(t.border)
            .bg(t.bg_canvas)
            .child(
                div().flex_1().min_w_0().h(px(24.)).flex().items_center().child(
                    Input::new(&field)
                        .appearance(false)
                        .px(px(0.))
                        .py(px(0.))
                        .text_size(px(13.)),
                ),
            )
            .child(send);
        let keep = {
            let me = me.clone();
            button("answer-keep")
                .ghost()
                .label("Keep as note")
                .tooltip("Leave the last answer here as a sticky note")
                .disabled(!has_answer)
                .on_click(move |_, _, cx| {
                    if let Some(c) = me.upgrade() {
                        c.update(cx, BoardCanvas::keep_answer);
                    }
                })
        };
        let open = {
            let me = me.clone();
            button("answer-open")
                .ghost()
                .label("Open as session")
                .tooltip("Put its session on the board")
                .disabled(!has_session)
                .on_click(move |_, _, cx| {
                    if let Some(c) = me.upgrade() {
                        c.update(cx, BoardCanvas::open_answer_as_session);
                    }
                })
        };

        let bubble = div()
            .id(("answer-bubble", id as usize))
            .occlude()
            .relative()
            .w(px(WIDTH))
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(10.))
            .rounded(px(14.))
            .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.94), 24., 1.8))
            .shadow(t.lg())
            .group_opacity(rise)
            .translate(px(0.), px(8. * (1. - rise)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.answer_key_down(e, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(head)
            .child(turns_el)
            .child(reply)
            .child(div().flex().gap(px(6.)).child(keep).child(open))
            // ASK-053: its height, for where it goes next frame.
            .child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let h = f32::from(bounds.size.height);
                        if (h - height.get()).abs() > 0.5 {
                            height.set(h);
                            window.refresh();
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        Some(div().absolute().left(px(x)).top(px(y)).child(bubble).into_any_element())
    }
}

/// What's drawn under a question: [`Said`], its answer owned.
enum Shown {
    Thinking,
    Answer(String),
    NeedsYou,
    Nothing,
}

impl Shown {
    fn from(said: Said<'_>) -> Self {
        match said {
            Said::Thinking => Self::Thinking,
            Said::Answer(md) => Self::Answer(md.to_owned()),
            Said::NeedsYou => Self::NeedsYou,
            Said::Nothing => Self::Nothing,
        }
    }

    /// Which it is, to tell when the newest turn changed.
    fn rank(&self) -> usize {
        match self {
            Self::Thinking => 0,
            Self::Answer(_) => 1,
            Self::NeedsYou => 2,
            Self::Nothing => 3,
        }
    }
}

/// ASK-056: the board's thinking look: the sparkle twinkling beside the
/// words, the light passing through them (MOTION-034); still in parity
/// shots and under reduced motion.
fn thinking_row(words: &str, sweep: Option<f64>, tw: f32, t: &Tokens) -> AnyElement {
    let text = match sweep {
        Some(phase) => StyledText::new(words.to_owned())
            .with_highlights(ai::sweep_highlights(words, phase, t.text_secondary))
            .into_any_element(),
        None => SharedString::from(words.to_owned()).into_any_element(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(t.text_secondary)
        .child(ai::sparkle(13., 2., ai::SPARKLE, tw))
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f32, f32) = (1200.0, 800.0);

    #[test]
    fn ask_053_right_of_what_was_picked_lined_up_with_its_top() {
        let (x, y) = bubble_origin((100.0, 200.0, 300.0, 150.0), WIDTH, 200.0, CANVAS);
        assert_eq!((x, y), (412.0, 200.0));
    }

    #[test]
    fn ask_053_left_of_it_with_no_room_on_the_right() {
        let (x, y) = bubble_origin((700.0, 200.0, 300.0, 150.0), WIDTH, 200.0, CANVAS);
        assert_eq!((x, y), (700.0 - CLEAR - WIDTH, 200.0));
    }

    #[test]
    fn ask_053_under_it_with_no_room_either_side() {
        let (x, y) = bubble_origin((300.0, 100.0, 700.0, 150.0), WIDTH, 200.0, CANVAS);
        assert_eq!((x, y), (300.0, 262.0));
        // Wider than the canvas: from the left edge.
        let (x, _) = bubble_origin((-50.0, 100.0, 1400.0, 150.0), WIDTH, 200.0, CANVAS);
        assert_eq!(x, EDGE);
    }

    #[test]
    fn ask_053_kept_inside_the_canvas_and_clear_of_the_prompt_bars_row() {
        let lowest = 800.0 - BAR_ROW - 300.0;
        // Low down: it rises to stay above the row.
        let (_, y) = bubble_origin((100.0, 600.0, 300.0, 100.0), WIDTH, 300.0, CANVAS);
        assert_eq!(y, lowest);
        // Picked above the canvas's top: at its top edge.
        let (_, y) = bubble_origin((100.0, -400.0, 300.0, 100.0), WIDTH, 300.0, CANVAS);
        assert_eq!(y, EDGE);
        // Panned far off to the left: under it, kept in.
        let (x, y) = bubble_origin((-2000.0, 100.0, 300.0, 100.0), WIDTH, 200.0, CANVAS);
        assert_eq!((x, y), (EDGE, 212.0));
        // Taller than the room: from the top.
        let (_, y) = bubble_origin((100.0, 300.0, 300.0, 100.0), WIDTH, 900.0, CANVAS);
        assert_eq!(y, EDGE);
    }
}
