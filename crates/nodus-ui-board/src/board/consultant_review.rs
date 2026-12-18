//! A consultant's review (spec 25, CONS-085…CONS-091), opened from its
//! card's `2 to review` or its menu: the lessons and assumptions its
//! settled consultations proposed, one line each with where it came from,
//! for its owner to accept, correct or skip, then this week's numbers and
//! its recent consultations.

use std::collections::HashMap;

use gpui::Focusable as _;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, SharedString, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    div, px,
};
use nodus_board::consult_review::ReviewDone;
use nodus_domain::{
    ConsultWeek, ConsultantCard, LoggedConsult, Review, ReviewKind, ReviewLine, consultant_initials, recent_note,
};

use super::canvas::BoardCanvas;
use super::cards::present::time_ago;
use crate::components::button::button;
use crate::components::icon::{Icon, icon};
use crate::components::modal::Modal;
use crate::components::switch::switch;
use crate::components::text_field::new_input;
use crate::theme::{self, fonts, tokens::*};

/// CONS-085: the panel's width.
const WIDTH: f32 = 560.0;
/// CONS-087: the corrected line's placeholder.
pub const CORRECT_PLACEHOLDER: &str = "What should it have said?";

/// CONS-085: the panel's title: `UX consultant`.
pub fn panel_title(card: &ConsultantCard) -> String {
    format!("{} consultant", card.title())
}

/// CONS-085: the line under it: whose it is and where its brain is.
pub fn panel_subtitle(card: &ConsultantCard) -> String {
    let owner = card.owner.as_deref().map_or_else(
        || "No owner named in its brain".to_owned(),
        |owner| format!("Owner: {owner}"),
    );
    format!("{owner} · {}", nodus_domain::shown_path(&card.brain))
}

/// CONS-086…CONS-088: what a line's buttons say: `Accept`, `Correct`
/// and `Skip` for a lesson, `Right`, `Wrong…` and `Skip` for an assumption.
pub fn action_labels(kind: ReviewKind) -> [&'static str; 3] {
    match kind {
        ReviewKind::Lesson => ["Accept", "Correct", "Skip"],
        ReviewKind::Assumption => ["Right", "Wrong…", "Skip"],
    }
}

/// CONS-082: where a line came from: `From T-61 Settings sheet · 5m ago`.
pub fn from_line(line: &ReviewLine, now: f64) -> String {
    let ago = time_ago(line.at, now);
    if ago.is_empty() {
        format!("From {}", line.asker)
    } else {
        format!("From {} · {ago}", line.asker)
    }
}

/// CONS-086…CONS-088: what a review did, said where its buttons were.
pub fn done_line(done: &ReviewDone) -> String {
    let Some(wrote) = &done.wrote else {
        return "Skipped. Nothing was written.".to_owned();
    };
    match &done.ticket {
        Some(ticket) => format!(
            "Corrected in lessons.md, and {} is on the board to fix what followed.",
            ticket.label()
        ),
        None if *wrote == done.line.text => "Added to lessons.md. Every consultation from now on reads it.".to_owned(),
        None => "Corrected in lessons.md. Every consultation from now on reads it.".to_owned(),
    }
}

/// CONS-087: the switch under a correction.
pub fn ticket_label(asker: &str) -> String {
    format!("Make a ticket to fix what {asker} did after it")
}

