//! A doc's own Claude (spec 24, DOC-080…DOC-102): the node that says whose
//! it is, its playbook, the messages the user's asks send it, how its chat
//! shows them, and what the message line says about a turn's work.

use serde::{Deserialize, Serialize};

use super::short_path;
use crate::board::BoardNode;
use crate::hosted::{read, write};
use crate::js;
use crate::markdown::{MdKind, md_lines, strip_markdown};
use crate::merge::{line_hunks, lines};

/// DOC-093: a selection's words quoted, at most.
pub const QUOTE_MAX: usize = 2000;
/// DOC-085: a selection's words in its Claude's chat, at most.
pub const SHOWN_MAX: usize = 60;
/// DOC-102: its last words on the message line, at most.
pub const WORDS_MAX: usize = 120;
/// DOC-094: Claude's colour, its flag's and its changes' glow.
pub const CLAUDE_COLOR: u32 = 0xbf5af2;
/// DOC-084: its chat's composer.
pub const CHAT_PLACEHOLDER: &str = "Message it…";
/// DOC-084: its chat before it has said anything.
pub const CHAT_EMPTY: &str = "This doc’s own Claude session. It remembers what you asked, and can read the repo.";

/// Every ask's message starts so (DOC-082).
const NODUS: &str = "[Nodus] ";

impl BoardNode {
    /// DOC-002: the doc whose Claude it is. Such a node isn't drawn (DOC-083).
    pub fn doc_of(&self) -> Option<String> {
        read::<String>(&self.extra, "docOf").filter(|id| !id.is_empty())
    }

    pub fn set_doc_of(&mut self, doc: Option<&str>) {
        write(&mut self.extra, "docOf", doc.map(str::to_owned).as_ref());
    }
}

/// DOC-002: its Claude's title: `<last two parts of the path>’s Claude`.
pub fn claude_title(path: &str) -> String {
    format!("{}’s Claude", short_path(path))
}

/// DOC-082: its Claude's playbook, after `--append-system-prompt` every
/// time it starts, resumes, is opened or is sent a prompt.
pub fn claude_playbook(path: &str) -> String {
    format!(
        "You are the Claude of one doc on the user's Nodus board: {path}, in this project's folder. The user asks you from the doc: asks arrive as messages starting [Nodus], saying what they selected or where, and what they want. Change the file directly with your edit tools, not as suggestions, and change only what's asked. Keep the doc's voice and markdown, and make no other file unless the user asks for one in your chat. Never stage, commit, push or change branch: the file is the user's draft. You may read the repo to answer or to get things right. Answer a comment with reply_to_comment. End each turn with one short sentence saying what you did."
    )
}

/// What the user asks a doc's Claude (DOC-090…DOC-093), as `docs:ask`
/// carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocAsk {
    /// About the words selected: `start` and `end` are UTF-16 offsets in
    /// the text as the editor has it, and `text` is what's asked.
    Selection { start: usize, end: usize, text: String },
    /// Write at `line` (from 1), which holds only `/` (DOC-092).
    Write { line: usize, text: String },
    /// A comment thread whose latest message mentions `@Claude` (DOC-113):
    /// the thread is what's asked.
    Comment {
        #[serde(rename = "commentId")]
        comment_id: String,
    },
}

impl DocAsk {
    /// What's asked; a comment's is its thread.
    pub fn text(&self) -> &str {
        match self {
            Self::Selection { text, .. } | Self::Write { text, .. } => text,
            Self::Comment { .. } => "",
        }
    }
}

/// DOC-091, DOC-092: the chips under the ask box, each a sentence (DOC-093).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocChip {
    Shorter,
    Clearer,
    Fix,
    OpenQuestions,
    Risks,
    OutOfScope,
}

impl DocChip {
    /// DOC-091: a selection's.
    pub const SELECTION: [Self; 3] = [Self::Shorter, Self::Clearer, Self::Fix];
    /// DOC-092: an empty line's.
    pub const WRITE: [Self; 3] = [Self::OpenQuestions, Self::Risks, Self::OutOfScope];

