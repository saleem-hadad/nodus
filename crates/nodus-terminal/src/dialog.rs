//! Claude Code's dialogs, read off its screen (16 CHAT-033, 27 MOB-145):
//! its folder trust check, a permission prompt, a question, a picker. They
//! live only in the terminal, so both apps read them from there: the Mac's
//! chat docks its terminal while one shows, and the phone puts up a `Claude
//! needs you` sheet with the dialog's options as buttons (MOB-144).
//!
//! A dialog opens under a rule (`────`), says what it asks, lists its
//! options with `❯` at the one picked, and ends with a foot such as `Enter
//! to confirm · Esc to cancel`:
//!
//! ```text
//! ────────────────────────────────
//!  Bash command
//!
//!    python3 -c "print(6*7)"
//!
//!  Do you want to proceed?
//!  ❯ 1. Yes
//!    2. Yes, and don’t ask again for: python3 *
//!    3. No
//!
//!  Esc to cancel · Tab to amend
//! ```

use crate::terminal::Terminal;

/// What Claude Code's dialogs say at their foot (CHAT-033).
const FEET: [&str; 7] = [
    "Enter to confirm",
    "Enter to select",
    "Enter to continue",
    "Esc to cancel",
    "Esc to exit",
    "Esc to go back",
    "Press Enter to",
];

/// A picked option's mark.
const POINTER: char = '❯';

/// How many lines above its options a dialog's words may start, when no
/// rule opens it.
const MOST_QUESTION_LINES: usize = 12;

/// Return, to confirm what's picked.
pub const RETURN: &str = "\r";
/// Esc, to cancel.
pub const ESC: &str = "\x1b";

/// The visible screen as text: a line per row, with a blank cell as a space.
pub fn screen_text(terminal: &Terminal) -> String {
    terminal
        .snapshot()
        .cells
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| if c.text.is_empty() { " " } else { c.text.as_str() })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// CHAT-033: the screen shows one of Claude Code's dialogs: it says what
/// their feet say, or has a line starting `❯ <number>.`.
pub fn shows_dialog(screen: &str) -> bool {
    FEET.iter().any(|f| screen.contains(f))
        || screen
            .lines()
            .any(|line| picked(unboxed(line)).and_then(numbered).is_some())
}

/// A dialog on the screen, as [`read_dialog`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    /// What it says above its options, from the rule that opens it, each
    /// line as it shows with the dialog's margin taken off, and blank lines
    /// between paragraphs. Without options: the screen's last lines (MOB-148).
    pub question: Vec<String>,
    /// Its options, top to bottom; none when none could be read.
    pub options: Vec<DialogOption>,
    /// Its foot, such as `Enter to confirm · Esc to cancel`.
    pub foot: Option<String>,
    /// It says `Esc to cancel`, so Esc cancels it (MOB-146).
    pub cancels: bool,
}

/// One of a dialog's options.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogOption {
    /// Its number, where the dialog numbers its options (`1` of `❯ 1. Yes`).
    pub number: Option<u32>,
    /// Its words, without the number.
    pub label: String,
    /// What shows under it: the rest of a label too long for one line, or
    /// what the option means. `""` when there's nothing.
    pub detail: String,
    /// `❯` is at it: Return picks it.
    pub picked: bool,
}

impl Dialog {
    /// The keys that pick option `index` (MOB-146): its number where the
    /// dialog numbers its options, which picks it at once, else ↓ or ↑ from
    /// the picked one to it, then Return. `application_cursor` is the
    /// terminal's DECCKM, which changes what an arrow sends.
    pub fn keys(&self, index: usize, application_cursor: bool) -> String {
        let Some(option) = self.options.get(index) else {
            return String::new();
        };
        if let Some(number) = option.number {
            return number.to_string();
        }
        let from = self.options.iter().position(|o| o.picked).unwrap_or(0);
        let arrow = |x: char| {
            if application_cursor {
                format!("\x1bO{x}")
            } else {
                format!("\x1b[{x}")
            }
        };
        let moves = if index >= from {
            arrow('B').repeat(index - from)
        } else {
            arrow('A').repeat(from - index)
        };
        moves + RETURN
    }
}

