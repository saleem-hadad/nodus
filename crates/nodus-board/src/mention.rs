//! The session composer's `@` mentions (16 CHAT-056…CHAT-062): what the
//! board offers to mention, narrowed as its name is typed, where a picked
//! one goes in the words, and what each mentioned thing tells Claude when
//! the message goes. Only rails can be mentioned now; another kind joins
//! [`MentionKind`] with its rows in [`mentionables`] and its item in
//! [`context`].

use std::ops::Range;

use nodus_domain::{BoardSnapshot, BoardTicket, TicketStatus, js};

use crate::compose::{ContextItem, OpenTicket, split_mentioned, status_word, with_mentions, with_picked_and_mentioned};
use crate::rails::order::Tickets;

/// What can be mentioned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MentionKind {
    Rail,
}

impl MentionKind {
    /// How a mention's token names its kind: `rail:<id>`.
    fn key(self) -> &'static str {
        match self {
            Self::Rail => "rail",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        match key {
            "rail" => Some(Self::Rail),
            _ => None,
        }
    }
}

/// A thing mentioned in the words: what its chip stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub kind: MentionKind,
    pub id: String,
    /// Its name when it was picked.
    pub name: String,
}

impl Mention {
    /// The id of the composer's token for it: `rail:<id>`.
    pub fn token_id(&self) -> String {
        format!("{}:{}", self.kind.key(), self.id)
    }

    /// Its words in the text: `@<name>`.
    pub fn text(&self) -> String {
        format!("@{}", self.name)
    }

    /// The mention a token stands for, from the token's id and text.
    pub fn from_token(id: &str, text: &str) -> Option<Self> {
        let (key, id) = id.split_once(':')?;
        Some(Self {
            kind: MentionKind::from_key(key)?,
            id: id.to_owned(),
            name: text.strip_prefix('@')?.to_owned(),
        })
    }
}

/// A row of the picker (CHAT-057): a thing on the board, its name, and its
/// short line.
#[derive(Debug, Clone, PartialEq)]
pub struct Mentionable {
    pub kind: MentionKind,
    pub id: String,
    pub name: String,
    /// A rail's open tickets by status ([`open_count`]).
    pub detail: String,
}

impl Mentionable {
    pub fn mention(&self) -> Mention {
        Mention {
            kind: self.kind,
            id: self.id.clone(),
            name: self.name.clone(),
        }
    }
}

/// A name on one line, as a chip shows it.
fn one_line(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// CHAT-056: what the board offers to mention, in its order: its rails,
/// oldest first, as list_rails gives them. A rail with no name can't be.
pub fn mentionables(board: &BoardSnapshot) -> Vec<Mentionable> {
    let tickets = Tickets::new(&board.tickets);
    let mut rails: Vec<_> = board.rails.iter().filter(|r| !one_line(&r.name).is_empty()).collect();
    rails.sort_by(|a, b| a.created_at.total_cmp(&b.created_at));
    rails
        .into_iter()
        .map(|r| Mentionable {
            kind: MentionKind::Rail,
            id: r.id.clone(),
            name: one_line(&r.name),
            detail: open_count(&tickets.on_rail(&r.id)),
        })
        .collect()
}

/// CHAT-057: a rail's tickets by status, the open ones first:
/// `3 waiting · 1 running · 1 needs you`; `2 done` when all are done, and
/// `No tickets yet` with none.
pub fn open_count(on: &[&BoardTicket]) -> String {
    let count = |status: TicketStatus| on.iter().filter(|t| t.status == status).count();
    let mut parts = Vec::new();
    match count(TicketStatus::Waiting) {
        0 => {}
        n => parts.push(format!("{n} waiting")),
    }
    match count(TicketStatus::Working) {
        0 => {}
        n => parts.push(format!("{n} running")),
    }
    match count(TicketStatus::NeedsYou) {
        0 => {}
        1 => parts.push("1 needs you".to_owned()),
        n => parts.push(format!("{n} need you")),
    }
    if parts.is_empty() {
        return match on.len() {
            0 => "No tickets yet".to_owned(),
            n => format!("{n} done"),
        };
    }
    parts.join(" · ")
}

/// What's typed after an `@` (CHAT-056): where the `@` is, in bytes, and
/// the words after it, up to the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed {
    pub at: usize,
    pub query: String,
}

