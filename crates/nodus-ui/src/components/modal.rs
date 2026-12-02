//! A centred panel over a dimmed, blurred backdrop (`Modal.tsx`,
//! `Modal.css`; UI-153…UI-157). Content and sizing come from the caller.
//! Escape is the owner's: it handles the key where 0.9.4's listener did.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, Styled, Window,
    anchored, deferred, div, point, px,
};

use crate::components::frosted::frosted;
use crate::components::tween::enter;
use crate::theme::tokens::*;
use crate::theme::{self, motion};

pub type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// A modal's panel and how it closes.
pub struct Modal {
    pub id: ElementId,
    /// The panel's width (it's never wider than the window less 48px).
    pub width: Pixels,
    /// Pressing the backdrop closes it (UI-156).
    pub close_on_backdrop: bool,
    pub on_close: OnClose,
    /// Drawn above the numbered rail? No: modals are z 500.
    pub z: usize,
    /// How far it has faded away, 0…1, while something is dragged out of
    /// it (DOC-072): faded, it lets the pointer through to what's under it.
    pub away: f32,
}

impl Modal {
    pub fn new(id: impl Into<ElementId>, width: Pixels, on_close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self {
            id: id.into(),
            width,
            close_on_backdrop: true,
            on_close: Rc::new(on_close),
            z: 500,
            away: 0.0,
        }
    }

    /// Faded `away` (0…1) while something is dragged out of it, letting the
    /// pointer through to what's under it.
    pub fn away(mut self, away: f32) -> Self {
        self.away = away.clamp(0.0, 1.0);
        self
    }

    /// The backdrop and its panel holding `content`, over the whole window.
    pub fn render(self, content: impl IntoElement, window: &mut Window, cx: &mut App) -> AnyElement {
        let t = theme::tokens(cx);
        let viewport = window.viewport_size();
        // UI-154: both fade in over 220ms, the panel rising 8px.
        let progress = enter(window, cx, (self.id.clone(), "enter"), DUR_MED, motion::ease_out);
        let on_close = self.on_close.clone();
        let close_on_backdrop = self.close_on_backdrop;
        let shown = 1.0 - self.away;
        let solid = self.away <= 0.0;
        let backdrop = div()
            .id(self.id.clone())
            .when(solid, InteractiveElement::occlude)
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .items_center()
            .justify_center()
            .map(|d| frosted(d, t.modal_backdrop, 3. * shown, 1.))
            .group_opacity(progress * shown)
            // UI-156: a press on the backdrop itself, not inside the panel.
            .when(solid, |d| {
                d.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if close_on_backdrop {
                        on_close(window, cx);
                    }
                })
            })
            .child(
                div()
                    .id((self.id.clone(), "panel"))
                    .relative()
                    .translate(px(0.), px(8. * (1. - progress)))
                    .scale(0.985 + 0.015 * progress)
                    .group_opacity(progress)
                    .flex()
                    .flex_col()
                    .w(self.width)
                    .max_w(viewport.width - px(48.))
                    .max_h(viewport.height - px(48.))
                    .rounded(RADIUS_XL)
                    .bg(t.bg_elevated)
                    .shadow(t.modal())
                    .overflow_hidden()
                    // A press inside never reaches the backdrop under it. The
                    // panel blocks the pointer rather than stopping the press,
                    // which the window's text selection needs to see (CHAT-009).
                    .when(solid, InteractiveElement::occlude)
                    .when(true, |d| d.child(content)),
            );
        deferred(anchored().position(point(px(0.), px(0.))).child(backdrop))
            .with_priority(self.z)
            .into_any_element()
    }
}
