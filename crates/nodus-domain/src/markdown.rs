//! Markdown as the app reads it in plain text: `stripMarkdown` (CARD-027),
//! which card previews and doc cards (DOC-011, DOC-012) share.

use crate::js;

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// CARD-027: `stripMarkdown`, as its four regular expressions run in V8.
pub fn strip_markdown(text: &str) -> String {
    // /```[\s\S]*?```/g → ' '
    let mut s = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after = &rest[open + 3..];
        let Some(close) = after.find("```") else {
            break;
        };
        s.push_str(&rest[..open]);
        s.push(' ');
        rest = &after[close + 3..];
    }
    s.push_str(rest);

    // /\[([^\]]+)\]\([^)]*\)/g → '$1'
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '['
            && let Some(close) = chars[i + 1..].iter().position(|&c| c == ']').map(|p| p + i + 1)
            && close > i + 1
            && chars.get(close + 1) == Some(&'(')
            && let Some(end) = chars[close + 2..].iter().position(|&c| c == ')').map(|p| p + close + 2)
        {
            out.extend(&chars[i + 1..close]);
            i = end + 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }

    // /(\*\*|__|`)/g → ''
    let chars: Vec<char> = out.chars().collect();
    let mut s = String::with_capacity(out.len());
    let mut i = 0;
    while i < chars.len() {
        let pair = (chars[i], chars.get(i + 1).copied());
        if matches!(pair, ('*', Some('*')) | ('_', Some('_'))) {
            i += 2;
        } else if chars[i] == '`' {
            i += 1;
        } else {
            s.push(chars[i]);
            i += 1;
        }
    }

    // /^\s{0,3}(#{1,6}|>)\s+/gm → ''
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let at_line_start = i == 0 || is_line_terminator(chars[i - 1]);
        if at_line_start && let Some(end) = heading_marker(&chars, i) {
            i = end;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The end of `\s{0,3}(#{1,6}|>)\s+` matched at `at`, backtracking as a
/// regular expression does.
fn heading_marker(chars: &[char], at: usize) -> Option<usize> {
    let lead_max = chars[at..].iter().take(3).take_while(|&&c| js::is_space(c)).count();
    for lead in (0..=lead_max).rev() {
        let q = at + lead;
        let markers: Vec<usize> = match chars.get(q) {
            Some('>') => vec![q + 1],
            Some('#') => {
                let hashes = chars[q..].iter().take(6).take_while(|&&c| c == '#').count();
                (1..=hashes).rev().map(|h| q + h).collect()
            }
            _ => vec![],
        };
        for m in markers {
            let ws = chars[m..].iter().take_while(|&&c| js::is_space(c)).count();
            if ws > 0 {
                return Some(m + ws);
            }
        }
    }
    None
}

// ---- a doc's lines, as its editor draws them (DOC-040, DOC-041) ----------------------

/// What a line of a doc is (DOC-041), which says how it's drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdKind {
    /// A blank line, compact off the caret's line (DOC-042).
    Blank,
    /// `#` to `######`.
    Heading(u8),
    /// `- `, `* ` or `+ `, `indent` spaces in.
    Bullet { indent: usize },
    /// `- [ ] ` or `- [x] `.
    Task { indent: usize, done: bool },
    /// `1. ` and on.
    Numbered { indent: usize },
    /// `> `.
    Quote,
    /// A fence's opening or closing line.
    Fence,
    /// A line inside a fence.
    Code,
    /// `---`, `***`, `___`.
    Rule,
    /// An HTML comment on a line of its own (the role line among them).
    Comment,
    /// A line of a front matter block, its `---` lines included.
    FrontMatter,
    /// A table row (`|`), drawn as its text.
    Table,
    /// Anything else: a paragraph's line.
    Text,
}

