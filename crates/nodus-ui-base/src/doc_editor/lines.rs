//! A doc's lines drawn as they read (DOC-040…DOC-042, DOC-047): each line
//! styled by what it is, its marks hidden. The editor draws every line but
//! the caret's this way; the caret's line shows its marks (`marks: true`).
//! Each line gives back its words' layout and where what it shows is in
//! the text, so the editor can put the caret and take a click there.
//! Lengths are in [`fu`], so a doc reads the same open on the board, where
//! they scale with it, and in the session window, where they're pixels.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, IntoElement, ParentElement, Rgba, SharedString, StrikethroughStyle, Styled, StyledText,
    TextLayout, TextRun, div, px,
};
use nodus_domain::markdown::{MdKind, MdLine, md_inline};

use crate::components::icon::{Icon, icon};
use crate::theme::fonts;
use crate::theme::fonts::font;
use crate::theme::tokens::Tokens;
use crate::units::fu;

/// DOC-040: the text's size and line height.
pub const TEXT: f32 = 15.0;
pub const LINE: f32 = 1.7;
/// DOC-042: a blank line off the caret's line, in lines.
pub const BLANK: f32 = 0.55;
/// DOC-041: how far a list item's text is in, and each level of indent.
pub const ITEM_IN: f32 = 22.0;
/// DOC-041: a list item's `•`, in from the item's edge.
const BULLET_IN: f32 = 7.0;
/// DOC-041: a task's box.
const BOX: f32 = 13.0;
/// DOC-041: a quote's text, in from its bar's edge.
const QUOTE_IN: f32 = 14.0;
/// DOC-041: code and tables, comments, and the raw markdown (DOC-047).
const CODE: f32 = 13.0;
const COMMENT: f32 = 12.0;
pub const RAW: f32 = 13.5;
/// DOC-041: `**bold**` and a level 1 heading.
const HEAVY: FontWeight = FontWeight(650.0);
/// GPUI draws a tab as nothing: a tab reads as this many spaces.
const TAB: &str = "    ";

/// How a line's words are drawn before their own styles: the face, its
/// weight and colour, and whether the whole line is struck.
#[derive(Debug, Clone, Copy)]
pub struct Ink {
    pub family: &'static str,
    pub weight: FontWeight,
    pub color: Rgba,
    pub strike: bool,
}

impl Ink {
    pub fn body(t: &Tokens) -> Self {
        Self {
            family: fonts::UI,
            weight: FontWeight::NORMAL,
            color: t.text_primary,
            strike: false,
        }
    }

    fn mono(color: Rgba) -> Self {
        Self {
            family: fonts::mono(),
            weight: FontWeight::NORMAL,
            color,
            strike: false,
        }
    }

    fn faint(self, t: &Tokens) -> Self {
        Self {
            color: t.text_tertiary,
            ..self
        }
    }
}

/// A heading's size, line height (in lines), space above and weight
/// (DOC-041).
pub fn heading_look(level: u8) -> (f32, f32, f32, FontWeight) {
    match level {
        1 => (26.0, 1.3, 0.0, HEAVY),
        2 => (18.0, 1.4, 8.0, FontWeight::SEMIBOLD),
        _ => (16.0, 1.5, 6.0, FontWeight::SEMIBOLD),
    }
}

/// DOC-041: how far in a list item's mark sits, for `indent` spaces.
pub fn item_indent(indent: usize) -> f32 {
    ITEM_IN * (indent / 2) as f32
}

/// A stretch of what a line shows and where it is in the doc's text: the
/// same length both sides, but for a tab drawn as spaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub shown: usize,
    pub src: usize,
    pub shown_len: usize,
    pub src_len: usize,
}

/// A line's words as drawn: their layout once laid out, and where each
/// stretch of what's shown is in the text (marks it hides left out).
#[derive(Clone, Default)]
pub struct Words {
    pub layout: TextLayout,
    pub segs: Vec<Seg>,
    /// What's shown.
    pub text: SharedString,
}