/// The dialog on the screen, with what it asks and its options; `None`
/// when no dialog shows (CHAT-033).
pub fn read_dialog(screen: &str) -> Option<Dialog> {
    if !shows_dialog(screen) {
        return None;
    }
    let lines: Vec<Vec<char>> = screen.lines().map(|line| unboxed(line).chars().collect()).collect();
    let foot_at = lines
        .iter()
        .rposition(|line| FEET.iter().any(|f| text(line).contains(f)));
    let foot = foot_at.map(|at| text(&lines[at]).trim().to_owned());
    let cancels = screen.contains("Esc to cancel");
    // The options are the last ones `❯` points into above the foot, under
    // the dialog's rule: a `❯` above that is the user's own prompt.
    let end = foot_at.map_or(lines.len(), |at| at + 1);
    let pointer = (0..end)
        .rev()
        .find_map(|at| label_column(&lines[at]).map(|column| (at, column)))
        .filter(|&(at, _)| !lines[at..end].iter().any(|line| is_rule(line)));
    let Some((at, column)) = pointer else {
        return Some(Dialog {
            question: question(&lines[..foot_at.unwrap_or(lines.len())]),
            options: Vec::new(),
            foot,
            cancels,
        });
    };
    let numbers = numbered(&text(&lines[at][column..])).is_some();
    let is_option = |line: &[char]| option_at(line, column) && (!numbers || numbered(&text(&line[column..])).is_some());
    // Up to the first option, past what belongs to the ones above.
    let mut first = at;
    let mut up = at;
    while up > 0 {
        let line = &lines[up - 1];
        if is_option(line) {
            first = up - 1;
        } else if !(indented_past(line, column)
            || numbers && blank(line) && up > 1 && reaches_option(&lines, up - 1, &is_option, false))
        {
            break;
        }
        up -= 1;
    }
    let mut options: Vec<DialogOption> = Vec::new();
    let mut row = first;
    while row < lines.len() {
        let line = &lines[row];
        if is_option(line) {
            let words = text(&line[column..]);
            let (number, label) = match numbered(&words) {
                Some((number, label)) => (Some(number), label.to_owned()),
                None => (None, words.trim().to_owned()),
            };
            options.push(DialogOption {
                number,
                label: label.trim().to_owned(),
                detail: String::new(),
                picked: picked(&text(line)).is_some(),
            });
        } else if indented_past(line, column)
            && let Some(option) = options.last_mut()
        {
            let more = text(line).trim().to_owned();
            if option.detail.is_empty() {
                option.detail = more;
            } else {
                option.detail = format!("{} {more}", option.detail);
            }
        } else if !(numbers && blank(line) && reaches_option(&lines, row, &is_option, true)) {
            break;
        }
        row += 1;
    }
    Some(Dialog {
        question: question(&lines[..first]),
        options,
        foot,
        cancels,
    })
}

/// A line without a box's side borders, for dialogs drawn in one.
fn unboxed(line: &str) -> &str {
    let line = line.trim_end();
    let line = line.strip_suffix('│').unwrap_or(line);
    match line.trim_start().strip_prefix('│') {
        Some(inside) => inside,
        None => line,
    }
}

fn text(chars: &[char]) -> String {
    chars.iter().collect()
}

fn blank(line: &[char]) -> bool {
    line.iter().all(|c| c.is_whitespace())
}

/// The words after a line's `❯`, when it starts with one.
fn picked(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix(POINTER).map(str::trim_start)
}

/// `3. No` as 3 and `No`.
fn numbered(words: &str) -> Option<(u32, &str)> {
    let (number, label) = words.trim_start().split_once(". ")?;
    if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((number.parse().ok()?, label))
}