/// CONS-090: this week's numbers, as the panel's four tiles say them.
pub fn week_tiles(week: &ConsultWeek) -> [(usize, &'static str); 4] {
    [
        (week.consultations, "consultations"),
        (week.from_written, "from what’s written"),
        (week.assumptions, "assumptions"),
        (week.lessons, "lessons accepted"),
    ]
}

/// A line being corrected: its field, and whether to make a ticket.
struct Correcting {
    line: String,
    field: Entity<InputState>,
    ticket: bool,
    _sub: Subscription,
}

/// The panel's state while it's up.
#[derive(Default)]
pub struct ReviewUi {
    /// The consultant it's up for; a new one starts it afresh.
    on: Option<String>,
    /// The lines in the order they were first shown, so a reviewed line
    /// keeps its place.
    order: Vec<ReviewLine>,
    correcting: Option<Correcting>,
    /// Lines on their way to the core.
    busy: Vec<String>,
    /// What each line reviewed while it's up did, said in its place.
    done: HashMap<String, String>,
    errors: HashMap<String, String>,
}

/// The review, while the canvas has one up.
pub fn render(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("consultant-review".into()), cx, |_, _| {
        ReviewUi::default()
    });
    let card = canvas.consultant_review.as_ref().and_then(|id| {
        canvas
            .board
            .as_ref()
            .and_then(|b| b.consultants.iter().find(|c| &c.id == id).cloned())
    });
    let Some(card) = card else {
        if state.read(cx).on.is_some() {
            state.update(cx, |s, _| *s = ReviewUi::default());
        }
        return None;
    };
    if state.read(cx).on.as_deref() != Some(card.id.as_str()) {
        state.update(cx, |s, _| {
            *s = ReviewUi {
                on: Some(card.id.clone()),
                ..ReviewUi::default()
            };
        });
    }
    // New lines join the end; reviewed ones keep their place.
    state.update(cx, |s, _| {
        for line in &card.review {
            if !s.order.iter().any(|l| l.id == line.id) {
                s.order.push(line.clone());
            }
        }
    });
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let now = crate::parity::now_ms(cx);
    let close = {
        let me = me.clone();
        move |window: &mut Window, cx: &mut App| close_review(&me, window, cx)
    };

    let section = |title: String| {
        div()
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .child(title)
    };
    let quiet = |text: &str| {
        div()
            .text_size(TEXT_SM)
            .line_height(px(17.))
            .text_color(t.text_tertiary)
            .child(text.to_owned())
    };

    // CONS-085: the header: its badge, name, owner and brain, and Edit brain.
    let header = div()
        .flex()
        .items_center()
        .gap(px(12.))
        .flex_none()
        .pt(px(18.))
        .px(px(22.))
        .pb(px(14.))
        .border_b(px(0.5))
        .border_color(t.separator)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(32.))
                .rounded_full()
                .border(px(1.5))
                .border_color(t.text_secondary)
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_secondary)
                .child(consultant_initials(&card.name)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(TEXT_LG)
                        .line_height(px(21.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .truncate()
                        .child(panel_title(&card)),
                )
                .child(
                    div()
                        .text_size(TEXT_SM)
                        .line_height(px(16.))
                        .text_color(t.text_tertiary)
                        .truncate()
                        .child(panel_subtitle(&card)),
                ),
        )
        .when(!canvas.read_only(), |d| {
            let me = me.clone();
            let id = card.id.clone();
            d.child(
                button("consultant-review-brain")
                    .ghost()
                    .label("Edit brain")
                    .on_click(move |_, window, cx| {
                        if let Some(c) = me.upgrade() {
                            c.update(cx, |c, cx| {
                                c.close_consultant_review(cx);
                                window.focus(&c.focus, cx);
                                c.edit_brain(&id, cx);
                            });
                        }
                    }),
            )
        });

    // CONS-085: To review, its lines in the order they came.
    let pending = card.review.len();
    let (order, correcting, busy, done, errors) = {
        let s = state.read(cx);
        (
            s.order.clone(),
            s.correcting
                .as_ref()
                .map(|c| (c.line.clone(), c.field.clone(), c.ticket)),
            s.busy.clone(),
            s.done.clone(),
            s.errors.clone(),
        )
    };
    let mut lines = div().flex().flex_col().gap(px(8.));
    let mut shown = 0;
    for line in &order {
        let said = done.get(&line.id);
        if said.is_none() && !card.review.iter().any(|l| l.id == line.id) {
            continue;
        }
        shown += 1;
        let ctx = LineCtx {
            me: me.clone(),
            state: state.clone(),
            card: card.id.clone(),
            read_only: canvas.read_only(),
        };
        let editing = correcting
            .as_ref()
            .filter(|(id, ..)| *id == line.id)
            .map(|(_, field, ticket)| (field.clone(), *ticket));
        lines = lines.child(render_line(
            line,
            &ctx,
            LineState {
                editing,
                busy: busy.contains(&line.id),
                done: said.cloned(),
                error: errors.get(&line.id).cloned(),
            },
            now,
            window,
            cx,
        ));
    }
    let to_review = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(section(if pending == 0 {
            "To review".to_owned()
        } else {
            format!("To review · {pending}")
        }))
        .when(shown == 0, |d| {
            d.child(quiet(
                "Nothing to review. The lessons and assumptions of settled consultations come here.",
            ))
        })
        .when(shown > 0, |d| d.child(lines));

    // CONS-090: this week's numbers.
    let tile = |(n, label): (usize, &'static str)| {
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .py(px(7.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(t.bg_sunken)
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_primary)
                    .child(n.to_string()),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .text_color(t.text_tertiary)
                    .truncate()
                    .child(label),
            )
    };
    let this_week = div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(section("This week".to_owned()))
        .child(div().flex().gap(px(6.)).children(week_tiles(&card.week).map(tile)));

    // CONS-091: its recent consultations.
    let recent_row = |consult: &LoggedConsult| {
        let (note, assumed) = recent_note(consult);
        div()
            .flex()
            .items_start()
            .gap(px(12.))
            .py(px(7.))
            .border_t(px(0.5))
            .border_color(t.separator)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(TEXT_MD)
                            .line_height(px(18.))
                            .text_color(t.text_primary)
                            .truncate()
                            .child(consult.asker.clone()),
                    )
                    .child(
                        div()
                            .text_size(TEXT_SM)
                            .line_height(px(16.))
                            .text_color(t.text_secondary)
                            .truncate()
                            .child(consult.question.clone()),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.))
                    .line_height(px(18.))
                    .when(assumed, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(if assumed { t.status_working } else { t.text_tertiary })
                    .child(note),
            )
    };
    let recent = div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(section("Recent".to_owned()))
        .when(card.recent.is_empty(), |d| d.child(quiet("No consultations yet.")))
        .when(!card.recent.is_empty(), |d| {
            d.child(div().flex().flex_col().children(card.recent.iter().map(recent_row)))
        });

    let viewport = window.viewport_size();
    let body = div()
        .id("consultant-review-body")
        .flex()
        .flex_col()
        .gap(px(18.))
        .flex_1()
        .min_h_0()
        .py(px(16.))
        .px(px(22.))
        .overflow_y_scroll()
        .child(to_review)
        .child(this_week)
        .child(recent);
    let content = div()
        .flex()
        .flex_col()
        .min_h_0()
        .max_h(px((f32::from(viewport.height) * 0.86).min(760.)))
        .on_key_down({
            let close = close.clone();
            let state = state.clone();
            move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    // Esc lets go of a correction first.
                    if state.read(cx).correcting.is_some() {
                        state.update(cx, |s, cx| {
                            s.correcting = None;
                            cx.notify();
                        });
                    } else {
                        close(window, cx);
                    }
                }
            }
        })
        .child(header)
        .child(body)
        .child(
            div()
                .flex()
                .items_center()
                .flex_none()
                .py(px(12.))
                .px(px(22.))
                .border_t(px(0.5))
                .border_color(t.separator)
                .child(div().flex_1())
                .child(button("consultant-review-done").label("Done").on_click({
                    let close = close.clone();
                    move |_, window, cx| close(window, cx)
                })),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    let width = px(WIDTH.min(f32::from(viewport.width) - 48.));
    Some(Modal::new(ElementId::Name("consultant-review-modal".into()), width, close).render(content, window, cx))
}

