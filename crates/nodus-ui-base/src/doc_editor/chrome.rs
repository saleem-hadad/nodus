//! The doc's chrome that the card on the board and the doc pane in the
//! session window share (spec 24): the open doc's title bar buttons and
//! their tooltips, the role chip, and what its Claude is doing.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, StyledText, Window, div,
};
use nodus_domain::SessionStatus;

use crate::components::tooltip::native_tooltip;
use crate::theme::{self, tokens::Tokens};
use crate::units::fu;

/// DOC-032: the open doc's title bar.
pub const TITLE_BAR_H: f32 = 40.0;
/// DOC-032: its buttons.
pub const BUTTON: f32 = 26.0;
/// DOC-032: the buttons' tooltips.
pub const SHOW_MARKDOWN: &str = "Show the markdown";
pub const ITS_CLAUDE: &str = "Its Claude";
pub const OPEN_IN_WINDOW: &str = "Open in the session window";
pub const COLLAPSE: &str = "Collapse (Esc)";

/// DOC-022: what its Claude is doing that the status line says first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeNow {
    /// `Claude is writing…`, the sparkle twinkling.
    Writing,
    /// `Claude needs you`, in `status_waiting`.
    NeedsYou,
}

impl ClaudeNow {
    pub const WRITING: &str = "Claude is writing…";
    pub const NEEDS_YOU: &str = "Claude needs you";

    /// DOC-022: from its Claude's status, while it runs.
    pub fn of(status: SessionStatus, live: bool) -> Option<Self> {
        match status {
            SessionStatus::Working if live => Some(Self::Writing),
            SessionStatus::Waiting if live => Some(Self::NeedsYou),
            _ => None,
        }
    }

    /// DOC-022, MOTION-034: the words, at `size`; writing, the sparkle
    /// twinkles beside them and the light passes through them.
    pub fn render(self, key: &str, size: f32, scale: f32, t: &Tokens, window: &mut Window, cx: &mut App) -> AnyElement {
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(fu(4.))
            .min_w_0()
            .text_size(fu(size))
            .line_height(fu(size + 3.));
        match self {
            Self::NeedsYou => row
                .text_color(t.status_waiting)
                .child(div().truncate().child(Self::NEEDS_YOU))
                .into_any_element(),
            Self::Writing => {
                let moving = !crate::parity::frozen(cx) && !cx.reduce_motion();
                let (sweep, tw) = if moving {
                    let key = |part: &str| ElementId::Name(format!("doc-writing-{part}-{key}").into());
                    let ms = |ms: f64| std::time::Duration::from_millis(ms as u64);
                    let sweep = crate::components::ambient::cycle(window, cx, key("sweep"), ms(theme::ai::SWEEP_MS));
                    let twinkle =
                        crate::components::ambient::cycle(window, cx, key("twinkle"), ms(theme::ai::TWINKLE_MS));
                    (Some(f64::from(sweep)), theme::ai::twinkle(f64::from(twinkle)))
                } else {
                    (None, 0.0)
                };
                let words = match sweep {
                    Some(phase) => StyledText::new(Self::WRITING)
                        .with_highlights(theme::ai::sweep_highlights(Self::WRITING, phase, t.text_secondary))
                        .into_any_element(),
                    None => Self::WRITING.into_any_element(),
                };
                row.text_color(t.text_secondary)
                    .child(theme::ai::sparkle(size * scale, 2.0, theme::ai::SPARKLE, tw))
                    .child(div().truncate().child(words))
                    .into_any_element()
            }
        }
    }
}

/// DOC-021: the role chip, on the card and in the open doc's title bar.
pub fn role_chip(role: &str, t: &Tokens) -> gpui::Div {
    div()
        .flex_none()
        .px(fu(6.))
        .py(fu(1.))
        .rounded(fu(8.))
        .bg(t.bg_hover)
        .text_size(fu(10.))
        .line_height(fu(13.))
        .text_color(t.text_secondary)
        .child(SharedString::from(role.to_owned()))
}

/// A 26-unit title-bar button (DOC-032): `text_secondary`; hovered,
/// `bg_hover` and `text_primary`; on, `bg_selected`. A press on it never
/// drags the doc or reaches the board.
pub fn bar_button(
    id: ElementId,
    tooltip: &'static str,
    on: bool,
    t: &Tokens,
    content: impl Fn(gpui::Rgba) -> AnyElement,
    press: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(fu(BUTTON))
        .rounded(fu(6.))
        .text_color(t.text_secondary)
        .when(on, |d| d.bg(t.bg_selected).text_color(t.text_primary))
        .hover(|d| d.bg(t.bg_hover).text_color(t.text_primary))
        .tooltip(native_tooltip(tooltip.into()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            press(window, cx);
        })
        .child(content(if on { t.text_primary } else { t.text_secondary }))
}

/// DOC-032: `M↓`, 12 and medium.
pub fn markdown_mark(color: gpui::Rgba) -> AnyElement {
    div()
        .text_size(fu(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child("M↓")
        .into_any_element()
}
