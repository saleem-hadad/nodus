//! A doc's comments (spec 24, DOC-110…DOC-116): threads kept with the board
//! in `state.json`, never in the file. Each is anchored to the words selected
//! when it was made, found again as the text around them changes; one that
//! mentions `@Claude` asks the doc's Claude, which answers in the thread.

use std::ops::Range;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::js;

/// DOC-110: a doc keeps at most this many threads.
pub const MAX_THREADS: usize = 200;
/// DOC-110: a thread keeps at most this many replies.
pub const MAX_REPLIES: usize = 50;
/// DOC-110: a comment or a reply, at most, in UTF-16 units.
pub const MAX_COMMENT: usize = 4000;
/// DOC-110: the words a comment is on, at most.
pub const ANCHOR_MAX: usize = 300;
/// DOC-110: the text kept before and after them, at most.
pub const CONTEXT_MAX: usize = 40;
/// DOC-031, DOC-111: the comment margin's width.
pub const MARGIN_W: f64 = 250.0;

/// DOC-111: the margin's heading.
pub const MARGIN_TITLE: &str = "Comments · kept in Nodus, not in the file";
/// DOC-112: a new thread's field.
pub const COMMENT_PLACEHOLDER: &str = "Comment, or @Claude to ask it";
/// DOC-111: a thread's reply field.
pub const REPLY_PLACEHOLDER: &str = "Reply…";
/// DOC-111: `Resolve`'s tooltip.
pub const RESOLVE_TOOLTIP: &str = "Resolve: remove this thread";
/// DOC-114: under a thread whose words are gone.
pub const WORDS_GONE: &str = "The words it was on are gone";
/// DOC-113: Claude's reply while it reads.
pub const CLAUDE_READING: &str = "Reading the doc and the code…";

string_enum! {
    /// Who wrote a reply (DOC-110).
    pub enum DocBy {
        You = "you",
        Claude = "claude",
    }
}

/// DOC-110: where a comment is: the words selected (trimmed), the text just
/// before and after them, and the line they start on (from 1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocAnchor {
    pub text: String,
    #[serde(default)]
    pub before: String,
    #[serde(default)]
    pub after: String,
    pub line: usize,
}

/// DOC-110: a reply in a thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocReply {
    pub by: DocBy,
    pub text: String,
    pub at: f64,
}

/// DOC-110: a comment thread on a doc, the user's comment first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocComment {
    pub id: String,
    pub anchor: DocAnchor,
    pub text: String,
    pub at: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub replies: Vec<DocReply>,
}

impl DocComment {
    /// Its messages, oldest first: the comment (the user's), then the replies.
    pub fn messages(&self) -> impl Iterator<Item = (DocBy, &str)> {
        std::iter::once((DocBy::You, self.text.as_str())).chain(self.replies.iter().map(|r| (r.by, r.text.as_str())))
    }

    /// Whether its Claude has replied since `at` (ms), as DOC-113 waits for.
    pub fn claude_replied_since(&self, at: f64) -> bool {
        self.replies.iter().any(|r| r.by == DocBy::Claude && r.at >= at)
    }
}

/// A list kept as far as it can be read: items that aren't threads (or
/// replies) are left out, and anything but a list reads as none (SHAPE-030's
/// leniency, item by item).
pub(crate) fn readable<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    Ok(match Value::deserialize(deserializer)? {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| serde_json::from_value(item).ok())
            .collect(),
        _ => Vec::new(),
    })
}

/// At most `max` UTF-16 units from the start of `s`, never splitting a
/// character.
fn head(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..at];
        }
    }
    s
}

/// At most `max` UTF-16 units from the end of `s`, never splitting a
/// character.
fn tail(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in s.char_indices().rev() {
        units += c.len_utf16();
        if units > max {
            return &s[at + c.len_utf8()..];
        }
    }
    s
}

/// `text` cut to `max` UTF-16 units, as a comment or a reply is kept.
pub fn cut_comment(text: &str, max: usize) -> String {
    head(text, max).to_owned()
}

/// The line (from 1) byte `at` of `text` is on.
fn line_at(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].matches('\n').count() + 1
}

impl DocAnchor {
    /// DOC-110: the anchor of the words selected in `text` (bytes): trimmed,
    /// up to 300 units of them, with up to 40 units on either side. None
    /// when only whitespace is selected.
    pub fn of_selection(text: &str, sel: Range<usize>) -> Option<Self> {
        let selected = text.get(sel.clone())?;
        let words = js::trim(selected);
        if words.is_empty() {
            return None;
        }
        let start = sel.start + (selected.len() - js::trim_start(selected).len());
        let words = head(words, ANCHOR_MAX);
        let end = start + words.len();
        Some(Self {
            text: words.to_owned(),
            before: tail(&text[..start], CONTEXT_MAX).to_owned(),
            after: head(&text[end..], CONTEXT_MAX).to_owned(),
            line: line_at(text, start),
        })
    }

