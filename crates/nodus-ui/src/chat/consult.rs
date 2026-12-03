//! A consultation in the chat (25's CONS-034…CONS-045): the asker's Agent
//! call to a consultant as one block, the talk with its copy nested in it,
//! folded to a line once it's over.

use std::time::Duration;

use gpui::base::text::TextView;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Rgba, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window, div, px,
};
use nodus_domain::{AnswerPoint, Consult, ConsultRound, ConsultState, answer_points};

use super::entries::markdown_style;
use super::look;
use super::view::ChatView;
use crate::components::icon::{Icon, icon};
use crate::theme::motion;
use crate::theme::tokens::Tokens;

/// How long a block takes to fold once its copy has answered (CONS-043),
/// and how much of that its talk takes to fade.
const FOLD: Duration = Duration::from_millis(320);
const FADE: Duration = Duration::from_millis(180);
/// The done dot's fade in (CONS-043).
const DOT_IN: Duration = Duration::from_millis(300);
/// A new message in an open block (CONS-044).
const MESSAGE_IN: Duration = Duration::from_millis(280);

impl ChatView {
    /// CONS-036: how a block is getting on. A copy can't work on once its
    /// session has stopped, so one still at work then has stopped.
    pub(crate) fn consult_state(&self, consult: &Consult, cx: &gpui::App) -> ConsultState {
        match consult.state() {
            ConsultState::Working if !self.card(cx).is_some_and(|c| c.live) => ConsultState::Stopped,
            state => state,
        }
    }

    /// CONS-042: open while its copy works, folded otherwise, unless the
    /// user opened or folded it, which holds while the chat is up.
    pub(crate) fn consult_open(&self, id: &str, state: &ConsultState) -> bool {
        self.consult_open
            .get(id)
            .copied()
            .unwrap_or(*state == ConsultState::Working)
    }