/// A line of a doc's text (DOC-040).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdLine {
    pub kind: MdKind,
    /// Its bytes in the text, its line break left out.
    pub range: std::ops::Range<usize>,
    /// Where its words start in it, after its marks (`## `, `- [ ] `,
    /// `> `): the marks are `..content`, shown only on the caret's line.
    pub content: usize,
}

impl MdLine {
    /// Its text, out of the doc's.
    pub fn text<'a>(&self, doc: &'a str) -> &'a str {
        &doc[self.range.clone()]
    }

    /// Its marks, then its words.
    pub fn split<'a>(&self, doc: &'a str) -> (&'a str, &'a str) {
        self.text(doc).split_at(self.content)
    }
}

/// DOC-040: the text's lines, each with what it is. A fence runs to its
/// closing line (or the end), and a front matter block is a first line
/// `---` up to the next.
pub fn md_lines(text: &str) -> Vec<MdLine> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut fence: Option<(char, usize)> = None;
    let has_front = text.split('\n').next().is_some_and(|l| l.trim_end() == "---")
        && text.split('\n').skip(1).any(|l| l.trim_end() == "---");
    let mut front = has_front;
    for (i, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let range = start..start + line.len();
        start += raw.len() + 1;
        if front {
            front = i == 0 || line.trim_end() != "---";
            out.push(MdLine {
                kind: MdKind::FrontMatter,
                range,
                content: 0,
            });
            continue;
        }
        let (kind, content) = match fence {
            Some((mark, count)) => {
                if crate::doc::fence_closes(line, mark, count) {
                    fence = None;
                    (MdKind::Fence, 0)
                } else {
                    (MdKind::Code, 0)
                }
            }
            None => match crate::doc::fence_open(line) {
                Some((mark, count, _)) => {
                    fence = Some((mark, count));
                    (MdKind::Fence, 0)
                }
                None => kind_of(line),
            },
        };
        out.push(MdLine { kind, range, content });
    }
    out
}

/// What a line outside a fence is, and where its words start.
fn kind_of(line: &str) -> (MdKind, usize) {
    let t = line.trim();
    if t.is_empty() {
        return (MdKind::Blank, line.len());
    }
    if let Some((level, _)) = crate::doc::heading(line) {
        let words = line.trim_start()[level..].trim_start();
        return (MdKind::Heading(level as u8), line.len() - words.len());
    }
    if t.starts_with("<!--") && t.ends_with("-->") {
        return (MdKind::Comment, 0);
    }
    if crate::doc::is_rule(line) && line.len() - line.trim_start().len() < 4 {
        return (MdKind::Rule, line.len());
    }
    if let Some((indent, numbered, rest)) = crate::doc::list_item(line) {
        if numbered {
            return (MdKind::Numbered { indent }, line.len() - rest.len());
        }
        for (mark, done) in [("[ ] ", false), ("[x] ", true), ("[X] ", true)] {
            if let Some(words) = rest.strip_prefix(mark) {
                return (MdKind::Task { indent, done }, line.len() - words.len());
            }
        }
        if let Some(done) = match rest.trim_end() {
            "[ ]" => Some(false),
            "[x]" | "[X]" => Some(true),
            _ => None,
        } {
            return (MdKind::Task { indent, done }, line.len());
        }
        return (MdKind::Bullet { indent }, line.len() - rest.len());
    }
    let lead = line.len() - line.trim_start().len();
    if lead < 4
        && let Some(rest) = line.trim_start().strip_prefix('>')
    {
        let words = rest.strip_prefix(' ').unwrap_or(rest);
        return (MdKind::Quote, line.len() - words.len());
    }
    if t.starts_with('|') {
        return (MdKind::Table, 0);
    }
    (MdKind::Text, 0)
}

/// How a stretch of a line's words is drawn (DOC-041's inline styles).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MdStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: bool,
}

/// A stretch of a line's words with one style. A mark (`**`, `` ` ``, `[`,
/// `](url)`, a `\` escaping what follows) shows only on the caret's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdRun {
    pub range: std::ops::Range<usize>,
    pub style: MdStyle,
    pub mark: bool,
}