    /// An anchor as it's kept: its words and context cut to their sizes
    /// (DOC-110), whatever the window sent.
    pub fn kept(&self) -> Self {
        Self {
            text: head(js::trim(&self.text), ANCHOR_MAX).to_owned(),
            before: tail(&self.before, CONTEXT_MAX).to_owned(),
            after: head(&self.after, CONTEXT_MAX).to_owned(),
            line: self.line.max(1),
        }
    }
}

/// DOC-114: where a thread's words are in `text` now (bytes): its words
/// with the same text before and after them, nearest its line; else its
/// words alone, nearest its line. None when they're gone.
pub fn find_anchor(text: &str, anchor: &DocAnchor) -> Option<Range<usize>> {
    if anchor.text.is_empty() {
        return None;
    }
    let len = anchor.text.len();
    // (distance from its line, the match), with its context and without.
    let mut with_context: Option<(usize, usize)> = None;
    let mut alone: Option<(usize, usize)> = None;
    let (mut line, mut counted) = (1, 0);
    for (at, _) in text.match_indices(anchor.text.as_str()) {
        line += text[counted..at].matches('\n').count();
        counted = at;
        let distance = line.abs_diff(anchor.line);
        let nearer = |best: Option<(usize, usize)>| best.is_none_or(|(d, _)| distance < d);
        if nearer(alone) {
            alone = Some((distance, at));
        }
        if nearer(with_context) && text[..at].ends_with(&anchor.before) && text[at + len..].starts_with(&anchor.after) {
            with_context = Some((distance, at));
        }
    }
    with_context.or(alone).map(|(_, at)| at..at + len)
}

/// DOC-114: the line (from 1) a thread's words start on in `text`, if
/// they're there.
pub fn anchor_line(text: &str, anchor: &DocAnchor) -> Option<usize> {
    find_anchor(text, anchor).map(|r| line_at(text, r.start))
}

/// DOC-111, DOC-114: a doc's threads in the order of their words in `text`,
/// each with where its words are; those whose words are gone last, oldest
/// first. Indices into `comments`.
pub fn threads_in_order(text: &str, comments: &[DocComment]) -> Vec<(usize, Option<Range<usize>>)> {
    let mut found: Vec<(usize, Option<Range<usize>>)> = comments
        .iter()
        .enumerate()
        .map(|(i, c)| (i, find_anchor(text, &c.anchor)))
        .collect();
    // Stable: threads on the same words stay oldest first.
    found.sort_by_key(|(_, at)| at.as_ref().map_or(usize::MAX, |r| r.start));
    found
}

/// Whether `c` is part of a word, for `@Claude` standing as one.
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// DOC-111, DOC-113: where `text` mentions `@Claude` (case aside, as a
/// word), in bytes.
pub fn claude_mentions(text: &str) -> Vec<Range<usize>> {
    const NAME: &str = "claude";
    text.match_indices('@')
        .filter_map(|(at, _)| {
            let end = at + 1 + NAME.len();
            let named = text.get(at + 1..end)?.eq_ignore_ascii_case(NAME);
            let alone_before = text[..at].chars().next_back().is_none_or(|c| !word_char(c));
            let alone_after = text[end..].chars().next().is_none_or(|c| !word_char(c));
            (named && alone_before && alone_after).then_some(at..end)
        })
        .collect()
}

/// DOC-113: whether a comment or a reply asks its Claude.
pub fn mentions_claude(text: &str) -> bool {
    !claude_mentions(text).is_empty()
}

/// The text of a comment ask's message before its thread (DOC-093).
const COMMENT_ASK: &str = "[Nodus] A comment on ";
/// And after it.
const COMMENT_ASK_END: &str = "Answer it with reply_to_comment. Change the doc only if it asks you to.";

