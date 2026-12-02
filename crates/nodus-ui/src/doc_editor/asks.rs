//! Asking a doc's Claude from its text (DOC-090…DOC-094): the selection bar
//! over words selected (whose `Comment` starts a thread in the margin,
//! DOC-112), the ask box with its chips, and `/` on an empty line. Both
//! float over the text, at the board's zoom, drawn last so nothing clips
//! them.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::component::input::{Input, InputEvent, InputState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Bounds, Context, Entity, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    anchored, deferred, div, point, px,
};
use nodus_domain::{DocAsk, DocChip, js};

use super::editor::DocEditor;
use crate::board::units::{fu, zoomed};
use crate::components::icon::{Icon, icon};
use crate::theme::{self, ai, tokens::alpha};

/// DOC-090: the bar sits this far above the selection.
pub const BAR_ABOVE: f32 = 40.0;
/// DOC-090: its buttons' height and its corners.
const BAR_BUTTON: f32 = 26.0;
const BAR_RADIUS: f32 = 9.0;
/// DOC-091: the ask box's width and corners, and about how tall it is.
pub const BOX_W: f32 = 360.0;
const BOX_H: f32 = 78.0;
const BOX_RADIUS: f32 = 10.0;
/// DOC-090: the selection bar's buttons.
pub const ASK_CLAUDE: &str = "Ask Claude…";
pub const COMMENT: &str = "Comment";
/// DOC-091, DOC-092: the ask box's placeholders.
pub const SELECTION_PLACEHOLDER: &str = "Ask Claude to change this…";
pub const WRITE_PLACEHOLDER: &str = "What should Claude write here?";

/// What the ask box asks about: words selected (bytes of the text), or a
/// line (from 0) that holds only `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskAt {
    Selection(Range<usize>),
    Write(usize),
}

impl AskAt {
    /// DOC-091, DOC-092: its chips.
    pub fn chips(&self) -> [DocChip; 3] {
        match self {
            Self::Selection(_) => DocChip::SELECTION,
            Self::Write(_) => DocChip::WRITE,
        }
    }

    pub fn placeholder(&self) -> &'static str {
        match self {
            Self::Selection(_) => SELECTION_PLACEHOLDER,
            Self::Write(_) => WRITE_PLACEHOLDER,
        }
    }

    /// DOC-093: what `docs:ask` carries for `asked`, with `text` the doc's
    /// text (UTF-16 offsets, lines from 1).
    pub fn ask(&self, text: &str, asked: &str) -> DocAsk {
        let asked = asked.to_owned();
        match self {
            Self::Selection(sel) => DocAsk::Selection {
                start: js::byte_to_utf16(text, sel.start),
                end: js::byte_to_utf16(text, sel.end),
                text: asked,
            },
            Self::Write(line) => DocAsk::Write {
                line: line + 1,
                text: asked,
            },
        }
    }
}

/// DOC-090: words worth asking about: more than whitespace.
pub fn worth_asking(text: &str, sel: &Range<usize>) -> bool {
    !sel.is_empty() && text.get(sel.clone()).is_some_and(|s| !js::trim(s).is_empty())
}

/// DOC-092: the line (from 0) the caret is on, when it holds only `/` and
/// the caret is just after it.
pub fn slash_line(text: &str, caret: usize) -> Option<usize> {
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    (&text[start..end] == "/" && caret == start + 1).then(|| text[..start].matches('\n').count())
}

