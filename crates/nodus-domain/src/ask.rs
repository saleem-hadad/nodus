//! Selection asks (spec 26): what Claude picks an ask from the selection
//! bar to become (ASK-040, ASK-080), the session behind an answer bubble or
//! a change, kept off the board (ASK-050, ASK-082), the notes they start
//! with, and the answers a transcript holds (ASK-055).

use crate::board::BoardNode;
use crate::chat::ChatEntry;
use crate::hosted::{read, write};
use crate::session::SessionModel;

/// ASK-040, ASK-080: what an ask from the selection bar becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AskKind {
    /// A short answer in a bubble beside what's picked, from a session kept
    /// off the board.
    Answer,
    /// Claude changes the board at once with its board tools, from a
    /// session kept off the board (ASK-082).
    Change,
    /// A session card beside what's picked (ASK-031).
    Session,
}

impl AskKind {
    /// The chip's segments, left to right (ASK-043, ASK-081).
    pub const ALL: [AskKind; 3] = [AskKind::Answer, AskKind::Change, AskKind::Session];

    /// Its segment's label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Answer => "Answer",
            Self::Change => "Change",
            Self::Session => "Session",
        }
    }
}

/// ASK-041: Claude's pick for an ask: what it becomes, the model it needs,
/// and one short line saying why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskPick {
    pub kind: AskKind,
    pub model: SessionModel,
    pub reason: String,
}

impl BoardNode {
    /// ASK-050: the session behind an answer bubble, kept in the board's
    /// cards but not drawn, until `Open as session` shows it or the bubble
    /// closes and it's archived (ASK-061, ASK-062).
    pub fn answer_bubble(&self) -> bool {
        read::<bool>(&self.extra, "answerBubble").unwrap_or(false)
    }

    pub fn set_answer_bubble(&mut self, on: bool) {
        write(&mut self.extra, "answerBubble", on.then_some(&true));
    }

    /// ASK-082: kept off the board, it changes the board for an ask instead
    /// of answering one, so it starts with [`CHANGE_NOTE`]. Read only while
    /// it's off the board ([`BoardNode::answer_bubble`]).
    pub fn ask_change(&self) -> bool {
        read::<bool>(&self.extra, "askChange").unwrap_or(false)
    }

    pub fn set_ask_change(&mut self, on: bool) {
        write(&mut self.extra, "askChange", on.then_some(&true));
    }
}

/// ASK-051: what an answer bubble's session reads after its system prompt.
pub const ANSWER_NOTE: &str = "You're answering in a bubble on the user's Nodus board. They picked some things on the board and asked about them: the first prompt has what they picked, each with its id (the one list_board gives and the Nodus board tools take), then their ask. Your reply shows in a small bubble beside what they picked, so answer in a few short sentences or a short list, in Markdown, with no headings and no preamble. Look before you answer: read what was picked, and use the board tools (list_board, look_at_board, list_notes, get_view…) and the repository when you need more. Look for yourself, in the foreground: no subagents, background agents or background tasks, since only your last words show. Change nothing: no edits, no commands that change things, no changes to the board, no new sessions or views. When the ask needs work done, say so in a sentence; the user can open this as a session. Don't ask with forms (ask, AskUserQuestion); if you must ask, ask in words. The user may follow up in the bubble.";

/// ASK-083: what a change's session reads after its system prompt.
pub const CHANGE_NOTE: &str = "You're changing the user's Nodus board for them. They picked some things on the board and asked for a change: the first prompt has what they picked, each with its id (the one list_board gives and the Nodus board tools take), then their ask. Make the change now with the Nodus board tools: change_board moves, resizes, lines up, recolours, restyles, links, groups, frames and removes things, update_note rewrites a note, and create_note, draw_on_board and create_frame add things. Change what they picked, or anything else on the board their ask names; look first with list_board or look_at_board when you need to. Don't ask before you change things: what you change glows, and one ⌘Z takes it all back. Change only the board: no edits to files, no commands that change things, no new sessions or views. Work in the foreground: no subagents, background agents or background tasks. When you've changed it, stop without describing it: a line on the board says what changed. If the ask can't be done on the board, or it's a question, answer instead in a few short sentences in Markdown, with no headings: your words then show in a bubble beside what they picked. Don't ask with forms (ask, AskUserQuestion); if you must ask, ask in words.";

