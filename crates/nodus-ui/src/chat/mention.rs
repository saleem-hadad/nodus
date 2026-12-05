//! The composer's `@` mentions (CHAT-056…CHAT-062): the picker over the
//! composer, in its look, and the context each mentioned rail sends with the
//! message. The picker's keys, rows and chips are shared with the board's
//! prompt bar (`components::mention`); what's offered and what it tells
//! Claude come from `nodus_board::mention`.

use gpui::component::input::TextareaState;
use gpui::{
    AnyElement, App, Context, CursorStyle, Entity, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    Window, div, px,
};
use nodus_board::mention::{self, Composed, Mention};
use nodus_domain::BoardSnapshot;

use super::look;
use super::view::ChatView;
use crate::components::mention::{MentionMenu, Mentions, content, token};
use crate::components::tween::enter;
use crate::theme::motion;
use crate::theme::tokens::{DUR_FAST, Tokens};

impl Mentions for ChatView {
    fn mention_field(&self) -> Option<&Entity<TextareaState>> {
        Some(&self.composer)
    }

    fn mention_menu(&mut self) -> &mut MentionMenu {
        &mut self.mention
    }

    /// The open board, when it's this session's project's.
    fn mention_board<'a>(&'a self, cx: &'a App) -> Option<&'a BoardSnapshot> {
        self.state
            .read(cx)
            .board
            .as_ref()
            .filter(|b| b.project.id == self.project_id)
    }
}

impl ChatView {
    /// CHAT-061: whether the board has something to mention.
    pub(crate) fn can_mention(&self, cx: &App) -> bool {
        self.mention_board(cx)
            .is_some_and(|b| !mention::mentionables(b).is_empty())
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
        let list = self.mention_list(&items, t, self.scale, cx);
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
            .child(list);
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