/// DOC-093: the message a comment that mentions `@Claude` sends its Claude:
/// where it is, then the thread so far, one message to a line, oldest
/// first. `line` is where its words start in the text as the editor has it
/// (its kept line when they're gone).
pub fn comment_message(path: &str, comment: &DocComment, line: usize) -> String {
    let thread: Vec<String> = comment
        .messages()
        .map(|(by, text)| {
            let who = match by {
                DocBy::You => "You",
                DocBy::Claude => "Claude",
            };
            format!("{who}: {}", js::trim(&js::collapse_spaces(text)))
        })
        .collect();
    format!(
        "{COMMENT_ASK}{path}, id {}, on “{}” (line {line}):\n\n{}\n\n{COMMENT_ASK_END}",
        comment.id,
        js::trim(&js::collapse_spaces(&comment.anchor.text)),
        thread.join("\n")
    )
}

/// DOC-085: a comment ask in its Claude's chat: `Comment: <text>`, the
/// user's latest message in the thread. None for any other message.
pub fn shown_comment(message: &str) -> Option<String> {
    let rest = message.strip_prefix(COMMENT_ASK)?;
    let (_, thread) = rest.split_once(":\n\n")?;
    let thread = thread.strip_suffix(COMMENT_ASK_END)?;
    let said = thread.lines().rev().find_map(|l| l.strip_prefix("You: "))?;
    Some(format!("Comment: {}", js::trim(said)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "# Billing\n\n## Goals\n\nCharge teams by seat.\nInvoice monthly.\n";

    fn sel(text: &str, words: &str) -> Range<usize> {
        let at = text.find(words).unwrap();
        at..at + words.len()
    }

    fn thread(anchor: DocAnchor) -> DocComment {
        DocComment {
            id: "c1".into(),
            anchor,
            text: "Per seat or per team? @Claude".into(),
            at: 10.0,
            replies: vec![],
        }
    }

    #[test]
    fn doc_110_an_anchor_is_the_words_selected_with_text_around_them() {
        let a = DocAnchor::of_selection(DOC, sel(DOC, " teams by ")).unwrap();
        assert_eq!(a.text, "teams by", "trimmed");
        assert_eq!(a.before, "# Billing\n\n## Goals\n\nCharge ");
        assert_eq!(a.after, " seat.\nInvoice monthly.\n");
        assert_eq!(a.line, 5);
        // Up to 40 units either side, and 300 of the words.
        let long = format!("{}{}{}", "a".repeat(60), "w".repeat(400), "z".repeat(60));
        let a = DocAnchor::of_selection(&long, 60..460).unwrap();
        assert_eq!((a.before.len(), a.text.len(), a.after.len()), (40, 300, 40));
        assert_eq!(a.after, "w".repeat(40), "after the words kept");
        // A character is never split.
        let emoji = format!("{}x", "😀".repeat(30));
        let a = DocAnchor::of_selection(&emoji, emoji.len() - 1..emoji.len()).unwrap();
        assert_eq!(a.before, "😀".repeat(20));
        assert_eq!(DocAnchor::of_selection(DOC, sel(DOC, "\n\n")), None, "whitespace only");
    }

    #[test]
    fn doc_110_keeps_threads_in_state_json_and_reads_what_it_can() {
        let raw = serde_json::json!({
            "id": "c1",
            "anchor": { "text": "teams", "before": "Charge ", "after": " by", "line": 5 },
            "text": "Which teams?",
            "at": 10,
            "replies": [
                { "by": "claude", "text": "All of them.", "at": 11 },
                { "by": "someone", "text": "?", "at": 12 },
                "nonsense"
            ]
        });
        let c: DocComment = serde_json::from_value(raw).unwrap();
        assert_eq!(c.replies.len(), 1, "replies it can't read are left out");
        assert_eq!(c.replies[0].by, DocBy::Claude);
        assert_eq!(
            crate::json::to_string(&c).unwrap(),
            r#"{"id":"c1","anchor":{"text":"teams","before":"Charge ","after":" by","line":5},"text":"Which teams?","at":10,"replies":[{"by":"claude","text":"All of them.","at":11}]}"#
        );
        let bare: DocComment = serde_json::from_value(serde_json::json!({
            "id": "c2", "anchor": { "text": "x", "line": 1 }, "text": "y", "at": 1, "replies": 5
        }))
        .unwrap();
        assert!(bare.replies.is_empty());
        assert_eq!(
            crate::json::to_string(&bare).unwrap(),
            r#"{"id":"c2","anchor":{"text":"x","before":"","after":"","line":1},"text":"y","at":1}"#
        );
    }

    #[test]
    fn doc_114_finds_its_words_again_as_the_text_changes() {
        let a = DocAnchor::of_selection(DOC, sel(DOC, "teams")).unwrap();
        assert_eq!(find_anchor(DOC, &a), Some(sel(DOC, "teams")));
        // Lines added above: found, a line further down.
        let moved = format!("# Billing\n\nIntro.\n\n{}", &DOC[11..]);
        assert_eq!(anchor_line(&moved, &a), Some(7));
        // The same words elsewhere: the ones with the same text around them.
        let twice = format!("Teams: teams.\n{DOC}");
        let at = sel(&twice, "Charge teams").start + "Charge ".len();
        assert_eq!(find_anchor(&twice, &a), Some(at..at + 5));
        // Their context changed: the words alone, nearest its line.
        let reworded = "teams up top\n\n\n\nCharge many teams per seat.\n\n\n\n\n\nteams far below";
        assert_eq!(anchor_line(reworded, &a), Some(5));
        // Gone.
        assert_eq!(find_anchor("# Billing\nCharge by seat.", &a), None);
        assert_eq!(anchor_line("", &a), None);
    }

    #[test]
    fn doc_111_orders_threads_by_their_words_gone_last() {
        let anchor = |words: &str| DocAnchor::of_selection(DOC, sel(DOC, words)).unwrap();
        let mut gone = anchor("Billing");
        gone.text = "Refunds".into();
        let comments = vec![
            thread(anchor("Invoice")),
            thread(gone),
            thread(anchor("Goals")),
            thread(anchor("seat")),
        ];
        let order: Vec<usize> = threads_in_order(DOC, &comments).into_iter().map(|(i, _)| i).collect();
        assert_eq!(order, [2, 3, 0, 1]);
        assert_eq!(threads_in_order(DOC, &comments)[3].1, None);
    }

    #[test]
    fn doc_113_mentions_of_claude_as_a_word() {
        assert!(mentions_claude("@Claude is this right?"));
        assert!(mentions_claude("what do you think, @claude?"));
        assert!(mentions_claude("ask @CLAUDE's view"));
        assert!(!mentions_claude("mail claude@example.com"));
        assert!(!mentions_claude("@Claudette"));
        assert!(!mentions_claude("Claude, look"));
        assert_eq!(claude_mentions("a @Claude b @claude"), vec![2..9, 12..19]);
    }

    #[test]
    fn doc_093_a_comments_message_carries_the_thread() {
        let mut c = thread(DocAnchor::of_selection(DOC, sel(DOC, "Charge teams by seat.\nInvoice")).unwrap());
        c.replies = vec![
            DocReply {
                by: DocBy::Claude,
                text: "Per seat, as line 5 says.".into(),
                at: 11.0,
            },
            DocReply {
                by: DocBy::You,
                text: "  @Claude then say\nso up top  ".into(),
                at: 12.0,
            },
        ];
        let m = comment_message("docs/billing.md", &c, 5);
        assert_eq!(
            m,
            "[Nodus] A comment on docs/billing.md, id c1, on “Charge teams by seat. Invoice” (line 5):\n\nYou: Per seat or per team? @Claude\nClaude: Per seat, as line 5 says.\nYou: @Claude then say so up top\n\nAnswer it with reply_to_comment. Change the doc only if it asks you to."
        );
        // DOC-085: drawn short in its chat, the user's latest words.
        assert_eq!(
            shown_comment(&m).as_deref(),
            Some("Comment: @Claude then say so up top")
        );
        assert_eq!(shown_comment("[Nodus] The user asks about a.md"), None);
    }

    #[test]
    fn doc_111_doc_112_doc_114_the_margins_words() {
        assert_eq!(MARGIN_TITLE, "Comments · kept in Nodus, not in the file");
        assert_eq!(COMMENT_PLACEHOLDER, "Comment, or @Claude to ask it");
        assert_eq!(REPLY_PLACEHOLDER, "Reply…");
        assert_eq!(RESOLVE_TOOLTIP, "Resolve: remove this thread");
        assert_eq!(WORDS_GONE, "The words it was on are gone");
        assert_eq!(CLAUDE_READING, "Reading the doc and the code…");
        assert_eq!((MARGIN_W, MAX_THREADS, MAX_REPLIES), (250.0, 200, 50));
    }

    #[test]
    fn doc_113_waits_for_a_reply_from_claude_after_the_ask() {
        let mut c = thread(DocAnchor::of_selection(DOC, sel(DOC, "seat")).unwrap());
        assert!(!c.claude_replied_since(0.0));
        c.replies.push(DocReply {
            by: DocBy::Claude,
            text: "Yes".into(),
            at: 20.0,
        });
        assert!(c.claude_replied_since(15.0));
        assert!(!c.claude_replied_since(25.0));
        assert_eq!(cut_comment(&"é".repeat(5000), MAX_COMMENT).chars().count(), 4000);
    }
}
