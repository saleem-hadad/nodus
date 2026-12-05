//! The bar's `@` mentions (BAR-043…BAR-047): the shared picker
//! (`crate::mention`) over the bar's field, offering the board's rails, and
//! the mentions in the field that go to Claude with what's typed. Under
//! `/view` or `/note` nothing is offered: a note isn't read by Claude, and a
//! view's words are its description.

use std::rc::Rc;

use gpui::{AnyElement, App, Context, Window};
use nodus_board::mention::{self, Composed, Mention, Mentionable};

use crate::board::canvas::BoardCanvas;
use crate::mention::{OnHover, OnPick, composed};
use crate::theme::tokens::Tokens;

impl BoardCanvas {
    /// BAR-043: what the bar can mention: the board's rails, unless a
    /// `/view` or `/note` target is set.
    fn bar_mentionables(&self) -> Vec<Mentionable> {
        if self.overlays.bar.target.is_some() {
            return Vec::new();
        }
        self.board.as_ref().map(mention::mentionables).unwrap_or_default()
    }

    /// The field's words and the mentions in them.
    pub(crate) fn bar_composed(&self, cx: &App) -> Composed {
        self.overlays
            .bar
            .field
            .as_ref()
            .map(|f| composed(&f.read(cx).content()))
            .unwrap_or_default()
    }

    /// BAR-045: the things mentioned in the field, in the order typed.
    pub(crate) fn bar_mentions(&self, cx: &App) -> Vec<Mention> {
        self.bar_composed(cx).mentions.into_iter().map(|(_, m)| m).collect()
    }

    /// BAR-043: what the picker offers now, best first; none while it's
    /// closed.
    pub(crate) fn bar_mention_items(&self, window: &Window, cx: &App) -> Vec<Mentionable> {
        let Some(field) = &self.overlays.bar.field else {
            return Vec::new();
        };
        self.overlays
            .bar
            .mention
            .items(field, &self.bar_mentionables(), window, cx)
    }

    /// BAR-043: the words changed: the picker opens again at its top.
    pub(crate) fn bar_mention_changed(&mut self, window: &Window, cx: &App) {
        if let Some(field) = &self.overlays.bar.field {
            self.overlays.bar.mention.changed(field, window, cx);
        }
    }

    /// BAR-044: ↓ or ↑ moves the highlight. True when the picker took the key.
    pub(crate) fn bar_mention_move(&mut self, down: bool, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(field) = self.overlays.bar.field.clone() else {
            return false;
        };
        let all = self.bar_mentionables();
        let took = self.overlays.bar.mention.step(down, &field, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// BAR-044: Return, Tab or a click on a row puts the highlighted (or
    /// that) row in as one chip. True when the picker took it.
    pub(crate) fn bar_mention_pick(
        &mut self,
        row: Option<usize>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(field) = self.overlays.bar.field.clone() else {
            return false;
        };
        let all = self.bar_mentionables();
        let took = self.overlays.bar.mention.pick(row, &field, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// BAR-044: Esc closes the picker for this `@`, which stays as typed;
    /// the field keeps the keyboard. True when the picker was open.
    pub(crate) fn bar_mention_dismiss(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(field) = self.overlays.bar.field.clone() else {
            return false;
        };
        let all = self.bar_mentionables();
        let took = self.overlays.bar.mention.dismiss(&field, &all, window, cx);
        if took {
            cx.notify();
        }
        took
    }

    /// BAR-043: the picker's rows, for the popover over the pill.
    pub(crate) fn render_bar_mentions(
        &self,
        t: &Tokens,
        items: &[Mentionable],
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let (hover_me, pick_me) = (cx.entity().downgrade(), cx.entity().downgrade());
        let on_hover: OnHover = Rc::new(move |i, at, cx| {
            let _ = hover_me.update(cx, |c, cx| {
                if c.overlays.bar.mention.hover(i, at) {
                    cx.notify();
                }
            });
        });
        let on_pick: OnPick = Rc::new(move |i, window, cx| {
            let _ = pick_me.update(cx, |c, cx| c.bar_mention_pick(Some(i), window, cx));
        });
        self.overlays.bar.mention.rows(items, t, 1., &on_hover, &on_pick)
    }
}