/// Where the option's words start, on a line whose `❯` points at one.
fn label_column(line: &[char]) -> Option<usize> {
    let pointer = line.iter().position(|c| !c.is_whitespace())?;
    if line[pointer] != POINTER {
        return None;
    }
    let words = pointer + 1 + line[pointer + 1..].iter().position(|c| !c.is_whitespace())?;
    Some(words)
}

/// The line is an option whose words start at `column`: nothing before them
/// but the margin and `❯`.
fn option_at(line: &[char], column: usize) -> bool {
    line.len() > column
        && !line[column].is_whitespace()
        && line[..column].iter().all(|&c| c.is_whitespace() || c == POINTER)
}

/// The line goes on under an option: it starts further in than the options do.
fn indented_past(line: &[char], column: usize) -> bool {
    line.iter()
        .position(|c| !c.is_whitespace())
        .is_some_and(|at| at > column)
}

/// Blank lines from `from` lead to another option, going down or up.
fn reaches_option(lines: &[Vec<char>], from: usize, is_option: &impl Fn(&[char]) -> bool, down: bool) -> bool {
    let mut at = from;
    loop {
        let line = &lines[at];
        if is_option(line) {
            return true;
        }
        if !blank(line) {
            return false;
        }
        if down {
            at += 1;
            if at >= lines.len() {
                return false;
            }
        } else {
            if at == 0 {
                return false;
            }
            at -= 1;
        }
    }
}

/// A rule across the screen, which opens a dialog.
fn is_rule(line: &[char]) -> bool {
    let line = text(line);
    let line = line.trim();
    line.starts_with('╭') || line.chars().count() >= 10 && line.chars().all(|c| c == '─' || c == '━')
}

/// What the dialog says above its options, or above its foot when it has
/// none (MOB-148): from the rule that opens it, or the last few lines when
/// there's none.
fn question(above: &[Vec<char>]) -> Vec<String> {
    let start = above
        .iter()
        .rposition(|line| is_rule(line))
        .map_or(above.len().saturating_sub(MOST_QUESTION_LINES), |rule| rule + 1);
    tidy(&above[start..])
}

