//! A consultant on the board (25's part 3, CONS-050…): its card, kept in the
//! board's `state.json` beside its docs, what the card says, and the
//! consultations going on now, which draw a line from the asking session's
//! card to the consultant's.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::board::BoardNode;
use crate::consult::consultant_title;
use crate::hosted::{read, write};

/// A consultant's card on the board (CONS-050). The consultant itself is a
/// folder in Nodus's data folder; the card is only where it sits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConsultant {
    /// A lowercase v4 UUID.
    pub id: String,
    /// Its folder's name (CONS-002), which names its agent: `ux`.
    pub name: String,
    /// The card's top left, in board units, rounded.
    pub x: f64,
    pub y: f64,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardConsultant {
    /// CONS-055: a consultant's card, in board units.
    pub const W: f64 = 264.0;
    pub const H: f64 = 132.0;
    /// The most consultants a board keeps a card for.
    pub const MAX: usize = 100;

    /// The card's box.
    pub fn rect(&self) -> crate::board::Rect {
        crate::board::Rect {
            x: self.x,
            y: self.y,
            w: Self::W,
            h: Self::H,
        }
    }
}

/// A consultant's card as the board draws it (CONS-055): its record and
/// what its brain's first lines say (CONS-003).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsultantCard {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    /// Its brain's `Owner:` line, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Its brain's `Ask me about:` line, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topics: Option<String>,
    /// Its brain, the file its owner writes (CONS-001).
    pub brain: String,
}

impl ConsultantCard {
    /// CONS-031: its name as the board writes it, `UX` for `ux`.
    pub fn title(&self) -> String {
        consultant_title(&self.name)
    }

    pub fn rect(&self) -> crate::board::Rect {
        crate::board::Rect {
            x: self.x,
            y: self.y,
            w: BoardConsultant::W,
            h: BoardConsultant::H,
        }
    }
}

/// A consultation going on now (CONS-060): a session on the board whose
/// chat has a block consulting this consultant (CONS-036).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardConsult {
    /// The asking session.
    pub session: String,
    /// The consultant's name: `ux`.
    pub consultant: String,
}

/// CONS-055: the badge's letters: the first letter of each of its first two
/// words, else its first two letters, in capitals: `ux` is `UX`,
/// `api-design` is `AD`, `security` is `SE`.
pub fn consultant_initials(name: &str) -> String {
    let words: Vec<&str> = name.split('-').filter(|w| !w.is_empty()).collect();
    let letters: String = match words.as_slice() {
        [] => String::new(),
        [one] => one.chars().take(2).collect(),
        [first, second, ..] => first.chars().take(1).chain(second.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

/// CONS-057: the card's status line: `Idle`, `1 consulting now`,
/// `3 consulting now`.
pub fn consulting_line(count: usize) -> String {
    if count == 0 {
        "Idle".to_owned()
    } else {
        format!("{count} consulting now")
    }
}

impl BoardNode {
    /// CONS-070: the consultant this session is a chat with, started by Ask
    /// on its card: it runs as a copy of its agent.
    pub fn consultant_of(&self) -> Option<String> {
        read::<String>(&self.extra, "consultantOf").filter(|name| !name.is_empty())
    }

    pub fn set_consultant_of(&mut self, name: Option<&str>) {
        write(&mut self.extra, "consultantOf", name.map(str::to_owned).as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cons_055_a_badge_takes_two_letters() {
        assert_eq!(consultant_initials("ux"), "UX");
        assert_eq!(consultant_initials("api-design"), "AD");
        assert_eq!(consultant_initials("security"), "SE");
        assert_eq!(consultant_initials("a11y"), "A1");
        assert_eq!(consultant_initials("x"), "X");
        assert_eq!(consultant_initials(""), "");
    }

    #[test]
    fn cons_057_the_status_line_counts_consultations() {
        assert_eq!(consulting_line(0), "Idle");
        assert_eq!(consulting_line(1), "1 consulting now");
        assert_eq!(consulting_line(2), "2 consulting now");
    }

    #[test]
    fn cons_070_a_chat_with_a_consultant_says_whose_it_is() {
        let mut node: BoardNode =
            serde_json::from_str(r#"{"sessionId":"s","x":0,"y":0,"archived":false,"createdAt":0}"#).unwrap();
        assert_eq!(node.consultant_of(), None);
        node.set_consultant_of(Some("ux"));
        assert_eq!(node.consultant_of().as_deref(), Some("ux"));
        assert_eq!(
            serde_json::to_string(&node).unwrap(),
            r#"{"sessionId":"s","x":0.0,"y":0.0,"archived":false,"createdAt":0.0,"consultantOf":"ux"}"#
        );
        node.set_consultant_of(None);
        assert_eq!(node.consultant_of(), None);
    }

    #[test]
    fn cons_056_a_brain_shows_its_last_two_parts() {
        assert_eq!(
            crate::shown_path("/Users/a/Library/Application Support/Nodus/consultants/p1/ux/brain.md"),
            "ux/brain.md"
        );
        assert_eq!(
            crate::shown_path("C:/Users/a/Nodus/consultants/p1/ux/brain.md"),
            "ux/brain.md"
        );
        assert_eq!(crate::shown_path("docs/work/x/intent.md"), "docs/work/x/intent.md");
    }

    #[test]
    fn cons_050_a_record_keeps_what_it_does_not_know() {
        let raw = r#"{"id":"c1","name":"ux","x":10.0,"y":20.0,"createdAt":1.0,"pinned":true}"#;
        let record: BoardConsultant = serde_json::from_str(raw).unwrap();
        assert_eq!(record.name, "ux");
        assert_eq!(serde_json::to_string(&record).unwrap(), raw);
    }
}
