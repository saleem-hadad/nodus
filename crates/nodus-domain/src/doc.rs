//! Doc cards (spec 24): a markdown file in the project, shown on the board
//! and kept in step with the file. What a doc is (its role, title, preview
//! and summary) is read from the file's text here (DOC-010…DOC-014).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::board::Rect;
use crate::js;
use crate::markdown::strip_markdown;

mod claude;
mod comments;

pub use claude::*;
pub use comments::*;

string_enum! {
    /// What a doc is for (DOC-010), from its name or a line at its top.
    pub enum DocRole {
        Intent = "intent",
        Spec = "spec",
        Plan = "plan",
        Rules = "rules",
        Doc = "doc",
    }
}

/// A doc card on the board (DOC-001): a markdown file in the project's
/// folder. Removing the card never touches the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardDoc {
    /// A lowercase v4 UUID.
    pub id: String,
    /// The file, relative to the project's folder, `/` between its parts
    /// (DOC-005). A board holds a file once.
    pub path: String,
    /// The card's top left, in board units, rounded.
    pub x: f64,
    pub y: f64,
    /// `true` while it's open in place (DOC-030).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    /// The open doc's text size, once resized (DOC-031).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    /// Its Claude's session (DOC-080), once it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The session that put it up with its board tools (DOC-130).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Its comment threads, oldest first, at most 200 (DOC-110): kept with
    /// the board, never in the file. Threads that can't be read are left out.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "comments::readable"
    )]
    pub comments: Vec<DocComment>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardDoc {
    /// DOC-020: a doc card's size, in board units.
    pub const W: f64 = 214.0;
    pub const H: f64 = 160.0;
    /// DOC-001: the most docs a board keeps.
    pub const MAX: usize = 200;
    /// DOC-001: the longest path kept, in UTF-16 units.
    pub const MAX_PATH: usize = 1000;

    /// DOC-031: the open doc's size until it's resized.
    pub const OPEN_W: f64 = 620.0;
    pub const OPEN_H: f64 = 560.0;
    /// DOC-031: the smallest it's resized to, for its text.
    pub const OPEN_MIN_W: f64 = 420.0;
    pub const OPEN_MIN_H: f64 = 320.0;
    /// DOC-031, DOC-084: its Claude's column, at the open doc's right.
    pub const CLAUDE_W: f64 = 300.0;

    /// The card's box (closed).
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: Self::W,
            h: Self::H,
        }
    }

    /// DOC-030: it's open in place.
    pub fn is_open(&self) -> bool {
        self.expanded == Some(true)
    }

    /// DOC-031: the open doc's size: its text's, 620×560 until resized.
    pub fn open_size(&self) -> (f64, f64) {
        (self.w.unwrap_or(Self::OPEN_W), self.h.unwrap_or(Self::OPEN_H))
    }

    /// How many comment threads it has (DOC-021, DOC-116).
    pub fn comment_count(&self) -> usize {
        self.comments.len()
    }

    /// A thread on it, by id.
    pub fn comment(&self, id: &str) -> Option<&DocComment> {
        self.comments.iter().find(|c| c.id == id)
    }

    /// The open doc's box, its top left where the card's is (DOC-030).
    pub fn open_rect(&self) -> Rect {
        let (w, h) = self.open_size();
        Rect {
            x: self.x,
            y: self.y,
            w,
            h,
        }
    }
}

/// A doc's file as the core last read it (DOC-003), in memory only.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocFile {
    /// Its text; empty when it isn't there, is too large or isn't text.
    pub text: String,
    /// When it was last modified (ms), 0 when it isn't there.
    pub mtime: f64,
    pub exists: bool,
    /// Over [`DocFile::MAX_BYTES`] (DOC-049).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_large: bool,
    /// Not UTF-8 (DOC-049).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_text: bool,
}

impl DocFile {
    /// DOC-049: the largest file read as text.
    pub const MAX_BYTES: u64 = 2 * 1024 * 1024;

    /// A file that isn't there (DOC-056).
    pub fn missing() -> Self {
        Self::default()
    }

    /// Whether its text can be read: it's there, not too large, and text.
    pub fn readable(&self) -> bool {
        self.exists && !self.too_large && !self.not_text
    }
}

