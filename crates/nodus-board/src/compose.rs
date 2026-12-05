//! What the prompt bar makes and what it hands a new session to read first
//! (`src/renderer/src/components/sidekick/compose.ts`, spec 11 › Slash
//! commands and Context template). The board builds the context from its
//! selection (BOARD-133, BAR-025, spec 26); the bar matches the slash commands.

pub use nodus_domain::{MENTIONED, split_mentioned};
use nodus_domain::{TicketStatus, js};

/// What the bar makes besides a session, which is what it makes unless told
/// otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    View,
    Note,
}

/// A slash command the bar offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlashCommand {
    pub target: Target,
    pub command: &'static str,
    pub description: &'static str,
}

pub const COMMANDS: [SlashCommand; 2] = [
    SlashCommand {
        target: Target::View,
        command: "/view",
        description: "A live page Claude keeps up to date",
    },
    SlashCommand {
        target: Target::Note,
        command: "/note",
        description: "A sticky on the board, nothing runs",
    },
];

/// The commands what's typed could still become: while it's one word that
/// starts with a slash (`/^\/\S*$/`).
pub fn match_commands(text: &str) -> Vec<SlashCommand> {
    let Some(word) = text.strip_prefix('/') else {
        return Vec::new();
    };
    if word.chars().any(js::is_space) {
        return Vec::new();
    }
    let typed = text.to_lowercase();
    COMMANDS
        .iter()
        .filter(|c| c.command.starts_with(&typed))
        .copied()
        .collect()
}

/// A command typed out and followed by a space, or pasted with more after
/// it: what it makes, and the rest (`/^\/(view|note)\s+([\s\S]*)$/i`).
pub fn take_command(text: &str) -> Option<(Target, String)> {
    let word = text.strip_prefix('/')?;
    let (target, after) = [("view", Target::View), ("note", Target::Note)]
        .into_iter()
        .find_map(|(name, target)| {
            let head = word.get(..name.len())?;
            head.eq_ignore_ascii_case(name).then(|| (target, &word[name.len()..]))
        })?;
    let rest = after.trim_start_matches(js::is_space);
    // `\s+` needs at least one space.
    (rest.len() < after.len()).then(|| (target, rest.to_owned()))
}

/// What a thing on the board is, as a context item or a link's end names it
/// (ASK-001).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Session,
    Note,
    View,
    Doc,
    Ticket,
    Rail,
    Frame,
    Link,
    Shape,
    Picture,
    Ink,
}

impl Kind {
    /// What the template calls it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Note => "note",
            Self::View => "view",
            Self::Doc => "doc",
            Self::Ticket => "ticket",
            Self::Rail => "rail",
            Self::Frame => "frame",
            Self::Link => "link",
            Self::Shape => "shape",
            Self::Picture => "picture",
            Self::Ink => "ink mark",
        }
    }
}

/// A thing by its kind and id, with its words: a shape, picture or ink mark
/// in an area (ASK-012), or a link's end (ASK-011).
#[derive(Debug, Clone, PartialEq)]
pub struct Thing {
    pub kind: Kind,
    pub id: String,
    pub words: String,
}

/// A ticket on a rail that isn't done, as a mentioned rail lists it
/// (16 CHAT-059): `number` as list_rails gives it (`T-41`), `status` in
/// words ([`status_word`]), and what it needs by number.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenTicket {
    pub id: String,
    pub number: String,
    pub title: String,
    pub status: String,
    pub needs: Vec<String>,
}

/// ASK-008: a ticket's status in the template's words.
pub fn status_word(status: TicketStatus) -> &'static str {
    match status {
        TicketStatus::Waiting => "waiting",
        TicketStatus::Working => "working",
        TicketStatus::Done => "done",
        TicketStatus::NeedsYou => "needs me",
    }
}