/// ASK-055: Claude's answer to each prompt in a transcript's chat, oldest
/// first: the words it ended that turn with (its text after its last tool
/// call, chart or form), or the API error the turn ended on. `None` for a
/// turn with no words yet. A prompt that's a form's answers, or one sent
/// while Claude worked, doesn't start a turn.
pub fn turn_answers(entries: &[ChatEntry]) -> Vec<Option<String>> {
    let mut out: Vec<Option<String>> = Vec::new();
    // The words since the turn's last call.
    let mut words: Vec<&str> = Vec::new();
    let close = |out: &mut Vec<Option<String>>, words: &mut Vec<&str>| {
        if let Some(last) = out.last_mut() {
            *last = (!words.is_empty()).then(|| words.join("\n\n"));
        }
    };
    for entry in entries {
        match entry {
            ChatEntry::User {
                mid_turn: false,
                answers: None,
                ..
            } => {
                close(&mut out, &mut words);
                out.push(None);
                words.clear();
            }
            ChatEntry::User { .. } | ChatEntry::Notice { .. } => {}
            ChatEntry::Text { markdown, .. } => {
                if !markdown.trim().is_empty() {
                    words.push(markdown.trim());
                }
            }
            ChatEntry::Error { text, .. } => {
                words.clear();
                words.push(text.trim());
            }
            ChatEntry::Tool { .. }
            | ChatEntry::Visual { .. }
            | ChatEntry::Questions { .. }
            | ChatEntry::Page { .. }
            | ChatEntry::Consult { .. } => words.clear(),
        }
    }
    close(&mut out, &mut words);
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn node() -> BoardNode {
        serde_json::from_value(json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0 })).unwrap()
    }

    fn user(text: &str) -> ChatEntry {
        ChatEntry::User {
            id: text.into(),
            at: 0.0,
            text: text.into(),
            queued: false,
            mid_turn: false,
            answers: None,
        }
    }

    fn said(markdown: &str) -> ChatEntry {
        ChatEntry::Text {
            id: markdown.into(),
            at: 0.0,
            markdown: markdown.into(),
        }
    }

    fn tool() -> ChatEntry {
        serde_json::from_value(json!({
            "kind": "tool", "id": "t", "at": 0, "name": "list_board", "detail": "", "done": true
        }))
        .unwrap()
    }

    #[test]
    fn ask_050_an_answer_bubbles_session_is_kept_off_the_board() {
        let mut n = node();
        assert!(!n.answer_bubble() && !n.off_board());
        n.set_answer_bubble(true);
        assert!(n.answer_bubble() && n.off_board());
        assert_eq!(n.extra.get("answerBubble"), Some(&json!(true)));
        n.set_answer_bubble(false);
        assert!(!n.answer_bubble() && !n.off_board());
        assert!(
            n.extra.get("answerBubble").is_none(),
            "nothing kept for an ordinary card"
        );
    }

    #[test]
    fn ask_055_each_turn_answers_with_its_words_after_its_last_call() {
        let entries = vec![
            user("context and the question"),
            said("Let me look at the board."),
            tool(),
            said("All three are about checkout."),
            said("The first is the oldest."),
            user("which first?"),
        ];
        assert_eq!(
            turn_answers(&entries),
            vec![
                Some("All three are about checkout.\n\nThe first is the oldest.".to_owned()),
                None
            ]
        );
    }

    #[test]
    fn ask_055_a_turn_that_ended_on_an_error_answers_with_it() {
        let error = ChatEntry::Error {
            id: "e".into(),
            at: 0.0,
            text: "API Error: overloaded".into(),
            passing: true,
        };
        let entries = vec![user("q"), said("Looking"), error];
        assert_eq!(turn_answers(&entries), vec![Some("API Error: overloaded".to_owned())]);
    }

    #[test]
    fn ask_055_mid_turn_prompts_and_form_answers_start_no_turn() {
        let mut mid = user("also this");
        if let ChatEntry::User { mid_turn, .. } = &mut mid {
            *mid_turn = true;
        }
        let entries = vec![user("q"), mid, said("Answer.")];
        assert_eq!(turn_answers(&entries), vec![Some("Answer.".to_owned())]);
        assert!(turn_answers(&[]).is_empty());
        assert_eq!(turn_answers(&[user("q"), tool()]), vec![None], "a call, no words yet");
    }
}
