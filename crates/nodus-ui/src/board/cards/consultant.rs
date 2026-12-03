//! A consultant's card on the board (spec 25, CONS-055…CONS-059): built as
//! a session card is, with a round badge of its initials before its name,
//! whose it is, what to ask it about, and a status line counting the
//! sessions consulting it now, with `Ask UX…` at its foot.

use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use nodus_domain::{SessionStatus, consultant_initials, consulting_line, to_review_line};

use super::session_card::{Surface, apply};
use super::status_dot::status_dot;
use super::{BoardEnv, Shade, Shadow, anim};
use crate::board::nodes::ConsultantNode;
use crate::components::tooltip::native_tooltip;
use crate::components::tween::transition;
use crate::theme::{self, motion};

/// CONS-055: the card's corner radius, as a session card's.
const RADIUS: f32 = 14.0;

/// CONS-057: the status line's tooltip: who's consulting it now.
pub fn consulting_tip(title: &str, sessions: &[String]) -> String {
    match sessions {
        [] => format!("No session is consulting {title} now"),
        [one] => format!("{one} is consulting {title}"),
        many => format!("Consulting {title}: {}", many.join(", ")),
    }
}

/// CONS-084: `2 to review`'s tooltip: what's to review.
pub fn review_tip(title: &str, lines: &[nodus_domain::ReviewLine]) -> String {
    let lessons = lines
        .iter()
        .filter(|l| l.kind == nodus_domain::ReviewKind::Lesson)
        .count();
    let assumptions = lines.len() - lessons;
    let count = |n: usize, one: &str, many: &str| match n {
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let what = match (lessons, assumptions) {
        (0, a) => count(a, "assumption", "assumptions"),
        (l, 0) => count(l, "lesson", "lessons"),
        (l, a) => format!(
            "{} and {}",
            count(l, "lesson", "lessons"),
            count(a, "assumption", "assumptions")
        ),
    };
    format!("{what} from {title}’s consultations, for you to review")
}

/// CONS-055: the line under its name: whose it is, else what to ask it.
pub fn owner_line(owner: Option<&str>) -> String {
    match owner {
        Some(owner) => format!("Owner: {owner}"),
        None => "No owner named in its brain".to_owned(),
    }
}

/// A consultant's card.
pub fn render(env: &Rc<BoardEnv>, node: &ConsultantNode<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let z = env.z();
    let t = theme::tokens(cx);
    let c = node.consultant;
    let id = c.id.clone();
    let title = c.title();
    let count = node.consulting.len();
    let hover = window.use_keyed_state(anim::key(&id, "hover"), cx, |_, _| false);
    let hovered = *hover.read(cx);
    // CARD-002…CARD-006's surface: a ring while selected or dragged.
    let md = &t.shadow_md;
    let shadow = if node.node.dragging {
        Shadow::with(&[Shade::ring(2.0, t.accent)], &t.shadow_lg)
    } else if node.node.selected {
        Shadow::with(&[Shade::ring(2.0, t.accent)], md)
    } else if hovered {
        Shadow::with(&[], md)
    } else {
        Shadow::with(&[], &t.shadow_sm)
    };
    let shadow = transition(
        window,
        cx,
        anim::key(&id, "shadow"),
        shadow,
        Duration::from_millis(220),
        motion::ease_out,
    )
    .ring_at_once(&shadow);
    let surface = Surface {
        shadow,
        ty: 0.0,
        scale: if node.node.dragging { 1.015 } else { 1.0 },
        bright: 1.0,
        opacity: 1.0,
        content: 1.0,
    };

    // CONS-055: the badge, its initials in a ring.
    let badge = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(z.px(30.))
        .rounded_full()
        .border(z.px(1.5))
        .border_color(t.text_secondary)
        .text_size(z.px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_secondary)
        .child(consultant_initials(&c.name));
    // CONS-084: what's to review, in orange, opening the review.
    let to_review = (!c.review.is_empty()).then(|| {
        let on = window.use_keyed_state(anim::key(&id, "review-hover"), cx, |_, _| false);
        let hot = *on.read(cx);
        let actions = env.actions.clone();
        let review_id = id.clone();
        div()
            .id(anim::key(&id, "to-review"))
            .flex_none()
            .self_start()
            .mt(z.px(1.))
            .px(z.px(6.))
            .rounded(z.px(5.))
            .when(hot, |d| d.bg(t.bg_hover))
            .text_size(z.px(12.))
            .line_height(z.px(18.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.status_working)
            .cursor_pointer()
            .on_hover(move |h, window, cx| {
                on.update(cx, |s, _| *s = *h);
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| actions.review_consultant(&review_id, cx))
            .tooltip(native_tooltip(review_tip(&title, &c.review).into()))
            .child(to_review_line(c.review.len()))
    });
    let heading = div()
        .flex()
        .items_center()
        .gap(z.px(10.))
        .child(badge)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(z.px(15.))
                        .line_height(z.px(19.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .truncate()
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_size(z.px(12.))
                        .line_height(z.px(16.))
                        .text_color(t.text_secondary)
                        .truncate()
                        .child(owner_line(c.owner.as_deref())),
                ),
        )
        .children(to_review);
    // CONS-055: what to ask it about, as its brain says.
    let topics = div()
        .text_size(z.px(12.))
        .line_height(z.px(16.))
        .text_color(t.text_tertiary)
        .truncate()
        .child(format!(
            "Ask me about: {}",
            c.topics.clone().unwrap_or_else(|| title.clone())
        ));

    // CONS-057: the status line: a working dot while any session consults
    // it, a resting one while none does.
    let dot = if count > 0 {
        status_dot(anim::key(&id, "dot"), SessionStatus::Working, true, z, window, cx).into_any_element()
    } else {
        div()
            .flex_none()
            .size(z.px(7.))
            .rounded_full()
            .bg(t.border_strong)
            .into_any_element()
    };
    let names: Vec<String> = node.consulting.iter().map(|(name, _)| name.clone()).collect();
    let actions = env.actions.clone();
    let status = div()
        .id(anim::key(&id, "consulting"))
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(z.px(7.))
        .tooltip(native_tooltip(consulting_tip(&title, &names).into()))
        .when(count > 0, |d| {
            let id = id.clone();
            d.cursor_pointer().on_mouse_down(MouseButton::Left, move |_, _, cx| {
                cx.stop_propagation();
                actions.show_consulting(&id, cx);
            })
        })
        .child(dot)
        .child(
            div()
                .text_size(z.px(12.))
                .line_height(z.px(16.))
                .text_color(if count > 0 { t.text_primary } else { t.text_tertiary })
                .truncate()
                .child(consulting_line(count)),
        );

    // CONS-070: Ask on the card.
    let ask = (!node.read_only).then(|| {
        let on = window.use_keyed_state(anim::key(&id, "ask-hover"), cx, |_, _| false);
        let hot = *on.read(cx);
        let actions = env.actions.clone();
        let ask_id = id.clone();
        div()
            .id(anim::key(&id, "ask"))
            .flex()
            .flex_none()
            .items_center()
            .h(z.px(22.))
            .px(z.px(9.))
            .rounded(z.px(6.))
            .border(z.px(0.5))
            .border_color(t.border_strong)
            .bg(if hot { t.bg_hover } else { t.bg_elevated })
            .text_size(z.px(12.))
            .line_height(z.px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text_primary)
            .on_hover(move |h, window, cx| {
                on.update(cx, |s, _| *s = *h);
                window.refresh();
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| actions.ask_consultant(&ask_id, cx))
            .tooltip(native_tooltip(
                format!("A chat with a fresh copy of {title}, for you to ask it yourself").into(),
            ))
            .child(format!("Ask {title}…"))
    });
    let foot = div()
        .flex()
        .items_center()
        .gap(z.px(10.))
        .mt_auto()
        .pt(z.px(9.))
        .border_t(z.px(0.5))
        .border_color(t.separator)
        .child(status)
        .children(ask);

    let hs = hover.clone();
    let body = div()
        .id(anim::key(&id, "consultant"))
        .absolute()
        .left_0()
        .top_0()
        .w(z.px(nodus_domain::BoardConsultant::W as f32))
        .h(z.px(nodus_domain::BoardConsultant::H as f32))
        .flex()
        .flex_col()
        .gap(z.px(8.))
        .pt(z.px(14.))
        .px(z.px(16.))
        .pb(z.px(11.))
        .rounded(z.px(RADIUS))
        .bg(t.bg_elevated)
        .shadow(surface.shadow.soft(z))
        .children(surface.shadow.rings(RADIUS, z))
        .on_hover(move |h, window, cx| {
            hs.update(cx, |v, _| *v = *h);
            window.refresh();
        })
        .child(heading)
        .child(topics)
        .child(foot);
    apply(body, &surface, z, None).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cons_057_the_status_line_says_who_consults_it() {
        assert_eq!(consulting_tip("UX", &[]), "No session is consulting UX now");
        assert_eq!(
            consulting_tip("UX", &["Settings sheet".into()]),
            "Settings sheet is consulting UX"
        );
        assert_eq!(
            consulting_tip("UX", &["Settings sheet".into(), "Docs search".into()]),
            "Consulting UX: Settings sheet, Docs search"
        );
        assert_eq!(owner_line(Some("Saleem")), "Owner: Saleem");
        assert_eq!(owner_line(None), "No owner named in its brain");
    }

    #[test]
    fn cons_084_to_review_says_what_it_holds() {
        use nodus_domain::{ReviewKind, ReviewLine};
        let line = |kind| ReviewLine {
            id: "l".into(),
            kind,
            text: "x".into(),
            consult: "s/t".into(),
            session: "s".into(),
            asker: "A".into(),
            at: 1.0,
        };
        assert_eq!(
            review_tip("UX", &[line(ReviewKind::Lesson), line(ReviewKind::Assumption)]),
            "1 lesson and 1 assumption from UX’s consultations, for you to review"
        );
        assert_eq!(
            review_tip("UX", &[line(ReviewKind::Assumption), line(ReviewKind::Assumption)]),
            "2 assumptions from UX’s consultations, for you to review"
        );
        assert_eq!(
            review_tip("UX", &[line(ReviewKind::Lesson)]),
            "1 lesson from UX’s consultations, for you to review"
        );
    }
}
