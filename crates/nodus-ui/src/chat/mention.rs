//! The composer's `@` mentions (CHAT-056…CHAT-062): the picker of the
//! board's rails that `@` opens, the chip a picked one becomes in the field,
//! and the context each mentioned rail sends with the message. What's
//! offered and what it tells Claude come from `nodus_board::mention`.

use std::ops::Range;

use gpui::component::input::{InlineToken, InlineTokenContext, InlineTokenSpan, InputContent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, CursorStyle, EntityInputHandler as _, FontWeight, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, px, relative,
};
use nodus_board::mention::{self, Composed, Mention, Mentionable, Pick, Picker, Typed};
use nodus_domain::BoardSnapshot;

use super::look;
use super::view::ChatView;
use crate::components::icon::{Icon, icon};
use crate::components::tween::enter;
use crate::theme::motion;
use crate::theme::tokens::{DUR_FAST, Tokens};

/// The rows the picker shows before it scrolls, and each row's height, as
/// the `/` menu's (CHAT-046).
const ROWS: f32 = 8.;
const ROW_H: f32 = 30.;
/// The picker's inset round its rows.
const PAD: f32 = 5.;

/// The picker's state, per chat.
#[derive(Default)]
pub(crate) struct MentionMenu {
    picker: Picker,
    /// The pointer as it last moved over a row, so rows scrolling under a
    /// still pointer don't take the highlight from the keys.
    pointer: Option<Point<Pixels>>,
    scroll: ScrollHandle,
}

/// The field's token for a mention: one unit, drawn as a chip (CHAT-058).
fn token(m: &Mention) -> InlineToken {
    InlineToken::new(m.token_id(), m.text())
}

/// The words with their mentions as the field's tokens; a mention whose
/// words aren't where it says is left as words.
pub(crate) fn content(composed: &Composed) -> InputContent {
    let mut content = InputContent::new(composed.text.clone());
    for (range, m) in &composed.mentions {
        if let Ok(with) = content.clone().with_token(range.clone(), token(m)) {
            content = with;
        }
    }
    content
}

/// The field's words and the mentions in them, from its content.
pub(crate) fn composed(content: &InputContent) -> Composed {
    Composed {
        text: content.text().to_string(),
        mentions: content
            .tokens()
            .iter()
            .filter_map(|span| {
                let m = Mention::from_token(span.token().id(), span.token().text())?;
                Some((span.range(), m))
            })
            .collect(),
    }
}

/// CHAT-058: a mention's chip: `@<name>` in the accent on a wash of it,
/// stronger while it's selected, at the chat's zoom.
pub(crate) fn chip(
    t: &Tokens,
    scale: f32,
) -> impl Fn(&InlineTokenContext, &mut Window, &mut App) -> AnyElement + use<> {
    let (accent, dark) = (t.accent, t.dark);
    move |token, _, _| {
        let wash = match (token.is_selected(), dark) {
            (true, true) => 0.42,
            (true, false) => 0.26,
            (false, true) => 0.22,
            (false, false) => 0.12,
        };
        div()
            .h(token.line_height())
            .flex()
            .items_center()
            .child(
                div()
                    .px(px(4. * scale))
                    .rounded(px(5. * scale))
                    .bg(gpui::Rgba { a: wash, ..accent })
                    .text_color(accent)
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(token.token().label().clone()),
            )
            .into_any_element()
    }
}

