//! The editor's keys (DOC-043…DOC-046): what Return, Tab, ⌘B and ⌘I do to
//! the text, a task's box ticked, moves by character and word, and the
//! bindings, in the editor's own key context so they outrank the window
//! root's Tab and the board's keys.

use std::ops::Range;

use gpui::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui::{App, KeyBinding, actions};
use nodus_domain::markdown::{MdKind, MdLine, md_lines};
use unicode_segmentation::UnicodeSegmentation as _;

use super::history::Edit;
use crate::platform::Platform;

actions!(
    doc_editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteToLineStart,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        LineStart,
        LineEnd,
        SelectLineStart,
        SelectLineEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        Newline,
        PlainNewline,
        Indent,
        Outdent,
        Bold,
        Italic,
    ]
);

/// The editor's key context: its bindings outrank the window root's Tab
/// and the board's keys while it holds the keyboard (DOC-048).
pub const KEY_CONTEXT: &str = "DocEditor";

/// DOC-043…DOC-046: the editor's keys, ⌘ on a Mac and Ctrl elsewhere.
pub fn bind_keys(cx: &mut App) {
    let c = Some(KEY_CONTEXT);
    let mut keys = vec![
        KeyBinding::new("backspace", Backspace, c),
        KeyBinding::new("shift-backspace", Backspace, c),
        KeyBinding::new("delete", Delete, c),
        KeyBinding::new("left", Left, c),
        KeyBinding::new("right", Right, c),
        KeyBinding::new("up", Up, c),
        KeyBinding::new("down", Down, c),
        KeyBinding::new("shift-left", SelectLeft, c),
        KeyBinding::new("shift-right", SelectRight, c),
        KeyBinding::new("shift-up", SelectUp, c),
        KeyBinding::new("shift-down", SelectDown, c),
        KeyBinding::new("home", LineStart, c),
        KeyBinding::new("end", LineEnd, c),
        KeyBinding::new("shift-home", SelectLineStart, c),
        KeyBinding::new("shift-end", SelectLineEnd, c),
        KeyBinding::new("enter", Newline, c),
        KeyBinding::new("shift-enter", PlainNewline, c),
        KeyBinding::new("tab", Indent, c),
        KeyBinding::new("shift-tab", Outdent, c),
    ];
    if Platform::CURRENT.is_mac() {
        keys.extend([
            KeyBinding::new("cmd-b", Bold, c),
            KeyBinding::new("cmd-i", Italic, c),
            KeyBinding::new("cmd-a", SelectAll, c),
            KeyBinding::new("cmd-c", Copy, c),
            KeyBinding::new("cmd-x", Cut, c),
            KeyBinding::new("cmd-v", Paste, c),
            KeyBinding::new("cmd-z", Undo, c),
            KeyBinding::new("cmd-shift-z", Redo, c),
            KeyBinding::new("alt-backspace", DeleteWordLeft, c),
            KeyBinding::new("cmd-backspace", DeleteToLineStart, c),
            KeyBinding::new("alt-left", WordLeft, c),
            KeyBinding::new("alt-right", WordRight, c),
            KeyBinding::new("alt-shift-left", SelectWordLeft, c),
            KeyBinding::new("alt-shift-right", SelectWordRight, c),
            KeyBinding::new("cmd-left", LineStart, c),
            KeyBinding::new("cmd-right", LineEnd, c),
            KeyBinding::new("cmd-shift-left", SelectLineStart, c),
            KeyBinding::new("cmd-shift-right", SelectLineEnd, c),
            KeyBinding::new("cmd-up", DocStart, c),
            KeyBinding::new("cmd-down", DocEnd, c),
            KeyBinding::new("cmd-shift-up", SelectDocStart, c),
            KeyBinding::new("cmd-shift-down", SelectDocEnd, c),
        ]);
    } else {
        keys.extend([
            KeyBinding::new("ctrl-b", Bold, c),
            KeyBinding::new("ctrl-i", Italic, c),
            KeyBinding::new("ctrl-a", SelectAll, c),
            KeyBinding::new("ctrl-c", Copy, c),
            KeyBinding::new("ctrl-x", Cut, c),
            KeyBinding::new("ctrl-v", Paste, c),
            KeyBinding::new("ctrl-z", Undo, c),
            KeyBinding::new("ctrl-shift-z", Redo, c),
            KeyBinding::new("ctrl-backspace", DeleteWordLeft, c),
            KeyBinding::new("ctrl-left", WordLeft, c),
            KeyBinding::new("ctrl-right", WordRight, c),
            KeyBinding::new("ctrl-shift-left", SelectWordLeft, c),
            KeyBinding::new("ctrl-shift-right", SelectWordRight, c),
            KeyBinding::new("ctrl-home", DocStart, c),
            KeyBinding::new("ctrl-end", DocEnd, c),
            KeyBinding::new("ctrl-shift-home", SelectDocStart, c),
            KeyBinding::new("ctrl-shift-end", SelectDocEnd, c),
            // DOC-046: Ctrl+Y redoes too.
            KeyBinding::new("ctrl-y", Redo, c),
        ]);
    }
    cx.bind_keys(keys);
}