impl Words {
    /// Where byte `shown` of what's drawn starts on screen, once laid out.
    /// At a soft wrap it's the start of the next row, where the words after
    /// it are.
    pub fn position(&self, shown: usize) -> Option<gpui::Point<gpui::Pixels>> {
        let at = self.layout.position_for_index(shown)?;
        let next = self
            .text
            .get(shown..)
            .and_then(|rest| rest.chars().next())
            .and_then(|c| self.layout.position_for_index(shown + c.len_utf8()));
        match next {
            Some(after) if after.y > at.y => Some(gpui::point(self.layout.bounds().left(), after.y)),
            _ => Some(at),
        }
    }

    /// The byte of the text at byte `shown` of what's drawn: where a
    /// stretch starts, after any marks hidden before it.
    pub fn to_src(&self, shown: usize) -> usize {
        let mut end = self.segs.first().map_or(0, |s| s.src);
        for s in &self.segs {
            if shown < s.shown + s.shown_len {
                return if s.shown_len == s.src_len {
                    s.src + (shown - s.shown)
                } else {
                    s.src
                };
            }
            end = s.src + s.src_len;
        }
        end
    }

    /// Where byte `src` of the text is drawn. What's shown runs on without
    /// the hidden marks, so a byte in one is drawn where the words either
    /// side of it meet.
    pub fn to_shown(&self, src: usize) -> usize {
        let mut end = 0;
        for s in &self.segs {
            if src < s.src {
                return s.shown;
            }
            if src < s.src + s.src_len {
                return if s.shown_len == s.src_len {
                    s.shown + (src - s.src)
                } else {
                    s.shown
                };
            }
            end = s.shown + s.shown_len;
        }
        end
    }

    /// The text's bytes the words cover.
    pub fn src_range(&self) -> Option<std::ops::Range<usize>> {
        let (first, last) = (self.segs.first()?, self.segs.last()?);
        Some(first.src..last.src + last.src_len)
    }
}

/// What a line shows, built a stretch at a time, with its runs and where
/// each stretch is in the text.
#[derive(Default)]
struct Shown {
    text: String,
    runs: Vec<TextRun>,
    segs: Vec<Seg>,
}

impl Shown {
    fn seg(&mut self, src: usize, shown_len: usize, src_len: usize) {
        let shown = self.text.len();
        if let Some(last) = self.segs.last_mut()
            && last.shown_len == last.src_len
            && shown_len == src_len
            && last.shown + last.shown_len == shown
            && last.src + last.src_len == src
        {
            last.shown_len += shown_len;
            last.src_len += src_len;
            return;
        }
        self.segs.push(Seg {
            shown,
            src,
            shown_len,
            src_len,
        });
    }

    fn run(&mut self, len: usize, ink: Ink, italic: bool, background: Option<Rgba>) {
        self.runs.push(TextRun {
            len,
            font: font(ink.family, ink.weight, italic),
            color: ink.color.into(),
            background_color: background.map(Into::into),
            underline: None,
            strikethrough: ink.strike.then(|| StrikethroughStyle {
                thickness: px(1.),
                color: Some(ink.color.into()),
            }),
        });
    }

    /// `text`, at byte `src` of the doc, in one ink, its tabs as spaces.
    fn plain(&mut self, text: &str, src: usize, ink: Ink) {
        let mut at = 0;
        for (i, part) in text.split('\t').enumerate() {
            if i > 0 {
                self.seg(src + at, TAB.len(), 1);
                self.text.push_str(TAB);
                self.run(TAB.len(), ink, false, None);
                at += 1;
            }
            if !part.is_empty() {
                self.seg(src + at, part.len(), part.len());
                self.text.push_str(part);
                self.run(part.len(), ink, false, None);
                at += part.len();
            }
        }
    }