/// The ask box, open.
pub struct AskBox {
    pub at: AskAt,
    pub field: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

/// The editor's asks: the ask box while it's open, and the selection Esc
/// put the bar away for.
#[derive(Default)]
pub struct Asks {
    pub open: Option<AskBox>,
    pub hidden_for: Option<Range<usize>>,
    /// Where what floats was last put: placed from the text as last laid
    /// out, it's put again once the text settles.
    pub last_at: Option<Point<Pixels>>,
    /// The selection bar's buttons as last drawn, `Ask Claude…` then
    /// `Comment` (for the test driver).
    pub bar_buttons: Rc<RefCell<Vec<Bounds<Pixels>>>>,
}

impl DocEditor {
    /// DOC-091, DOC-092: the ask box opens, its field taking the keyboard.
    pub(super) fn open_ask(&mut self, at: AskAt, window: &mut Window, cx: &mut Context<'_, Self>) {
        let placeholder = at.placeholder();
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder).context_menu(false));
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |this, field, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    let asked = js::trim(&field.read(cx).value()).to_owned();
                    // DOC-091: nothing's sent while it's empty.
                    if !asked.is_empty() {
                        this.send_ask(&asked, window, cx);
                    }
                }
            }),
        ];
        field.update(cx, |f, cx| f.focus(window, cx));
        self.asks.open = Some(AskBox {
            at,
            field,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    /// DOC-091: Esc, or a press outside: it closes, the selection kept and
    /// the keyboard back in the text.
    pub(super) fn close_ask(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.asks.open.take().is_some() {
            self.asks.hidden_for = Some(self.selection());
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// DOC-093: what's asked goes to its Claude; the box closes.
    pub(super) fn send_ask(&mut self, asked: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(open) = self.asks.open.take() else { return };
        self.asks.hidden_for = Some(self.selection());
        window.focus(&self.focus, cx);
        self.ask_claude(&open.at, asked, cx);
    }

    /// DOC-090: the bar shows over words selected, in the text holding the
    /// keyboard, while nothing else floats over it.
    pub(super) fn bar_shows(&self, window: &Window) -> bool {
        let sel = self.selection();
        self.can_ask()
            && self.focus.is_focused(window)
            && self.asks.open.is_none()
            && !self.is_dragging()
            && self.asks.hidden_for.as_ref() != Some(&sel)
            && worth_asking(self.text(), &sel)
    }

    /// DOC-092: a `/` typed alone on a line opens the ask box under it.
    pub(super) fn slash_typed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.can_ask() || self.asks.open.is_some() {
            return;
        }
        let sel = self.selection();
        if sel.is_empty()
            && let Some(line) = slash_line(self.text(), sel.end)
        {
            self.open_ask(AskAt::Write(line), window, cx);
        }
    }

    /// DOC-092: typing anything else on a `/` line closes its box (it was a
    /// slash); so does its line going.
    pub(super) fn check_slash(&mut self, cx: &mut Context<'_, Self>) {
        let Some(AskAt::Write(line)) = self.asks.open.as_ref().map(|o| o.at.clone()) else {
            return;
        };
        if self.text().split('\n').nth(line) != Some("/") {
            self.asks.open = None;
            cx.notify();
        }
    }

    /// Where the floating bar or box goes, in window pixels: `above` the
    /// selection (or the line) by [`BAR_ABOVE`] (the ask box by its height,
    /// over the words above) when there's room, else under it. None before
    /// the text has been laid out.
    fn float_at(&self, at: &AskAt, above: bool) -> Option<Point<Pixels>> {
        let (first, last) = match at {
            AskAt::Selection(sel) => {
                let rects = self.selection_rects(sel);
                (*rects.first()?, *rects.last()?)
            }
            AskAt::Write(line) => {
                let row = self.row_bounds(*line)?;
                (row, row)
            }
        };
        let scale = self.scale();
        let view = self.view_bounds();
        let lift = if self.asks.open.is_some() {
            BOX_H + 6.0
        } else {
            BAR_ABOVE
        };
        let top = first.top() - px(lift * scale);
        let x = first.left() - px(4.0 * scale);
        if above && view.is_none_or(|v| top >= v.top()) {
            Some(point(x, top))
        } else {
            Some(point(x, last.bottom() + px(6.0 * scale)))
        }
    }

    /// What floats over the text and where, in window pixels: `bar`, or the
    /// ask box as `selection` or `write` (for the test driver).
    pub fn ask_float(&self) -> Option<(&'static str, Point<Pixels>)> {
        match &self.asks.open {
            Some(open) => {
                let kind = match open.at {
                    AskAt::Selection(_) => "selection",
                    AskAt::Write(_) => "write",
                };
                Some((kind, self.float_at(&open.at, kind == "selection")?))
            }
            None => self
                .bar_seen
                .then(|| self.float_at(&AskAt::Selection(self.selection()), true))
                .flatten()
                .map(|p| ("bar", p)),
        }
    }

    /// DOC-090…DOC-092: the selection bar or the ask box, floating over the
    /// text, if one shows.
    pub(super) fn render_asks(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let scale = self.scale();
        let content = if let Some(open) = &self.asks.open {
            self.float_at(&open.at, matches!(open.at, AskAt::Selection(_)))
                .map(|at| (at, self.ask_box(window, cx)))
        } else if self.bar_shows(window) {
            self.float_at(&AskAt::Selection(self.selection()), true)
                .map(|at| (at, self.bar(cx)))
        } else {
            None
        };
        self.bar_seen = content.is_some() && self.asks.open.is_none();
        let at = content.as_ref().map(|(at, _)| *at);
        if at != self.asks.last_at || (at.is_none() && (self.asks.open.is_some() || self.bar_shows(window))) {
            self.asks.last_at = at;
            window.request_animation_frame();
        }
        let (at, content) = content?;
        Some(
            deferred(anchored().position(at).child(zoomed(scale, content)))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// DOC-090: a frosted row: `Ask Claude…` with the sparkle.
    fn bar(&mut self, cx: &mut Context<'_, Self>) -> AnyElement {
        let t = theme::tokens(cx);
        let ask = div()
            .id("doc-ask-claude")
            .flex()
            .items_center()
            .gap(fu(6.))
            .h(fu(BAR_BUTTON))
            .px(fu(10.))
            .rounded(fu(BAR_RADIUS - 3.))
            .text_size(fu(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(t.text_primary)
            .hover(|d| d.bg(t.bg_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|e, _, window, cx| {
                cx.stop_propagation();
                let sel = e.selection();
                e.open_ask(AskAt::Selection(sel), window, cx);
            }))
            .child(ai::sparkle(13.0 * self.scale(), 2.0, ai::SPARKLE, 0.0))
            .child(ASK_CLAUDE);
        // DOC-090, DOC-112: `Comment` starts a thread on the words.
        let comment = div()
            .id("doc-comment")
            .flex()
            .items_center()
            .gap(fu(6.))
            .h(fu(BAR_BUTTON))
            .px(fu(10.))
            .rounded(fu(BAR_RADIUS - 3.))
            .text_size(fu(12.5))
            .text_color(t.text_secondary)
            .hover(|d| d.bg(t.bg_hover).text_color(t.text_primary))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|e, _, window, cx| {
                cx.stop_propagation();
                e.comment_on_selection(window, cx);
            }))
            .child(icon(Icon::MessageSquare, 13., 2., t.text_secondary).size(fu(13.)))
            .child(COMMENT);
        let buttons = self.asks.bar_buttons.clone();
        div()
            .on_children_prepainted(move |bounds, _, _| *buttons.borrow_mut() = bounds)
            .id("doc-selection-bar")
            .flex()
            .items_center()
            .gap(fu(2.))
            .p(fu(4.))
            .rounded(fu(BAR_RADIUS))
            .bg(alpha(t.bg_elevated, 0.96))
            .border(fu(1.))
            .border_color(t.border)
            .shadow(crate::views::card::shadows(&t.shadow_md, self.scale()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(ask)
            .child(comment)
            .into_any_element()
    }

    /// DOC-091, DOC-092: the sparkle, the field and `Ask`, the chips under them.
    fn ask_box(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let t = theme::tokens(cx);
        let Some(open) = &self.asks.open else {
            return div().into_any_element();
        };
        let field = open.field.clone();
        let empty = js::trim(&field.read(cx).value()).is_empty();
        let chips = open.at.chips().map(|chip| {
            div()
                .id(SharedString::from(format!("doc-chip-{}", chip.label())))
                .flex_none()
                .whitespace_nowrap()
                .px(fu(8.))
                .py(fu(2.))
                .rounded(fu(10.))
                .border(fu(1.))
                .border_color(t.border)
                .text_size(fu(11.5))
                .line_height(fu(16.))
                .text_color(t.text_secondary)
                .hover(|d| d.bg(t.bg_hover).text_color(t.text_primary))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                // DOC-091: a chip sends at once.
                .on_click(cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    e.send_ask(chip.ask(), window, cx);
                }))
                .child(chip.label())
        });
        let send = {
            let field = field.clone();
            div()
                .id("doc-ask-send")
                .flex_none()
                .h(fu(26.))
                .px(fu(10.))
                .flex()
                .items_center()
                .rounded(fu(6.))
                .bg(t.accent)
                .when(empty, |d| d.opacity(0.5))
                .text_size(fu(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(gpui::white())
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |e, _, window, cx| {
                    cx.stop_propagation();
                    let asked = js::trim(&field.read(cx).value()).to_owned();
                    if !asked.is_empty() {
                        e.send_ask(&asked, window, cx);
                    }
                }))
                .child("Ask")
        };
        let _ = window;
        div()
            .id("doc-ask-box")
            .w(fu(BOX_W))
            .p(fu(8.))
            .flex()
            .flex_col()
            .gap(fu(8.))
            .rounded(fu(BOX_RADIUS))
            .bg(t.bg_elevated)
            .border(fu(1.))
            .border_color(t.border)
            .shadow(crate::views::card::shadows(&t.shadow_md, self.scale()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // DOC-091: a press outside closes it.
            .on_mouse_down_out(cx.listener(|e, _, window, cx| e.close_ask(window, cx)))
            // DOC-091, DOC-092: Esc closes it, and never folds the doc.
            .on_key_down(cx.listener(|e, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && !ev.keystroke.modifiers.modified() {
                    cx.stop_propagation();
                    e.close_ask(window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(fu(8.))
                    .child(ai::sparkle(14.0 * self.scale(), 2.0, ai::SPARKLE, 0.0))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&field)
                                .appearance(false)
                                .px(px(0.))
                                .py(px(0.))
                                .text_size(fu(13.))
                                .line_height(fu(18.)),
                        ),
                    )
                    .child(send),
            )
            .child(div().flex().flex_wrap().gap(fu(6.)).children(chips))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_090_doc_112_the_bar_asks_claude_or_comments() {
        assert_eq!((ASK_CLAUDE, COMMENT), ("Ask Claude…", "Comment"));
    }

    #[test]
    fn doc_090_shows_over_words_not_whitespace() {
        let text = "# A\n\nsome words";
        assert!(worth_asking(text, &(5..9)));
        assert!(!worth_asking(text, &(3..5)), "only line breaks");
        assert!(!worth_asking(text, &(6..6)));
    }

    #[test]
    fn doc_092_a_slash_alone_on_its_line() {
        let text = "# A\n/\nnext";
        assert_eq!(slash_line(text, 5), Some(1));
        assert_eq!(slash_line("/", 1), Some(0));
        assert_eq!(slash_line("a/", 2), None, "not alone");
        assert_eq!(slash_line("# A\n/ x", 5), None);
        assert_eq!(slash_line(text, 4), None, "the caret before it");
    }

    #[test]
    fn doc_091_doc_092_each_ask_has_its_place_chips_and_words() {
        let sel = AskAt::Selection(4..9);
        assert_eq!(sel.placeholder(), "Ask Claude to change this…");
        assert_eq!(sel.chips().map(DocChip::label), ["Shorter", "Clearer", "Fix"]);
        let write = AskAt::Write(1);
        assert_eq!(write.placeholder(), "What should Claude write here?");
        assert_eq!(
            write.chips().map(DocChip::label),
            ["Open questions", "Risks", "Out of scope"]
        );
        // DOC-093: UTF-16 offsets and lines from 1.
        assert_eq!(
            AskAt::Selection(4..8).ask("é\n\nabcd", "x"),
            DocAsk::Selection {
                start: 3,
                end: 7,
                text: "x".into()
            }
        );
        assert_eq!(
            write.ask("", "Risks"),
            DocAsk::Write {
                line: 2,
                text: "Risks".into()
            }
        );
    }
}
