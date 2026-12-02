//! A doc's undo history (DOC-046): its own, 100 steps, kept in memory while
//! the app runs. Typing with less than 900 ms between keys is one step, and
//! so is each other edit, each change read from the file (DOC-053), and
//! everything its Claude changed in one turn (DOC-101).

use std::ops::Range;

/// DOC-046: the steps kept.
pub const STEPS: usize = 100;
/// DOC-046: keys closer than this are one step of typing.
pub const TYPING_MS: f64 = 900.0;

/// One replacement in the text: `old`, at byte `at`, became `new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub at: usize,
    pub old: String,
    pub new: String,
}

impl Edit {
    /// `range` of `text` replaced by `new`.
    pub fn replace(text: &str, range: Range<usize>, new: impl Into<String>) -> Self {
        Self {
            at: range.start,
            old: text[range].to_owned(),
            new: new.into(),
        }
    }

    /// The smallest edit that turns `old` into `new`: what's the same at
    /// either end left out. None when they're the same.
    pub fn between(old: &str, new: &str) -> Option<Self> {
        if old == new {
            return None;
        }
        let mut head = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(head) || !new.is_char_boundary(head) {
            head -= 1;
        }
        let room = old.len().min(new.len()) - head;
        let mut tail = old
            .bytes()
            .rev()
            .zip(new.bytes().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        while !old.is_char_boundary(old.len() - tail) || !new.is_char_boundary(new.len() - tail) {
            tail -= 1;
        }
        Some(Self {
            at: head,
            old: old[head..old.len() - tail].to_owned(),
            new: new[head..new.len() - tail].to_owned(),
        })
    }

    pub fn apply(&self, text: &mut String) {
        text.replace_range(self.at..self.at + self.old.len(), &self.new);
    }

    fn inverse(&self) -> Self {
        Self {
            at: self.at,
            old: self.new.clone(),
            new: self.old.clone(),
        }
    }
}

/// What kind of change a step is: typing joins the typing before it, and
/// a change its Claude made joins the one before it in the same turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Typing,
    Other,
    /// Its Claude's, in turn `n` (DOC-101).
    Claude(u64),
}

/// One step back: its edits in the order they were made, and the
/// selection before and after them.
#[derive(Debug, Clone)]
struct Step {
    edits: Vec<Edit>,
    before: Range<usize>,
    after: Range<usize>,
    kind: Kind,
    at: f64,
}