/// The text the editor holds for a file's (DOC-040): `\n` between lines,
/// whatever the file has, and without the file's final line break, which
/// a save puts back (DOC-052).
pub fn editor_text(file_text: &str) -> String {
    let text = file_text.replace("\r\n", "\n");
    match text.strip_suffix('\n') {
        Some(body) => body.to_owned(),
        None => text,
    }
}

/// DOC-052: the editor's text as the file is written: with the line endings
/// the file had (CRLF when its first line break was) and a final line break
/// as it had one. A new file (`was` none) ends with one.
pub fn file_text(text: &str, was: Option<&str>) -> String {
    let crlf = was.is_some_and(|w| w.find('\n').is_some_and(|at| w[..at].ends_with('\r')));
    let mut out = text.to_owned();
    if was.is_none_or(|w| w.ends_with('\n')) {
        out.push('\n');
    }
    if crlf { out.replace('\n', "\r\n") } else { out }
}

/// Who changed a doc's file on disk (DOC-053), as `ev:doc-file`'s `by`
/// names them: `nodus`, `claude`, a session's id, or `editor`.
pub const DOC_BY_NODUS: &str = "nodus";
pub const DOC_BY_CLAUDE: &str = "claude";
pub const DOC_BY_EDITOR: &str = "editor";

/// What a doc card's face says (DOC-021), read from its path and file.
#[derive(Debug, Clone, PartialEq)]
pub struct DocFace {
    /// DOC-014.
    pub short_path: String,
    /// DOC-010.
    pub role: DocRole,
    /// DOC-011.
    pub title: String,
    /// DOC-012: its first paragraph, or none for `No text yet`.
    pub preview: Option<String>,
    /// DOC-013, none when its role has nothing to say.
    pub summary: Option<String>,
    /// Whether its text was read: a file that's gone, too large or not text
    /// shows its role, short path and name only (DOC-049, DOC-056).
    pub readable: bool,
}

impl DocFace {
    pub fn read(path: &str, file: &DocFile) -> Self {
        let short_path = short_path(path);
        if !file.readable() {
            return Self {
                short_path,
                role: role(path, ""),
                title: file_stem(path),
                preview: None,
                summary: None,
                readable: false,
            };
        }
        let text = &file.text;
        let role = role(path, text);
        Self {
            short_path,
            role,
            title: title(path, text),
            preview: preview(text),
            summary: summary(role, text),
            readable: true,
        }
    }
}

/// DOC-005: whether a path names a markdown file, `.md` or `.markdown`,
/// case aside.
pub fn is_markdown(path: &str) -> bool {
    let name = file_name(path).to_lowercase();
    (name.ends_with(".md") && name.len() > 3) || (name.ends_with(".markdown") && name.len() > 9)
}

/// The path's last part.
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The file's name without its extension.
pub fn file_stem(path: &str) -> String {
    let name = file_name(path);
    match name.rfind('.') {
        Some(dot) if dot > 0 => name[..dot].to_owned(),
        _ => name.to_owned(),
    }
}

/// DOC-014: the path's last two parts, or the file name for a file at the
/// folder's root.
pub fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    match parts.as_slice() {
        [] => String::new(),
        [name] => (*name).to_owned(),
        [.., folder, name] => format!("{folder}/{name}"),
    }
}

/// The path an open doc's header shows: as the board keeps it, or for a
/// file outside the project (a consultant's brain, CONS-056), its last two
/// parts (`ux/brain.md`) rather than the data folder's whole path.
pub fn shown_path(path: &str) -> String {
    let bytes = path.as_bytes();
    let absolute = path.starts_with('/') || (bytes.len() > 2 && bytes[1] == b':' && bytes[2] == b'/');
    if absolute { short_path(path) } else { path.to_owned() }
}

/// A line of the text as the face reads it: prose, or a line inside a
/// fence, with the fence's language. Fence lines themselves and a front
/// matter block are left out (DOC-010…DOC-013).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Line<'a> {
    Prose(&'a str),
    Fenced { lang: &'a str, text: &'a str },
}