/// CHAT-056: the `@` the caret is typing after: one at the start or after a
/// space or line break, on the caret's line, with no chip between it and
/// the caret. What follows it may hold single spaces (rails' names do) but
/// doesn't start with one. None when there's no such `@`.
pub fn typed(text: &str, caret: usize, chips: &[Range<usize>]) -> Option<Typed> {
    let before = text.get(..caret)?;
    let line = before.rfind('\n').map_or(0, |i| i + 1);
    let at = line + before[line..].rfind('@')?;
    if at > 0 && !before[..at].ends_with(char::is_whitespace) {
        return None;
    }
    let query = &before[at + 1..];
    if query.starts_with(char::is_whitespace) || query.contains("  ") {
        return None;
    }
    if chips.iter().any(|c| c.start < caret && at < c.end) {
        return None;
    }
    Some(Typed {
        at,
        query: query.to_owned(),
    })
}

/// Where `query` starts a word of `name`: at its start, or after a
/// character that isn't a letter or a digit.
fn starts_a_word(name: &str, query: &str) -> bool {
    name.match_indices(query)
        .any(|(i, _)| name[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric()))
}

/// CHAT-056: the things whose names hold what's typed, case aside: those
/// whose names start with it, then those with a word that does, then the
/// rest that hold it, each lot in the board's order. Everything for
/// nothing typed.
pub fn matching<'a>(items: &'a [Mentionable], query: &str) -> Vec<&'a Mentionable> {
    let query = query.to_lowercase();
    let rank = |item: &Mentionable| {
        let name = item.name.to_lowercase();
        if name.starts_with(&query) {
            Some(0)
        } else if starts_a_word(&name, &query) {
            Some(1)
        } else if name.contains(&query) {
            Some(2)
        } else {
            None
        }
    };
    let mut ranked: Vec<(u8, &Mentionable)> = items.iter().filter_map(|i| Some((rank(i)?, i))).collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked.into_iter().map(|(_, item)| item).collect()
}

/// The picker's state in a composer (CHAT-057, CHAT-058): the highlighted
/// row, and the `@` Esc closed it at.
#[derive(Debug, Default)]
pub struct Picker {
    pub active: usize,
    closed_at: Option<usize>,
}

impl Picker {
    /// The words changed: the highlight goes back to the top, and the
    /// picker stays closed only while the `@` Esc closed it at is still the
    /// one typed after.
    pub fn changed(&mut self, typed: Option<&Typed>) {
        self.active = 0;
        if typed.map(|t| t.at) != self.closed_at {
            self.closed_at = None;
        }
    }

    /// Whether it shows for what's typed, when something matches.
    pub fn open_for(&self, typed: &Typed) -> bool {
        self.closed_at != Some(typed.at)
    }

    /// ↓ or ↑ among `rows`, both wrapping.
    pub fn step(&mut self, down: bool, rows: usize) {
        if rows == 0 {
            return;
        }
        let active = self.active.min(rows - 1);
        self.active = if down {
            (active + 1) % rows
        } else {
            (active + rows - 1) % rows
        };
    }

    /// Esc: it closes and stays closed for this `@`, which stays as typed.
    pub fn close(&mut self, typed: &Typed) {
        self.closed_at = Some(typed.at);
    }
}

/// CHAT-058: what picking does to the words: `range` (the `@` and what was
/// typed after it) becomes the mention's chip, and a space follows it
/// unless one does already.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    pub range: Range<usize>,
    pub mention: Mention,
    pub space: bool,
}

impl Pick {
    pub fn new(text: &str, caret: usize, typed: &Typed, item: &Mentionable) -> Self {
        Self {
            range: typed.at..caret,
            mention: item.mention(),
            space: !text
                .get(caret..)
                .is_some_and(|rest| rest.starts_with(char::is_whitespace)),
        }
    }

    /// The words once picked, the chip's range in them, and where the caret
    /// goes: after the space.
    pub fn apply(&self, text: &str) -> (String, Range<usize>, usize) {
        let chip = self.mention.text();
        let mut out = format!("{}{chip}", &text[..self.range.start]);
        let end = out.len();
        if self.space {
            out.push(' ');
        }
        out.push_str(&text[self.range.end..]);
        let caret = if self.space || out[end..].starts_with(char::is_whitespace) {
            end + 1
        } else {
            end
        };
        (out, self.range.start..end, caret)
    }
}