    /// DOC-041: `text` (at byte `src`) with its inline styles: `**bold**`
    /// at 650, italics, `` `code` `` in mono on `bg_sunken`, `~~struck~~`,
    /// and a link's words in the accent. With `marks`, the marks show in
    /// `text_tertiary` (the caret's line); without, they're left out.
    fn styled(&mut self, text: &str, src: usize, ink: Ink, marks: bool, t: &Tokens) {
        for run in md_inline(text) {
            if run.mark && !marks {
                continue;
            }
            let part = &text[run.range.clone()];
            let s = run.style;
            let code = s.code && !run.mark;
            let color = if run.mark {
                t.text_tertiary
            } else if s.link {
                t.accent
            } else {
                ink.color
            };
            let weight = if s.bold && !run.mark {
                FontWeight(ink.weight.0.max(HEAVY.0))
            } else {
                ink.weight
            };
            let look = Ink {
                family: if code { fonts::mono() } else { ink.family },
                weight,
                color,
                strike: (s.strike || ink.strike) && !run.mark,
            };
            self.seg(src + run.range.start, part.len(), part.len());
            self.text.push_str(part);
            self.run(part.len(), look, s.italic && !run.mark, code.then_some(t.bg_sunken));
        }
    }

    /// Drawn, with its words' map.
    fn done(self) -> (StyledText, Words) {
        let shown = SharedString::from(self.text);
        let text = StyledText::new(shown.clone()).with_runs(self.runs);
        let words = Words {
            layout: text.layout().clone(),
            segs: self.segs,
            text: shown,
        };
        (text, words)
    }
}

/// DOC-041: a line's words with their inline styles, as text and runs
/// (see [`Shown::styled`]).
pub fn styled(text: &str, ink: Ink, marks: bool, t: &Tokens) -> (String, Vec<TextRun>) {
    let mut shown = Shown::default();
    shown.styled(text, 0, ink, marks, t);
    (shown.text, shown.runs)
}

/// A line's box: `size`/`line` (in lines) tall at the least, its words
/// wrapping inside.
fn row(size: f32, line: f32) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .min_h(fu(size * line))
        .text_size(fu(size))
        .line_height(fu(size * line))
}