    pub fn label(self) -> &'static str {
        match self {
            Self::Shorter => "Shorter",
            Self::Clearer => "Clearer",
            Self::Fix => "Fix",
            Self::OpenQuestions => "Open questions",
            Self::Risks => "Risks",
            Self::OutOfScope => "Out of scope",
        }
    }

    /// DOC-093: what it asks.
    pub fn ask(self) -> &'static str {
        match self {
            Self::Shorter => "Make it shorter; keep what it says.",
            Self::Clearer => "Make it clearer.",
            Self::Fix => "Fix its spelling, grammar and punctuation, and nothing else.",
            Self::OpenQuestions => "Write a short section of the questions this doc leaves open.",
            Self::Risks => "Write a short section on the risks.",
            Self::OutOfScope => "Write a short section on what’s out of scope.",
        }
    }
}

/// The line (from 1) byte `at` of `text` is on.
fn line_of(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count() + 1
}

/// DOC-093: the message an ask sends its Claude, `text` being the doc's
/// text as the editor has it when it's sent. None when the ask doesn't fit
/// the text (a selection past its end, a line it doesn't have) or asks
/// nothing. A comment's is [`super::comment_message`], from its thread.
pub fn ask_message(path: &str, text: &str, ask: &DocAsk) -> Option<String> {
    let wanted = js::trim(ask.text());
    if wanted.is_empty() {
        return None;
    }
    match ask {
        DocAsk::Selection { start, end, .. } => {
            let len = js::utf16_len(text);
            if start >= end || *end > len {
                return None;
            }
            let (a, b) = (js::utf16_to_byte(text, *start), js::utf16_to_byte(text, *end));
            let selected = &text[a..b];
            // The line its last character is on: a selection ending with a
            // line's break ends on that line.
            let last = line_of(text, b) - usize::from(selected.ends_with('\n'));
            let (first, last) = (line_of(text, a), last.max(line_of(text, a)));
            let lines = if first == last {
                format!("line {first}")
            } else {
                format!("lines {first}–{last}")
            };
            let quoted: Vec<String> = js::slice_utf16(selected, 0, QUOTE_MAX)
                .split('\n')
                .map(|l| js::trim_end(&format!("> {l}")).to_owned())
                .collect();
            Some(format!(
                "{NODUS}The user asks about {path}, {lines}, where they selected:\n\n{}\n\n{wanted}",
                quoted.join("\n")
            ))
        }
        DocAsk::Write { line, .. } => {
            let md = md_lines(text);
            let at = line.checked_sub(1).filter(|i| *i < md.len())?;
            let heading = md[..at]
                .iter()
                .rev()
                .find(|l| matches!(l.kind, MdKind::Heading(_)))
                .map(|l| js::trim(&strip_markdown(l.split(text).1)).to_owned())
                .filter(|h| !h.is_empty());
            let place = match heading {
                Some(h) => format!("under the heading “{h}”"),
                None => "at the top".to_owned(),
            };
            Some(format!(
                "{NODUS}The user asks you to write in {path}, at line {line}, which holds only “/”, {place}:\n\n{wanted}\n\nReplace that line with what you write."
            ))
        }
        DocAsk::Comment { .. } => None,
    }
}

/// `text` cut to `max` UTF-16 units, `…` after it when it was longer.
fn cut(text: &str, max: usize) -> String {
    if js::utf16_len(text) <= max {
        return text.to_owned();
    }
    format!("{}…", js::trim_end(&js::slice_utf16(text, 0, max)))
}

/// DOC-085: how its chat draws a message the user sent: an ask drawn
/// short, its `[Nodus]` text left out (`<ask>: “<words…>”`, `Write:
/// <ask>` or `Comment: <text>`). None for anything else, drawn as it is.
pub fn shown_ask(message: &str) -> Option<String> {
    if let Some(comment) = super::shown_comment(message) {
        return Some(comment);
    }
    let rest = message.strip_prefix(NODUS)?;
    if rest.starts_with("The user asks about ") {
        let (_, after) = rest.split_once(", where they selected:\n\n")?;
        let quote_end = after.find("\n\n")?;
        let (quote, ask) = (&after[..quote_end], js::trim(&after[quote_end..]));
        let words: Vec<&str> = quote
            .split('\n')
            .map(|l| js::trim(l.strip_prefix('>').unwrap_or(l)))
            .filter(|l| !l.is_empty())
            .collect();
        let words = js::collapse_spaces(&words.join(" "));
        // A chip's sentence ends with a full stop, which the colon takes.
        let ask = ask.strip_suffix('.').unwrap_or(ask);
        return Some(format!("{ask}: “{}”", cut(&words, SHOWN_MAX)));
    }
    if rest.starts_with("The user asks you to write in ") {
        let (_, after) = rest.split_once(":\n\n")?;
        let ask = after
            .rsplit_once("\n\nReplace that line with what you write.")
            .map_or(after, |(ask, _)| ask);
        return Some(format!("Write: {}", js::trim(ask)));
    }
    None
}