/// What a key does to the text: its edits, each to the text the one before
/// left, and the selection after them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub edits: Vec<Edit>,
    pub sel: Range<usize>,
}

impl Change {
    fn one(edit: Edit, sel: Range<usize>) -> Self {
        Self { edits: vec![edit], sel }
    }

    /// `text` becoming `new`, as one edit.
    fn to(text: &str, new: &str, sel: Range<usize>) -> Option<Self> {
        Edit::between(text, new).map(|edit| Self::one(edit, sel))
    }
}

/// The index of the line holding byte `at` (a line's end counts as its own).
pub fn line_index(lines: &[MdLine], at: usize) -> usize {
    lines
        .iter()
        .position(|l| at <= l.range.end)
        .unwrap_or(lines.len().saturating_sub(1))
}

fn is_item(kind: MdKind) -> bool {
    matches!(
        kind,
        MdKind::Bullet { .. } | MdKind::Task { .. } | MdKind::Numbered { .. }
    )
}

/// The spaces and tabs a line starts with.
fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// DOC-043: the mark the item after this one starts with, at its indent:
/// the same bullet, an empty task, or the next number.
fn next_mark(kind: MdKind, lead: &str) -> String {
    let indent = indent_of(lead);
    let mark = lead[indent.len()..].trim_end();
    let bullet = mark.chars().next().unwrap_or('-');
    match kind {
        MdKind::Task { .. } => format!("{indent}{bullet} [ ] "),
        MdKind::Numbered { .. } => {
            let digits: String = mark.chars().take_while(char::is_ascii_digit).collect();
            let next = digits.parse::<u64>().map_or(1, |n| n + 1);
            format!("{indent}{next}. ")
        }
        _ => format!("{indent}{bullet} "),
    }
}

/// DOC-043: Return (or ⇧Return, `plain`) over the selection. After a list
/// item's marks the next line starts with the next item's; on an empty item
/// the mark goes and the line stays, empty, ending the list. In a fence the
/// next line keeps the line's indent.
pub fn newline(text: &str, sel: Range<usize>, plain: bool) -> Change {
    let lines = md_lines(text);
    let line = &lines[line_index(&lines, sel.start)];
    let col = sel.start - line.range.start;
    let (lead, rest) = line.split(text);
    let insert = |after: String| {
        let caret = sel.start + 1 + after.len();
        Change::one(Edit::replace(text, sel.clone(), format!("\n{after}")), caret..caret)
    };
    if plain {
        return insert(String::new());
    }
    match line.kind {
        kind if is_item(kind) && col >= line.content => {
            let empty = rest.trim().is_empty() && sel.is_empty() && sel.end == line.range.end;
            if empty {
                let start = line.range.start;
                Change::one(Edit::replace(text, line.range.clone(), ""), start..start)
            } else {
                insert(next_mark(kind, lead))
            }
        }
        MdKind::Fence | MdKind::Code => insert(indent_of(line.text(text)).to_owned()),
        _ => insert(String::new()),
    }
}

/// Where byte `at` goes when `len` bytes go in (positive) or out at `start`.
fn shifted(at: usize, start: usize, len: isize) -> usize {
    if len >= 0 {
        if at > start { at + len as usize } else { at }
    } else {
        let gone = (-len) as usize;
        if at <= start {
            at
        } else if at <= start + gone {
            start
        } else {
            at - gone
        }
    }
}