/// A fence's opening: its mark (``` ` ``` or `~`), how many, and its language.
pub(crate) fn fence_open(line: &str) -> Option<(char, usize, &str)> {
    let t = line.trim_start();
    let mark = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let count = t.chars().take_while(|c| *c == mark).count();
    if count < 3 {
        return None;
    }
    let info = t[count..].trim();
    // A backtick fence's info string has no backticks.
    if mark == '`' && info.contains('`') {
        return None;
    }
    Some((mark, count, info.split_whitespace().next().unwrap_or("")))
}

pub(crate) fn fence_closes(line: &str, mark: char, count: usize) -> bool {
    let t = line.trim();
    t.chars().take_while(|c| *c == mark).count() >= count && t.chars().all(|c| c == mark)
}

fn lines(text: &str) -> Vec<Line<'_>> {
    let all: Vec<&str> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    // Front matter: a first line `---` up to the next `---`.
    let mut start = 0;
    if all.first().is_some_and(|l| l.trim_end() == "---")
        && let Some(end) = all.iter().skip(1).position(|l| l.trim_end() == "---")
    {
        start = end + 2;
    }
    let mut out = Vec::new();
    let mut fence: Option<(char, usize, &str)> = None;
    for line in &all[start.min(all.len())..] {
        match fence {
            Some((mark, count, _)) if fence_closes(line, mark, count) => fence = None,
            Some((_, _, lang)) => out.push(Line::Fenced { lang, text: line }),
            None => match fence_open(line) {
                Some(open) => fence = Some(open),
                None => out.push(Line::Prose(line)),
            },
        }
    }
    out
}

fn prose(text: &str) -> impl Iterator<Item = &str> {
    lines(text).into_iter().filter_map(|l| match l {
        Line::Prose(text) => Some(text),
        Line::Fenced { .. } => None,
    })
}

/// A heading's level and words: `#`…`######`, then a space or the end.
pub(crate) fn heading(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    if line.len() - t.len() > 3 {
        return None;
    }
    let level = t.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &t[level..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    Some((level, rest.trim()))
}

/// How a list item starts: its indent, whether it's numbered, and what
/// follows its mark (`- `, `* `, `+ `, `1. `).
pub(crate) fn list_item(line: &str) -> Option<(usize, bool, &str)> {
    let t = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - t.len();
    for mark in ["- ", "* ", "+ "] {
        if let Some(rest) = t.strip_prefix(mark) {
            return Some((indent, false, rest));
        }
    }
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits)
        && let Some(rest) = t[digits..].strip_prefix(". ")
    {
        return Some((indent, true, rest));
    }
    None
}

/// A list item at the left edge (an indent under 2), not one nested in another.
fn top_item(line: &str) -> Option<(bool, &str)> {
    list_item(line)
        .filter(|(indent, ..)| *indent < 2)
        .map(|(_, n, rest)| (n, rest))
}

/// A thematic break: three or more of `-`, `*` or `_`, spaces aside.
pub(crate) fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && ['-', '*', '_'].iter().any(|m| t.chars().all(|c| c == *m))
}

fn words_of(line: &str) -> impl Iterator<Item = String> + '_ {
    line.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

/// DOC-010: its role, first that applies: a `<!-- role: … -->` first line,
/// then its name and folders.
pub fn role(path: &str, text: &str) -> DocRole {
    if let Some(first) = prose(text).find(|l| !js::trim(l).is_empty()) {
        let squeezed: String = first
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_lowercase();
        if let Some(role) = squeezed
            .strip_prefix("<!--role:")
            .and_then(|r| r.strip_suffix("-->"))
            .and_then(DocRole::parse)
        {
            return role;
        }
    }
    let name = file_name(path).to_lowercase();
    let folders: Vec<String> = path.split('/').rev().skip(1).map(str::to_lowercase).collect();
    let named = |word: &str| {
        name == format!("{word}.md") || name.ends_with(&format!("-{word}.md")) || name.ends_with(&format!(".{word}.md"))
    };
    let under = |folder: &str| folders.iter().any(|f| f == folder) && name != "readme.md";
    if name == "claude.md" || name == "claude.local.md" {
        DocRole::Rules
    } else if named("intent") {
        DocRole::Intent
    } else if named("spec") || under("specs") {
        DocRole::Spec
    } else if named("plan") || under("plans") {
        DocRole::Plan
    } else {
        DocRole::Doc
    }
}

