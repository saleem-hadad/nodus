//! `@` mentions in a text field (spec 16 CHAT-056…CHAT-062, spec 11
//! BAR-043…BAR-047): the picker of the board's rails that `@` opens over a
//! field, the chip a picked one becomes in it, and the field's words with
//! their mentions. The session composer (`chat::mention`) and the board's
//! prompt bar (`board::overlays::bar::mention`) each hold a [`MentionMenu`]
//! for their field and draw its [`rows`] in their own popover. What's
//! offered and what it tells Claude come from `nodus_board::mention`.

use std::ops::Range;
use std::rc::Rc;

use gpui::component::input::{InlineToken, InlineTokenContext, InlineTokenSpan, InputContent, TextareaState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Entity, EntityInputHandler as _, Focusable as _, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, point,
    px, relative,
};
use nodus_board::mention::{self, Composed, Mention, Mentionable, Pick, Picker, Typed};

use crate::components::icon::{Icon, icon};
use crate::theme::tokens::Tokens;

/// The rows the picker shows before it scrolls, and each row's height, as
/// the composer's `/` menu's (CHAT-046).
const ROWS: f32 = 8.;
const ROW_H: f32 = 30.;
/// The picker's inset round its rows.
const PAD: f32 = 5.;

/// A row the pointer moved over, and where it was.
pub(crate) type OnHover = Rc<dyn Fn(usize, Point<Pixels>, &mut App)>;
/// A row clicked.
pub(crate) type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// A field's picker: its state, kept by whoever holds the field.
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

impl MentionMenu {
    /// CHAT-056: the `@` the caret is typing after, while `field` has the
    /// keyboard and nothing is selected.
    fn typed(field: &Entity<TextareaState>, window: &Window, cx: &App) -> Option<Typed> {
        let state = field.read(cx);
        if !state.focus_handle(cx).is_focused(window) {
            return None;
        }
        let selected = state.selected_range();
        if !selected.is_empty() {
            return None;
        }
        let chips: Vec<Range<usize>> = state.tokens().iter().map(InlineTokenSpan::range).collect();
        mention::typed(&state.value(), selected.end, &chips)
    }

    /// CHAT-056: what the picker offers now out of `all`, best first; none
    /// while it's closed.
    pub(crate) fn items(
        &self,
        field: &Entity<TextareaState>,
        all: &[Mentionable],
        window: &Window,
        cx: &App,
    ) -> Vec<Mentionable> {
        let Some(typed) = Self::typed(field, window, cx) else {
            return Vec::new();
        };
        if !self.picker.open_for(&typed) {
            return Vec::new();
        }
        mention::matching(all, &typed.query).into_iter().cloned().collect()
    }

    /// The picker's rows while the keys are its: none while an input method
    /// composes (CHAT-058).
    fn keyed(
        &self,
        field: &Entity<TextareaState>,
        all: &[Mentionable],
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<Mentionable> {
        let composing = field.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some();
        if composing {
            return Vec::new();
        }
        self.items(field, all, window, cx)
    }

    /// The highlighted row, among `rows`.
    pub(crate) fn active(&self, rows: usize) -> usize {
        self.picker.active.min(rows.saturating_sub(1))
    }

    /// CHAT-056: the words changed: the picker opens again at its top,
    /// unless Esc closed it for the `@` still typed after.
    pub(crate) fn changed(&mut self, field: &Entity<TextareaState>, window: &Window, cx: &App) {
        let typed = Self::typed(field, window, cx);
        self.picker.changed(typed.as_ref());
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// CHAT-058: ↓ or ↑ moves the highlight. True when the picker took the
    /// key; the field's holder redraws then.
    pub(crate) fn step(
        &mut self,
        down: bool,
        field: &Entity<TextareaState>,
        all: &[Mentionable],
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let rows = self.keyed(field, all, window, cx).len();
        if rows == 0 {
            return false;
        }
        self.picker.step(down, rows);
        self.scroll.scroll_to_item(self.picker.active);
        true
    }

    /// CHAT-058: Return, Tab or a click on a row puts the highlighted (or
    /// that) row's `@<name>` where the `@` and what followed it were, as one
    /// chip, then a space. True when the picker took it.
    pub(crate) fn pick(
        &mut self,
        row: Option<usize>,
        field: &Entity<TextareaState>,
        all: &[Mentionable],
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let items = self.keyed(field, all, window, cx);
        let row = row.unwrap_or(self.picker.active);
        let Some(item) = items.get(row.min(items.len().saturating_sub(1))) else {
            return false;
        };
        let Some(typed) = Self::typed(field, window, cx) else {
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
        self.picker.active = 0;
        true
    }

    /// CHAT-058: Esc closes the picker for this `@`, which stays as typed.
    /// True when the picker was open.
    pub(crate) fn dismiss(
        &mut self,
        field: &Entity<TextareaState>,
        all: &[Mentionable],
        window: &Window,
        cx: &App,
    ) -> bool {
        if self.items(field, all, window, cx).is_empty() {
            return false;
        }
        let Some(typed) = Self::typed(field, window, cx) else {
            return false;
        };
        self.picker.close(&typed);
        true
    }

    /// CHAT-058: the pointer moved over row `i`: it takes the highlight,
    /// unless the row scrolled under a still pointer. True when it moved.
    pub(crate) fn hover(&mut self, i: usize, at: Point<Pixels>) -> bool {
        let moved = self.pointer != Some(at) && self.picker.active != i;
        if moved {
            self.picker.active = i;
        }
        self.pointer = Some(at);
        moved
    }

    /// CHAT-057: the picker's rows, at `scale`, 8 of them before they
    /// scroll: each the rail glyph, `@<name>` and its tickets by status;
    /// the highlighted one on the selected background. Its holder puts them
    /// in its popover, over the field.
    pub(crate) fn rows(
        &self,
        items: &[Mentionable],
        t: &Tokens,
        scale: f32,
        on_hover: &OnHover,
        on_pick: &OnPick,
    ) -> AnyElement {
        let at = |v: f32| px(v * scale);
        let active = self.active(items.len());
        let rows = items.iter().enumerate().map(|(i, item)| {
            let (on_hover, on_pick) = (on_hover.clone(), on_pick.clone());
            div()
                .id(("mention-row", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(at(8.))
                .h(at(ROW_H))
                .px(at(10.))
                .rounded(at(8.))
                .when(i == active, |d| d.bg(t.bg_selected))
                .on_mouse_move(move |e, _, cx| on_hover(i, e.position, cx))
                .on_click(move |_, window, cx| on_pick(i, window, cx))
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
            .max_h(at(ROWS * ROW_H + 2. * PAD))
            .p(at(PAD))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_size(at(12.5))
            .line_height(at(16.))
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

    /// CHAT-058: a row scrolling under a still pointer leaves the highlight
    /// where the keys put it; the pointer moving takes it.
    #[test]
    fn only_a_moving_pointer_takes_the_highlight() {
        let mut menu = MentionMenu::default();
        let at = point(px(10.), px(40.));
        assert!(menu.hover(1, at));
        assert_eq!(menu.active(3), 1);
        menu.picker.active = 2;
        assert!(!menu.hover(1, at));
        assert_eq!(menu.active(3), 2);
        assert!(menu.hover(1, point(px(10.), px(41.))));
        assert_eq!(menu.active(3), 1);
        assert_eq!(menu.active(1), 0);
    }
}