/// DOC-101: what its Claude's turn has done so far, from a line diff of
/// the text before the turn and now. None while it's the same.
pub fn turn_said(before: &str, now: &str) -> Option<String> {
    let (old, new) = (lines(before), lines(now));
    let hunks = line_hunks(&old, &new);
    if hunks.is_empty() {
        return None;
    }
    let count = |n: usize, verb: &str| {
        let lines = if n == 1 { "line" } else { "lines" };
        format!("Claude {verb} {n} {lines}")
    };
    // A heading among the lines it added: more headings where it wrote
    // than were there before, so one only reworded is a change.
    let headings = |lines: &[&str]| lines.iter().filter(|l| super::heading(l).is_some()).count();
    let wrote_heading = hunks
        .iter()
        .any(|h| headings(&new[h.b.clone()]) > headings(&old[h.a.clone()]));
    if wrote_heading {
        return Some("Claude wrote a section".to_owned());
    }
    let (added, removed): (usize, usize) = (
        hunks.iter().map(|h| h.b.len()).sum(),
        hunks.iter().map(|h| h.a.len()).sum(),
    );
    Some(if hunks.iter().all(|h| h.a.is_empty()) {
        count(added, "added")
    } else if hunks.iter().all(|h| h.b.is_empty()) {
        count(removed, "removed")
    } else {
        count(hunks.iter().map(|h| h.a.len().max(h.b.len())).sum(), "changed")
    })
}