/// DOC-041: a line's words cut into runs, end to end: `**bold**`,
/// `*italic*` and `_italic_`, `` `code` ``, `~~struck~~` and
/// `[words](url)`, nested as they're written.
pub fn md_inline(text: &str) -> Vec<MdRun> {
    let mut out = Vec::new();
    inline(text, 0, MdStyle::default(), &mut out);
    out
}

fn push(out: &mut Vec<MdRun>, range: std::ops::Range<usize>, style: MdStyle, mark: bool) {
    if range.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut()
        && last.range.end == range.start
        && last.style == style
        && last.mark == mark
    {
        last.range.end = range.end;
        return;
    }
    out.push(MdRun { range, style, mark });
}

fn inline(s: &str, base: usize, style: MdStyle, out: &mut Vec<MdRun>) {
    let b = s.as_bytes();
    let mut plain = 0;
    let mut i = 0;
    let flush = |out: &mut Vec<MdRun>, from: usize, to: usize| push(out, base + from..base + to, style, false);
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1).is_some_and(u8::is_ascii_punctuation) => {
                flush(out, plain, i);
                push(out, base + i..base + i + 1, style, true);
                plain = i + 1;
                i += 2;
            }
            b'`' => {
                let n = b[i..].iter().take_while(|c| **c == b'`').count();
                match code_close(b, i + n, n) {
                    Some(close) if close > i + n => {
                        flush(out, plain, i);
                        push(out, base + i..base + i + n, style, true);
                        let code = MdStyle { code: true, ..style };
                        push(out, base + i + n..base + close, code, false);
                        push(out, base + close..base + close + n, style, true);
                        i = close + n;
                        plain = i;
                    }
                    _ => i += n,
                }
            }
            b'[' => match link_end(b, i) {
                Some((close, end)) => {
                    flush(out, plain, i);
                    push(out, base + i..base + i + 1, style, true);
                    let link = MdStyle { link: true, ..style };
                    inline(&s[i + 1..close], base + i + 1, link, out);
                    push(out, base + close..base + end, style, true);
                    i = end;
                    plain = i;
                }
                None => i += 1,
            },
            b'*' | b'_' | b'~' => match emphasis(b, i) {
                Some((n, close, add)) => {
                    flush(out, plain, i);
                    push(out, base + i..base + i + n, style, true);
                    inline(&s[i + n..close], base + i + n, add(style), out);
                    push(out, base + close..base + close + n, style, true);
                    i = close + n;
                    plain = i;
                }
                None => i += b[i..].iter().take_while(|c| **c == b[i]).count(),
            },
            _ => i += 1,
        }
    }
    flush(out, plain, b.len());
}

/// DOC-041: the url of the link whose words are at byte `at` of a line, if
/// one is: ⌘-click opens it.
pub fn link_at(text: &str, at: usize) -> Option<String> {
    let runs = md_inline(text);
    let words = runs
        .iter()
        .position(|r| r.style.link && !r.mark && r.range.start <= at && at < r.range.end)?;
    runs[words..]
        .iter()
        .find(|r| r.mark && text[r.range.clone()].starts_with("]("))
        .map(|r| text[r.range.start + 2..r.range.end - 1].to_owned())
}

/// The backtick run of exactly `n` that closes a code span from `from`.
fn code_close(b: &[u8], from: usize, n: usize) -> Option<usize> {
    let mut j = from;
    while j < b.len() {
        if b[j] == b'`' {
            let run = b[j..].iter().take_while(|c| **c == b'`').count();
            if run == n {
                return Some(j);
            }
            j += run;
        } else {
            j += 1;
        }
    }
    None
}