/// What a line's buttons need.
struct LineCtx {
    me: WeakEntity<BoardCanvas>,
    state: Entity<ReviewUi>,
    card: String,
    read_only: bool,
}

/// How a line stands.
struct LineState {
    /// Its correction's field and switch, while it's corrected.
    editing: Option<(Entity<InputState>, bool)>,
    busy: bool,
    done: Option<String>,
    error: Option<String>,
}

/// CONS-085: one line to review: what it is, its words, where it came from,
/// and its buttons, its correction, or what was done.
fn render_line(
    line: &ReviewLine,
    ctx: &LineCtx,
    at: LineState,
    now: f64,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = theme::tokens(cx);
    let (kind, kind_color) = match line.kind {
        ReviewKind::Lesson => ("Lesson", t.text_secondary),
        ReviewKind::Assumption => ("Assumption", t.status_working),
    };
    let reviewed = at.done.is_some();
    let key = |what: &str| SharedString::from(format!("consultant-review-{what}-{}", line.id));
    let mut item = div()
        .id(key("line"))
        .flex()
        .flex_col()
        .gap(px(2.))
        .py(px(9.))
        .px(px(12.))
        .rounded(px(10.))
        .bg(t.bg_sunken)
        .child(
            div()
                .text_size(px(11.))
                .line_height(px(15.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(kind_color)
                .child(kind),
        )
        .child(
            div()
                .text_size(TEXT_MD)
                .line_height(px(19.))
                .text_color(if reviewed { t.text_secondary } else { t.text_primary })
                .child(line.text.clone()),
        )
        .child(
            div()
                .text_size(px(11.))
                .line_height(px(15.))
                .text_color(t.text_tertiary)
                .child(from_line(line, now)),
        );

    if let Some(said) = at.done {
        // CONS-086…CONS-088: what was done, where the buttons were.
        item = item.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .mt(px(6.))
                .text_size(TEXT_SM)
                .line_height(px(17.))
                .text_color(t.text_secondary)
                .child(icon(Icon::Check, 13., 2.0, t.text_secondary))
                .child(said),
        );
        return item.into_any_element();
    }
    if ctx.read_only {
        return item.into_any_element();
    }

    if let Some((field, ticket)) = at.editing {
        // CONS-087: the line rewritten, and the ticket's switch.
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        let handle = field.read(cx).focus_handle(cx);
        crate::views::inputs::focus_once(key("focus"), &handle, window, cx);
        let toggle = {
            let state = ctx.state.clone();
            move |on: bool, _: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| {
                    if let Some(c) = s.correcting.as_mut() {
                        c.ticket = on;
                    }
                    cx.notify();
                });
            }
        };
        let send = {
            let (me, state, card, id) = (ctx.me.clone(), ctx.state.clone(), ctx.card.clone(), line.id.clone());
            move |_: &mut Window, cx: &mut App| correct(&me, &state, &card, &id, cx)
        };
        let cancel = {
            let state = ctx.state.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                state.update(cx, |s, cx| {
                    s.correcting = None;
                    cx.notify();
                });
            }
        };
        item = item.child(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .mt(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .w_full()
                        .h(px(32.))
                        .px(px(10.))
                        .border(px(0.5))
                        .border_color(if focused { t.accent } else { t.border_strong })
                        .rounded(px(8.))
                        .bg(t.bg_window)
                        .when(focused, |d| d.shadow(vec![shadow(0., 0., 0., 3., t.focus_ring)]))
                        .when(at.busy, |d| d.opacity(0.6))
                        .font_family(fonts::UI)
                        .text_size(TEXT_MD)
                        .text_color(t.text_primary)
                        .child(
                            Input::new(&field)
                                .appearance(false)
                                .disabled(at.busy)
                                .px(px(0.))
                                .py(px(0.))
                                .text_size(TEXT_MD),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(switch(key("ticket"), ticket).disabled(at.busy).on_change(toggle))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(TEXT_SM)
                                .line_height(px(17.))
                                .text_color(t.text_secondary)
                                .truncate()
                                .child(ticket_label(&line.asker)),
                        )
                        .child(
                            button(key("cancel"))
                                .ghost()
                                .label("Cancel")
                                .disabled(at.busy)
                                .on_click(cancel),
                        )
                        .child(
                            button(key("correct-it"))
                                .primary()
                                .label(if at.busy { "Correcting…" } else { "Correct it" })
                                .disabled(at.busy)
                                .on_click(move |_, window, cx| send(window, cx)),
                        ),
                ),
        );
    } else {
        // CONS-086…CONS-088: its three buttons.
        let [yes, fix, skip] = action_labels(line.kind);
        let review = |what: Review| {
            let (me, state, card, id) = (ctx.me.clone(), ctx.state.clone(), ctx.card.clone(), line.id.clone());
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| send(&me, &state, &card, &id, what.clone(), cx)
        };
        let start = {
            let (state, line) = (ctx.state.clone(), line.clone());
            let (me, card) = (ctx.me.clone(), ctx.card.clone());
            move |_: &gpui::ClickEvent, window: &mut Window, cx: &mut App| {
                start_correcting(&me, &state, &card, &line, window, cx);
            }
        };
        item = item.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .mt(px(8.))
                .child(
                    button(key("accept"))
                        .primary()
                        .label(yes)
                        .disabled(at.busy)
                        .on_click(review(Review::Accept)),
                )
                .child(button(key("fix")).label(fix).disabled(at.busy).on_click(start))
                .child(
                    button(key("skip"))
                        .ghost()
                        .label(skip)
                        .disabled(at.busy)
                        .on_click(review(Review::Skip)),
                ),
        );
    }
    if let Some(error) = at.error {
        item = item.child(
            div()
                .mt(px(6.))
                .text_size(TEXT_SM)
                .line_height(px(17.))
                .text_color(t.status_waiting)
                .child(error),
        );
    }
    item.into_any_element()
}

