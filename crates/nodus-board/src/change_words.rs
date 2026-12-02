//! What a change made on the board, in one line for the pill over it when
//! a selection's ask changed the board (spec 26 ASK-086): `Moved 2 notes
//! and made them green`. Read from the turn's step in the history
//! ([`Change`]), so it says what was done, whatever Claude said.

use nodus_domain::{BoardDoc, BoardLink, BoardNode, BoardNote, BoardRail, BoardSection, BoardShape, BoardView};

use crate::drawing::{Change, Edit};

/// The most phrases a line has; more end it with `and more`.
const MOST: usize = 3;

/// What was done to some things, in the order a line says it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Verb {
    Moved,
    Resized,
    /// Made one colour, by its name; `None` when they went to several.
    Colored(Option<&'static str>),
    Restyled,
    Renamed,
    Rewrote,
    Added,
    Grouped,
    Ungrouped,
    Archived,
    Restored,
    Removed,
}

/// The things a change did one thing to: each thing's kind, as a word, and
/// its id.
type Things = Vec<(&'static str, String)>;

#[derive(Default)]
struct Phrases(Vec<(Verb, Things)>);

impl Phrases {
    fn add(&mut self, verb: Verb, word: &'static str, id: &str) {
        let at = match self.0.iter().position(|(v, _)| *v == verb) {
            Some(at) => at,
            None => {
                self.0.push((verb, Vec::new()));
                self.0.len() - 1
            }
        };
        let things = &mut self.0[at].1;
        if !things.iter().any(|(_, i)| i == id) {
            things.push((word, id.to_owned()));
        }
    }
}

/// `2 notes`, `2 notes and 1 card`; `4 things` for more kinds than two, or
/// for two in a line of several phrases (`plain`), where the `and` would
/// read as the line's own.
fn counted(things: &Things, plain: bool) -> String {
    let mut kinds: Vec<(&str, usize)> = Vec::new();
    for (word, _) in things {
        match kinds.iter_mut().find(|(w, _)| w == word) {
            Some((_, n)) => *n += 1,
            None => kinds.push((word, 1)),
        }
    }
    let one = |(word, n): &(&str, usize)| format!("{n} {word}{}", if *n == 1 { "" } else { "s" });
    match kinds.as_slice() {
        [kind] => one(kind),
        [a, b] if !plain => format!("{} and {}", one(a), one(b)),
        _ => format!(
            "{} {}",
            things.len(),
            if things.len() == 1 { "thing" } else { "things" }
        ),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn listed(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The edits whose thing was there before and after.
fn both<T>(edits: &[Edit<T>]) -> impl Iterator<Item = (&T, &T)> {
    edits.iter().filter_map(|(b, a)| b.as_ref().zip(a.as_ref()))
}

fn came<T>(edits: &[Edit<T>]) -> impl Iterator<Item = &T> {
    edits.iter().filter_map(|e| match e {
        (None, Some(a)) => Some(a),
        _ => None,
    })
}

fn went<T>(edits: &[Edit<T>]) -> impl Iterator<Item = &T> {
    edits.iter().filter_map(|e| match e {
        (Some(b), None) => Some(b),
        _ => None,
    })
}

/// Moved and resized, from where a thing is and its size.
fn placed(p: &mut Phrases, word: &'static str, id: &str, at: [(f64, f64); 2], size: [(Option<f64>, Option<f64>); 2]) {
    if at[0] != at[1] {
        p.add(Verb::Moved, word, id);
    }
    if size[0] != size[1] {
        p.add(Verb::Resized, word, id);
    }
}

fn notes(p: &mut Phrases, edits: &[Edit<BoardNote>]) {
    for (b, a) in both(edits) {
        placed(p, "note", &a.id, [(b.x, b.y), (a.x, a.y)], [(b.w, b.h), (a.w, a.h)]);
        if b.color != a.color {
            p.add(Verb::Colored(Some(a.color.as_str())), "note", &a.id);
        }
        if b.text != a.text {
            p.add(Verb::Rewrote, "note", &a.id);
        }
    }
    came(edits).for_each(|n| p.add(Verb::Added, "note", &n.id));
    went(edits).for_each(|n| p.add(Verb::Removed, "note", &n.id));
}

fn shape_word(s: &BoardShape) -> &'static str {
    if s.image.is_some() { "picture" } else { "shape" }
}

fn shapes(p: &mut Phrases, edits: &[Edit<BoardShape>]) {
    for (b, a) in both(edits) {
        let word = shape_word(a);
        placed(
            p,
            word,
            &a.id,
            [(b.x, b.y), (a.x, a.y)],
            [(Some(b.w), Some(b.h)), (Some(a.w), Some(a.h))],
        );
        if b.color != a.color {
            p.add(Verb::Colored(Some(a.color.as_str())), word, &a.id);
        }
        if b.style != a.style || b.kind != a.kind {
            p.add(Verb::Restyled, word, &a.id);
        }
        if b.text != a.text {
            p.add(Verb::Rewrote, word, &a.id);
        }
    }
    came(edits).for_each(|s| p.add(Verb::Added, shape_word(s), &s.id));
    went(edits).for_each(|s| p.add(Verb::Removed, shape_word(s), &s.id));
}

fn links(p: &mut Phrases, edits: &[Edit<BoardLink>]) {
    for (b, a) in both(edits) {
        if b.color != a.color {
            p.add(Verb::Colored(Some(a.color.as_str())), "link", &a.id);
        }
        if b.style != a.style {
            p.add(Verb::Restyled, "link", &a.id);
        }
        if b.label != a.label {
            p.add(Verb::Renamed, "link", &a.id);
        }
    }
    came(edits).for_each(|l| p.add(Verb::Added, "link", &l.id));
    went(edits).for_each(|l| p.add(Verb::Removed, "link", &l.id));
}

/// A card archived or restored also moves to or from the archive: that's
/// not said as a move.
fn cards(p: &mut Phrases, edits: &[Edit<BoardNode>]) {
    for (b, a) in both(edits) {
        let id = &a.session_id;
        match (b.archived, a.archived) {
            (false, true) => p.add(Verb::Archived, "card", id),
            (true, false) => p.add(Verb::Restored, "card", id),
            _ => placed(p, "card", id, [(b.x, b.y), (a.x, a.y)], [(b.w, b.h), (a.w, a.h)]),
        }
        if b.title != a.title {
            p.add(Verb::Renamed, "card", id);
        }
    }
}

fn views(p: &mut Phrases, edits: &[Edit<BoardView>]) {
    for (b, a) in both(edits) {
        placed(p, "view", &a.id, [(b.x, b.y), (a.x, a.y)], [(b.w, b.h), (a.w, a.h)]);
        if b.title != a.title {
            p.add(Verb::Renamed, "view", &a.id);
        }
    }
    went(edits).for_each(|v| p.add(Verb::Removed, "view", &v.id));
}

fn docs(p: &mut Phrases, edits: &[Edit<BoardDoc>]) {
    for (b, a) in both(edits) {
        placed(p, "doc", &a.id, [(b.x, b.y), (a.x, a.y)], [(b.w, b.h), (a.w, a.h)]);
    }
    went(edits).for_each(|d| p.add(Verb::Removed, "doc", &d.id));
}

fn frames(p: &mut Phrases, edits: &[Edit<BoardSection>]) {
    for (b, a) in both(edits) {
        placed(p, "frame", &a.id, [(b.x, b.y), (a.x, a.y)], [(b.w, b.h), (a.w, a.h)]);
        if b.color != a.color {
            p.add(Verb::Colored(Some(a.color.as_str())), "frame", &a.id);
        }
        if b.name != a.name {
            p.add(Verb::Renamed, "frame", &a.id);
        }
    }
    came(edits).for_each(|f| p.add(Verb::Added, "frame", &f.id));
    went(edits).for_each(|f| p.add(Verb::Removed, "frame", &f.id));
}

fn rails(p: &mut Phrases, edits: &[Edit<BoardRail>]) {
    for (b, a) in both(edits) {
        placed(
            p,
            "rail",
            &a.id,
            [(b.x, b.y), (a.x, a.y)],
            [(Some(b.w), Some(b.h)), (Some(a.w), Some(a.h))],
        );
        if b.name != a.name {
            p.add(Verb::Renamed, "rail", &a.id);
        }
    }
}

/// ASK-086: what `change` did, in one line: up to three phrases in a fixed
/// order (moved, resized, made a colour, restyled, renamed, rewrote, added,
/// grouped, ungrouped, archived, restored, removed), each with what it was
/// done to, counted by kind; `them` or `it` when that's what the phrase
/// before was done to; `and more` after the third. Things it changed in
/// ways a line doesn't name are `Changed 2 things`. `None` when it changed
/// nothing.
pub fn change_words(change: &Change) -> Option<String> {
    if change.is_empty() {
        return None;
    }
    let mut p = Phrases::default();
    notes(&mut p, &change.notes);
    cards(&mut p, &change.cards);
    views(&mut p, &change.views);
    docs(&mut p, &change.docs);
    shapes(&mut p, &change.shapes);
    frames(&mut p, &change.frames);
    rails(&mut p, &change.rails);
    links(&mut p, &change.links);
    for group in came(&change.groups) {
        for id in &group.members {
            p.add(Verb::Grouped, "thing", id);
        }
    }
    for group in went(&change.groups) {
        for id in &group.members {
            p.add(Verb::Ungrouped, "thing", id);
        }
    }
    // One colour each: several colours of one verb are `recoloured`.
    let mut phrases: Vec<(Verb, Things)> = Vec::new();
    for (verb, things) in p.0 {
        match (&verb, phrases.iter_mut().find(|(v, _)| matches!(v, Verb::Colored(_)))) {
            (Verb::Colored(_), Some((v, all))) => {
                *v = Verb::Colored(None);
                all.extend(things);
            }
            _ => phrases.push((verb, things)),
        }
    }
    phrases.sort_by(|a, b| a.0.cmp(&b.0));
    if phrases.is_empty() {
        let n = change.touched().len().max(1);
        return Some(format!("Changed {n} {}", if n == 1 { "thing" } else { "things" }));
    }
    let more = phrases.len() > MOST;
    let plain = phrases.len() > 1;
    let mut parts: Vec<String> = Vec::new();
    let mut last: Option<Vec<&str>> = None;
    for (verb, things) in phrases.iter().take(MOST) {
        let mut ids: Vec<&str> = things.iter().map(|(_, id)| id.as_str()).collect();
        ids.sort_unstable();
        let what = if last.as_ref() == Some(&ids) {
            if ids.len() == 1 {
                "it".to_owned()
            } else {
                "them".to_owned()
            }
        } else {
            counted(things, plain)
        };
        parts.push(match verb {
            Verb::Moved => format!("moved {what}"),
            Verb::Resized => format!("resized {what}"),
            Verb::Colored(Some(color)) => format!("made {what} {color}"),
            Verb::Colored(None) => format!("recoloured {what}"),
            Verb::Restyled => format!("restyled {what}"),
            Verb::Renamed => format!("renamed {what}"),
            Verb::Rewrote => format!("rewrote {what}"),
            Verb::Added => format!("added {what}"),
            Verb::Grouped => format!("grouped {what}"),
            Verb::Ungrouped => format!("ungrouped {what}"),
            Verb::Archived => format!("archived {what}"),
            Verb::Restored => format!("restored {what}"),
            Verb::Removed => format!("removed {what}"),
        });
        last = Some(ids);
    }
    if more {
        parts.push("more".to_owned());
    }
    let line = listed(&parts);
    let mut chars = line.chars();
    Some(
        chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use nodus_domain::{FolderColor, InkColor};
    use serde_json::json;

    use super::*;

    fn note(id: &str, x: f64, color: FolderColor) -> BoardNote {
        BoardNote {
            id: id.into(),
            text: "Done: cart badge".into(),
            color,
            x,
            y: 0.0,
            w: None,
            h: None,
            session_id: None,
            from: None,
            from_project: None,
            from_title: None,
            created_at: 0.0,
            extra: serde_json::Map::new(),
        }
    }

    fn card(id: &str, x: f64, archived: bool) -> BoardNode {
        serde_json::from_value(json!({ "sessionId": id, "x": x, "y": 0, "archived": archived, "createdAt": 0 }))
            .unwrap()
    }

    fn shape(id: &str, color: InkColor) -> BoardShape {
        serde_json::from_value(json!({
            "id": id, "kind": "rect", "x": 0, "y": 0, "w": 100, "h": 60, "color": color.as_str(), "createdAt": 0
        }))
        .unwrap()
    }

    #[test]
    fn ask_086_moved_and_made_them_green() {
        let change = Change {
            notes: vec![
                (
                    Some(note("a", 0.0, FolderColor::Yellow)),
                    Some(note("a", 400.0, FolderColor::Green)),
                ),
                (
                    Some(note("b", 0.0, FolderColor::Yellow)),
                    Some(note("b", 640.0, FolderColor::Green)),
                ),
            ],
            ..Change::default()
        };
        assert_eq!(
            change_words(&change).as_deref(),
            Some("Moved 2 notes and made them green")
        );
    }

    #[test]
    fn ask_086_each_phrase_counts_what_it_did_by_kind() {
        let change = Change {
            notes: vec![
                (
                    Some(note("a", 0.0, FolderColor::Yellow)),
                    Some(note("a", 400.0, FolderColor::Yellow)),
                ),
                (
                    Some(note("b", 0.0, FolderColor::Yellow)),
                    Some(note("b", 640.0, FolderColor::Yellow)),
                ),
            ],
            // Archived: it went to the archive, which isn't said as a move.
            cards: vec![(Some(card("c", 0.0, false)), Some(card("c", -900.0, true)))],
            ..Change::default()
        };
        assert_eq!(
            change_words(&change).as_deref(),
            Some("Moved 2 notes and archived 1 card")
        );
        let one = Change {
            shapes: vec![(Some(shape("s", InkColor::Graphite)), Some(shape("s", InkColor::Green)))],
            ..Change::default()
        };
        assert_eq!(change_words(&one).as_deref(), Some("Made 1 shape green"));
    }

    #[test]
    fn ask_086_two_kinds_in_one_phrase_and_things_in_several() {
        let moved = Change {
            notes: vec![(
                Some(note("a", 0.0, FolderColor::Yellow)),
                Some(note("a", 9.0, FolderColor::Yellow)),
            )],
            cards: vec![(Some(card("c", 0.0, false)), Some(card("c", 9.0, false)))],
            ..Change::default()
        };
        assert_eq!(change_words(&moved).as_deref(), Some("Moved 1 note and 1 card"));
        let mut more = moved.clone();
        more.shapes = vec![(None, Some(shape("s", InkColor::Blue)))];
        assert_eq!(change_words(&more).as_deref(), Some("Moved 2 things and added 1 shape"));
    }

    #[test]
    fn ask_086_several_colours_are_recoloured_and_a_fourth_phrase_is_more() {
        let change = Change {
            notes: vec![
                (
                    Some(note("a", 0.0, FolderColor::Yellow)),
                    Some(note("a", 0.0, FolderColor::Green)),
                ),
                (
                    Some(note("b", 0.0, FolderColor::Yellow)),
                    Some(note("b", 0.0, FolderColor::Blue)),
                ),
            ],
            ..Change::default()
        };
        assert_eq!(change_words(&change).as_deref(), Some("Recoloured 2 notes"));
        let busy = Change {
            notes: vec![
                (
                    Some(note("a", 0.0, FolderColor::Yellow)),
                    Some(note("a", 5.0, FolderColor::Green)),
                ),
                (None, Some(note("n", 0.0, FolderColor::Yellow))),
                (Some(note("gone", 0.0, FolderColor::Yellow)), None),
            ],
            cards: vec![(Some(card("c", 0.0, false)), Some(card("c", -900.0, true)))],
            ..Change::default()
        };
        assert_eq!(
            change_words(&busy).as_deref(),
            Some("Moved 1 note, made it green, added 1 note and more")
        );
    }

    #[test]
    fn ask_086_nothing_changed_says_nothing() {
        assert_eq!(change_words(&Change::default()), None);
        // Only put in a frame: no phrase for it.
        let mut framed = card("c", 0.0, false);
        framed.section_id = Some("f".into());
        let change = Change {
            cards: vec![(Some(card("c", 0.0, false)), Some(framed))],
            ..Change::default()
        };
        assert_eq!(change_words(&change).as_deref(), Some("Changed 1 thing"));
    }
}