/// CHAT-059: what the mentions tell Claude: each thing once, in the order
/// it was first mentioned. A thing that's gone, or was renamed since it was
/// picked, is left out, and its words go as typed.
pub fn context(board: Option<&BoardSnapshot>, mentions: &[Mention]) -> Vec<ContextItem> {
    let Some(board) = board else {
        return Vec::new();
    };
    let tickets = Tickets::new(&board.tickets);
    let mut seen: Vec<&str> = Vec::new();
    let mut items = Vec::new();
    for m in mentions {
        if seen.contains(&m.id.as_str()) {
            continue;
        }
        seen.push(&m.id);
        match m.kind {
            MentionKind::Rail => {
                let Some(rail) = board.rails.iter().find(|r| r.id == m.id) else {
                    continue;
                };
                if one_line(&rail.name) != m.name {
                    continue;
                }
                let on = tickets.on_rail(&rail.id);
                let open = on
                    .iter()
                    .filter(|t| t.status != TicketStatus::Done)
                    .map(|t| OpenTicket {
                        id: t.id.clone(),
                        number: t.label(),
                        title: t.title.clone(),
                        status: status_word(t.status).to_owned(),
                        needs: t
                            .needs
                            .iter()
                            .filter_map(|n| tickets.get(n))
                            .map(BoardTicket::label)
                            .collect(),
                    })
                    .collect();
                items.push(ContextItem::Rail {
                    id: rail.id.clone(),
                    name: rail.name.clone(),
                    tickets: on.len(),
                    job: rail.job.clone(),
                    open: Some(open),
                });
            }
        }
    }
    items
}

/// CHAT-059: the message that goes for what's typed: the words, after what
/// each mentioned thing tells Claude; the words alone when none goes.
pub fn message(board: Option<&BoardSnapshot>, text: &str, mentions: &[Mention]) -> String {
    with_mentions(&context(board, mentions), text)
}

/// 11 BAR-045: the prompt the board's bar sends for what's typed: what's
/// picked on the board (`picked`, BAR-025, ASK-016) and what each mentioned
/// thing tells Claude, each thing once, then the words
/// ([`with_picked_and_mentioned`]). Words that start with `/` take no
/// mentions' context, as a slash command in the composer doesn't.
pub fn bar_message(board: Option<&BoardSnapshot>, picked: &[ContextItem], text: &str, mentions: &[Mention]) -> String {
    let mentioned = if text.starts_with('/') {
        Vec::new()
    } else {
        context(board, mentions)
    };
    with_picked_and_mentioned(picked, &mentioned, text)
}

/// The composer's words and the mentions in them, each by its range in
/// bytes (CHAT-058).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Composed {
    pub text: String,
    pub mentions: Vec<(Range<usize>, Mention)>,
}

impl Composed {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            mentions: Vec::new(),
        }
    }

    /// CHAT-062: a message sent with mentions, back as what was typed, each
    /// mentioned rail's `@<name>` in it a mention again; any other message
    /// as it is.
    pub fn from_message(message: &str) -> Self {
        let Some((context, typed)) = split_mentioned(message) else {
            return Self::plain(message);
        };
        let mut named: Vec<Mention> = context
            .lines()
            .filter_map(|line| {
                let (name, rest) = line.strip_prefix("## Rail “")?.rsplit_once("” (id: ")?;
                Some(Mention {
                    kind: MentionKind::Rail,
                    id: rest.strip_suffix(')')?.to_owned(),
                    name: one_line(name),
                })
            })
            .collect();
        // The longest first, so `@Code review` isn't taken for `@Code`.
        named.sort_by_key(|m| std::cmp::Reverse(m.name.len()));
        let mut mentions: Vec<(Range<usize>, Mention)> = Vec::new();
        for m in named {
            let chip = m.text();
            for (start, _) in typed.match_indices(&chip) {
                let end = start + chip.len();
                let word_start = typed[..start].chars().next_back().is_none_or(char::is_whitespace);
                let word_end = typed[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
                let free = mentions.iter().all(|(r, _)| end <= r.start || r.end <= start);
                if word_start && word_end && free {
                    mentions.push((start..end, m.clone()));
                }
            }
        }
        mentions.sort_by_key(|(r, _)| r.start);
        Self {
            text: typed.to_owned(),
            mentions,
        }
    }

    /// `self`, then `sep`, then `other`.
    pub fn join(mut self, sep: &str, other: Self) -> Self {
        if self.text.is_empty() {
            return other;
        }
        self.text.push_str(sep);
        let shift = self.text.len();
        self.text.push_str(&other.text);
        self.mentions.extend(
            other
                .mentions
                .into_iter()
                .map(|(r, m)| (r.start + shift..r.end + shift, m)),
        );
        self
    }

    /// The words as the bubble and the queue show them (CHAT-062).
    pub fn shown(message: &str) -> &str {
        split_mentioned(message).map_or(message, |(_, typed)| typed)
    }

    /// Whether it holds no words.
    pub fn is_blank(&self) -> bool {
        js::trim(&self.text).is_empty()
    }
}