/// CONS-087: Correct (`Wrong…`): the line's field, holding its words to
/// rewrite, and a ticket made by default for an assumption, whose wrong
/// guess the asker went on with.
fn start_correcting(
    me: &WeakEntity<BoardCanvas>,
    state: &Entity<ReviewUi>,
    card: &str,
    line: &ReviewLine,
    window: &mut Window,
    cx: &mut App,
) {
    let field = new_input(&line.text, CORRECT_PLACEHOLDER, false, window, cx);
    let sub = {
        let (me, state, card, id) = (me.clone(), state.clone(), card.to_owned(), line.id.clone());
        window.subscribe(&field, cx, move |_, e: &InputEvent, _, cx| {
            if let InputEvent::PressEnter { .. } = e {
                correct(&me, &state, &card, &id, cx);
            }
        })
    };
    state.update(cx, |s, cx| {
        s.correcting = Some(Correcting {
            line: line.id.clone(),
            field,
            ticket: line.kind == ReviewKind::Assumption,
            _sub: sub,
        });
        s.errors.remove(&line.id);
        cx.notify();
    });
}

/// CONS-087: `Correct it` (or Return in the field).
fn correct(me: &WeakEntity<BoardCanvas>, state: &Entity<ReviewUi>, card: &str, id: &str, cx: &mut App) {
    let Some((text, ticket)) = state
        .read(cx)
        .correcting
        .as_ref()
        .filter(|c| c.line == id)
        .map(|c| (c.field.read(cx).value().to_string(), c.ticket))
    else {
        return;
    };
    send(me, state, card, id, Review::Correct { text, ticket }, cx);
}

