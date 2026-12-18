//! A consultation as the asker's chat shows it (25's CONS-030…CONS-045): the
//! rounds of one consultant's copy, each the asker's words and the copy's
//! answer with its closing block read apart, and an answer cut into the
//! points the chat draws, each with where it came from.

use serde::{Deserialize, Serialize};

/// What Nodus's plugin names a consultant's agent, before its name
/// (CONS-010): `nodus:consult-ux`.
pub const CONSULT_AGENT: &str = "nodus:consult-";

/// Whether a folder's name can name an agent: lowercase letters, digits and
/// hyphens, starting with a letter or digit, up to 50 (CONS-002).
pub fn is_consultant_name(name: &str) -> bool {
    name.len() <= 50
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// CONS-030: the consultant an Agent call's `subagent_type` names (`ux`
/// for `nodus:consult-ux`); none for any other agent.
pub fn consultant_of(subagent_type: &str) -> Option<&str> {
    let name = subagent_type.strip_prefix(CONSULT_AGENT)?;
    is_consultant_name(name).then_some(name)
}

/// CONS-031: a consultant's name as the chat writes it. Each word of three
/// letters or fewer is in capitals and hyphens are spaces, the first letter
/// a capital: `ux` is `UX`, `api-design` is `API design`, `copy` is `Copy`.
pub fn consultant_title(name: &str) -> String {
    let words: Vec<String> = name
        .split('-')
        .filter(|w| !w.is_empty())
        .map(|w| {
            if w.chars().count() <= 3 {
                w.to_uppercase()
            } else {
                w.to_owned()
            }
        })
        .collect();
    let joined = words.join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => joined,
    }
}

/// The closing block a copy ends every answer with (CONS-014).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Closing {
    /// `settled: yes`.
    pub settled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lessons: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
}

const OPEN: &str = "<consultation>";
const CLOSE: &str = "</consultation>";

/// CONS-033: an answer's words and its closing block, the block taken off
/// with everything after it. The last `<consultation>` in it is the block,
/// written plainly or with `&lt;` and `&gt;` (a task notification's result);
/// an answer without one has none.
pub fn split_closing(answer: &str) -> (String, Option<Closing>) {
    let plain;
    let text = if answer.contains("&lt;consultation&gt;") {
        plain = answer.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        plain.as_str()
    } else {
        answer
    };
    let Some(open) = text.rfind(OPEN) else {
        return (answer.trim().to_owned(), None);
    };
    let inside = &text[open + OPEN.len()..];
    let inside = inside.find(CLOSE).map_or(inside, |close| &inside[..close]);
    let mut closing = Closing::default();
    for line in inside.lines() {
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match label.trim().to_ascii_lowercase().as_str() {
            "settled" => closing.settled = value.eq_ignore_ascii_case("yes"),
            "lesson" if !value.is_empty() => closing.lessons.push(value.to_owned()),
            "assumption" if !value.is_empty() => closing.assumptions.push(value.to_owned()),
            _ => {}
        }
    }
    (text[..open].trim().to_owned(), Some(closing))
}

/// One round of a consultation: the asker's words and the copy's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsultRound {
    /// What the asker sent: the Agent call's prompt, or a SendMessage's.
    pub ask: String,
    /// The copy's answer once it gave one, its closing block taken off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closing: Option<Closing>,
    /// The asker's call failed, with its error's first line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
    /// The copy stopped without answering it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stopped: bool,
}

impl ConsultRound {
    pub fn asked(ask: &str) -> Self {
        Self {
            ask: ask.trim().to_owned(),
            ..Self::default()
        }
    }

    /// Takes the copy's whole answer, its closing block read apart. A round
    /// with an answer didn't stop without one, whichever the chat read first.
    pub fn set_answer(&mut self, answer: &str) {
        let (words, closing) = split_closing(answer);
        self.answer = Some(words);
        self.closing = closing;
        self.stopped = false;
    }
}

/// A consultation's block in the chat: one consultant, and the rounds the
/// block holds (CONS-034).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Consult {
    /// The consultant's name, as its folder names it: `ux`.
    pub consultant: String,
    pub rounds: Vec<ConsultRound>,
}

