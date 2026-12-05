//! The composer's `@` mentions (CHAT-056…CHAT-062): the composer's side of
//! the shared picker (`crate::mention`), over the session's own board, and
//! the context each mentioned rail sends with the message. What's offered
//! and what it tells Claude come from `nodus_board::mention`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, CursorStyle, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled, Window,
    div, px,
};
use nodus_board::mention::{self, Composed, Mention, Mentionable};
use nodus_domain::BoardSnapshot;

use super::look;
use super::view::ChatView;
use crate::components::tween::enter;
use crate::mention::{OnHover, OnPick, composed, content, token};
use crate::theme::motion;
use crate::theme::tokens::{DUR_FAST, Tokens};

impl ChatView {
    /// The open board, when it's this session's project's.
    fn mention_board<'a>(&self, cx: &'a App) -> Option<&'a BoardSnapshot> {
        self.state
            .read(cx)
            .board
            .as_ref()
            .filter(|b| b.project.id == self.project_id)
    }

    /// CHAT-056: what the board offers to mention.
    fn mentionables(&self, cx: &App) -> Vec<Mentionable> {
        self.mention_board(cx).map(mention::mentionables).unwrap_or_default()
    }

    /// CHAT-061: whether the board has something to mention.
    pub(crate) fn can_mention(&self, cx: &App) -> bool {
        !self.mentionables(cx).is_empty()
    }

    /// The composer's words and the mentions in them.
    pub(crate) fn composed(&self, cx: &App) -> Composed {
        composed(&self.composer.read(cx).content())
    }

    /// CHAT-056: what the picker offers now, best first; none while it's
    /// closed.
    pub(crate) fn mention_items(&self, window: &Window, cx: &App) -> Vec<Mentionable> {
        self.mention.items(&self.composer, &self.mentionables(cx), window, cx)
    }

    /// CHAT-056: the words changed: the picker opens again at its top,
    /// unless Esc closed it for the `@` still typed after.
    pub(crate) fn mention_changed(&mut self, window: &Window, cx: &App) {
        self.mention.changed(&self.composer, window, cx);
    }

    /// CHAT-058: ↓ or ↑ moves the highlight. True when the picker took the key.
    pub(crate) fn mention_move(&mut self, down: bool, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let all = self.mentionables(cx);
        let took = self.mention.step(down, &self.composer, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// CHAT-058: Return, Tab or a click on a row picks the highlighted (or
    /// that) row, as one chip. True when the picker took it.
    pub(crate) fn mention_pick(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let all = self.mentionables(cx);
        let took = self.mention.pick(row, &self.composer, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// CHAT-058: Esc closes the picker for this `@`, which stays as typed
    /// (and doesn't stop Claude). True when the picker was open.
    pub(crate) fn mention_dismiss(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let all = self.mentionables(cx);
        let took = self.mention.dismiss(&self.composer, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// CHAT-059: the message that goes for the composer's words: what each
    /// mentioned rail tells Claude, then the words as typed.
    pub(crate) fn mention_message(&self, text: &str, mentions: &[Mention], cx: &App) -> String {
        mention::message(self.mention_board(cx), text, mentions)
    }

    /// CHAT-062: words given back to the composer, their mentions chips
    /// again: in place of what's there (`replace`), or at the caret.
    pub(crate) fn put_composed(
        &mut self,
        composed: &Composed,
        replace: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.composer.update(cx, |s, cx| {
            if replace {
                s.set_value(content(composed), window, cx);
                let end = composed.text.len();
                s.set_selected_range(end..end, cx);
                return;
            }
            // Where `insert` puts it.
            let start = s.cursor();
            let lead = if s.value().trim().is_empty() { "" } else { " " };
            s.insert(format!("{lead}{}", composed.text), window, cx);
            let end = s.selected_range().end;
            let at = start + lead.len();
            for (range, m) in composed.mentions.iter().rev() {
                let _ = s.replace_range_with_token(range.start + at..range.end + at, token(m), window, cx);
            }
            s.set_selected_range(end..end, cx);
        });
    }

    /// CHAT-057: the picker, its bottom 8px over the composer's top, as wide
    /// as the composer, in the `/` menu's look; it rises in over 120ms.
    pub(crate) fn render_mention_menu(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let items = self.mention_items(window, cx);
        if items.is_empty() {
            return None;
        }
        let id = cx.entity_id();
        let rise = enter(window, cx, ("chat-mention", id), DUR_FAST, motion::ease_out);
        let (hover_me, pick_me) = (cx.entity().downgrade(), cx.entity().downgrade());
        let on_hover: OnHover = Rc::new(move |i, at, cx| {
            let _ = hover_me.update(cx, |this, cx| {
                if this.mention.hover(i, at) {
                    cx.notify();
                }
            });
        });
        let on_pick: OnPick = Rc::new(move |i, window, cx| {
            let _ = pick_me.update(cx, |this, cx| this.mention_pick(Some(i), window, cx));
        });
        let card = div()
            .id("chat-mention")
            .occlude()
            .cursor(CursorStyle::Arrow)
            .rounded(self.px(14.))
            .border_1()
            .border_color(t.border)
            .bg(look::field_bg(t))
            .shadow(t.lg())
            .opacity(rise)
            .translate(px(0.), self.px(6. * (1. - rise)))
            // Keeps the keyboard in the composer.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .child(self.mention.rows(&items, t, self.scale, &on_hover, &on_pick));
        Some(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_full()
                .pb(self.px(8.))
                .child(card)
                .into_any_element(),
        )
    }
}