/// Lines without the margin they share, trailing spaces, or blank lines at
/// either end or in a row.
fn tidy(lines: &[Vec<char>]) -> Vec<String> {
    let margin = lines
        .iter()
        .filter(|line| !blank(line))
        .map(|line| line.iter().position(|c| !c.is_whitespace()).unwrap_or(0))
        .min()
        .unwrap_or(0);
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if blank(line) {
            if out.last().is_some_and(|last| !last.is_empty()) {
                out.push(String::new());
            }
            continue;
        }
        out.push(text(&line[margin..]).trim_end().to_owned());
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use nodus_domain::SessionKind;

    use super::*;
    use crate::keys::Platform;

    /// A recording of Claude Code's own output, as its terminal got it.
    fn recorded(name: &str) -> String {
        let path = format!("{}/tests/fixtures/claude/{name}.ansi", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::read(path).unwrap();
        let mut terminal = Terminal::new(SessionKind::Claude, Platform::Mac, 100, 30);
        terminal.feed(&String::from_utf8_lossy(&bytes));
        screen_text(&terminal)
    }

    #[test]
    fn chat_033_dialogs_are_seen_on_the_screen() {
        assert!(shows_dialog(
            " ❯ No, exit\n   Yes, I trust this folder\n\n Enter to confirm · Esc to cancel"
        ));
        assert!(shows_dialog(" Do you want to proceed?\n ❯ 1. Yes\n   2. No"));
        assert!(!shows_dialog("╭──────╮\n│ >    │\n╰──────╯\n  ? for shortcuts"));
        assert!(!shows_dialog("❯ fix the tests"));
        // Claude Code's own screens, recorded (2.1.281).
        assert!(shows_dialog(&recorded("permission")));
        assert!(shows_dialog(&recorded("trust")));
        assert!(!shows_dialog(&recorded("answered")));
        assert_eq!(read_dialog(&recorded("answered")), None);
    }

    #[test]
    fn mob_145_a_permission_prompt_reads_as_its_question_and_options() {
        let dialog = read_dialog(&recorded("permission")).unwrap();
        assert_eq!(
            dialog.question,
            [
                "Bash command",
                "",
                "  python3 -c \"print(6*7)\"",
                "  Run Python calculation",
                "",
                "This command requires approval",
                "",
                "Do you want to proceed?",
            ]
        );
        let options: Vec<_> = dialog
            .options
            .iter()
            .map(|o| (o.number, o.label.as_str(), o.picked))
            .collect();
        assert_eq!(
            options,
            [
                (Some(1), "Yes", true),
                (Some(2), "Yes, and don’t ask again for: python3 *", false),
                (Some(3), "No", false),
            ]
        );
        assert_eq!(dialog.foot.as_deref(), Some("Esc to cancel · Tab to amend"));
        assert!(dialog.cancels);
        // MOB-146: a number picks its option at once.
        assert_eq!(dialog.keys(0, false), "1");
        assert_eq!(dialog.keys(2, true), "3");
        assert_eq!(dialog.keys(3, false), "");
    }

    #[test]
    fn mob_146_options_without_numbers_are_reached_with_arrows() {
        let dialog = read_dialog(&recorded("trust")).unwrap();
        assert_eq!(
            dialog.question.first().map(String::as_str),
            Some("Accessing workspace:")
        );
        assert_eq!(dialog.question.last().map(String::as_str), Some("Security guide"));
        let options: Vec<_> = dialog
            .options
            .iter()
            .map(|o| (o.number, o.label.as_str(), o.picked))
            .collect();
        assert_eq!(
            options,
            [(None, "No, exit", true), (None, "Yes, I trust this folder", false)]
        );
        assert_eq!(dialog.foot.as_deref(), Some("Enter to confirm · Esc to cancel"));
        assert_eq!(dialog.keys(1, false), "\x1b[B\r");
        assert_eq!(dialog.keys(1, true), "\x1bOB\r");
        assert_eq!(dialog.keys(0, false), "\r");

        // After ↓, `❯` is at the second, and ↑ goes back.
        let moved = read_dialog(&recorded("trust-down")).unwrap();
        assert_eq!(
            moved.options.iter().map(|o| o.picked).collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(moved.keys(0, false), "\x1b[A\r");
    }

    #[test]
    fn mob_145_options_go_on_under_their_first_line() {
        let screen = "\
──────────────────────────────
 Which one?

 ❯ 1. Red
      Warm, and loud
   2. Blue, the colour of the sea on a day
      with no wind at all

   3. Green
 Enter to select · Esc to cancel";
        let dialog = read_dialog(screen).unwrap();
        assert_eq!(dialog.question, ["Which one?"]);
        let options: Vec<_> = dialog
            .options
            .iter()
            .map(|o| (o.label.as_str(), o.detail.as_str()))
            .collect();
        assert_eq!(
            options,
            [
                ("Red", "Warm, and loud"),
                ("Blue, the colour of the sea on a day", "with no wind at all"),
                ("Green", ""),
            ]
        );
    }

    #[test]
    fn mob_145_a_dialog_in_a_box_reads_inside_it() {
        let screen = "\
╭────────────────────────────────╮
│ Do you want to make this edit? │
│ ❯ 1. Yes                       │
│   2. No                        │
╰────────────────────────────────╯";
        let dialog = read_dialog(screen).unwrap();
        assert_eq!(dialog.question, ["Do you want to make this edit?"]);
        assert_eq!(
            dialog.options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(),
            ["Yes", "No"]
        );
        assert!(!dialog.cancels);
    }

    #[test]
    fn mob_148_a_dialog_with_no_options_gives_its_last_lines() {
        let screen = "\
⏺ Done.

──────────────────────────────
 Your session has ended.
 Press Enter to continue";
        let dialog = read_dialog(screen).unwrap();
        assert!(dialog.options.is_empty());
        assert_eq!(dialog.question, ["Your session has ended."]);
        assert_eq!(dialog.foot.as_deref(), Some("Press Enter to continue"));
    }
}