/// Something selected on the board, which a session gets to read first,
/// each thing with the id the board tools take (ASK-001).
#[derive(Debug, Clone, PartialEq)]
pub enum ContextItem {
    Session {
        id: String,
        title: String,
        branch: Option<String>,
        last_reply: Option<String>,
        transcript: Option<String>,
    },
    Note {
        id: String,
        text: String,
    },
    View {
        id: String,
        title: String,
        description: String,
    },
    /// ASK-007: its file, and its first lines ([`opening`]) once the file
    /// is read; none when it couldn't be.
    Doc {
        id: String,
        title: String,
        path: String,
        lines: Option<Vec<String>>,
    },
    /// ASK-008: `status` in words.
    Ticket {
        id: String,
        number: u32,
        title: String,
        rail: Option<String>,
        status: String,
    },
    /// ASK-009: `tickets` counts those on it. A rail mentioned with `@`
    /// (16 CHAT-059) also gives its job and its open tickets; one selected
    /// gives none (`job` and `open` are None).
    Rail {
        id: String,
        name: String,
        tickets: usize,
        job: Option<String>,
        open: Option<Vec<OpenTicket>>,
    },
    /// ASK-010: a frame all of whose things are picked, and their ids.
    Frame {
        id: String,
        name: String,
        holds: Vec<String>,
    },
    /// ASK-011: a link between two things picked.
    Link {
        id: String,
        from: Thing,
        to: Thing,
        label: String,
    },
    /// Shapes, pictures or ink selected (BAR-042, TOOL-111, ASK-012): what
    /// they are, as words, each by id, and the box around them, for the
    /// session to look at.
    Area {
        what: String,
        things: Vec<Thing>,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    /// Where on the board a bubble asked, and the area around it (BUBBLE-033):
    /// the session's card goes there, over what the user pointed at.
    Spot {
        x: f64,
        y: f64,
        area: [f64; 4],
    },
}

impl ContextItem {
    /// How many things on the board it stands for (ASK-015): a frame and a
    /// link come with the things picked, so they add none.
    pub fn count(&self) -> usize {
        match self {
            Self::Area { things, .. } => things.len(),
            Self::Frame { .. } | Self::Link { .. } | Self::Spot { .. } => 0,
            _ => 1,
        }
    }

    /// What it is, as the board tools know it (ASK-001); an area is several
    /// things, and a spot none.
    pub fn kind(&self) -> Option<Kind> {
        Some(match self {
            Self::Session { .. } => Kind::Session,
            Self::Note { .. } => Kind::Note,
            Self::View { .. } => Kind::View,
            Self::Doc { .. } => Kind::Doc,
            Self::Ticket { .. } => Kind::Ticket,
            Self::Rail { .. } => Kind::Rail,
            Self::Frame { .. } => Kind::Frame,
            Self::Link { .. } => Kind::Link,
            Self::Area { .. } | Self::Spot { .. } => return None,
        })
    }

    /// Its id, the one list_board gives and the board tools take (ASK-001).
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::Session { id, .. }
            | Self::Note { id, .. }
            | Self::View { id, .. }
            | Self::Doc { id, .. }
            | Self::Ticket { id, .. }
            | Self::Rail { id, .. }
            | Self::Frame { id, .. }
            | Self::Link { id, .. } => Some(id),
            Self::Area { .. } | Self::Spot { .. } => None,
        }
    }
}

/// ASK-013: how much of a long field the template shows: a doc's first
/// lines, each line's length, a shape's words, and how many ids a frame and
/// things an area list.
pub const DOC_LINES: usize = 5;
pub const LINE_CHARS: usize = 160;
pub const WORDS_CHARS: usize = 80;
pub const LISTED: usize = 20;
/// 16 CHAT-059: how much of a mentioned rail's job goes.
pub const JOB_CHARS: usize = 400;

/// How a session is told to look: `look_at_board` is a board tool, and a
/// session started with a prompt may build its first turn before its board
/// tools are listed, so it's told how to load it (BAR-042, BUBBLE-033).
const LOOK: &str = "look_at_board (a Nodus board tool; if it isn’t in your tools yet, load it first with ToolSearch, query \"select:mcp__nodus__look_at_board\")";