/// Sends a review of line `id` to the core; once it's done, what it did
/// takes the buttons' place, and a failure is said under them.
fn send(me: &WeakEntity<BoardCanvas>, state: &Entity<ReviewUi>, card: &str, id: &str, review: Review, cx: &mut App) {
    let Some(canvas) = me.upgrade() else { return };
    if state.read(cx).busy.iter().any(|b| b == id) {
        return;
    }
    state.update(cx, |s, cx| {
        s.busy.push(id.to_owned());
        s.errors.remove(id);
        cx.notify();
    });
    let task = canvas.update(cx, |c, cx| c.review_consultant_line(card, id, review, cx));
    let (state, id) = (state.clone(), id.to_owned());
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            state.update(cx, |s, cx| {
                s.busy.retain(|b| *b != id);
                match result {
                    Ok(done) => {
                        s.done.insert(id.clone(), done_line(&done));
                        if s.correcting.as_ref().is_some_and(|c| c.line == id) {
                            s.correcting = None;
                        }
                    }
                    Err(err) => {
                        s.errors.insert(id.clone(), err);
                    }
                }
                cx.notify();
            });
        });
    })
    .detach();
}

/// Esc, `Done` or the backdrop: the review goes, and the board has the
/// keyboard again.
fn close_review(me: &WeakEntity<BoardCanvas>, window: &mut Window, cx: &mut App) {
    if let Some(c) = me.upgrade() {
        c.update(cx, |c, cx| {
            c.close_consultant_review(cx);
            window.focus(&c.focus, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::BoardTicket;

    fn line(kind: ReviewKind, text: &str) -> ReviewLine {
        ReviewLine {
            id: "l1".into(),
            kind,
            text: text.into(),
            consult: "s/t".into(),
            session: "s".into(),
            asker: "T-61 Settings sheet".into(),
            at: 1_000.0,
        }
    }

    #[test]
    fn cons_086_088_the_buttons_and_what_they_did() {
        assert_eq!(action_labels(ReviewKind::Lesson), ["Accept", "Correct", "Skip"]);
        assert_eq!(action_labels(ReviewKind::Assumption), ["Right", "Wrong…", "Skip"]);
        let guess = line(ReviewKind::Assumption, "Captions at 11px.");
        let done = |wrote: Option<&str>, ticket: Option<BoardTicket>| ReviewDone {
            line: guess.clone(),
            wrote: wrote.map(str::to_owned),
            ticket,
        };
        assert_eq!(
            done_line(&done(Some("Captions at 11px."), None)),
            "Added to lessons.md. Every consultation from now on reads it."
        );
        assert_eq!(
            done_line(&done(Some("Captions are 12px."), None)),
            "Corrected in lessons.md. Every consultation from now on reads it."
        );
        let ticket: BoardTicket = serde_json::from_value(serde_json::json!({
            "id": "t", "number": 90, "title": "Fix", "brief": "b", "rail": "", "status": "waiting",
            "since": 1.0, "createdAt": 1.0, "source": { "kind": "you" }
        }))
        .unwrap();
        assert_eq!(
            done_line(&done(Some("Captions are 12px."), Some(ticket))),
            "Corrected in lessons.md, and T-90 is on the board to fix what followed."
        );
        assert_eq!(done_line(&done(None, None)), "Skipped. Nothing was written.");
        assert_eq!(
            ticket_label("T-61 Settings sheet"),
            "Make a ticket to fix what T-61 Settings sheet did after it"
        );
    }

    #[test]
    fn cons_082_085_where_a_line_came_from_and_whose_panel_it_is() {
        let guess = line(ReviewKind::Assumption, "x");
        assert_eq!(
            from_line(&guess, 1_000.0 + 5.0 * 60_000.0),
            "From T-61 Settings sheet · 5m ago"
        );
        let card: ConsultantCard = serde_json::from_value(serde_json::json!({
            "id": "c", "name": "ux", "x": 0.0, "y": 0.0, "owner": "Saleem",
            "brain": "/data/consultants/p1/ux/brain.md"
        }))
        .unwrap();
        assert_eq!(panel_title(&card), "UX consultant");
        assert_eq!(panel_subtitle(&card), "Owner: Saleem · ux/brain.md");
        assert_eq!(
            week_tiles(&ConsultWeek {
                consultations: 14,
                from_written: 11,
                assumptions: 3,
                lessons: 5
            })
            .map(|(n, _)| n),
            [14, 11, 3, 5]
        );
    }
}