/// DOC-102: a turn that ended with the file unchanged, in its last words
/// (none when it said nothing).
pub fn didnt_change(words: Option<&str>) -> String {
    match words.map(js::trim).filter(|w| !w.is_empty()) {
        Some(words) => format!(
            "Claude didn’t change it: {}",
            cut(&js::collapse_spaces(words), WORDS_MAX)
        ),
        None => "Claude didn’t change it".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "# Billing\n\n## Goals\n\nCharge teams by seat.\nInvoice monthly.\n\n/\n";

    fn node() -> BoardNode {
        serde_json::from_value(
            serde_json::json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0 }),
        )
        .unwrap()
    }

    #[test]
    fn doc_002_its_node_says_whose_claude_it_is_and_isnt_drawn() {
        let mut n = node();
        assert!(n.doc_of().is_none() && !n.off_board());
        n.set_doc_of(Some("d1"));
        assert_eq!(n.doc_of().as_deref(), Some("d1"));
        assert!(n.off_board(), "DOC-083: kept in the board's cards but not drawn");
        assert_eq!(
            crate::json::to_string(&n).unwrap(),
            r#"{"sessionId":"s","x":0,"y":0,"archived":false,"createdAt":0,"docOf":"d1"}"#
        );
        n.set_doc_of(None);
        assert!(n.doc_of().is_none() && !n.off_board());
        assert_eq!(
            claude_title("docs/work/billing/intent.md"),
            "billing/intent.md’s Claude"
        );
        assert_eq!(claude_title("CLAUDE.md"), "CLAUDE.md’s Claude");
    }

    #[test]
    fn doc_082_its_playbook_names_the_doc_and_its_rules() {
        let p = claude_playbook("docs/specs/24-doc-cards.md");
        assert!(p.starts_with(
            "You are the Claude of one doc on the user's Nodus board: docs/specs/24-doc-cards.md, in this project's folder."
        ));
        for rule in [
            "asks arrive as messages starting [Nodus]",
            "Change the file directly with your edit tools, not as suggestions",
            "change only what's asked",
            "Keep the doc's voice and markdown",
            "Never stage, commit, push or change branch",
            "You may read the repo",
            "Answer a comment with reply_to_comment.",
            "End each turn with one short sentence saying what you did.",
        ] {
            assert!(p.contains(rule), "{rule}");
        }
    }

    fn utf16(text: &str, word: &str) -> (usize, usize) {
        let at = text.find(word).unwrap();
        (js::byte_to_utf16(text, at), js::byte_to_utf16(text, at + word.len()))
    }

    #[test]
    fn doc_093_a_selections_message() {
        let (start, end) = utf16(DOC, "Charge teams by seat.");
        let ask = DocAsk::Selection {
            start,
            end,
            text: DocChip::Shorter.ask().into(),
        };
        assert_eq!(
            ask_message("docs/billing.md", DOC, &ask).unwrap(),
            "[Nodus] The user asks about docs/billing.md, line 5, where they selected:\n\n> Charge teams by seat.\n\nMake it shorter; keep what it says."
        );
        // Over lines, each quoted; a blank one is a bare `>`.
        let (start, _) = utf16(DOC, "## Goals");
        let (_, end) = utf16(DOC, "Charge teams");
        let ask = DocAsk::Selection {
            start,
            end,
            text: "  Say why  ".into(),
        };
        assert_eq!(
            ask_message("a.md", DOC, &ask).unwrap(),
            "[Nodus] The user asks about a.md, lines 3–5, where they selected:\n\n> ## Goals\n>\n> Charge teams\n\nSay why"
        );
        // A selection ending at a line's break is on that line.
        let (start, end) = utf16(DOC, "Invoice monthly.\n");
        let ask = DocAsk::Selection {
            start,
            end,
            text: "x".into(),
        };
        assert!(ask_message("a.md", DOC, &ask).unwrap().contains(", line 6, "));
        // Up to 2000 units of it.
        let long = format!("{}\n", "é".repeat(2500));
        let ask = DocAsk::Selection {
            start: 0,
            end: 2500,
            text: "x".into(),
        };
        let m = ask_message("a.md", &long, &ask).unwrap();
        assert!(m.contains(&format!("> {}\n\nx", "é".repeat(2000))) && !m.contains(&"é".repeat(2001)));
        // Nothing asked, or no such words.
        let empty = DocAsk::Selection {
            start,
            end,
            text: " ".into(),
        };
        assert_eq!(ask_message("a.md", DOC, &empty), None);
        let past = DocAsk::Selection {
            start: 5,
            end: 500,
            text: "x".into(),
        };
        assert_eq!(ask_message("a.md", DOC, &past), None);
    }

    #[test]
    fn doc_093_a_writes_message() {
        let ask = DocAsk::Write {
            line: 8,
            text: DocChip::Risks.ask().into(),
        };
        assert_eq!(
            ask_message("docs/billing.md", DOC, &ask).unwrap(),
            "[Nodus] The user asks you to write in docs/billing.md, at line 8, which holds only “/”, under the heading “Goals”:\n\nWrite a short section on the risks.\n\nReplace that line with what you write."
        );
        let top = DocAsk::Write {
            line: 1,
            text: "An intro".into(),
        };
        assert!(
            ask_message("a.md", "/\n# Later", &top)
                .unwrap()
                .contains("which holds only “/”, at the top:\n\nAn intro\n\n")
        );
        // A heading's marks aren't its words; one inside a fence isn't one.
        let text = "## The **plan**\n```\n# not this\n```\n/";
        let ask = DocAsk::Write {
            line: 5,
            text: "x".into(),
        };
        assert!(
            ask_message("a.md", text, &ask)
                .unwrap()
                .contains("under the heading “The plan”")
        );
        let gone = DocAsk::Write {
            line: 40,
            text: "x".into(),
        };
        assert_eq!(ask_message("a.md", DOC, &gone), None);
    }

    #[test]
    fn doc_093_the_chips_ask_in_sentences() {
        let labels: Vec<&str> = DocChip::SELECTION.iter().map(|c| c.label()).collect();
        assert_eq!(labels, ["Shorter", "Clearer", "Fix"]);
        let labels: Vec<&str> = DocChip::WRITE.iter().map(|c| c.label()).collect();
        assert_eq!(labels, ["Open questions", "Risks", "Out of scope"]);
        assert_eq!(DocChip::Clearer.ask(), "Make it clearer.");
        assert_eq!(
            DocChip::Fix.ask(),
            "Fix its spelling, grammar and punctuation, and nothing else."
        );
        assert_eq!(
            DocChip::OpenQuestions.ask(),
            "Write a short section of the questions this doc leaves open."
        );
        assert_eq!(
            DocChip::OutOfScope.ask(),
            "Write a short section on what’s out of scope."
        );
    }

    #[test]
    fn doc_004_an_ask_travels_as_docs_ask_has_it() {
        let ask: DocAsk =
            serde_json::from_value(serde_json::json!({ "kind": "selection", "start": 1, "end": 4, "text": "x" }))
                .unwrap();
        assert_eq!(
            ask,
            DocAsk::Selection {
                start: 1,
                end: 4,
                text: "x".into()
            }
        );
        let write = serde_json::to_value(DocAsk::Write {
            line: 3,
            text: "y".into(),
        })
        .unwrap();
        assert_eq!(write, serde_json::json!({ "kind": "write", "line": 3, "text": "y" }));
        let comment: DocAsk =
            serde_json::from_value(serde_json::json!({ "kind": "comment", "commentId": "c1" })).unwrap();
        assert_eq!(
            comment,
            DocAsk::Comment {
                comment_id: "c1".into()
            }
        );
        assert_eq!(ask_message("a.md", DOC, &comment), None, "its thread is its message");
    }

    #[test]
    fn doc_085_its_chat_draws_asks_short() {
        let (start, end) = utf16(DOC, "Charge teams by seat.");
        let sel = DocAsk::Selection {
            start,
            end,
            text: "Make it clearer.".into(),
        };
        let m = ask_message("a.md", DOC, &sel).unwrap();
        assert_eq!(
            shown_ask(&m).as_deref(),
            Some("Make it clearer: “Charge teams by seat.”")
        );
        // The words joined and cut to 60 units.
        let text = format!("{}\n{}", "a".repeat(40), "b".repeat(40));
        let sel = DocAsk::Selection {
            start: 0,
            end: 81,
            text: "Shorter".into(),
        };
        let m = ask_message("a.md", &text, &sel).unwrap();
        assert_eq!(
            shown_ask(&m).unwrap(),
            format!("Shorter: “{} {}…”", "a".repeat(40), "b".repeat(19))
        );
        let write = DocAsk::Write {
            line: 8,
            text: "A summary\nof it".into(),
        };
        let m = ask_message("a.md", DOC, &write).unwrap();
        assert_eq!(shown_ask(&m).as_deref(), Some("Write: A summary\nof it"));
        assert_eq!(shown_ask("Make the intro friendlier"), None, "typed in its chat");
        assert_eq!(shown_ask("[Nodus] Something else"), None);
    }

    #[test]
    fn doc_101_says_what_the_turn_did() {
        let before = "# A\none\ntwo\nthree";
        assert_eq!(turn_said(before, before), None);
        assert_eq!(
            turn_said(before, "# A\none\nnew\ntwo\nthree").as_deref(),
            Some("Claude added 1 line")
        );
        assert_eq!(
            turn_said(before, "# A\none\ntwo\nthree\nfour\nfive").as_deref(),
            Some("Claude added 2 lines")
        );
        assert_eq!(
            turn_said(before, "# A\nthree").as_deref(),
            Some("Claude removed 2 lines")
        );
        assert_eq!(
            turn_said(before, "# A\nONE\ntwo\nthree").as_deref(),
            Some("Claude changed 1 line")
        );
        // Changed, added and removed lines all count.
        assert_eq!(
            turn_said(before, "# A\nONE\nTWO\nx\nthree").as_deref(),
            Some("Claude changed 3 lines")
        );
        assert_eq!(
            turn_said(before, "# A\nONE\ntwo").as_deref(),
            Some("Claude changed 2 lines")
        );
        // A heading among what it added is a section, `/` replaced or not.
        assert_eq!(
            turn_said("# A\n/", "# A\n## Risks\n- Late invoices").as_deref(),
            Some("Claude wrote a section")
        );
        assert_eq!(
            turn_said("# A\nx", "# A\nx\n\n## Risks\n- y").as_deref(),
            Some("Claude wrote a section")
        );
        // A heading it only reworded is a change.
        assert_eq!(
            turn_said("# A\n## Gaols", "# A\n## Goals").as_deref(),
            Some("Claude changed 1 line")
        );
    }

    #[test]
    fn doc_102_says_why_it_didnt_change_it() {
        assert_eq!(
            didnt_change(Some("  The section already says that.  ")),
            "Claude didn’t change it: The section already says that."
        );
        let long = "word ".repeat(40);
        let said = didnt_change(Some(&long));
        assert!(said.ends_with('…'));
        // 120 units, the space it was cut at trimmed, then `…`.
        assert_eq!(js::utf16_len(said.trim_start_matches("Claude didn’t change it: ")), 120);
        assert_eq!(didnt_change(None), "Claude didn’t change it");
        assert_eq!(didnt_change(Some(" ")), "Claude didn’t change it");
    }
}