#[derive(Debug, Clone, Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl History {
    /// Edits just made (each to the text the one before left), the
    /// selection before and after them, at `now` (ms). Undone steps can't
    /// be redone after it.
    pub fn record(&mut self, edits: Vec<Edit>, before: Range<usize>, after: Range<usize>, kind: Kind, now: f64) {
        if edits.is_empty() {
            return;
        }
        self.redo.clear();
        let joins = |last: &Step| match kind {
            Kind::Typing => last.kind == Kind::Typing && now - last.at < TYPING_MS,
            Kind::Claude(_) => last.kind == kind,
            Kind::Other => false,
        };
        if let Some(last) = self.undo.last_mut()
            && joins(last)
        {
            last.edits.extend(edits);
            last.after = after;
            last.at = now;
            return;
        }
        self.undo.push(Step {
            edits,
            before,
            after,
            kind,
            at: now,
        });
        if self.undo.len() > STEPS {
            self.undo.remove(0);
        }
    }

    /// The last step taken back: `text` as it was, and the selection then.
    pub fn undo(&mut self, text: &mut String) -> Option<Range<usize>> {
        let step = self.undo.pop()?;
        for edit in step.edits.iter().rev() {
            edit.inverse().apply(text);
        }
        let sel = step.before.clone();
        self.redo.push(step);
        Some(sel)
    }

    /// The last step undone, made again.
    pub fn redo(&mut self, text: &mut String) -> Option<Range<usize>> {
        let mut step = self.redo.pop()?;
        for edit in &step.edits {
            edit.apply(text);
        }
        let sel = step.after.clone();
        // A step redone doesn't join the typing after it.
        step.kind = Kind::Other;
        self.undo.push(step);
        Some(sel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(h: &mut History, text: &mut String, s: &str, now: f64) {
        let at = text.len();
        let edit = Edit::replace(text, at..at, s);
        edit.apply(text);
        h.record(vec![edit], at..at, text.len()..text.len(), Kind::Typing, now);
    }

    #[test]
    fn doc_046_typing_within_900_ms_is_one_step() {
        let mut h = History::default();
        let mut text = String::from("# A");
        typed(&mut h, &mut text, "b", 0.0);
        typed(&mut h, &mut text, "c", 500.0);
        typed(&mut h, &mut text, "d", 1300.0);
        // A pause of 900 ms or more starts a step.
        typed(&mut h, &mut text, "e", 2200.0);
        assert_eq!(text, "# Abcde");
        assert_eq!(h.undo(&mut text), Some(6..6));
        assert_eq!(text, "# Abcd");
        assert_eq!(h.undo(&mut text), Some(3..3));
        assert_eq!(text, "# A");
        assert_eq!(h.undo(&mut text), None);
        // ⇧⌘Z makes them again.
        assert_eq!(h.redo(&mut text), Some(6..6));
        assert_eq!(h.redo(&mut text), Some(7..7));
        assert_eq!(text, "# Abcde");
        assert_eq!(h.redo(&mut text), None);
    }

    #[test]
    fn doc_046_each_other_edit_is_a_step_and_a_new_edit_ends_redo() {
        let mut h = History::default();
        let mut text = String::from("ab");
        let wrap = Edit::replace(&text, 0..2, "**ab**");
        wrap.apply(&mut text);
        h.record(vec![wrap], 0..2, 2..4, Kind::Other, 0.0);
        typed(&mut h, &mut text, "!", 10.0);
        assert_eq!(text, "**ab**!");
        h.undo(&mut text);
        assert_eq!(text, "**ab**", "the typing isn't part of the wrap");
        h.undo(&mut text);
        assert_eq!(text, "ab");
        h.redo(&mut text);
        typed(&mut h, &mut text, "?", 20.0);
        assert_eq!(h.redo(&mut text), None, "a new edit ends what could be redone");
    }

    #[test]
    fn doc_101_one_turn_of_its_claude_is_one_step() {
        let mut h = History::default();
        let mut text = String::from("a\nb");
        let claude = |h: &mut History, text: &mut String, new: &str, turn: u64, now: f64| {
            let edit = Edit::between(text, new).unwrap();
            edit.apply(text);
            h.record(vec![edit], 0..0, 0..0, Kind::Claude(turn), now);
        };
        claude(&mut h, &mut text, "a\nB", 1, 0.0);
        // However long it takes between its edits.
        claude(&mut h, &mut text, "A\nB\nc", 1, 60_000.0);
        typed(&mut h, &mut text, "!", 61_000.0);
        claude(&mut h, &mut text, "A\nB\nc!\nd", 2, 62_000.0);
        h.undo(&mut text);
        assert_eq!(text, "A\nB\nc!", "turn 2");
        h.undo(&mut text);
        assert_eq!(text, "A\nB\nc", "the typing");
        h.undo(&mut text);
        assert_eq!(text, "a\nb", "all of turn 1 at once");
        // Redone, a turn doesn't take the next one in.
        h.redo(&mut text);
        claude(&mut h, &mut text, "A\nB\nc\nz", 1, 63_000.0);
        h.undo(&mut text);
        assert_eq!(text, "A\nB\nc");
    }

    #[test]
    fn doc_046_keeps_100_steps() {
        let mut h = History::default();
        let mut text = String::new();
        for i in 0..150 {
            let at = text.len();
            let edit = Edit::replace(&text, at..at, "x");
            edit.apply(&mut text);
            h.record(vec![edit], at..at, at + 1..at + 1, Kind::Other, f64::from(i));
        }
        let mut undone = 0;
        while h.undo(&mut text).is_some() {
            undone += 1;
        }
        assert_eq!((undone, text.len()), (100, 50));
    }

    #[test]
    fn the_smallest_edit_between_two_texts() {
        assert_eq!(Edit::between("a\nb\nc", "a\nb\nc"), None);
        assert_eq!(
            Edit::between("a\nold\nc", "a\nnew!\nc"),
            Some(Edit {
                at: 2,
                old: "old".into(),
                new: "new!".into()
            })
        );
        // Never splits a character.
        let e = Edit::between("café", "cafè").unwrap();
        assert_eq!((e.at, e.old.as_str(), e.new.as_str()), (3, "é", "è"));
        let e = Edit::between("aaa", "aa").unwrap();
        let mut t = String::from("aaa");
        e.apply(&mut t);
        assert_eq!(t, "aa");
    }
}