/// How a consultation's block is getting on (CONS-036), from its last round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsultState {
    /// The copy is at work on the last round.
    Working,
    /// It answered, and its closing block says `settled: yes`.
    Settled,
    /// It answered, but not settled: `settled: no`, or no closing block.
    Unsettled,
    /// It stopped without answering.
    Stopped,
    /// The asker's call failed, with the error's first line.
    Failed(String),
}

impl Consult {
    pub fn state(&self) -> ConsultState {
        let Some(last) = self.rounds.last() else {
            return ConsultState::Working;
        };
        if let Some(error) = &last.failed {
            return ConsultState::Failed(error.clone());
        }
        if last.answer.is_some() {
            return if last.closing.as_ref().is_some_and(|c| c.settled) {
                ConsultState::Settled
            } else {
                ConsultState::Unsettled
            };
        }
        if last.stopped {
            ConsultState::Stopped
        } else {
            ConsultState::Working
        }
    }

    /// CONS-037: the different `assumption:` lines of the rounds' closing
    /// blocks.
    pub fn assumptions(&self) -> usize {
        let mut seen: Vec<&str> = Vec::new();
        for line in self
            .rounds
            .iter()
            .filter_map(|r| r.closing.as_ref())
            .flat_map(|c| &c.assumptions)
        {
            if !seen.contains(&line.as_str()) {
                seen.push(line);
            }
        }
        seen.len()
    }

    /// The consultant's name as the chat writes it (CONS-031).
    pub fn title(&self) -> String {
        consultant_title(&self.consultant)
    }
}

/// One point of an answer as the chat draws it (CONS-039): a paragraph, a
/// list item, a heading, a table, a quote or a fenced block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerPoint {
    /// How deep a list item sits: 0 at the left.
    pub depth: usize,
    /// A list item's marker: `•`, or its number as written (`2.`).
    pub marker: Option<String>,
    /// Its words as Markdown, the marker, the source and the `Assumption:`
    /// label taken off.
    pub markdown: String,
    /// Where it came from: the bracket that ended it, without the brackets.
    pub source: Option<String>,
    /// It began `Assumption:`.
    pub assumption: bool,
}

impl AnswerPoint {
    fn new(depth: usize, marker: Option<String>, line: &str) -> Self {
        Self {
            depth,
            marker,
            markdown: line.to_owned(),
            source: None,
            assumption: false,
        }
    }
}

/// A list item's line: its depth, marker and words.
fn list_item(line: &str) -> Option<(usize, String, &str)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = &line[indent..];
    let (marker, words) = if let Some(words) = ["- ", "* ", "+ "].iter().find_map(|m| rest.strip_prefix(m)) {
        ("•".to_owned(), words)
    } else {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let after = rest.get(digits..)?;
        if !(1..=9).contains(&digits) || !(after.starts_with(". ") || after.starts_with(") ")) {
            return None;
        }
        (format!("{}.", &rest[..digits]), &after[2..])
    };
    Some((indent / 2, marker, words.trim()))
}

fn is_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3
        && (line.chars().all(|c| c == '-') || line.chars().all(|c| c == '*') || line.chars().all(|c| c == '_'))
}