/// `[words](url)` from `at`: where `](` is, and the byte after `)`.
fn link_end(b: &[u8], at: usize) -> Option<(usize, usize)> {
    let close = at + 1 + b[at + 1..].iter().position(|c| *c == b']')?;
    if close == at + 1 || b.get(close + 1) != Some(&b'(') {
        return None;
    }
    let end = close + 2 + b[close + 2..].iter().position(|c| *c == b')')?;
    Some((close, end + 1))
}

type AddStyle = fn(MdStyle) -> MdStyle;

/// An emphasis opening at `at`: how many marks, where its closing marks
/// start, and the style it adds. It opens before a non-space and closes
/// after one, and `_` only at a word's edges, so `snake_case` stays as it is.
fn emphasis(b: &[u8], at: usize) -> Option<(usize, usize, AddStyle)> {
    let c = b[at];
    let run = b[at..].iter().take_while(|x| **x == c).count();
    let (n, add): (usize, AddStyle) = match (c, run) {
        (b'*', 2..) => (2, |s| MdStyle { bold: true, ..s }),
        (b'~', 2..) => (2, |s| MdStyle { strike: true, ..s }),
        (b'*' | b'_', 1) => (1, |s| MdStyle { italic: true, ..s }),
        _ => return None,
    };
    let word = |x: Option<&u8>| x.is_some_and(u8::is_ascii_alphanumeric);
    if b.get(at + n).is_none_or(u8::is_ascii_whitespace) || (c == b'_' && at > 0 && word(b.get(at - 1))) {
        return None;
    }
    let mut j = at + n + 1;
    while j + n <= b.len() {
        let same = b[j..j + n].iter().all(|x| *x == c);
        let alone = b.get(j + n) != Some(&c) && b[j - 1] != c;
        if same && alone && !b[j - 1].is_ascii_whitespace() && !(c == b'_' && word(b.get(j + n))) {
            return Some((n, j, add));
        }
        j += 1;
    }
    None
}