/// DOC-043: Tab and ⇧Tab on list items: the items the selection is on go
/// 2 spaces in or out. None when it's on no item.
pub fn indent(text: &str, sel: Range<usize>, out: bool) -> Option<Change> {
    let lines = md_lines(text);
    let first = line_index(&lines, sel.start);
    let last = line_index(&lines, sel.end).max(first);
    let items: Vec<&MdLine> = lines[first..=last].iter().filter(|l| is_item(l.kind)).collect();
    if items.is_empty() {
        return None;
    }
    let mut new = text.to_owned();
    let (mut a, mut b) = (sel.start, sel.end);
    // From the last line up, so the earlier lines' places hold.
    for line in items.iter().rev() {
        let start = line.range.start;
        let len: isize = if out {
            let lead = line.text(text).bytes().take(2).take_while(|c| *c == b' ').count();
            new.replace_range(start..start + lead, "");
            -(lead as isize)
        } else {
            new.insert_str(start, "  ");
            2
        };
        a = shifted(a, start, len);
        b = shifted(b, start, len);
    }
    Change::to(text, &new, a..b)
}

/// How many `c` run up to byte `at` and from it.
fn run_before(text: &str, at: usize, c: u8) -> usize {
    text.as_bytes()[..at].iter().rev().take_while(|b| **b == c).count()
}

fn run_after(text: &str, at: usize, c: u8) -> usize {
    text.as_bytes()[at..].iter().take_while(|b| **b == c).count()
}

/// Whether runs of a mark's character either side of words make that mark:
/// `**` takes two or more, `*` (or `_`) one or three (bold and italic).
fn wraps(n: usize, before: usize, after: usize) -> bool {
    if n == 2 {
        before >= 2 && after >= 2
    } else {
        matches!(before, 1 | 3) && matches!(after, 1 | 3)
    }
}

/// DOC-045: ⌘B (`**`) and ⌘I (`*`) wrap the selection in the mark, spaces
/// at its ends left out; a selection already wrapped so (inside or out) is
/// unwrapped. With no selection the pair goes in with the caret between.
pub fn wrap(text: &str, sel: Range<usize>, mark: &str) -> Change {
    let n = mark.len();
    let (mut s, mut e) = (sel.start, sel.end);
    while s < e && text[s..e].starts_with(char::is_whitespace) {
        s += text[s..].chars().next().map_or(1, char::len_utf8);
    }
    while e > s && text[s..e].ends_with(char::is_whitespace) {
        e -= text[..e].chars().next_back().map_or(1, char::len_utf8);
    }
    if s == e {
        let at = sel.end;
        let caret = at + n;
        return Change::one(Edit::replace(text, at..at, format!("{mark}{mark}")), caret..caret);
    }
    let chars: &[u8] = if n == 1 { b"*_" } else { b"*" };
    for &c in chars {
        // The marks just outside the selection.
        let (before, after) = (run_before(text, s, c), run_after(text, e, c));
        if wraps(n, before, after) {
            let mut new = text.to_owned();
            new.replace_range(e..e + n, "");
            new.replace_range(s - n..s, "");
            return Change::to(text, &new, s - n..e - n).expect("marks went");
        }
        // The marks just inside it.
        if e - s > 2 * n {
            let (inner_before, inner_after) = (run_after(text, s, c), run_before(text, e, c));
            if wraps(n, inner_before, inner_after) {
                let mut new = text.to_owned();
                new.replace_range(e - n..e, "");
                new.replace_range(s..s + n, "");
                return Change::to(text, &new, s..e - 2 * n).expect("marks went");
            }
        }
    }
    let mut new = text.to_owned();
    new.insert_str(e, mark);
    new.insert_str(s, mark);
    Change::to(text, &new, s + n..e + n).expect("marks came")
}

/// DOC-044: a task's box ticked or unticked: `[ ]` ↔ `[x]`.
pub fn toggle_task(text: &str, line: &MdLine) -> Option<Edit> {
    let MdKind::Task { done, .. } = line.kind else {
        return None;
    };
    let (lead, _) = line.split(text);
    let at = line.range.start + lead.find('[')? + 1;
    Some(Edit::replace(text, at..at + 1, if done { " " } else { "x" }))
}