/// DOC-041: one line of `doc` as it reads, and its words. `marks`: it's
/// the caret's line, whose marks show (and a blank one is whole, DOC-042).
pub fn line(doc: &str, line: &MdLine, marks: bool, t: &Tokens) -> (AnyElement, Option<Words>) {
    let (lead, rest) = line.split(doc);
    let (start, content) = (line.range.start, line.range.start + line.content);
    let body = Ink::body(t);
    // Its words, and on the caret's line its marks before them, as text.
    let words = |ink: Ink, marks: bool| {
        let mut shown = Shown::default();
        if marks {
            shown.plain(lead, start, ink.faint(t));
        }
        shown.styled(rest, content, ink, marks, t);
        shown.done()
    };
    let plain = |text: &str, ink: Ink| {
        let mut shown = Shown::default();
        shown.plain(text, start, ink);
        shown.done()
    };
    let (el, w): (AnyElement, Words) = match line.kind {
        MdKind::Blank => {
            let el = div()
                .w_full()
                .h(fu(TEXT * LINE * if marks { 1.0 } else { BLANK }))
                .into_any_element();
            return (el, None);
        }
        MdKind::Heading(level) => {
            let (size, lh, above, weight) = heading_look(level);
            let (text, w) = words(Ink { weight, ..body }, marks);
            (row(size, lh).mt(fu(above)).child(text).into_any_element(), w)
        }
        MdKind::Bullet { .. } | MdKind::Task { .. } | MdKind::Numbered { .. } if marks => {
            let (text, w) = words(body, true);
            (row(TEXT, LINE).child(text).into_any_element(), w)
        }
        MdKind::Bullet { indent } => {
            let bullet = div()
                .absolute()
                .left(fu(BULLET_IN))
                .top_0()
                .text_color(t.text_secondary)
                .child("•");
            let (text, w) = words(body, false);
            (item(indent, bullet.into_any_element(), text), w)
        }
        MdKind::Task { indent, done } => {
            let ink = if done {
                Ink {
                    color: t.text_tertiary,
                    strike: true,
                    ..body
                }
            } else {
                body
            };
            let (text, w) = words(ink, false);
            (item(indent, task_box(done, t), text), w)
        }
        MdKind::Numbered { indent } => {
            // DOC-041: the number stays, in `text_secondary`.
            let number = div()
                .absolute()
                .left_0()
                .top_0()
                .text_color(t.text_secondary)
                .child(SharedString::from(lead.trim().to_owned()));
            let (text, w) = words(body, false);
            (item(indent, number.into_any_element(), text), w)
        }
        MdKind::Quote => {
            let (text, w) = words(
                Ink {
                    color: t.text_secondary,
                    ..body
                },
                marks,
            );
            let el = row(TEXT, LINE)
                .flex()
                .child(div().flex_none().w(fu(2.)).bg(t.border_strong))
                .child(div().flex_1().min_w_0().pl(fu(QUOTE_IN - 2.)).child(text));
            (el.into_any_element(), w)
        }
        MdKind::Fence | MdKind::Code => {
            let color = if line.kind == MdKind::Fence {
                t.text_tertiary
            } else {
                t.text_primary
            };
            let (text, w) = plain(line.text(doc), Ink::mono(color));
            let el = row(CODE, LINE).px(fu(12.)).bg(t.bg_sunken).child(text);
            (el.into_any_element(), w)
        }
        MdKind::Rule if !marks => {
            let el = row(TEXT, LINE)
                .flex()
                .items_center()
                .child(div().w_full().h(px(1.)).bg(t.separator));
            return (el.into_any_element(), None);
        }
        MdKind::Comment | MdKind::FrontMatter => {
            let (text, w) = plain(line.text(doc), Ink::mono(t.text_tertiary));
            (row(COMMENT, LINE).child(text).into_any_element(), w)
        }
        MdKind::Table => {
            let (text, w) = plain(line.text(doc), Ink::mono(t.text_primary));
            (row(CODE, LINE).child(text).into_any_element(), w)
        }
        MdKind::Rule | MdKind::Text => {
            let mut shown = Shown::default();
            shown.styled(line.text(doc), start, body, marks, t);
            let (text, w) = shown.done();
            (row(TEXT, LINE).child(text).into_any_element(), w)
        }
    };
    (el, Some(w))
}

/// DOC-041: a list item, `indent` spaces in: its mark, then its words 22 in.
fn item(indent: usize, mark: AnyElement, words: StyledText) -> AnyElement {
    let left = item_indent(indent);
    row(TEXT, LINE)
        .relative()
        .pl(fu(left + ITEM_IN))
        .child(div().absolute().left(fu(left)).top_0().size_full().child(mark))
        .child(words)
        .into_any_element()
}

/// DOC-041: a task's box, with a white tick on the accent when it's done.
fn task_box(done: bool, t: &Tokens) -> AnyElement {
    div()
        .absolute()
        .left(fu((ITEM_IN - BOX) / 2.0 - 2.0))
        .top(fu((TEXT * LINE - BOX) / 2.0))
        .size(fu(BOX))
        .flex()
        .items_center()
        .justify_center()
        .rounded(fu(3.))
        .map(|d| {
            if done {
                d.bg(t.accent)
                    .child(icon(Icon::Check, 10., 3., t.text_on_accent).size(fu(10.)))
            } else {
                d.border(fu(1.5)).border_color(t.border_strong)
            }
        })
        .into_any_element()
}