/// DOC-011: its first level-1 heading, without its markdown, else the file
/// name without its extension.
pub fn title(path: &str, text: &str) -> String {
    prose(text)
        .filter_map(heading)
        .filter(|(level, words)| *level == 1 && !words.is_empty())
        .map(|(_, words)| js::trim(&strip_markdown(words)).to_owned())
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| file_stem(path))
}

/// DOC-012: whether a line starts a paragraph: not a heading, a list item,
/// a quote, a table row, a rule or an HTML comment.
fn is_paragraph(line: &str) -> bool {
    let t = js::trim(line);
    !t.is_empty()
        && heading(line).is_none()
        && list_item(line).is_none()
        && !t.starts_with('>')
        && !t.starts_with('|')
        && !t.starts_with("<!--")
        && !is_rule(line)
}

/// DOC-012: its first paragraph, its lines joined, without its markdown;
/// none when it has none (`No text yet`).
pub fn preview(text: &str) -> Option<String> {
    let lines: Vec<&str> = prose(text).collect();
    let start = lines.iter().position(|l| is_paragraph(l))?;
    let paragraph: Vec<&str> = lines[start..]
        .iter()
        .take_while(|l| is_paragraph(l))
        .map(|l| js::trim(l))
        .collect();
    let text = js::collapse_spaces(&strip_markdown(&paragraph.join(" ")));
    let text = js::trim(&text);
    (!text.is_empty()).then(|| text.to_owned())
}

fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The lines under the first heading whose words `pick` takes, up to the
/// next heading of its level or above.
fn section<'a>(lines: &[&'a str], pick: impl Fn(&str) -> bool) -> Option<Vec<&'a str>> {
    let (at, level) = lines.iter().enumerate().find_map(|(i, l)| {
        heading(l)
            .filter(|(_, words)| words_of(words).any(|w| pick(&w)))
            .map(|(level, _)| (i, level))
    })?;
    Some(
        lines[at + 1..]
            .iter()
            .take_while(|l| heading(l).is_none_or(|(next, _)| next > level))
            .copied()
            .collect(),
    )
}

/// A list item that starts with a bold id, such as `**RAIL-001**`.
fn has_bold_id(rest: &str) -> bool {
    let Some(inner) = rest.strip_prefix("**") else {
        return false;
    };
    let Some(end) = inner.find("**") else {
        return false;
    };
    let id = &inner[..end];
    let Some((prefix, number)) = id.rsplit_once('-') else {
        return false;
    };
    !prefix.is_empty()
        && prefix.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && prefix
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
}

