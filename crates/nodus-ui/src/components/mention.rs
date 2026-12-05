//! A text field's `@` mentions (16 CHAT-056…CHAT-062, 11 BAR-043…BAR-045):
//! the picker of the board's rails that `@` opens, the chip a picked one
//! becomes in the field, and the field's words with the mentions in them.
//! The session composer (`chat/mention.rs`) and the board's prompt bar
//! (`board/overlays/bar`) each hold a [`MentionMenu`] for their field, take
//! its keys through [`Mentions`], and draw [`Mentions::mention_list`] in
//! their own popover. What's offered and what it tells Claude come from
//! `nodus_board::mention`.

use std::ops::Range;

use gpui::component::input::{InlineToken, InlineTokenContext, InlineTokenSpan, InputContent, TextareaState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, EntityInputHandler as _, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, ParentElement, Pixels, Point, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, point, px, relative,
};
use nodus_board::mention::{self, Composed, Mention, Mentionable, Pick, Picker, Typed};
use nodus_domain::BoardSnapshot;

use crate::components::icon::{Icon, icon};
use crate::theme::tokens::Tokens;

/// The rows the picker shows before it scrolls, and each row's height, as
/// the `/` menu's (CHAT-046).
const ROWS: f32 = 8.;
const ROW_H: f32 = 30.;
/// The picker's inset round its rows.
const PAD: f32 = 5.;

/// The picker's state, per field.
#[derive(Default)]
pub(crate) struct MentionMenu {
    picker: Picker,
    /// The pointer as it last moved over a row, so rows scrolling under a
    /// still pointer don't take the highlight from the keys.
    pointer: Option<Point<Pixels>>,
    scroll: ScrollHandle,
}

/// The field's token for a mention: one unit, drawn as a chip (CHAT-058).
pub(crate) fn token(m: &Mention) -> InlineToken {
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
/// stronger while it's selected, at the field's zoom.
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

/// A view whose text field takes `@` mentions: the session's chat (its
/// composer) and the board (its prompt bar).
pub(crate) trait Mentions: Sized + 'static {
    /// The field, once made.
    fn mention_field(&self) -> Option<&Entity<TextareaState>>;

    /// The field's picker.
    fn mention_menu(&mut self) -> &mut MentionMenu;

    /// The board whose things the picker offers.
    fn mention_board<'a>(&'a self, cx: &'a App) -> Option<&'a BoardSnapshot>;

    /// CHAT-056: the `@` the caret is typing after, while the field has the
    /// keyboard and nothing is selected.
    fn mention_typed(&self, window: &Window, cx: &App) -> Option<Typed> {
        let field = self.mention_field()?.read(cx);
        if !field.focus_handle(cx).is_focused(window) {
            return None;
        }
        let selected = field.selected_range();
        if !selected.is_empty() {
            return None;
        }
        let chips: Vec<Range<usize>> = field.tokens().iter().map(InlineTokenSpan::range).collect();
        mention::typed(&field.value(), selected.end, &chips)
    }

    /// CHAT-056: what the picker offers now, best first; none while it's
    /// closed.
    fn mention_items(&mut self, window: &Window, cx: &App) -> Vec<Mentionable> {
        let Some(typed) = self.mention_typed(window, cx) else {
            return Vec::new();
        };
        if !self.mention_menu().picker.open_for(&typed) {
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
        let Some(field) = self.mention_field().cloned() else {
            return Vec::new();
        };
        if field.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some() {
            return Vec::new();
        }
        self.mention_items(window, cx)
    }

    /// CHAT-056: the words changed: the picker opens again at its top,
    /// unless Esc closed it for the `@` still typed after.
    fn mention_changed(&mut self, window: &Window, cx: &App) {
        let typed = self.mention_typed(window, cx);
        let menu = self.mention_menu();
        menu.picker.changed(typed.as_ref());
        menu.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// CHAT-058: ↓ or ↑ moves the highlight. True when the picker took the key.
    fn mention_move(&mut self, down: bool, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let rows = self.mention_keyed(window, cx).len();
        if rows == 0 {
            return false;
        }
        let menu = self.mention_menu();
        menu.picker.step(down, rows);
        menu.scroll.scroll_to_item(menu.picker.active);
        cx.notify();
        true
    }

    /// CHAT-058: Return, Tab or a click on a row puts the highlighted (or
    /// that) row's `@<name>` where the `@` and what followed it were, as one
    /// chip, then a space. True when the picker took it.
    fn mention_pick(&mut self, row: Option<usize>, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let items = self.mention_keyed(window, cx);
        let row = row.unwrap_or(self.mention_menu().picker.active);
        let Some(item) = items.get(row.min(items.len().saturating_sub(1))) else {
            return false;
        };
        let Some(typed) = self.mention_typed(window, cx) else {
            return false;
        };
        let Some(field) = self.mention_field().cloned() else {
            return false;
        };
        field.update(cx, |s, cx| {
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
        self.mention_menu().picker.active = 0;
        cx.notify();
        true
    }

    /// CHAT-058: Esc closes the picker for this `@`, which stays as typed.
    /// True when the picker was open.
    fn mention_dismiss(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        if self.mention_items(window, cx).is_empty() {
            return false;
        }
        let Some(typed) = self.mention_typed(window, cx) else {
            return false;
        };
        self.mention_menu().picker.close(&typed);
        cx.notify();
        true
    }

    /// The words in the field and the mentions among them.
    fn mention_composed(&self, cx: &App) -> Composed {
        self.mention_field()
            .map(|field| composed(&field.read(cx).content()))
            .unwrap_or_default()
    }

    /// CHAT-057: the picker's rows in a list that scrolls after 8, for the
    /// popover each field puts it in, at its zoom (`scale`): the rail glyph,
    /// `@<name>` and the rail's tickets by status; the highlighted row on
    /// the selection's surface.
    fn mention_list(
        &mut self,
        items: &[Mentionable],
        t: &Tokens,
        scale: f32,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let px = |v: f32| px(v * scale);
        let menu = self.mention_menu();
        let active = menu.picker.active.min(items.len().saturating_sub(1));
        let scroll = menu.scroll.clone();
        let me = cx.entity().downgrade();
        let rows = items.iter().enumerate().map(|(i, item)| {
            let (hover_me, click_me) = (me.clone(), me.clone());
            div()
                .id(("mention-row", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .h(px(ROW_H))
                .px(px(10.))
                .rounded(px(8.))
                .when(i == active, |d| d.bg(t.bg_selected))
                .on_mouse_move(move |e, _, cx| {
                    let _ = hover_me.update(cx, |this, cx| {
                        let menu = this.mention_menu();
                        let moved = menu.pointer != Some(e.position);
                        menu.pointer = Some(e.position);
                        if moved && menu.picker.active != i {
                            menu.picker.active = i;
                            cx.notify();
                        }
                    });
                })
                .on_click(move |_, window, cx| {
                    let _ = click_me.update(cx, |this, cx| this.mention_pick(Some(i), window, cx));
                })
                .child(icon(Icon::TrainTrack, 13. * scale, 1.8, t.text_tertiary))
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
        div()
            .id("mention-list")
            .flex()
            .flex_col()
            .max_h(px(ROWS * ROW_H + 2. * PAD))
            .p(px(PAD))
            .text_size(px(12.5))
            .line_height(px(16.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .children(rows)
            .into_any_element()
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