/// CONS-039: an answer's points, in order. A blank line ends a paragraph,
/// each list item is a point of its own (lines under it that aren't items
/// join it), a heading is a point in bold, and a fenced block, a table or a
/// quote is one point as written. Rules are left out.
pub fn answer_points(answer: &str) -> Vec<AnswerPoint> {
    #[derive(PartialEq)]
    enum Open {
        None,
        Words,
        Block,
        Fence,
    }
    let mut points: Vec<AnswerPoint> = Vec::new();
    let mut open = Open::None;
    for line in answer.lines() {
        if open == Open::Fence {
            let point = points.last_mut().expect("an open fence has its point");
            point.markdown.push('\n');
            point.markdown.push_str(line);
            if is_fence(line) {
                open = Open::None;
            }
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            open = Open::None;
            continue;
        }
        if is_fence(line) {
            points.push(AnswerPoint::new(0, None, trimmed));
            open = Open::Fence;
            continue;
        }
        if trimmed.starts_with('|') || trimmed.starts_with('>') {
            if open == Open::Block {
                let point = points.last_mut().expect("an open block has its point");
                point.markdown.push('\n');
                point.markdown.push_str(trimmed);
            } else {
                points.push(AnswerPoint::new(0, None, trimmed));
                open = Open::Block;
            }
            continue;
        }
        if is_rule(line) {
            open = Open::None;
            continue;
        }
        if let Some((depth, marker, words)) = list_item(line) {
            points.push(AnswerPoint::new(depth, Some(marker), words));
            open = Open::Words;
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix('#') {
            let heading = heading.trim_start_matches('#').trim();
            points.push(AnswerPoint::new(0, None, &format!("**{heading}**")));
            open = Open::None;
            continue;
        }
        if open == Open::Words {
            let point = points.last_mut().expect("open words have their point");
            point.markdown.push('\n');
            point.markdown.push_str(trimmed);
        } else {
            points.push(AnswerPoint::new(0, None, trimmed));
            open = Open::Words;
        }
    }
    for point in &mut points {
        let raw = point.markdown.starts_with("```")
            || point.markdown.starts_with("~~~")
            || point.markdown.starts_with('|')
            || point.markdown.starts_with('>');
        if raw {
            continue;
        }
        if let Some(rest) = strip_assumption(&point.markdown) {
            point.markdown = rest;
            point.assumption = true;
        }
        if let Some((words, source)) = trailing_source(&point.markdown) {
            point.markdown = words;
            point.source = Some(source);
        }
    }
    points
}

/// CONS-041: the words after an `Assumption:` label that starts a point,
/// plain or emphasised (`**Assumption:** …`, `**Assumption: …**`).
fn strip_assumption(text: &str) -> Option<String> {
    for wrap in ["**", "__", "*", "_", ""] {
        let Some(rest) = text.strip_prefix(wrap) else {
            continue;
        };
        let label = rest.get(..11)?;
        if !label.eq_ignore_ascii_case("assumption:") {
            continue;
        }
        let rest = &rest[11..];
        // `**Assumption:** words`: the emphasis closes round the label.
        if !wrap.is_empty()
            && let Some(words) = rest.strip_prefix(wrap)
        {
            return Some(words.trim().to_owned());
        }
        // `**Assumption: words**`: it closes round the words.
        return Some(format!("{wrap}{}", rest.trim_start()));
    }
    None
}

/// CONS-040: a point's last bracket, when it reads as where the point came
/// from, and the words without it. It ends the point (a full stop after it
/// is kept), and one of its words is a source: `brain`, `brain.md`,
/// `lessons` or `lessons.md`, `mock`, `ticket` or `spec`, a file with an
/// extension of two to five letters (`15-motion.md`, `docs/specs/…`), a
/// spec's id (`MOTION-036`) or a ticket's (`T-41`).
fn trailing_source(text: &str) -> Option<(String, String)> {
    let trimmed = text.trim_end();
    let (body, stop) = match trimmed.strip_suffix('.') {
        Some(body) if body.ends_with(')') => (body, "."),
        _ => (trimmed, ""),
    };
    let body = body.strip_suffix(')')?;
    // The bracket that opens the last one, counting any inside it.
    let mut depth = 0usize;
    let mut open = None;
    for (i, c) in body.char_indices().rev() {
        match c {
            ')' => depth += 1,
            '(' if depth == 0 => {
                open = Some(i);
                break;
            }
            '(' => depth -= 1,
            _ => {}
        }
    }
    let open = open?;
    let inside = body[open + 1..].trim();
    if inside.is_empty()
        || !inside
            .split(|c: char| c.is_whitespace() || ",;`\"'".contains(c))
            .any(is_source_word)
    {
        return None;
    }
    let words = body[..open].trim_end();
    if words.is_empty() {
        return None;
    }
    Some((format!("{words}{stop}"), inside.to_owned()))
}

fn is_source_word(word: &str) -> bool {
    let word = word.trim_matches(|c: char| ".:)(".contains(c));
    if word.is_empty() {
        return false;
    }
    let lower = word.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "brain" | "brain.md" | "lessons" | "lessons.md" | "mock" | "ticket" | "spec" | "specs"
    ) {
        return true;
    }
    // A file: a name, a dot and an extension of letters.
    if let Some((name, ext)) = word.rsplit_once('.')
        && !name.is_empty()
        && (2..=5).contains(&ext.len())
        && ext.bytes().all(|b| b.is_ascii_lowercase())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"/_.-".contains(&b))
    {
        return true;
    }
    // A spec's id (`MOTION-036`) or a ticket's (`T-41`).
    if let Some((prefix, number)) = word.split_once('-') {
        let id = !number.is_empty() && number.len() <= 5 && number.bytes().all(|b| b.is_ascii_digit());
        let prefix_ok = (1..=10).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_uppercase());
        if id && prefix_ok && (prefix == "T" || prefix.len() >= 2) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cons_030_only_nodus_consultants_are_consultations() {
        assert_eq!(consultant_of("nodus:consult-ux"), Some("ux"));
        assert_eq!(consultant_of("nodus:consult-api-design"), Some("api-design"));
        assert_eq!(consultant_of("consult-ux"), None);
        assert_eq!(consultant_of("general-purpose"), None);
        assert_eq!(consultant_of("nodus:consult-UX"), None);
        assert_eq!(consultant_of("nodus:consult-"), None);
        assert_eq!(consultant_of("nodus:views"), None);
    }

    #[test]
    fn cons_031_names_read_as_titles() {
        assert_eq!(consultant_title("ux"), "UX");
        assert_eq!(consultant_title("api-design"), "API design");
        assert_eq!(consultant_title("copy"), "Copy");
        assert_eq!(consultant_title("design-system"), "Design system");
        assert_eq!(consultant_title("a11y"), "A11y");
    }

    #[test]
    fn cons_033_the_closing_block_comes_off_the_answer() {
        let answer = "A button (brain.md).\n\n<consultation>\nsettled: yes\nlesson: Empty states offer the next step.\nassumption: Narrow sheets take links.\nassumption: The sheet is 280 wide.\n</consultation>\n";
        let (words, closing) = split_closing(answer);
        assert_eq!(words, "A button (brain.md).");
        assert_eq!(
            closing,
            Some(Closing {
                settled: true,
                lessons: vec!["Empty states offer the next step.".into()],
                assumptions: vec!["Narrow sheets take links.".into(), "The sheet is 280 wide.".into()],
            })
        );
        let (words, closing) = split_closing("Not sure yet.\n<consultation>\nsettled: no\n</consultation>");
        assert_eq!(words, "Not sure yet.");
        assert!(!closing.unwrap().settled);
        // A task notification's result has it escaped.
        let (words, closing) = split_closing("Yes.\n&lt;consultation&gt;\nsettled: yes\n&lt;/consultation&gt;");
        assert_eq!(words, "Yes.");
        assert!(closing.unwrap().settled);
        assert_eq!(split_closing("  Just words. "), ("Just words.".into(), None));
    }

    fn round(answer: Option<&str>) -> ConsultRound {
        let mut round = ConsultRound::asked("Which?");
        if let Some(answer) = answer {
            round.set_answer(answer);
        }
        round
    }

    #[test]
    fn cons_036_the_last_round_says_how_it_is_going() {
        let block = |rounds| Consult {
            consultant: "ux".into(),
            rounds,
        };
        assert_eq!(block(vec![round(None)]).state(), ConsultState::Working);
        let settled = "A.\n<consultation>\nsettled: yes\nassumption: one\n</consultation>";
        let open = "B.\n<consultation>\nsettled: no\nassumption: one\nassumption: two\n</consultation>";
        assert_eq!(block(vec![round(Some(settled))]).state(), ConsultState::Settled);
        assert_eq!(block(vec![round(Some(open))]).state(), ConsultState::Unsettled);
        assert_eq!(block(vec![round(Some("No block."))]).state(), ConsultState::Unsettled);
        let both = block(vec![round(Some(open)), round(Some(settled))]);
        assert_eq!(both.state(), ConsultState::Settled);
        // CONS-037: the same assumption twice counts once.
        assert_eq!(both.assumptions(), 2);
        assert_eq!(
            block(vec![round(Some(settled)), round(None)]).state(),
            ConsultState::Working
        );
        let mut stopped = round(None);
        stopped.stopped = true;
        assert_eq!(block(vec![stopped]).state(), ConsultState::Stopped);
        let mut failed = round(None);
        failed.failed = Some("Agent type not found".into());
        assert_eq!(
            block(vec![failed]).state(),
            ConsultState::Failed("Agent type not found".into())
        );
    }

    #[test]
    fn cons_039_an_answer_comes_apart_into_points() {
        let answer = "**1. Colour: none of its own.**\n- Use the toast the board has (docs/specs/11-board-overlays.md, Toast visual spec).\n- Keep it free of accent (brain.md, Colour; MOTION-001).\n  - Words say who replied,\n    in sentence case (brain.md).\n2. Stays 4200ms (BOARD-139, BAR-032; `TOAST_MS` in crates/nodus-ui-board/src/board/canvas.rs).\n\nAssumption: a reply is everyday UI (no source).\n\n```rust\nlet x = (1);\n```\n\n---\n\n## Check\n| a | b |\n|---|---|\n\nPlain words (as I said).";
        /// A point as depth, marker, words, source and whether it's an assumption.
        type Shown<'a> = (usize, Option<&'a str>, &'a str, Option<&'a str>, bool);
        let points = answer_points(answer);
        let shown: Vec<Shown<'_>> = points
            .iter()
            .map(|p| {
                (
                    p.depth,
                    p.marker.as_deref(),
                    p.markdown.as_str(),
                    p.source.as_deref(),
                    p.assumption,
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (0, None, "**1. Colour: none of its own.**", None, false),
                (
                    0,
                    Some("•"),
                    "Use the toast the board has.",
                    Some("docs/specs/11-board-overlays.md, Toast visual spec"),
                    false
                ),
                (
                    0,
                    Some("•"),
                    "Keep it free of accent.",
                    Some("brain.md, Colour; MOTION-001"),
                    false
                ),
                (
                    1,
                    Some("•"),
                    "Words say who replied,\nin sentence case.",
                    Some("brain.md"),
                    false
                ),
                (
                    0,
                    Some("2."),
                    "Stays 4200ms.",
                    Some("BOARD-139, BAR-032; `TOAST_MS` in crates/nodus-ui-board/src/board/canvas.rs"),
                    false
                ),
                (0, None, "a reply is everyday UI (no source).", None, true),
                (0, None, "```rust\nlet x = (1);\n```", None, false),
                (0, None, "**Check**", None, false),
                (0, None, "| a | b |\n|---|---|", None, false),
                (0, None, "Plain words (as I said).", None, false),
            ]
        );
    }

    #[test]
    fn cons_040_only_a_bracket_that_names_a_source_moves() {
        let source = trailing_source;
        assert_eq!(source("A button (brain)."), Some(("A button.".into(), "brain".into())));
        assert_eq!(source("A link (T-41)"), Some(("A link".into(), "T-41".into())));
        assert_eq!(
            source("Quiet (lessons.md 2026-11-14)"),
            Some(("Quiet".into(), "lessons.md 2026-11-14".into()))
        );
        assert_eq!(
            source("Fades (see MOTION-036 (draw-in))"),
            Some(("Fades".into(), "see MOTION-036 (draw-in)".into()))
        );
        assert_eq!(source("Two options (a or b)."), None);
        assert_eq!(source("Version (v1.0)"), None);
        assert_eq!(source("e.g. this (e.g.)"), None);
        assert_eq!(source("(brain.md)"), None);
        assert_eq!(source("Mid (brain.md) sentence."), None);
    }

    #[test]
    fn cons_041_the_assumption_label_comes_off() {
        assert_eq!(
            strip_assumption("Assumption: narrow sheets"),
            Some("narrow sheets".into())
        );
        assert_eq!(strip_assumption("**Assumption:** narrow"), Some("narrow".into()));
        assert_eq!(strip_assumption("**Assumption: narrow**"), Some("**narrow**".into()));
        assert_eq!(strip_assumption("assumption: lower"), Some("lower".into()));
        assert_eq!(strip_assumption("An assumption: no"), None);
        assert_eq!(strip_assumption("Assume"), None);
    }
}