/// `{"x": …, "y": …, "w": …, "h": …}`, rounded, as look_at_board takes an area.
fn area_arg(x: f64, y: f64, w: f64, h: f64) -> String {
    format!(
        "{{\"x\": {}, \"y\": {}, \"w\": {}, \"h\": {}}}",
        js::round(x),
        js::round(y),
        js::round(w),
        js::round(h)
    )
}

fn quote(text: &str) -> String {
    js::trim(text)
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `text`, cut to `max` UTF-16 units with an ellipsis when it's longer.
fn clip(text: &str, max: usize) -> String {
    if js::utf16_len(text) <= max {
        return text.to_owned();
    }
    format!("{}…", js::trim_end(&js::slice_utf16(text, 0, max)))
}

/// ASK-007, ASK-013: a doc's first lines with words, each cut to
/// [`LINE_CHARS`], at most [`DOC_LINES`], and `…` after them when there's more.
pub fn opening(text: &str) -> Vec<String> {
    let mut lines = text.lines().map(js::trim_end).filter(|l| !js::trim(l).is_empty());
    let mut out: Vec<String> = lines.by_ref().take(DOC_LINES).map(|l| clip(l, LINE_CHARS)).collect();
    if lines.next().is_some() {
        out.push("…".to_owned());
    }
    out
}

/// `“title” (id: …)`, or `(id: …)` for a thing with no title.
fn titled(title: &str, id: &str) -> String {
    let title = js::trim(title);
    if title.is_empty() {
        format!("(id: {id})")
    } else {
        format!("“{title}” (id: {id})")
    }
}

/// A list of ids, the first [`LISTED`] and how many more.
fn ids(ids: &[String]) -> String {
    let shown = ids.iter().take(LISTED).cloned().collect::<Vec<_>>().join(", ");
    match ids.len().saturating_sub(LISTED) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// `- Shape “Login flow” (id: …)`: an area's thing, its words on one line.
fn thing_line(t: &Thing) -> String {
    let word = t.kind.word();
    let kind = format!("{}{}", word[..1].to_uppercase(), &word[1..]);
    let words = t.words.split_whitespace().collect::<Vec<_>>().join(" ");
    format!("- {kind} {}", titled(&clip(&words, WORDS_CHARS), &t.id))
}

/// `- T-41 “Fix the cart” (id: …): waiting, needs T-40`: a mentioned rail's
/// open ticket (16 CHAT-059).
fn open_line(t: &OpenTicket) -> String {
    let title = t.title.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut line = format!(
        "- {} {}: {}",
        t.number,
        titled(&clip(&title, LINE_CHARS), &t.id),
        t.status
    );
    if !t.needs.is_empty() {
        line.push_str(&format!(", needs {}", t.needs.join(", ")));
    }
    line
}

fn describe(item: &ContextItem) -> String {
    match item {
        ContextItem::Session {
            id,
            title,
            branch,
            last_reply,
            transcript,
        } => {
            let mut lines = vec![format!("## Session “{title}” (id: {id})")];
            if let Some(branch) = branch.as_deref().filter(|b| !b.is_empty()) {
                lines.push(format!("Branch: {branch}"));
            }
            match last_reply.as_deref().filter(|r| !js::trim(r).is_empty()) {
                Some(reply) => lines.push(format!("Its last reply:\n{}", quote(reply))),
                None => lines.push("It has no replies yet.".to_owned()),
            }
            if let Some(transcript) = transcript.as_deref().filter(|t| !t.is_empty()) {
                lines.push(format!("Its whole conversation, if you need more: {transcript}"));
            }
            lines.join("\n")
        }
        ContextItem::Note { id, text } => format!("## Note (id: {id})\n{}", js::trim(text)),
        ContextItem::View { id, title, description } => {
            let head = format!("## View {}", titled(title, id));
            match js::trim(description) {
                "" => head,
                description => format!("{head}\n{description}"),
            }
        }
        ContextItem::Doc { id, title, path, lines } => {
            let mut out = vec![format!("## Doc {}", titled(title, id)), format!("File: {path}")];
            match lines.as_deref() {
                Some([]) => out.push("It has no text yet.".to_owned()),
                Some(lines) => out.push(format!("It starts:\n{}", quote(&lines.join("\n")))),
                None => {}
            }
            out.join("\n")
        }
        ContextItem::Ticket {
            id,
            number,
            title,
            rail,
            status,
        } => {
            let at = match rail.as_deref().map(js::trim).filter(|r| !r.is_empty()) {
                Some(rail) => format!("On the rail “{rail}”"),
                None => "On no rail".to_owned(),
            };
            format!(
                "## Ticket T-{number} {}\n{at}. Status: {status}.",
                titled(&clip(title, LINE_CHARS), id)
            )
        }
        ContextItem::Rail {
            id,
            name,
            tickets,
            job,
            open,
        } => {
            let has = match tickets {
                0 => "no tickets".to_owned(),
                1 => "1 ticket".to_owned(),
                n => format!("{n} tickets"),
            };
            let mut lines = vec![format!("## Rail {}", titled(name, id)), format!("It has {has}.")];
            // 16 CHAT-059: a mentioned rail's job and open tickets.
            if let Some(job) = job.as_deref().map(js::trim).filter(|j| !j.is_empty()) {
                lines.push(format!("Its job:\n{}", quote(&clip(job, JOB_CHARS))));
            }
            match open.as_deref() {
                Some([]) => lines.push("It has no open tickets.".to_owned()),
                Some(open) => {
                    lines.push("Its open tickets, in its order:".to_owned());
                    lines.extend(open.iter().take(LISTED).map(open_line));
                    if open.len() > LISTED {
                        lines.push(format!("- and {} more", open.len() - LISTED));
                    }
                }
                None => {}
            }
            lines.join("\n")
        }
        ContextItem::Frame { id, name, holds } => {
            let head = format!("## Frame {}", titled(name, id));
            if holds.is_empty() {
                format!("{head}\nIt holds nothing.")
            } else {
                format!("{head}\nIt holds {}.", ids(holds))
            }
        }
        ContextItem::Link { id, from, to, label } => {
            let mut line = format!(
                "From the {} {} to the {} {}",
                from.kind.word(),
                from.id,
                to.kind.word(),
                to.id
            );
            if !js::trim(label).is_empty() {
                line.push_str(&format!(", labelled “{}”", js::trim(label)));
            }
            format!("## Link (id: {id})\n{line}.")
        }
        ContextItem::Area {
            what,
            things,
            x,
            y,
            w,
            h,
        } => {
            let mut lines = vec![format!(
                "## On the board\n{what}, in the area at ({}, {}), {} by {} board units. To see them, call {LOOK} with area {}.",
                js::round(*x),
                js::round(*y),
                js::round(*w),
                js::round(*h),
                area_arg(*x, *y, *w, *h)
            )];
            lines.extend(things.iter().take(LISTED).map(thing_line));
            if things.len() > LISTED {
                lines.push(format!("- and {} more", things.len() - LISTED));
            }
            lines.join("\n")
        }
        ContextItem::Spot { x, y, area } => format!(
            "## Where I asked\nI asked this at ({}, {}) on my board, pointing at what is there; your card now sits with its top left on that spot. To see what I pointed at, call {LOOK} with area {}, and put what you draw for it near there.",
            js::round(*x),
            js::round(*y),
            area_arg(area[0], area[1], area[2], area[3])
        ),
    }
}

/// The items, or none when none of them counts (ASK-002): a frame and a
/// link go only with something picked, never on their own.
pub fn unless_bare(items: Vec<ContextItem>) -> Vec<ContextItem> {
    if items.iter().all(|i| i.count() == 0) {
        return Vec::new();
    }
    items
}

/// The prompt, after what was selected on the board, written out for Claude
/// to read first (ASK-003).
pub fn with_context(items: &[ContextItem], prompt: &str) -> String {
    if items.is_empty() {
        return prompt.to_owned();
    }
    let selected = items.iter().any(|i| !matches!(i, ContextItem::Spot { .. }));
    let head = if selected {
        "For context, I selected these on my board, each with its id (the one list_board gives and the Nodus board tools take):"
    } else {
        "For context:"
    };
    written(head, items, prompt)
}

/// The prompt, after what its `@` mentions stand for (16 CHAT-059), in
/// ASK-003's template under its own head ([`MENTIONED`], which the
/// transcripts' readers know too); as typed when there are none.
pub fn with_mentions(items: &[ContextItem], prompt: &str) -> String {
    if items.is_empty() {
        return prompt.to_owned();
    }
    written(MENTIONED, items, prompt)
}

/// 11 BAR-045: the head when what's picked and what's mentioned go together.
pub const PICKED_AND_MENTIONED: &str = "For context, I selected these on my board or mentioned them with @, each with its id (the one list_board gives and the Nodus board tools take):";

/// 11 BAR-045: what's picked on the board (BAR-025, ASK-016) with what the
/// words' `@` mentions stand for (16 CHAT-059), each thing once: a thing
/// mentioned and picked goes as mentioned (a rail with its job and open
/// tickets) where it was picked, and the rest of the mentioned go after
/// what's picked, in the order first mentioned.
pub fn picked_and_mentioned(picked: &[ContextItem], mentioned: &[ContextItem]) -> Vec<ContextItem> {
    let same = |a: &ContextItem, b: &ContextItem| a.id().is_some() && a.kind() == b.kind() && a.id() == b.id();
    let mut items: Vec<ContextItem> = picked
        .iter()
        .map(|p| mentioned.iter().find(|m| same(p, m)).unwrap_or(p).clone())
        .collect();
    items.extend(mentioned.iter().filter(|m| !picked.iter().any(|p| same(p, m))).cloned());
    items
}

/// 11 BAR-045: the prompt, after what's picked and what's mentioned
/// ([`picked_and_mentioned`]) under [`PICKED_AND_MENTIONED`]; with nothing
/// picked, as the composer sends it ([`with_mentions`], so the session's
/// chat shows what was typed, 16 CHAT-062), and with nothing mentioned, as
/// [`with_context`] does.
pub fn with_picked_and_mentioned(picked: &[ContextItem], mentioned: &[ContextItem], prompt: &str) -> String {
    match (picked.is_empty(), mentioned.is_empty()) {
        (_, true) => with_context(picked, prompt),
        (true, false) => with_mentions(mentioned, prompt),
        (false, false) => written(PICKED_AND_MENTIONED, &picked_and_mentioned(picked, mentioned), prompt),
    }
}

fn written(head: &str, items: &[ContextItem], prompt: &str) -> String {
    let body = items.iter().map(describe).collect::<Vec<_>>().join("\n\n");
    format!("{head}\n\n{body}\n\n---\n\n{prompt}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commands(text: &str) -> Vec<&'static str> {
        match_commands(text).into_iter().map(|c| c.command).collect()
    }

    #[test]
    fn match_commands_offers_every_command_for_a_lone_slash() {
        assert_eq!(commands("/"), ["/view", "/note"]);
    }

    #[test]
    fn match_commands_narrows_as_the_word_is_typed_in_any_case() {
        assert_eq!(commands("/V"), ["/view"]);
        assert_eq!(commands("/note"), ["/note"]);
    }

    #[test]
    fn match_commands_offers_nothing_for_other_words_or_once_there_is_a_space() {
        assert!(commands("/x").is_empty());
        assert!(commands("/view ").is_empty());
        assert!(commands("fix the /view").is_empty());
        assert!(commands("").is_empty());
    }

    #[test]
    fn take_command_takes_a_command_followed_by_a_space_with_what_comes_after() {
        assert_eq!(take_command("/view "), Some((Target::View, String::new())));
        assert_eq!(
            take_command("/NOTE  ask finance\nby Friday"),
            Some((Target::Note, "ask finance\nby Friday".to_owned()))
        );
    }

    #[test]
    fn take_command_leaves_a_command_still_being_typed_and_anything_else() {
        assert_eq!(take_command("/view"), None);
        assert_eq!(take_command("/views of x"), None);
        assert_eq!(take_command("add a /view"), None);
    }

    fn thing(kind: Kind, id: &str, words: &str) -> Thing {
        Thing {
            kind,
            id: id.into(),
            words: words.into(),
        }
    }

    const HEAD: &str = "For context, I selected these on my board, each with its id (the one list_board gives and the Nodus board tools take):";

    #[test]
    fn with_context_points_the_session_at_what_it_should_look_at() {
        let area = ContextItem::Area {
            what: "1 picture and 2 ink marks".into(),
            things: vec![
                thing(Kind::Picture, "p1", ""),
                thing(Kind::Ink, "k1", ""),
                thing(Kind::Ink, "k2", "  "),
            ],
            x: 10.4,
            y: -20.0,
            w: 300.0,
            h: 200.0,
        };
        assert_eq!(area.count(), 3);
        assert_eq!((area.kind(), area.id()), (None, None));
        let prompt = with_context(&[area], "What is this?");
        assert!(prompt.starts_with(&format!(
            "{HEAD}\n\n## On the board\n1 picture and 2 ink marks, in the area at (10, -20), 300 by 200 board units."
        )));
        assert!(prompt.contains(r#"with ToolSearch, query "select:mcp__nodus__look_at_board") with area {"x": 10, "y": -20, "w": 300, "h": 200}."#));
        assert!(prompt.contains("200}.\n- Picture (id: p1)\n- Ink mark (id: k1)\n- Ink mark (id: k2)\n\n---"));
        assert!(prompt.ends_with("---\n\nWhat is this?"));
        let spot = ContextItem::Spot {
            x: 100.0,
            y: 50.0,
            area: [-500.0, -350.0, 1200.0, 800.0],
        };
        assert_eq!(spot.count(), 0);
        let prompt = with_context(&[spot], "Explain");
        assert!(prompt.starts_with("For context:\n\n## Where I asked\nI asked this at (100, 50) on my board"));
        assert!(prompt.contains(r#"area {"x": -500, "y": -350, "w": 1200, "h": 800}"#));
    }

    #[test]
    fn with_context_leaves_a_prompt_alone_when_nothing_is_selected() {
        assert_eq!(with_context(&[], "Fix it"), "Fix it");
    }

    #[test]
    fn with_context_writes_the_selection_out_before_the_prompt() {
        let prompt = with_context(
            &[
                ContextItem::Session {
                    id: "c1".into(),
                    title: "Fix cart rounding".into(),
                    branch: Some("fix/cart-rounding".into()),
                    last_reply: Some("All 6 tests pass.\n\nDone.".into()),
                    transcript: Some("/t/a.jsonl".into()),
                },
                ContextItem::Session {
                    id: "c2".into(),
                    title: "New session".into(),
                    branch: None,
                    last_reply: None,
                    transcript: None,
                },
                ContextItem::Note {
                    id: "n1".into(),
                    text: " EUR rounding: ask finance ".into(),
                },
                ContextItem::View {
                    id: "v1".into(),
                    title: "Tests".into(),
                    description: "Test results by file".into(),
                },
            ],
            "Why does cart.test.js fail?",
        );
        assert_eq!(
            prompt,
            [
                HEAD,
                "",
                "## Session “Fix cart rounding” (id: c1)",
                "Branch: fix/cart-rounding",
                "Its last reply:",
                "> All 6 tests pass.",
                ">",
                "> Done.",
                "Its whole conversation, if you need more: /t/a.jsonl",
                "",
                "## Session “New session” (id: c2)",
                "It has no replies yet.",
                "",
                "## Note (id: n1)",
                "EUR rounding: ask finance",
                "",
                "## View “Tests” (id: v1)",
                "Test results by file",
                "",
                "---",
                "",
                "Why does cart.test.js fail?",
            ]
            .join("\n")
        );
    }

    /// ASK-001: every kind, each with its id, and what each counts for.
    #[test]
    fn every_kind_goes_with_its_id() {
        let items = [
            ContextItem::Session {
                id: "c1".into(),
                title: "Fix cart".into(),
                branch: None,
                last_reply: None,
                transcript: None,
            },
            ContextItem::Note {
                id: "n1".into(),
                text: "Ask finance".into(),
            },
            ContextItem::View {
                id: "v1".into(),
                title: String::new(),
                description: " ".into(),
            },
            ContextItem::Doc {
                id: "d1".into(),
                title: "Selection asks".into(),
                path: "docs/specs/26-selection-asks.md".into(),
                lines: Some(opening("# Selection asks\n\nYou pick things.\n")),
            },
            ContextItem::Ticket {
                id: "t1".into(),
                number: 41,
                title: "Fix the cart".into(),
                rail: Some("Building".into()),
                status: "waiting".into(),
            },
            ContextItem::Rail {
                id: "r1".into(),
                name: "Building".into(),
                tickets: 1,
                job: None,
                open: None,
            },
            ContextItem::Frame {
                id: "f1".into(),
                name: "Checkout".into(),
                holds: vec!["c1".into(), "n1".into()],
            },
            ContextItem::Link {
                id: "l1".into(),
                from: thing(Kind::Session, "c1", ""),
                to: thing(Kind::Note, "n1", ""),
                label: "blocks".into(),
            },
            ContextItem::Area {
                what: "1 shape".into(),
                things: vec![thing(Kind::Shape, "s1", "Login\n  flow")],
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 80.0,
            },
        ];
        let kinds: Vec<_> = items.iter().map(|i| (i.kind(), i.id())).collect();
        assert_eq!(
            kinds,
            [
                (Some(Kind::Session), Some("c1")),
                (Some(Kind::Note), Some("n1")),
                (Some(Kind::View), Some("v1")),
                (Some(Kind::Doc), Some("d1")),
                (Some(Kind::Ticket), Some("t1")),
                (Some(Kind::Rail), Some("r1")),
                (Some(Kind::Frame), Some("f1")),
                (Some(Kind::Link), Some("l1")),
                (None, None),
            ]
        );
        // ASK-015: a frame and a link come with what's picked.
        assert_eq!(
            items.iter().map(ContextItem::count).collect::<Vec<_>>(),
            [1, 1, 1, 1, 1, 1, 0, 0, 1]
        );
        let prompt = with_context(&items, "Tidy these");
        let body = prompt
            .strip_prefix(&format!("{HEAD}\n\n"))
            .and_then(|p| p.strip_suffix("\n\n---\n\nTidy these"))
            .unwrap();
        let (body, area) = body.split_once("\n\n## On the board\n").unwrap();
        assert_eq!(
            body,
            [
                "## Session “Fix cart” (id: c1)",
                "It has no replies yet.",
                "",
                "## Note (id: n1)",
                "Ask finance",
                "",
                "## View (id: v1)",
                "",
                "## Doc “Selection asks” (id: d1)",
                "File: docs/specs/26-selection-asks.md",
                "It starts:",
                "> # Selection asks",
                "> You pick things.",
                "",
                "## Ticket T-41 “Fix the cart” (id: t1)",
                "On the rail “Building”. Status: waiting.",
                "",
                "## Rail “Building” (id: r1)",
                "It has 1 ticket.",
                "",
                "## Frame “Checkout” (id: f1)",
                "It holds c1, n1.",
                "",
                "## Link (id: l1)",
                "From the session c1 to the note n1, labelled “blocks”.",
            ]
            .join("\n")
        );
        assert!(area.starts_with("1 shape, in the area at (0, 0), 100 by 80 board units."));
        assert!(area.ends_with("\n- Shape “Login flow” (id: s1)"));
    }

    #[test]
    fn a_doc_says_what_of_it_could_be_read() {
        let doc = |lines| ContextItem::Doc {
            id: "d1".into(),
            title: String::new(),
            path: "notes/plan.md".into(),
            lines,
        };
        assert_eq!(describe(&doc(None)), "## Doc (id: d1)\nFile: notes/plan.md");
        assert_eq!(
            describe(&doc(Some(opening("\n  \n")))),
            "## Doc (id: d1)\nFile: notes/plan.md\nIt has no text yet."
        );
    }

    #[test]
    fn tickets_rails_frames_and_links_say_what_they_hold() {
        let ticket = ContextItem::Ticket {
            id: "t2".into(),
            number: 7,
            title: "Loose one".into(),
            rail: None,
            status: "done".into(),
        };
        assert_eq!(
            describe(&ticket),
            "## Ticket T-7 “Loose one” (id: t2)\nOn no rail. Status: done."
        );
        let rail = |tickets| ContextItem::Rail {
            id: "r2".into(),
            name: String::new(),
            tickets,
            job: None,
            open: None,
        };
        assert_eq!(describe(&rail(0)), "## Rail (id: r2)\nIt has no tickets.");
        assert_eq!(describe(&rail(3)), "## Rail (id: r2)\nIt has 3 tickets.");
        let frame = ContextItem::Frame {
            id: "f2".into(),
            name: String::new(),
            holds: Vec::new(),
        };
        assert_eq!(describe(&frame), "## Frame (id: f2)\nIt holds nothing.");
        let link = ContextItem::Link {
            id: "l2".into(),
            from: thing(Kind::Rail, "r1", ""),
            to: thing(Kind::Rail, "r2", ""),
            label: " ".into(),
        };
        assert_eq!(describe(&link), "## Link (id: l2)\nFrom the rail r1 to the rail r2.");
        // ASK-002: a frame or a link alone isn't context.
        assert!(unless_bare(vec![frame.clone(), link.clone()]).is_empty());
        assert_eq!(unless_bare(vec![frame, link, rail(0)]).len(), 3);
    }

    /// ASK-013: long fields are cut, and long lists say how many more.
    #[test]
    fn long_fields_are_capped() {
        let long = "x".repeat(LINE_CHARS + 10);
        let lines = opening(&format!("{long}\n2\n3\n4\n5\n6\n"));
        assert_eq!(lines.len(), DOC_LINES + 1);
        assert_eq!(lines[0], format!("{}…", "x".repeat(LINE_CHARS)));
        assert_eq!(lines[DOC_LINES], "…");
        let many: Vec<String> = (0..LISTED + 3).map(|i| format!("id{i}")).collect();
        let frame = describe(&ContextItem::Frame {
            id: "f".into(),
            name: "Big".into(),
            holds: many.clone(),
        });
        assert!(frame.ends_with(&format!(", id{} and 3 more.", LISTED - 1)));
        let area = describe(&ContextItem::Area {
            what: "23 shapes".into(),
            things: many
                .iter()
                .map(|id| thing(Kind::Shape, id, &"w".repeat(WORDS_CHARS + 1)))
                .collect(),
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        });
        assert_eq!(area.lines().filter(|l| l.starts_with("- Shape")).count(), LISTED);
        assert!(area.contains(&format!("- Shape “{}…” (id: id0)", "w".repeat(WORDS_CHARS))));
        assert!(area.ends_with("\n- and 3 more"));
    }
}