#[cfg(test)]
mod tests {
    use nodus_domain::BoardRail;
    use serde_json::json;

    use super::*;

    fn rail(id: &str, name: &str, at: f64, job: Option<&str>) -> BoardRail {
        let mut rail: BoardRail = serde_json::from_value(json!({
            "id": id, "name": name, "x": 0, "y": 0, "w": 286, "h": 470,
            "mode": "simple", "pace": 2, "processor": "fresh", "createdAt": at,
        }))
        .unwrap();
        rail.job = job.map(str::to_owned);
        rail
    }

    fn ticket(id: &str, number: u32, rail: &str, status: TicketStatus, needs: &[&str]) -> BoardTicket {
        let mut ticket: BoardTicket = serde_json::from_value(json!({
            "id": id, "number": number, "title": format!("Ticket {number}"), "brief": "",
            "source": { "kind": "you" }, "rail": rail, "status": "waiting", "since": 1,
            "createdAt": number,
        }))
        .unwrap();
        ticket.status = status;
        ticket.needs = needs.iter().map(|n| (*n).to_owned()).collect();
        ticket
    }

    fn board() -> BoardSnapshot {
        let mut board: BoardSnapshot = serde_json::from_value(json!({
            "project": { "id": "p", "name": "p", "repoPath": "/p", "color": "blue", "createdAt": 1 },
            "cards": [], "archive": { "x": 0, "y": 0, "w": 0, "h": 0 },
            "sections": [], "notes": [], "views": [], "ink": [],
        }))
        .unwrap();
        board.rails = vec![
            rail("r2", "Code review", 2.0, None),
            rail("r1", "Building", 1.0, Some("Build each ticket.\n\nOpen a PR.")),
            rail("r3", "Release", 3.0, None),
            rail("r4", "  ", 4.0, None),
        ];
        board.tickets = vec![
            ticket("t1", 41, "r1", TicketStatus::Working, &[]),
            ticket("t2", 42, "r1", TicketStatus::Waiting, &["t1"]),
            ticket("t3", 43, "r1", TicketStatus::Waiting, &[]),
            ticket("t4", 44, "r1", TicketStatus::Done, &[]),
            ticket("t5", 45, "r1", TicketStatus::NeedsYou, &["t1", "t4"]),
            ticket("t6", 46, "r3", TicketStatus::Done, &[]),
        ];
        board
    }