    /// CONS-034…CONS-044: the block.
    pub(crate) fn render_consult(
        &mut self,
        id: &str,
        consult: &Consult,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let state = self.consult_state(consult, cx);
        let open = self.consult_open(id, &state);
        let ended = self.consult_ended.get(id).copied();
        // CONS-043: folding itself, the talk fades and the block folds down
        // to its line; a block the user opened or folded does what they said.
        let folding = if open || self.consult_open.contains_key(id) {
            None
        } else {
            let p = look::arrival(ended, FOLD, window, cx);
            (p < 1.).then_some(p)
        };
        let head = self.consult_head(id, consult, &state, open, ended, t, window, cx);
        let mut block = div()
            .w_full()
            .flex()
            .flex_col()
            .p(self.px(4.))
            .rounded(self.px(12.))
            .bg(t.bg_sunken)
            .border_1()
            .border_color(t.separator)
            .text_size(self.px(12.))
            .child(head);
        if open || folding.is_some() {
            let talk = self.consult_talk(id, consult, &state, t, window, cx);
            let heights = self.consult_heights.clone();
            let key = id.to_owned();
            let mut body = div()
                .w_full()
                .overflow_hidden()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(b) = bounds.first() {
                        heights.borrow_mut().insert(key.clone(), f32::from(b.size.height));
                    }
                })
                .child(talk);
            if let Some(p) = folding {
                let height = self.consult_heights.borrow().get(id).copied();
                let fade = (p * FOLD.as_secs_f32() / FADE.as_secs_f32()).min(1.);
                body = body.opacity(1. - motion::ease_out(fade));
                if let Some(height) = height {
                    body = body.h(px(height * (1. - motion::ease_out(p))));
                }
            }
            block = block.child(body);
        }
        block.into_any_element()
    }

    /// CONS-035, CONS-036: the block's line, which opens and folds it.
    #[allow(clippy::too_many_arguments)]
    fn consult_head(
        &self,
        id: &str,
        consult: &Consult,
        state: &ConsultState,
        open: bool,
        ended: Option<std::time::Instant>,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let title = consult.title();
        let glyph: AnyElement = match state {
            ConsultState::Working => {
                look::dots(12. * self.scale, look::clock(window, cx), t.text_secondary).into_any_element()
            }
            ConsultState::Settled | ConsultState::Unsettled => {
                let e = motion::ease_out(look::arrival(ended, DOT_IN, window, cx));
                div()
                    .size(self.px(7.))
                    .rounded_full()
                    .bg(t.status_done)
                    .opacity(e)
                    .into_any_element()
            }
            ConsultState::Stopped | ConsultState::Failed(_) => {
                let p = look::arrival(ended, Duration::from_millis(500), window, cx);
                look::outcome(true, 11. * self.scale, p, t).into_any_element()
            }
        };
        let words = match state {
            ConsultState::Working => format!("Consulting {title}"),
            ConsultState::Settled | ConsultState::Unsettled => format!("Consulted {title}"),
            ConsultState::Stopped => format!("Stopped consulting {title}"),
            ConsultState::Failed(_) => format!("Couldn\u{2019}t consult {title}"),
        };
        // A light passes through the words while the copy works (CHAT-038).
        let label = match (state, self.working_ms(window, cx)) {
            (ConsultState::Working, Some(ms)) => StyledText::new(SharedString::from(words.clone()))
                .with_highlights(look::shimmer(&words, ms, t.text_primary))
                .into_any_element(),
            _ => SharedString::from(words).into_any_element(),
        };
        let quiet = |text: String, color: Rgba| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_color(color)
                .child(SharedString::from(text))
        };
        let assumptions = consult.assumptions();
        let mut after: Vec<Div> = Vec::new();
        match state {
            ConsultState::Settled => after.push(quiet("· settled".into(), t.text_tertiary)),
            ConsultState::Unsettled => after.push(quiet("· not settled".into(), t.text_tertiary)),
            _ => {}
        }
        if matches!(state, ConsultState::Settled | ConsultState::Unsettled) && assumptions > 0 {
            let words = if assumptions == 1 {
                "· 1 assumption".to_owned()
            } else {
                format!("· {assumptions} assumptions")
            };
            after.push(quiet(words, t.status_working));
        }
        let error = match state {
            ConsultState::Failed(error) if !error.is_empty() => Some(error.clone()),
            _ => None,
        };
        let me = cx.entity().downgrade();
        let key = id.to_owned();
        let shut = !open;
        div()
            .id(SharedString::from(format!("chat-consult-{id}")))
            .flex()
            .items_center()
            .gap(self.px(8.))
            .h(self.px(26.))
            .px(self.px(8.))
            .rounded(self.px(8.))
            .min_w_0()
            .cursor_pointer()
            .hover(|d| d.bg(t.bg_hover))
            .child(div().flex_none().w(self.px(14.)).flex().justify_center().child(glyph))
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_secondary)
                    .whitespace_nowrap()
                    .child(label),
            )
            .children(after)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(t.text_tertiary)
                    .when_some(error, |d, error| d.child(SharedString::from(format!("· {error}")))),
            )
            .child(div().flex_none().child(icon(
                if shut { Icon::ChevronRight } else { Icon::ChevronDown },
                11. * self.scale,
                2.2,
                t.text_tertiary,
            )))
            .on_click(move |_, _, cx| {
                let _ = me.update(cx, |this, cx| this.toggle_consult(&key, shut, cx));
            })
            .into_any_element()
    }

    /// CONS-038: the talk, nested under the line beside a rule: each round's
    /// ask under `Claude` and its answer under the consultant's name.
    fn consult_talk(
        &self,
        id: &str,
        consult: &Consult,
        state: &ConsultState,
        t: &Tokens,
        window: &mut Window,
        cx: &gpui::App,
    ) -> AnyElement {
        let title = consult.title();
        let mut messages = Vec::new();
        let last = consult.rounds.len().saturating_sub(1);
        for (r, round) in consult.rounds.iter().enumerate() {
            messages.push(self.consult_message(
                &format!("{id}:{r}"),
                "Claude",
                self.consult_ask(&format!("{id}:{r}"), round, t),
                t,
                window,
                cx,
            ));
            if let Some(answer) = &round.answer {
                let key = format!("{id}:{r}:a");
                let body = self.consult_answer(&key, answer, t);
                messages.push(self.consult_message(&key, &title, body, t, window, cx));
            } else if r < last || *state == ConsultState::Stopped {
                messages.push(
                    div()
                        .text_size(self.px(12.))
                        .text_color(t.text_tertiary)
                        .child("No answer")
                        .into_any_element(),
                );
            }
        }
        div()
            .flex_none()
            .w_full()
            .flex()
            .gap(self.px(10.))
            .pt(self.px(2.))
            .pb(self.px(8.))
            .pl(self.px(14.))
            .pr(self.px(10.))
            // The rule sits under the line's glyph.
            .child(div().flex_none().w(self.px(2.)).rounded_full().bg(t.border_strong))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(self.px(8.))
                    .children(messages),
            )
            .into_any_element()
    }

    /// One message in the talk: who said it, then what. A message that came
    /// in while the chat was up fades up 4px (CONS-044).
    fn consult_message(
        &self,
        key: &str,
        who: &str,
        body: AnyElement,
        t: &Tokens,
        window: &mut Window,
        cx: &gpui::App,
    ) -> AnyElement {
        let p = look::arrival(self.born.get(key).copied(), MESSAGE_IN, window, cx);
        let message = div()
            .flex()
            .flex_col()
            .gap(self.px(2.))
            .child(
                div()
                    .text_size(self.px(11.))
                    .line_height(self.px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_tertiary)
                    .child(SharedString::from(who.to_owned())),
            )
            .child(body);
        look::rise(message, motion::ease_out(p), 4. * self.scale).into_any_element()
    }

    /// The asker's words, in the secondary colour (CONS-038).
    fn consult_ask(&self, key: &str, round: &ConsultRound, t: &Tokens) -> AnyElement {
        self.consult_markdown(&format!("{key}:ask"), &round.ask, t.text_secondary, t)
    }

    /// CONS-039…CONS-041: the copy's answer, point by point, each one's
    /// source under it in the tertiary colour, and `Assumption` in orange.
    fn consult_answer(&self, key: &str, answer: &str, t: &Tokens) -> AnyElement {
        let points = answer_points(answer);
        let mut column = div().flex().flex_col().gap(self.px(6.));
        for (n, point) in points.iter().enumerate() {
            column = column.child(self.consult_point(&format!("{key}:{n}"), point, t));
        }
        column.into_any_element()
    }

    fn consult_point(&self, key: &str, point: &AnswerPoint, t: &Tokens) -> AnyElement {
        let words = self.consult_markdown(key, &point.markdown, t.text_primary, t);
        let words = if point.assumption {
            div()
                .flex()
                .items_start()
                .gap(self.px(6.))
                .child(
                    div()
                        .flex_none()
                        .text_size(self.px(13.))
                        .line_height(self.px(20.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.status_working)
                        .child("Assumption"),
                )
                .child(div().flex_1().min_w_0().child(words))
                .into_any_element()
        } else {
            words
        };
        let content =
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(words)
                .when_some(point.source.clone(), |d, source| {
                    d.child(
                        div()
                            .mt(self.px(2.))
                            .text_size(self.px(11.))
                            .line_height(self.px(15.))
                            .text_color(t.text_tertiary)
                            .child(SharedString::from(source)),
                    )
                });
        div()
            .flex()
            .items_start()
            .pl(self.px(16. * point.depth.min(4) as f32))
            .when_some(point.marker.clone(), |d, marker| {
                d.child(
                    div()
                        .flex_none()
                        .min_w(self.px(16.))
                        .pr(self.px(4.))
                        .text_size(self.px(13.))
                        .line_height(self.px(20.))
                        .text_color(t.text_tertiary)
                        .child(SharedString::from(marker)),
                )
            })
            .child(content)
            .into_any_element()
    }

    /// Markdown in the chat's look, selectable, in `color`.
    fn consult_markdown(&self, key: &str, markdown: &str, color: Rgba, t: &Tokens) -> AnyElement {
        div()
            .w_full()
            .text_size(self.px(13.))
            .line_height(self.px(20.))
            .text_color(color)
            .child(
                TextView::markdown(SharedString::from(format!("chat-consult-{key}")), markdown.to_owned())
                    .shared_code_block_highlighter(super::syntax::highlighter(t))
                    .style(markdown_style(t, self.scale).with_foreground(color.into()))
                    .selectable(true),
            )
            .into_any_element()
    }

    /// CONS-042: opens or folds a block by hand, which then holds.
    pub(crate) fn toggle_consult(&mut self, id: &str, open: bool, cx: &mut Context<'_, Self>) {
        self.consult_open.insert(id.to_owned(), open);
        if let Some(ix) = self.rows.iter().position(|r| match r.kind {
            super::view::RowKind::Entry(i) => self.entries.get(i).is_some_and(|e| e.id() == id),
            _ => false,
        }) {
            self.list.splice(ix..ix + 1, 1);
        }
        cx.notify();
    }
}