/// The start of the character (a grapheme) before byte `at`.
pub fn prev_char(text: &str, at: usize) -> usize {
    text[..at].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
}

/// The end of the character after byte `at`.
pub fn next_char(text: &str, at: usize) -> usize {
    text[at..].graphemes(true).next().map_or(at, |g| at + g.len())
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

/// The start of the word before byte `at` (⌥←), past spaces and marks.
pub fn prev_word(text: &str, at: usize) -> usize {
    text[..at]
        .split_word_bound_indices()
        .rev()
        .find(|(_, w)| is_word(w))
        .map_or(0, |(i, _)| i)
}

/// The end of the word after byte `at` (⌥→).
pub fn next_word(text: &str, at: usize) -> usize {
    text[at..]
        .split_word_bound_indices()
        .find(|(_, w)| is_word(w))
        .map_or(text.len(), |(i, w)| at + i + w.len())
}

/// The word around byte `at` (a double-click), or the character there.
pub fn word_at(text: &str, at: usize) -> Range<usize> {
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let line = &text[line_start..line_end];
    let col = at - line_start;
    line.split_word_bound_indices()
        .find(|(i, w)| *i <= col && col < i + w.len())
        .or_else(|| {
            line.split_word_bound_indices()
                .next_back()
                .filter(|(i, w)| col == i + w.len())
        })
        .map_or(at..at, |(i, w)| line_start + i..line_start + i + w.len())
}

/// The line around byte `at`, its line break included (a triple-click).
pub fn line_at(text: &str, at: usize) -> Range<usize> {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i + 1);
    start..end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text after a change, with `|` at the caret (or `[`…`]` around
    /// the selection).
    fn after(text: &str, c: &Change) -> String {
        let mut t = text.to_owned();
        for e in &c.edits {
            e.apply(&mut t);
        }
        if c.sel.is_empty() {
            t.insert(c.sel.start, '|');
        } else {
            t.insert(c.sel.end, ']');
            t.insert(c.sel.start, '[');
        }
        t
    }

    /// `text` with `|` at the caret (or `[`…`]` around the selection), split.
    fn at(marked: &str) -> (String, Range<usize>) {
        if let Some(c) = marked.find('|') {
            return (marked.replacen('|', "", 1), c..c);
        }
        let s = marked.find('[').unwrap();
        let e = marked.find(']').unwrap() - 1;
        (marked.replacen('[', "", 1).replacen(']', "", 1), s..e)
    }

    fn enter(marked: &str) -> String {
        let (text, sel) = at(marked);
        after(&text, &newline(&text, sel, false))
    }

    #[test]
    fn doc_043_return_continues_a_list() {
        assert_eq!(enter("- one|"), "- one\n- |");
        assert_eq!(enter("* one|"), "* one\n* |");
        assert_eq!(enter("+ one|\n+ two"), "+ one\n+ |\n+ two");
        assert_eq!(enter("  - nested|"), "  - nested\n  - |", "at the item's indent");
        assert_eq!(enter("- [x] done|"), "- [x] done\n- [ ] |", "a task, unticked");
        assert_eq!(enter("3. third|"), "3. third\n4. |");
        assert_eq!(enter("9. ninth|"), "9. ninth\n10. |");
        // Mid-item, the rest goes on with the new item.
        assert_eq!(enter("- one| two"), "- one\n- | two");
    }

    #[test]
    fn doc_043_return_on_an_empty_item_ends_the_list() {
        assert_eq!(enter("- one\n- |"), "- one\n|");
        assert_eq!(enter("- one\n  - |"), "- one\n|");
        assert_eq!(enter("- [ ] a\n- [ ] |"), "- [ ] a\n|");
        assert_eq!(enter("1. a\n2. |"), "1. a\n|");
        // Then a plain line follows.
        assert_eq!(enter("- one\n|"), "- one\n\n|");
    }

    #[test]
    fn doc_043_return_elsewhere() {
        assert_eq!(enter("plain|"), "plain\n|");
        assert_eq!(enter("# Head|"), "# Head\n|");
        assert_eq!(
            enter("```\n    code|\n```"),
            "```\n    code\n    |\n```",
            "a fence keeps the indent"
        );
        assert_eq!(enter("|- one"), "\n|- one", "before the marks it's a plain line");
        assert_eq!(enter("- [one] two"), "- \n- | two", "over a selection");
        // ⇧Return starts a plain line.
        let (text, sel) = at("- one|");
        assert_eq!(after(&text, &newline(&text, sel, true)), "- one\n|");
    }

    fn tab(marked: &str, out: bool) -> Option<String> {
        let (text, sel) = at(marked);
        indent(&text, sel, out).map(|c| after(&text, &c))
    }

    #[test]
    fn doc_043_tab_indents_and_outdents_list_items() {
        assert_eq!(tab("- one|", false).as_deref(), Some("  - one|"));
        assert_eq!(tab("  - one|", true).as_deref(), Some("- one|"));
        assert_eq!(tab(" - one|", true).as_deref(), Some("- one|"));
        assert_eq!(tab("- one|", true), None, "nothing to take out");
        assert_eq!(tab("plain|", false), None, "not on an item");
        // A selection over several items moves them all.
        assert_eq!(tab("- [a\n- b]\nc", false).as_deref(), Some("  - [a\n  - b]\nc"));
    }

    fn bold(marked: &str) -> String {
        let (text, sel) = at(marked);
        after(&text, &wrap(&text, sel, "**"))
    }

    fn italic(marked: &str) -> String {
        let (text, sel) = at(marked);
        after(&text, &wrap(&text, sel, "*"))
    }

    #[test]
    fn doc_045_cmd_b_and_cmd_i_wrap_the_selection() {
        assert_eq!(bold("a [word] b"), "a **[word]** b");
        assert_eq!(italic("a [word] b"), "a *[word]* b");
        assert_eq!(bold("a [word ]b"), "a **[word]** b", "a space at its end stays out");
        // Already wrapped: unwrapped, from outside or in.
        assert_eq!(bold("a **[word]** b"), "a [word] b");
        assert_eq!(bold("a [**word**] b"), "a [word] b");
        assert_eq!(italic("a *[word]* b"), "a [word] b");
        assert_eq!(italic("a _[word]_ b"), "a [word] b");
        // Bold isn't italic's, nor italic bold's.
        assert_eq!(italic("a **[word]** b"), "a ***[word]*** b");
        assert_eq!(italic("a ***[word]*** b"), "a **[word]** b");
        assert_eq!(bold("a *[word]* b"), "a ***[word]*** b");
        // No selection: the pair, the caret between.
        assert_eq!(bold("a |b"), "a **|**b");
        assert_eq!(italic("a |b"), "a *|*b");
    }

    #[test]
    fn doc_044_a_tasks_box_ticks_and_unticks() {
        let text = "- [ ] one\n  * [x] two\n- three";
        let lines = md_lines(text);
        let tick = |i: usize| {
            let mut t = text.to_owned();
            toggle_task(text, &lines[i]).unwrap().apply(&mut t);
            t
        };
        assert_eq!(tick(0), "- [x] one\n  * [x] two\n- three");
        assert_eq!(tick(1), "- [ ] one\n  * [ ] two\n- three");
        assert_eq!(toggle_task(text, &lines[2]), None, "not a task");
    }

    #[test]
    fn moves_by_character_and_word() {
        let text = "café **bold** 👍🏽 end";
        assert_eq!(prev_char(text, 5), 3, "é is one character");
        assert_eq!(next_char(text, 3), 5);
        let thumb = text.find('👍').unwrap();
        assert_eq!(next_char(text, thumb), thumb + "👍🏽".len(), "with its skin tone");
        assert_eq!(prev_word(text, text.len()), text.len() - 3);
        assert_eq!(prev_word(text, 13), 8, "past the marks");
        assert_eq!(next_word(text, 5), 12);
        assert_eq!(word_at(text, 9), 8..12);
        assert_eq!(line_at("a\nbc\nd", 3), 2..5);
        assert_eq!(line_at("a\nbc", 3), 2..4);
    }
}