    fn names<'a>(items: impl IntoIterator<Item = &'a Mentionable>) -> Vec<&'a str> {
        items.into_iter().map(|i| i.name.as_str()).collect()
    }

    #[test]
    fn the_picker_offers_the_boards_named_rails_oldest_first_with_their_counts() {
        let items = mentionables(&board());
        assert_eq!(names(&items), ["Building", "Code review", "Release"]);
        let details: Vec<&str> = items.iter().map(|i| i.detail.as_str()).collect();
        assert_eq!(
            details,
            ["2 waiting · 1 running · 1 needs you", "No tickets yet", "1 done"]
        );
        assert_eq!(items[0].mention().token_id(), "rail:r1");
        assert_eq!(items[0].mention().text(), "@Building");
    }

    #[test]
    fn the_picker_narrows_by_name_starts_then_word_starts_then_anywhere() {
        let mut items = mentionables(&board());
        items.push(Mentionable {
            kind: MentionKind::Rail,
            id: "r5".into(),
            name: "Rebuild".into(),
            detail: String::new(),
        });
        assert_eq!(
            names(matching(&items, "")),
            ["Building", "Code review", "Release", "Rebuild"]
        );
        assert_eq!(names(matching(&items, "re")), ["Release", "Rebuild", "Code review"]);
        assert_eq!(names(matching(&items, "BUILD")), ["Building", "Rebuild"]);
        assert_eq!(names(matching(&items, "code r")), ["Code review"]);
        assert!(matching(&items, "deploy").is_empty());
    }

    #[test]
    fn an_at_opens_the_picker_at_the_start_or_after_a_space() {
        let at = |text: &str| typed(text, text.len(), &[]).map(|t| (t.at, t.query));
        assert_eq!(at("@"), Some((0, String::new())));
        assert_eq!(at("fix @Bui"), Some((4, "Bui".into())));
        assert_eq!(at("one\n@code r"), Some((4, "code r".into())));
        // Mid-word, as in an address, it's just a character.
        assert_eq!(at("mail me@home"), None);
        // A space right after it, or two in a row, ends it.
        assert_eq!(at("@ x"), None);
        assert_eq!(at("@code  "), None);
        assert_eq!(at("no at here"), None);
        // The caret's line only; the caret anywhere in the words.
        assert_eq!(at("@x\ny"), None);
        assert_eq!(typed("@Bu tail", 3, &[]).map(|t| t.query), Some("Bu".into()));
    }

    #[test]
    fn a_chip_is_never_typed_after() {
        // `@Building ` is a chip: its own `@` doesn't open the picker.
        let chip = 0..9;
        let chips = std::slice::from_ref(&chip);
        assert_eq!(typed("@Building fo", 12, chips), None);
        assert_eq!(typed("@Building @co", 13, chips).map(|t| t.at), Some(10));
    }

    #[test]
    fn picking_puts_a_chip_and_a_space_where_the_at_was() {
        let items = mentionables(&board());
        let text = "fix @bui";
        let t = typed(text, text.len(), &[]).unwrap();
        let pick = Pick::new(text, text.len(), &t, &items[0]);
        assert_eq!(pick.range, 4..8);
        assert!(pick.space);
        assert_eq!(pick.apply(text), ("fix @Building ".to_owned(), 4..13, 14));
        // Picked mid-text, before a space that's there already.
        let text = "@co please";
        let t = typed(text, 3, &[]).unwrap();
        let pick = Pick::new(text, 3, &t, &items[1]);
        assert!(!pick.space);
        assert_eq!(pick.apply(text), ("@Code review please".to_owned(), 0..12, 13));
    }

    #[test]
    fn esc_closes_the_picker_for_that_at_until_another() {
        let mut picker = Picker::default();
        let first = typed("@bu", 3, &[]).unwrap();
        picker.step(true, 3);
        picker.step(true, 3);
        assert_eq!(picker.active, 2);
        picker.step(true, 3);
        assert_eq!(picker.active, 0);
        picker.step(false, 3);
        assert_eq!(picker.active, 2);
        assert!(picker.open_for(&first));
        picker.close(&first);
        assert!(!picker.open_for(&first));
        // Typing on after the same `@` leaves it closed.
        let more = typed("@bui", 4, &[]).unwrap();
        picker.changed(Some(&more));
        assert!(!picker.open_for(&more));
        assert_eq!(picker.active, 0);
        // Another `@` opens it again, and so does the first once it's gone
        // and typed anew.
        let second = typed("@bui @", 6, &[]).unwrap();
        picker.changed(Some(&second));
        assert!(picker.open_for(&second));
        picker.close(&second);
        picker.changed(None);
        assert!(picker.open_for(&second));
    }

    #[test]
    fn a_mention_is_one_token_that_names_its_rail() {
        let m = Mention::from_token("rail:r1", "@Building").unwrap();
        assert_eq!(
            (m.kind, m.id.as_str(), m.name.as_str()),
            (MentionKind::Rail, "r1", "Building")
        );
        assert_eq!(Mention::from_token("note:n1", "@x"), None);
        assert_eq!(Mention::from_token("rail:r1", "Building"), None);
    }

    fn building() -> Mention {
        Mention {
            kind: MentionKind::Rail,
            id: "r1".into(),
            name: "Building".into(),
        }
    }

    #[test]
    fn a_sent_message_carries_each_mentioned_rails_id_job_and_open_tickets() {
        let board = board();
        let release = Mention {
            kind: MentionKind::Rail,
            id: "r3".into(),
            name: "Release".into(),
        };
        let sent = message(
            Some(&board),
            "Move @Building on to @Release, then check @Building",
            &[building(), release.clone(), building()],
        );
        assert_eq!(
            sent,
            [
                crate::compose::MENTIONED,
                "",
                "## Rail “Building” (id: r1)",
                "It has 5 tickets.",
                "Its job:",
                "> Build each ticket.",
                ">",
                "> Open a PR.",
                "Its open tickets, in its order:",
                "- T-41 “Ticket 41” (id: t1): working",
                "- T-42 “Ticket 42” (id: t2): waiting, needs T-41",
                "- T-43 “Ticket 43” (id: t3): waiting",
                "- T-45 “Ticket 45” (id: t5): needs me, needs T-41, T-44",
                "",
                "## Rail “Release” (id: r3)",
                "It has 1 ticket.",
                "It has no open tickets.",
                "",
                "---",
                "",
                "Move @Building on to @Release, then check @Building",
            ]
            .join("\n")
        );
        // What was typed shows alone in the chat and the queue.
        assert_eq!(
            Composed::shown(&sent),
            "Move @Building on to @Release, then check @Building"
        );
        assert_eq!(Composed::shown("plain words"), "plain words");
        // Back in the composer, both rails are mentions again.
        let back = Composed::from_message(&sent);
        assert_eq!(back.text, "Move @Building on to @Release, then check @Building");
        let ranges: Vec<_> = back.mentions.iter().map(|(r, m)| (r.clone(), m.id.as_str())).collect();
        assert_eq!(ranges, [(5..14, "r1"), (21..29, "r3"), (42..51, "r1")]);
        assert_eq!(back.mentions[1].1, release);
    }

    #[test]
    fn a_rail_renamed_or_deleted_before_sending_goes_as_words() {
        let mut board = board();
        board.rails[1].name = "Built".into();
        let text = "Look at @Building";
        assert_eq!(message(Some(&board), text, &[building()]), text);
        board.rails.retain(|r| r.id != "r1");
        assert_eq!(message(Some(&board), text, &[building()]), text);
        assert_eq!(message(None, text, &[building()]), text);
        assert_eq!(message(Some(&board), "no mentions", &[]), "no mentions");
    }

    #[test]
    fn a_long_rail_is_capped() {
        let mut board = board();
        board.rails[1].job = Some("j".repeat(crate::compose::JOB_CHARS + 5));
        board.tickets = (1..=25)
            .map(|n| ticket(&format!("t{n}"), n, "r1", TicketStatus::Waiting, &[]))
            .collect();
        board.tickets[0].title = format!("{}\nsecond line", "x".repeat(crate::compose::LINE_CHARS));
        let sent = message(Some(&board), "Go", &[building()]);
        assert!(sent.contains(&format!("> {}…\n", "j".repeat(crate::compose::JOB_CHARS))));
        assert!(sent.contains(&format!(
            "- T-1 “{}…” (id: t1): waiting\n",
            "x".repeat(crate::compose::LINE_CHARS)
        )));
        assert_eq!(
            sent.lines().filter(|l| l.starts_with("- T-")).count(),
            crate::compose::LISTED
        );
        assert!(sent.contains("\n- and 5 more\n\n---\n\nGo"));
    }

    /// Building's item as a mention gives it (CHAT-059).
    const BUILDING: &str = "## Rail “Building” (id: r1)