/// DOC-013: what's in it, by its role; none for an intent without sections.
pub fn summary(role: DocRole, text: &str) -> Option<String> {
    let prose_lines: Vec<&str> = prose(text).collect();
    match role {
        DocRole::Spec => {
            let n = match section(&prose_lines, |w| w == "criteria" || w == "criterion") {
                Some(under) => under.iter().filter(|l| top_item(l).is_some()).count(),
                None => prose_lines
                    .iter()
                    .filter_map(|l| list_item(l))
                    .filter(|(_, _, rest)| has_bold_id(rest))
                    .count(),
            };
            Some(match n {
                0 => "No criteria yet".into(),
                n => count(n, "criterion", "criteria"),
            })
        }
        DocRole::Plan => {
            let numbered = |l: &&str| top_item(l).is_some_and(|(numbered, _)| numbered);
            let n = match section(&prose_lines, |w| w == "slice" || w == "slices") {
                Some(under) => under.iter().filter(|l| numbered(l)).count(),
                None => prose_lines
                    .iter()
                    .filter(|l| list_item(l).is_some_and(|(indent, numbered, _)| indent == 0 && numbered))
                    .count(),
            };
            Some(match n {
                0 => "No slices yet".into(),
                n => count(n, "slice", "slices"),
            })
        }
        DocRole::Rules => {
            let listed = prose_lines
                .iter()
                .filter_map(|l| list_item(l))
                .filter(|(_, _, rest)| rest.starts_with('`'))
                .count();
            let fenced = lines(text)
                .into_iter()
                .filter(|l| match l {
                    Line::Fenced { lang, text } => {
                        ["sh", "bash", "zsh", "shell", "console"].contains(&lang.to_lowercase().as_str())
                            && !js::trim(text).is_empty()
                    }
                    Line::Prose(_) => false,
                })
                .count();
            Some(match listed + fenced {
                0 => "No commands yet".into(),
                n => count(n, "command", "commands"),
            })
        }
        DocRole::Intent => {
            let sections: Vec<String> = prose_lines
                .iter()
                .filter_map(|l| heading(l))
                .filter(|(level, _)| *level == 2)
                .map(|(_, words)| js::trim(&strip_markdown(words)).to_lowercase())
                .filter(|w| !w.is_empty())
                .collect();
            (!sections.is_empty()).then(|| sections.join(" · "))
        }
        DocRole::Doc => {
            // Marks on their own (`#`, `-`, `|`) aren't words.
            let n: usize = prose_lines
                .iter()
                .map(|l| {
                    l.split_whitespace()
                        .filter(|w| w.chars().any(char::is_alphanumeric))
                        .count()
                })
                .sum();
            Some(count(n, "word", "words"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> DocFile {
        DocFile {
            text: text.into(),
            mtime: 1.0,
            exists: true,
            ..DocFile::default()
        }
    }

    #[test]
    fn doc_052_writes_the_editors_text_as_the_file_had_it() {
        assert_eq!(editor_text("# A\nb\n"), "# A\nb");
        assert_eq!(editor_text("# A\r\nb\r\n\r\n"), "# A\nb\n");
        assert_eq!(editor_text("no break"), "no break");
        // Its line endings and final break come back.
        assert_eq!(file_text("# A\nb!", Some("# A\nb\n")), "# A\nb!\n");
        assert_eq!(file_text("# A\nb!", Some("# A\r\nb\r\n")), "# A\r\nb!\r\n");
        assert_eq!(file_text("a\nb", Some("a\nb")), "a\nb", "no final break, none added");
        assert_eq!(file_text("a\nb", None), "a\nb\n", "a new file ends with one");
        // Round trip, blank lines at the end kept.
        for was in ["# A\n\nb\n\n", "x\r\ny\r\n", "", "\n"] {
            assert_eq!(file_text(&editor_text(was), Some(was)), was);
        }
    }

    #[test]
    fn doc_001_keeps_a_doc_as_state_json_has_it() {
        let raw = serde_json::json!({
            "id": "d1", "path": "docs/specs/24-doc-cards.md", "x": 10, "y": 20,
            "comments": [{
                "id": "c1",
                "anchor": { "text": "cards", "before": "Doc ", "after": "", "line": 1 },
                "text": "Why cards?",
                "at": 4
            }],
            "createdAt": 5,
            "later": true
        });
        let doc: BoardDoc = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(
            (doc.x, doc.y, doc.expanded, doc.from.as_deref()),
            (10.0, 20.0, None, None)
        );
        assert_eq!(doc.comment_count(), 1, "DOC-110: its comments, with the board");
        assert_eq!(doc.comment("c1").map(|c| c.text.as_str()), Some("Why cards?"));
        // A thread that can't be read is left out, not the doc.
        let odd: BoardDoc = serde_json::from_value(serde_json::json!({
            "id": "d2", "path": "a.md", "x": 0, "y": 0, "createdAt": 1, "comments": [{ "id": "c1" }]
        }))
        .unwrap();
        assert_eq!(odd.comment_count(), 0);
        assert_eq!(
            crate::json::to_string(&doc).unwrap(),
            crate::json::to_string(&raw).unwrap(),
            "what it doesn't know yet is kept"
        );
        assert_eq!(
            doc.rect(),
            Rect {
                x: 10.0,
                y: 20.0,
                w: 214.0,
                h: 160.0
            }
        );
    }

    #[test]
    fn doc_030_doc_031_opens_in_place_at_620_by_560_until_resized() {
        let raw = serde_json::json!({ "id": "d1", "path": "a.md", "x": 10, "y": 20, "createdAt": 5 });
        let mut doc: BoardDoc = serde_json::from_value(raw).unwrap();
        assert!(!doc.is_open());
        assert_eq!(doc.open_size(), (620.0, 560.0));
        doc.expanded = Some(true);
        (doc.w, doc.h) = (Some(800.0), Some(400.0));
        assert!(doc.is_open());
        assert_eq!(
            doc.open_rect(),
            Rect {
                x: 10.0,
                y: 20.0,
                w: 800.0,
                h: 400.0
            },
            "its top left stays where the card's is"
        );
    }

    #[test]
    fn doc_005_knows_markdown_files() {
        for path in ["a.md", "docs/A.MD", "x/notes.markdown", "README.Markdown"] {
            assert!(is_markdown(path), "{path}");
        }
        for path in ["a.txt", "md", ".md", "docs/.markdown", "a.md/b", "a.mdx"] {
            assert!(!is_markdown(path), "{path}");
        }
    }

    #[test]
    fn doc_010_reads_the_role_from_a_first_line_then_the_name() {
        assert_eq!(role("notes.md", "\n\n<!--  Role: PLAN -->\n# Hi"), DocRole::Plan);
        assert_eq!(role("CLAUDE.md", "<!-- role: intent -->"), DocRole::Intent);
        assert_eq!(role("x.md", "---\ntitle: x\n---\n<!-- role: spec -->"), DocRole::Spec);
        assert_eq!(
            role("x.md", "# Hi\n<!-- role: spec -->"),
            DocRole::Doc,
            "only the first line"
        );
        assert_eq!(role("x.md", "<!-- role: memo -->"), DocRole::Doc);
        for (path, expected) in [
            ("CLAUDE.md", DocRole::Rules),
            ("app/claude.local.md", DocRole::Rules),
            ("docs/work/billing/intent.md", DocRole::Intent),
            ("billing-intent.md", DocRole::Intent),
            ("billing.intent.md", DocRole::Intent),
            ("spec.md", DocRole::Spec),
            ("a/billing-spec.md", DocRole::Spec),
            ("docs/specs/23-rails.md", DocRole::Spec),
            ("specs/deep/er/thing.md", DocRole::Spec),
            ("docs/specs/README.md", DocRole::Doc),
            ("plan.md", DocRole::Plan),
            ("x.plan.md", DocRole::Plan),
            ("plans/q1.md", DocRole::Plan),
            ("plans/readme.md", DocRole::Doc),
            ("intents.md", DocRole::Doc),
            ("notes/specsheet.md", DocRole::Doc),
            ("README.md", DocRole::Doc),
        ] {
            assert_eq!(role(path, ""), expected, "{path}");
        }
    }

    #[test]
    fn doc_011_takes_the_first_level_1_heading_else_the_name() {
        assert_eq!(
            title("a/b.md", "intro\n## Two\n#  **Saved** `searches` \n# Later"),
            "Saved searches"
        );
        assert_eq!(title("a/b.md", "```\n# not this\n```\n# This"), "This");
        assert_eq!(title("docs/team-billing.md", "## Only level two"), "team-billing");
        assert_eq!(title("notes.markdown", "#hashtag"), "notes");
        assert_eq!(title("x.md", "---\n# front\n---\nbody"), "x");
    }

    #[test]
    fn doc_012_previews_the_first_paragraph() {
        let text = "# Title\n\n<!-- c -->\n- a list\n> quoted\n| a | b |\n---\n\nThe **first** line\nruns [on](http://x) here.\n\nNext.";
        assert_eq!(preview(text).as_deref(), Some("The first line runs on here."));
        assert_eq!(preview("# Only a heading\n\n- and a list"), None);
        assert_eq!(preview("```\ncode only\n```"), None);
        assert_eq!(preview("1. numbered\n***\nAfter"), Some("After".into()));
    }

    #[test]
    fn doc_013_summarises_a_spec_by_its_criteria() {
        let text = "# S\n## Acceptance criteria\n- one\n  - detail\n- two\n### More\n- three\n## Next\n- not this";
        assert_eq!(summary(DocRole::Spec, text).as_deref(), Some("3 criteria"));
        let ids = "# 23\n- **RAIL-001** a\n  - sub\n- **RAIL-002** b\n- plain\n```\n- **RAIL-003** fenced\n```";
        assert_eq!(summary(DocRole::Spec, ids).as_deref(), Some("2 criteria"));
        assert_eq!(
            summary(DocRole::Spec, "## Criteria\n- one").as_deref(),
            Some("1 criterion")
        );
        assert_eq!(summary(DocRole::Spec, "# Nothing").as_deref(), Some("No criteria yet"));
    }

    #[test]
    fn doc_013_summarises_a_plan_by_its_slices() {
        let text = "# P\n1. not a slice\n## Slices\n1. one\n   1. nested\n2. two\n- bullet\n## After\n3. no";
        assert_eq!(summary(DocRole::Plan, text).as_deref(), Some("2 slices"));
        assert_eq!(
            summary(DocRole::Plan, "1. a\n  2. b\n3. c").as_deref(),
            Some("2 slices")
        );
        assert_eq!(summary(DocRole::Plan, "## Slice\n1. one").as_deref(), Some("1 slice"));
        assert_eq!(summary(DocRole::Plan, "- a").as_deref(), Some("No slices yet"));
    }

    #[test]
    fn doc_013_summarises_rules_by_their_commands() {
        let text = "# Rules\n- `cargo test`\n- run `x`\n```sh\ncargo fmt\n\ncargo clippy\n```\n```rust\nfn main() {}\n```\n~~~console\n$ ls\n~~~";
        assert_eq!(summary(DocRole::Rules, text).as_deref(), Some("4 commands"));
        assert_eq!(summary(DocRole::Rules, "- `a`").as_deref(), Some("1 command"));
        assert_eq!(summary(DocRole::Rules, "Be kind.").as_deref(), Some("No commands yet"));
    }

    #[test]
    fn doc_013_summarises_an_intent_by_its_sections_and_a_doc_by_its_words() {
        let intent = "# Saved searches\n\n## Desired outcome\n\n## **Success**\n### deeper\n## Out of scope\n";
        assert_eq!(
            summary(DocRole::Intent, intent).as_deref(),
            Some("desired outcome · success · out of scope")
        );
        assert_eq!(summary(DocRole::Intent, "# Just a title"), None);
        assert_eq!(
            summary(DocRole::Doc, "# Hi there\n\none  two\n```\nskipped words\n```").as_deref(),
            Some("4 words")
        );
        assert_eq!(summary(DocRole::Doc, "word").as_deref(), Some("1 word"));
        assert_eq!(summary(DocRole::Doc, "").as_deref(), Some("0 words"));
    }

    #[test]
    fn doc_014_shortens_the_path_to_its_last_two_parts() {
        assert_eq!(short_path("docs/work/team-billing/intent.md"), "team-billing/intent.md");
        assert_eq!(short_path("docs/a.md"), "docs/a.md");
        assert_eq!(short_path("CLAUDE.md"), "CLAUDE.md");
    }

    #[test]
    fn doc_049_doc_056_a_file_it_cant_read_shows_its_name_only() {
        let face = DocFace::read("docs/specs/x-spec.md", &DocFile::missing());
        assert_eq!(
            face,
            DocFace {
                short_path: "specs/x-spec.md".into(),
                role: DocRole::Spec,
                title: "x-spec".into(),
                preview: None,
                summary: None,
                readable: false,
            }
        );
        let large = DocFile {
            exists: true,
            too_large: true,
            ..DocFile::default()
        };
        assert!(!DocFace::read("a.md", &large).readable);
        let face = DocFace::read("docs/plan.md", &file("# Ship it\n\nIn two steps.\n\n1. One\n2. Two"));
        assert_eq!(
            (
                face.role,
                face.title.as_str(),
                face.preview.as_deref(),
                face.summary.as_deref()
            ),
            (DocRole::Plan, "Ship it", Some("In two steps."), Some("2 slices"))
        );
    }

    #[test]
    fn handles_crlf_and_unclosed_front_matter() {
        assert_eq!(title("x.md", "# Win\r\n\r\nBody\r\n"), "Win");
        assert_eq!(preview("# Win\r\n\r\nBody\r\n").as_deref(), Some("Body"));
        // No closing `---`: it's a rule, not front matter.
        assert_eq!(preview("---\nHello").as_deref(), Some("Hello"));
    }
}