/// DOC-047: a line of the raw markdown, `text` at byte `src` of the doc:
/// mono 13.5, marks and all, blank lines whole.
pub fn raw_line(text: &str, src: usize, t: &Tokens) -> (AnyElement, Words) {
    let mut shown = Shown::default();
    shown.plain(text, src, Ink::mono(t.text_primary));
    let (text, w) = shown.done();
    (row(RAW, LINE).child(text).into_any_element(), w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::markdown::md_lines;

    fn shown(text: &str, marks: bool) -> String {
        let t = Tokens::LIGHT;
        styled(text, Ink::body(&t), marks, &t).0
    }

    #[test]
    fn doc_040_hides_marks_off_the_carets_line() {
        assert_eq!(shown("a **b** and [c](d)", false), "a b and c");
        assert_eq!(shown("a **b** and [c](d)", true), "a **b** and [c](d)");
    }

    #[test]
    fn doc_041_styles_words_by_their_marks() {
        let t = Tokens::LIGHT;
        let (_, runs) = styled("a **b** `c` [d](e) ~~f~~", Ink::body(&t), false, &t);
        let looks: Vec<(usize, f32, bool, bool, bool)> = runs
            .iter()
            .map(|r| {
                (
                    r.len,
                    r.font.weight.0,
                    r.background_color.is_some(),
                    r.color == t.accent.into(),
                    r.strikethrough.is_some(),
                )
            })
            .collect();
        assert_eq!(
            looks,
            vec![
                (2, 400.0, false, false, false),
                (1, 650.0, false, false, false),
                (1, 400.0, false, false, false),
                (1, 400.0, true, false, false),
                (1, 400.0, false, false, false),
                (1, 400.0, false, true, false),
                (1, 400.0, false, false, false),
                (1, 400.0, false, false, true),
            ]
        );
        assert_eq!(runs[3].font.family.as_ref(), fonts::mono(), "code is mono");
    }

    #[test]
    fn doc_041_headings_and_lists_sit_as_the_spec_says() {
        assert_eq!(heading_look(1), (26.0, 1.3, 0.0, FontWeight(650.0)));
        assert_eq!(heading_look(2), (18.0, 1.4, 8.0, FontWeight::SEMIBOLD));
        assert_eq!(heading_look(4).0, 16.0);
        assert_eq!(item_indent(0), 0.0);
        assert_eq!(item_indent(2), 22.0);
        assert_eq!(item_indent(5), 44.0);
    }

    /// A line's words' map, drawn with or without its marks.
    fn words_of(doc: &str, i: usize, marks: bool) -> Words {
        let t = Tokens::LIGHT;
        let lines = md_lines(doc);
        line(doc, &lines[i], marks, &t).1.unwrap()
    }

    #[test]
    fn doc_040_maps_what_a_line_shows_to_the_text() {
        let doc = "# T\n- a **b** c";
        // Off the caret's line, "a b c" is shown for "- a **b** c".
        let w = words_of(doc, 1, false);
        assert_eq!(w.to_src(0), 6, "after the bullet's marks");
        assert_eq!(w.to_src(2), 10, "b, past the hidden **");
        assert_eq!(w.to_src(5), 15, "the line's end");
        assert_eq!(w.to_shown(6), 0);
        assert_eq!(w.to_shown(9), 2, "inside the ** goes to b");
        assert_eq!(w.to_shown(10), 2);
        assert_eq!(w.to_shown(15), 5);
        // On it, everything shows: one to one.
        let w = words_of(doc, 1, true);
        for at in 4..=15 {
            assert_eq!(w.to_shown(at), at - 4);
            assert_eq!(w.to_src(at - 4), at);
        }
        assert_eq!(w.src_range(), Some(4..15));
    }

    #[test]
    fn doc_041_a_tab_is_drawn_as_spaces() {
        let doc = "```\n\tx\n```";
        let w = words_of(doc, 1, false);
        // `\tx` at 4 shows as "    x".
        assert_eq!(w.to_shown(4), 0);
        assert_eq!(w.to_shown(5), 4);
        assert_eq!(w.to_src(4), 5);
        assert_eq!(w.to_src(2), 4, "inside the tab's spaces: before it");
        assert_eq!(w.to_src(5), 6);
    }
}