impl ChatView {
    /// The open board, when it's this session's project's.
    fn mention_board<'a>(&self, cx: &'a App) -> Option<&'a BoardSnapshot> {
        self.state
            .read(cx)
            .board
            .as_ref()
            .filter(|b| b.project.id == self.project_id)
    }

    /// CHAT-061: whether the board has something to mention.
    pub(crate) fn can_mention(&self, cx: &App) -> bool {
        self.mention_board(cx)
            .is_some_and(|b| !mention::mentionables(b).is_empty())
    }

    /// The composer's words and the mentions in them.
    pub(crate) fn composed(&self, cx: &App) -> Composed {
        composed(&self.composer.read(cx).content())
    }

    /// CHAT-056: the `@` the caret is typing after, while the composer has
    /// the keyboard and nothing is selected.
    fn mention_typed(&self, window: &Window, cx: &App) -> Option<Typed> {
        if !self.composer_handle(cx).is_focused(window) {
            return None;
        }
        let state = self.composer.read(cx);
        let selected = state.selected_range();
        if !selected.is_empty() {
            return None;
        }
        let chips: Vec<Range<usize>> = state.tokens().iter().map(InlineTokenSpan::range).collect();
        mention::typed(&state.value(), selected.end, &chips)
    }

    /// CHAT-056: what the picker offers now, best first; none while it's
    /// closed.
    pub(crate) fn mention_items(&self, window: &Window, cx: &App) -> Vec<Mentionable> {
        let Some(typed) = self.mention_typed(window, cx) else {
            return Vec::new();
        };
        if !self.mention.picker.open_for(&typed) {
            return Vec::new();
        }
        let Some(board) = self.mention_board(cx) else {
            return Vec::new();
        };
        let all = mention::mentionables(board);
        mention::matching(&all, &typed.query).into_iter().cloned().collect()
    }

    /// The picker's rows while the keys are its: none while an input method
    /// composes (CHAT-058).
    fn mention_keyed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<Mentionable> {
        let composing = self
            .composer
            .update(cx, |s, cx| s.marked_text_range(window, cx))
            .is_some();
        if composing {
            return Vec::new();
        }
        self.mention_items(window, cx)
    }

    /// CHAT-056: the words changed: the picker opens again at its top,
    /// unless Esc closed it for the `@` still typed after.
    pub(crate) fn mention_changed(&mut self, window: &Window, cx: &App) {
        let typed = self.mention_typed(window, cx);
        self.mention.picker.changed(typed.as_ref());
        self.mention.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// CHAT-058: ↓ or ↑ moves the highlight. True when the picker took the key.
    pub(crate) fn mention_move(&mut self, down: bool, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let rows = self.mention_keyed(window, cx).len();
        if rows == 0 {
            return false;
        }
        self.mention.picker.step(down, rows);
        self.mention.scroll.scroll_to_item(self.mention.picker.active);
        cx.notify();
        true
    }

    /// CHAT-058: Return, Tab or a click on a row puts the highlighted (or
    /// that) row's `@<name>` where the `@` and what followed it were, as one
    /// chip, then a space. True when the picker took it.
    pub(crate) fn mention_pick(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let items = self.mention_keyed(window, cx);
        let row = row.unwrap_or(self.mention.picker.active);
        let Some(item) = items.get(row.min(items.len().saturating_sub(1))) else {
            return false;
        };
        let Some(typed) = self.mention_typed(window, cx) else {
            return false;
        };
        self.composer.update(cx, |s, cx| {
            let text = s.value();
            let caret = s.selected_range().end;
            let pick = Pick::new(&text, caret, &typed, item);
            let (_, chip, after) = pick.apply(&text);
            if s.replace_range_with_token(pick.range.clone(), token(&pick.mention), window, cx)
                .is_err()
            {
                // A name the field can't hold as a chip goes in as words.
                s.set_selected_range(pick.range.clone(), cx);
                s.replace(pick.mention.text(), window, cx);
            }
            s.set_selected_range(chip.end..chip.end, cx);
            if pick.space {
                s.insert(" ", window, cx);
            } else {
                s.set_selected_range(after..after, cx);
            }
        });
        self.mention.picker.active = 0;
        cx.notify();
        true
    }

    /// CHAT-058: Esc closes the picker for this `@`, which stays as typed
    /// (and doesn't stop Claude). True when the picker was open.
    pub(crate) fn mention_dismiss(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if self.mention_items(window, cx).is_empty() {
            return false;
        }
        let Some(typed) = self.mention_typed(window, cx) else {
            return false;
        };
        self.mention.picker.close(&typed);
        cx.notify();
        true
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
        let active = self.mention.picker.active.min(items.len() - 1);
        let id = cx.entity_id();
        let rise = enter(window, cx, ("chat-mention", id), DUR_FAST, motion::ease_out);
        let me = cx.entity().downgrade();
        let rows = items.iter().enumerate().map(|(i, item)| {
            let (hover_me, click_me) = (me.clone(), me.clone());
            div()
                .id(("chat-mention-row", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(self.px(8.))
                .h(self.px(ROW_H))
                .px(self.px(10.))
                .rounded(self.px(8.))
                .when(i == active, |d| d.bg(t.bg_selected))
                .on_mouse_move(move |e, _, cx| {
                    let _ = hover_me.update(cx, |this, cx| {
                        if this.mention.pointer != Some(e.position) && this.mention.picker.active != i {
                            this.mention.picker.active = i;
                            cx.notify();
                        }
                        this.mention.pointer = Some(e.position);
                    });
                })
                .on_click(move |_, window, cx| {
                    let _ = click_me.update(cx, |this, cx| this.mention_pick(Some(i), window, cx));
                })
                .child(icon(Icon::TrainTrack, 13. * self.scale, 1.8, t.text_tertiary))
                .child(
                    div()
                        .flex_none()
                        .max_w(relative(0.5))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                        .child(SharedString::from(format!("@{}", item.name))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(t.text_secondary)
                        .child(SharedString::from(item.detail.clone())),
                )
        });
        let list = div()
            .id("chat-mention-list")
            .flex()
            .flex_col()
            .max_h(self.px(ROWS * ROW_H + 2. * PAD))
            .p(self.px(PAD))
            .overflow_y_scroll()
            .track_scroll(&self.mention.scroll)
            .children(rows);
        let card = div()
            .id("chat-mention")
            .occlude()
            .cursor(CursorStyle::Arrow)
            .rounded(self.px(14.))
            .border_1()
            .border_color(t.border)
            .bg(look::field_bg(t))
            .shadow(t.lg())
            .text_size(self.px(12.5))
            .line_height(self.px(16.))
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

#[cfg(test)]
mod tests {
    use nodus_board::mention::MentionKind;

    use super::*;

    fn building() -> Mention {
        Mention {
            kind: MentionKind::Rail,
            id: "r1".into(),
            name: "Building".into(),
        }
    }

    /// CHAT-058: each mention is one token of the field, over its `@<name>`
    /// exactly, which the field edits as a whole.
    #[test]
    fn each_mention_is_one_token_over_its_words() {
        let words = Composed {
            text: "fix @Building now".into(),
            mentions: vec![(4..13, building())],
        };
        let field = content(&words);
        assert_eq!(field.text().as_ref(), "fix @Building now");
        let spans: Vec<_> = field
            .tokens()
            .iter()
            .map(|s| (s.range(), s.token().id().to_string(), s.token().text().to_string()))
            .collect();
        assert_eq!(spans, [(4..13, "rail:r1".to_owned(), "@Building".to_owned())]);
        assert_eq!(composed(&field), words);
    }

    /// A mention whose words aren't where it says stays words, and a token
    /// that isn't a mention is no mention.
    #[test]
    fn words_that_moved_are_no_mention() {
        let moved = Composed {
            text: "fix @Building".into(),
            mentions: vec![(0..9, building())],
        };
        assert!(content(&moved).tokens().is_empty());
        let other = InputContent::new("@x")
            .with_token(0..2, InlineToken::new("x", "@x"))
            .unwrap();
        assert!(composed(&other).mentions.is_empty());
    }
}