/// Lines in a fenced block whose fence is a backtick longer than any run
/// of backticks in them, and at least three (28 CHECK-024, CHECK-088).
pub fn fenced(lines: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in lines.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}\n{lines}\n{fence}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<MdKind> {
        md_lines(text).into_iter().map(|l| l.kind).collect()
    }

    /// The runs as `(text, style letters, mark)`: b, i, c, s, l.
    fn runs(text: &str) -> Vec<(&str, String, bool)> {
        md_inline(text)
            .into_iter()
            .map(|r| {
                let s = r.style;
                let letters: String = [
                    (s.bold, 'b'),
                    (s.italic, 'i'),
                    (s.code, 'c'),
                    (s.strike, 's'),
                    (s.link, 'l'),
                ]
                .into_iter()
                .filter_map(|(on, c)| on.then_some(c))
                .collect();
                (&text[r.range], letters, r.mark)
            })
            .collect()
    }

    /// What a line reads as with its marks hidden.
    fn shown(text: &str) -> String {
        md_inline(text)
            .into_iter()
            .filter(|r| !r.mark)
            .map(|r| &text[r.range])
            .collect()
    }

    #[test]
    fn doc_041_tells_each_line_what_it_is() {
        let text = "# Title\n\n## Part\n### Small\n- one\n  * nested\n- [ ] todo\n- [x] done\n3. third\n> quoted\n---\n<!-- role: spec -->\n| a | b |\nplain words\n```rust\nlet x = 1;\n```\n";
        use MdKind::*;
        assert_eq!(
            kinds(text),
            vec![
                Heading(1),
                Blank,
                Heading(2),
                Heading(3),
                Bullet { indent: 0 },
                Bullet { indent: 2 },
                Task { indent: 0, done: false },
                Task { indent: 0, done: true },
                Numbered { indent: 0 },
                Quote,
                Rule,
                Comment,
                Table,
                Text,
                Fence,
                Code,
                Fence,
                Blank,
            ]
        );
    }

    #[test]
    fn doc_040_marks_come_before_the_words() {
        let text = "## Part two\n- [ ] Ship it\n  - nested\n12. twelfth\n> said\n#nope";
        let lines = md_lines(text);
        let split: Vec<(&str, &str)> = lines.iter().map(|l| l.split(text)).collect();
        assert_eq!(
            split,
            vec![
                ("## ", "Part two"),
                ("- [ ] ", "Ship it"),
                ("  - ", "nested"),
                ("12. ", "twelfth"),
                ("> ", "said"),
                ("", "#nope"),
            ]
        );
        assert_eq!(lines[5].kind, MdKind::Text, "a heading needs its space");
    }

    #[test]
    fn doc_040_ranges_skip_line_breaks_crlf_too() {
        let text = "# A\r\nb\r\n";
        let lines = md_lines(text);
        assert_eq!(
            lines.iter().map(|l| l.text(text)).collect::<Vec<_>>(),
            vec!["# A", "b", ""]
        );
        assert_eq!(lines[1].range, 5..6);
    }

    #[test]
    fn doc_041_fences_hold_what_looks_like_markdown() {
        use MdKind::*;
        assert_eq!(
            kinds("~~~\n# not a heading\n- nor a list\n~~~\n# heading"),
            vec![Fence, Code, Code, Fence, Heading(1)]
        );
        assert_eq!(
            kinds("```\nopen to the end"),
            vec![Fence, Code],
            "an unclosed fence runs on"
        );
    }

    #[test]
    fn doc_041_front_matter_is_its_own_block() {
        use MdKind::*;
        assert_eq!(
            kinds("---\ntitle: x\n---\n# T"),
            vec![FrontMatter, FrontMatter, FrontMatter, Heading(1)]
        );
        assert_eq!(kinds("---\nno end"), vec![Rule, Text], "a lone rule isn't front matter");
    }

    #[test]
    fn doc_041_draws_bold_italic_code_struck_and_links() {
        assert_eq!(
            runs("a **b** c"),
            vec![
                ("a ", String::new(), false),
                ("**", String::new(), true),
                ("b", "b".into(), false),
                ("**", String::new(), true),
                (" c", String::new(), false),
            ]
        );
        assert_eq!(
            shown("*it* and _it_ and `x*y*` and ~~gone~~"),
            "it and it and x*y* and gone"
        );
        assert_eq!(runs("`a*b*`")[1], ("a*b*", "c".into(), false), "nothing styles code");
        assert_eq!(shown("see [the spec](docs/x.md) now"), "see the spec now");
        assert_eq!(runs("[**big** link](u)")[2], ("big", "bl".into(), false));
        assert_eq!(shown("*a **b** c*"), "a b c");
        assert_eq!(runs("*a **b** c*")[3], ("b", "bi".into(), false));
    }

    #[test]
    fn doc_041_finds_the_link_under_a_click() {
        let text = "see [the **spec**](docs/x.md) or [b](u)";
        assert_eq!(link_at(text, 5).as_deref(), Some("docs/x.md"));
        assert_eq!(link_at(text, 12).as_deref(), Some("docs/x.md"), "its bold words too");
        assert_eq!(link_at(text, 34).as_deref(), Some("u"));
        assert_eq!(link_at(text, 36), None, "its url isn't its words");
        assert_eq!(link_at(text, 1), None);
    }

    #[test]
    fn doc_041_leaves_what_isnt_emphasis() {
        assert_eq!(shown("snake_case_name"), "snake_case_name");
        assert_eq!(shown("2 * 3 * 4"), "2 * 3 * 4");
        assert_eq!(shown("**not closed"), "**not closed");
        assert_eq!(shown("a ** b ** c"), "a ** b ** c");
        assert_eq!(shown("[no url] here"), "[no url] here");
        assert_eq!(shown(r"\*kept\*"), "*kept*");
        assert_eq!(shown("café **naïve**"), "café naïve");
    }
}