It has 5 tickets.
Its job:
> Build each ticket.
>
> Open a PR.
Its open tickets, in its order:
- T-41 “Ticket 41” (id: t1): working
- T-42 “Ticket 42” (id: t2): waiting, needs T-41
- T-43 “Ticket 43” (id: t3): waiting
- T-45 “Ticket 45” (id: t5): needs me, needs T-41, T-44";

    /// What the board's selection gives for a note and a rail picked
    /// (BAR-025, ASK-009): the rail with no job or tickets.
    fn picked_note() -> ContextItem {
        ContextItem::Note {
            id: "n1".into(),
            text: "Ship by Friday".into(),
        }
    }

    fn picked_rail(board: &BoardSnapshot, id: &str) -> ContextItem {
        let rail = board.rails.iter().find(|r| r.id == id).unwrap();
        ContextItem::Rail {
            id: rail.id.clone(),
            name: rail.name.clone(),
            tickets: board.tickets.iter().filter(|t| t.rail == rail.id).count(),
            job: None,
            open: None,
        }
    }

    #[test]
    fn a_bar_prompt_carries_a_mentioned_rails_context_after_whats_picked() {
        let board = board();
        let text = "What's left on @Building?";
        let sent = bar_message(Some(&board), &[picked_note()], text, &[building()]);
        assert_eq!(
            sent,
            [
                crate::compose::PICKED_AND_MENTIONED,
                "",
                "## Note (id: n1)",
                "Ship by Friday",
                "",
                BUILDING,
                "",
                "---",
                "",
                text,
            ]
            .join("\n")
        );
        // With nothing picked it's the composer's message, so the chat shows
        // what was typed.
        let alone = bar_message(Some(&board), &[], text, &[building()]);
        assert_eq!(alone, message(Some(&board), text, &[building()]));
        assert_eq!(Composed::shown(&alone), text);
    }

    #[test]
    fn a_rail_picked_and_mentioned_goes_once_as_mentioned_where_it_was_picked() {
        let board = board();
        let release = Mention {
            kind: MentionKind::Rail,
            id: "r3".into(),
            name: "Release".into(),
        };
        let picked = [picked_note(), picked_rail(&board, "r1"), picked_rail(&board, "r2")];
        let text = "Move @Building on to @Release";
        let sent = bar_message(Some(&board), &picked, text, &[building(), release, building()]);
        assert_eq!(sent.matches("## Rail “Building”").count(), 1);
        assert_eq!(
            sent,
            [
                crate::compose::PICKED_AND_MENTIONED,
                "",
                "## Note (id: n1)",
                "Ship by Friday",
                "",
                BUILDING,
                "",
                "## Rail “Code review” (id: r2)",
                "It has no tickets.",
                "",
                "## Rail “Release” (id: r3)",
                "It has 1 ticket.",
                "It has no open tickets.",
                "",
                "---",
                "",
                text,
            ]
            .join("\n")
        );
        // The rail picked alone and mentioned goes once too.
        let only = bar_message(
            Some(&board),
            &[picked_rail(&board, "r1")],
            "Go @Building",
            &[building()],
        );
        assert_eq!(only.matches("## Rail “Building”").count(), 1);
        assert!(only.contains(BUILDING));
    }

    #[test]
    fn a_bar_prompt_with_nothing_mentioned_or_a_slash_goes_as_picked() {
        let board = board();
        let picked = [picked_rail(&board, "r1")];
        let as_picked = crate::compose::with_context(&picked, "Go");
        assert_eq!(bar_message(Some(&board), &picked, "Go", &[]), as_picked);
        assert!(!as_picked.contains("Its job"));
        // A mention renamed since goes as words, and a slash command takes no
        // mentions.
        let mut renamed = board.clone();
        renamed.rails[1].name = "Built".into();
        assert_eq!(bar_message(Some(&renamed), &picked, "Go", &[building()]), as_picked);
        assert_eq!(
            bar_message(Some(&board), &[], "/compact @Building", &[building()]),
            "/compact @Building"
        );
        assert_eq!(bar_message(Some(&board), &[], "plain", &[]), "plain");
    }

    #[test]
    fn composed_words_join_with_their_mentions_moved_along() {
        let first = Composed {
            text: "@Building now".into(),
            mentions: vec![(0..9, building())],
        };
        let joined = Composed::plain("").join("\n\n", first.clone()).join("\n\n", first);
        assert_eq!(joined.text, "@Building now\n\n@Building now");
        let ranges: Vec<_> = joined.mentions.iter().map(|(r, _)| r.clone()).collect();
        assert_eq!(ranges, [0..9, 15..24]);
        assert!(Composed::plain(" \n").is_blank());
    }
}
