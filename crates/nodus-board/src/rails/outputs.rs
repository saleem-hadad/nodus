//! What a rail does with a finished ticket (RAIL-065, RAIL-100…RAIL-108):
//! the ticket done, its arrows' transfers kept right, a ticket moved or
//! copied to the next rail, a line on a sticky note, and the footer's
//! counts.

use std::collections::HashMap;

use chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use nodus_domain::js::{slice_utf16, trim, utf16_len};
use nodus_domain::{
    BoardLink, BoardRail, BoardTicket, CreatedBy, PauseWhy, PrRef, RailPause, TicketResults, TicketSource,
    TicketSourceKind, TicketStatus, Transfer,
};
use nodus_store::BoardState;
use serde_json::Map;

use super::diagram::places;
use super::order::Tickets;
use crate::NOTE_MAX_CHARS;

/// RAIL-103: a ticket moves on at most this many times.
pub const MAX_MOVES: usize = 20;
/// RAIL-103: why one that has moved on that often needs the user.
pub const GONE_ROUND: &str = "It has gone round the rails 20 times";

/// RAIL-101: each link from a rail to another rail has a transfer: the one
/// it was given, or `move` for a new one, however many a rail has. Any
/// other link has none.
pub fn settle_transfers(board: &mut BoardState) {
    let rails = &board.rails;
    let is_rail = |id: Option<&str>| id.is_some_and(|id| rails.contains_key(id));
    for l in board.links.values_mut() {
        l.transfer = (is_rail(l.from.node.as_deref()) && is_rail(l.to.node.as_deref()))
            .then(|| l.transfer.unwrap_or(Transfer::Move));
    }
}

/// What each link's transfer is, by id: what the window had before links
/// were saved or removed, to tell whether settling changed any (RAIL-101).
pub fn transfers(board: &BoardState) -> HashMap<String, Option<Transfer>> {
    board.links.values().map(|l| (l.id.clone(), l.transfer)).collect()
}

/// RAIL-101: whether a link's transfer is now other than the window had it
/// (`had`): the window then reloads the board to show the settled one.
pub fn transfers_settled(board: &BoardState, had: &HashMap<String, Option<Transfer>>) -> bool {
    board
        .links
        .values()
        .any(|l| had.get(&l.id).is_some_and(|t| *t != l.transfer))
}

/// RAIL-100: the links a rail holds at their `from` end, oldest first.
pub fn outputs_of<'a>(links: impl IntoIterator<Item = &'a BoardLink>, rail_id: &str) -> Vec<&'a BoardLink> {
    let mut out: Vec<&BoardLink> = links
        .into_iter()
        .filter(|l| l.from.node.as_deref() == Some(rail_id))
        .collect();
    out.sort_by(|a, b| a.created_at.total_cmp(&b.created_at));
    out
}

/// RAIL-100, RAIL-148: the links that act for a ticket done on a rail: the
/// rail's outputs, oldest first, less those to rails its session left out
/// of `send_to` (every one when it's empty). Links to anything but a rail
/// act whatever it picked, and with no `send_to` every link acts.
pub fn routed<'a>(
    links: impl IntoIterator<Item = &'a BoardLink>,
    rail_id: &str,
    send_to: Option<&[String]>,
    is_rail: impl Fn(&str) -> bool,
) -> Vec<&'a BoardLink> {
    let mut out = outputs_of(links, rail_id);
    if let Some(picked) = send_to {
        out.retain(|l| match l.to.node.as_deref() {
            Some(to) if is_rail(to) => picked.iter().any(|p| p == to),
            _ => true,
        });
    }
    out
}

/// RAIL-149: the link a ticket done on a rail moves along, from those that
/// act for it (`routed`): its one link to a rail that's `move`. With two
/// or more, none moves it and each copies, so it stays done on its rail: a
/// ticket can't be in two places.
pub fn moves_along<'a>(acting: &[&'a BoardLink], is_rail: impl Fn(&str) -> bool) -> Option<&'a BoardLink> {
    let mut moves = acting.iter().copied().filter(|l| {
        l.to.node.as_deref().is_some_and(&is_rail) && l.transfer.unwrap_or(Transfer::Move) == Transfer::Move
    });
    match (moves.next(), moves.next()) {
        (Some(one), None) => Some(one),
        _ => None,
    }
}

/// RAIL-148: the rails a rail's arrows lead to, each once, in the order of
/// its oldest arrow to each.
pub fn rails_after<'a>(board: &'a BoardState, rail_id: &str) -> Vec<&'a BoardRail> {
    let mut out: Vec<&BoardRail> = Vec::new();
    for l in outputs_of(board.links.values(), rail_id) {
        if let Some(to) = l.to.node.as_deref().and_then(|to| board.rails.get(to))
            && !out.iter().any(|r| r.id == to.id)
        {
            out.push(to);
        }
    }
    out
}

/// RAIL-025: whether a rail has an arrow to another rail, so its tickets
/// move on rather than stay done.
pub fn leads_to_a_rail<'a>(
    links: impl IntoIterator<Item = &'a BoardLink>,
    rail_id: &str,
    is_rail: impl Fn(&str) -> bool,
) -> bool {
    outputs_of(links, rail_id)
        .iter()
        .any(|l| l.to.node.as_deref().is_some_and(&is_rail))
}

/// RAIL-065: a ticket done on its rail: its rail added to `passed`, its
/// results taken from its last report and the pull requests its sessions'
/// cards keep (`card_prs`), each once. Results from earlier rails stay. A
/// loose one done where it is (TICKET-037) has no rail to add.
pub fn ticket_done(ticket: &mut BoardTicket, card_prs: &[String], now: f64) {
    ticket.status = TicketStatus::Done;
    ticket.done_at = Some(now);
    if ticket.on_rail() && ticket.passed.last() != Some(&ticket.rail) {
        ticket.passed.push(ticket.rail.clone());
    }
    let report = ticket.report.as_ref();
    if let Some(summary) = report.map(|r| trim(&r.summary)).filter(|s| !s.is_empty()) {
        ticket.results.summary = Some(slice_utf16(summary, 0, BoardTicket::SUMMARY_MAX));
    }
    let found = report
        .map(|r| r.prs.as_slice())
        .unwrap_or_default()
        .iter()
        .chain(card_prs);
    for url in found {
        if !ticket.results.prs.contains(url) {
            ticket.results.prs.push(url.clone());
        }
    }
    ticket.reason = None;
    ticket.tries = 0;
}

/// What became of a ticket sent along a rail's arrow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    /// It's on the next rail.
    On,
    /// It has moved on too often, and needs the user (RAIL-103).
    GoneRound,
}

/// RAIL-103: a ticket moved on to `to_rail`, waiting there from now. Its
/// work and what it has come to stay; its tries, report, reason, `looked`
/// and a dropped session's step go, since they were this rail's. None when
/// it isn't on the board.
pub fn move_ticket(board: &mut BoardState, ticket_id: &str, to_rail: &str, now: f64) -> Option<Moved> {
    let ticket = board.tickets.get_mut(ticket_id)?;
    // Each move follows its being done on a rail, which `passed` counts.
    if ticket.passed.len() > MAX_MOVES {
        ticket.status = TicketStatus::NeedsYou;
        ticket.reason = Some(GONE_ROUND.to_owned());
        return Some(Moved::GoneRound);
    }
    moved_on(ticket, to_rail, now);
    Some(Moved::On)
}

/// RAIL-103, TICKET-027: a ticket on `to_rail`, waiting there from now,
/// as an arrow or a drag moves it. Its work and what it has come to stay
/// (title, brief, done-when lines, needs, results, sessions, worktree,
/// `passed`, `passes`); its tries, report, reason, `looked`, a dropped
/// session's step, `startCommit`, check run and conflicts go, since they
/// were the last rail's (CHECK-006, LAND-014).
pub fn moved_on(ticket: &mut BoardTicket, to_rail: &str, now: f64) {
    ticket.rail = to_rail.to_owned();
    ticket.x = None;
    ticket.y = None;
    ticket.status = TicketStatus::Waiting;
    ticket.since = now;
    ticket.tries = 0;
    ticket.report = None;
    ticket.reason = None;
    ticket.looked = false;
    ticket.step = None;
    ticket.start_commit = None;
    ticket.check_run = None;
    ticket.conflicts = 0;
}

/// TICKET-030: a ticket off its rail, loose on the board with its chip's
/// top-left at (`x`, `y`). It's the same ticket as it was, status and all,
/// on no rail.
pub fn went_loose(ticket: &mut BoardTicket, x: f64, y: f64) {
    ticket.rail = String::new();
    ticket.x = Some(x);
    ticket.y = Some(y);
}

/// RAIL-104: a copy of a ticket on `to_rail`, with the board's next number,
/// waiting there from now. It does the original's work again, keeping what
/// that came to, and starts from the original's branch; the original stays
/// done where it is. None when the original isn't on the board, or the
/// board holds as many tickets as it keeps.
pub fn copy_ticket(board: &mut BoardState, ticket_id: &str, to_rail: &str, now: f64) -> Option<BoardTicket> {
    let original = board.tickets.get(ticket_id)?.clone();
    if board.tickets.values().count() >= BoardTicket::MAX {
        return None;
    }
    let from = board
        .rails
        .get(&original.rail)
        .map_or_else(String::new, |r| r.name.clone());
    let copy = BoardTicket {
        id: uuid::Uuid::new_v4().to_string(),
        number: super::take_number(board),
        title: original.title.clone(),
        brief: original.brief.clone(),
        done_when: original.done_when.clone(),
        needs: original.needs.clone(),
        brain_needs: original.brain_needs.clone(),
        links: original.links.clone(),
        // TICKET-050: where the work lives outside Nodus goes with it.
        key: original.key.clone(),
        url: original.url.clone(),
        source: TicketSource::from(TicketSourceKind::Rail, &original.rail, &from),
        rail: to_rail.to_owned(),
        x: None,
        y: None,
        view: None,
        status: TicketStatus::Waiting,
        since: now,
        looked: false,
        tries: 0,
        reason: None,
        report: None,
        // LAND-003: a copy starts without its original's landing.
        results: TicketResults {
            landed: None,
            ..original.results.clone()
        },
        sessions: Vec::new(),
        worktree: None,
        copied_from: Some(original.id.clone()),
        passed: Vec::new(),
        step: None,
        done_at: None,
        // CHECK-006: a copy starts with what passed on its original.
        start_commit: None,
        check_run: None,
        passes: original.passes.clone(),
        conflicts: 0,
        main_ci: None,
        created_at: now,
        extra: Map::new(),
    };
    // SRV-228: a copy keeps its original's maker.
    let mut copy = copy;
    copy.set_created_by(original.created_by());
    board.tickets.insert(copy.id.clone(), copy.clone());
    Some(copy)
}

/// RAIL-106: the line a finished ticket adds to a sticky note: `• <title>
/// (#93, #94)`, or `• <title>` with no pull requests.
pub fn note_line(ticket: &BoardTicket) -> String {
    let numbers: Vec<String> = ticket
        .results
        .prs
        .iter()
        .filter_map(|url| PrRef::parse(url))
        .map(|pr| format!("#{}", pr.number))
        .collect();
    if numbers.is_empty() {
        format!("• {}", ticket.title)
    } else {
        format!("• {} ({})", ticket.title, numbers.join(", "))
    }
}

/// RAIL-106: a note's text with a line added at its end, on a new line.
/// None when the whole line doesn't fit (NOTE_MAX_CHARS): it's left as it is.
pub fn add_line(text: &str, line: &str) -> Option<String> {
    let joined = if text.is_empty() || text.ends_with('\n') {
        format!("{text}{line}")
    } else {
        format!("{text}\n{line}")
    };
    (utf16_len(&joined) <= NOTE_MAX_CHARS).then_some(joined)
}

/// RAIL-025, RAIL-108: what a rail's footer counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FooterCounts {
    /// Its tickets and the places of those that moved on.
    pub total: usize,
    /// Its done tickets and those places.
    pub finished: usize,
    pub running: usize,
    /// Its tickets whose rail's checks run (28 CHECK-005).
    pub checking: usize,
    pub waiting: usize,
    pub need_you: usize,
}

impl FooterCounts {
    /// The share finished, for the progress bar.
    pub fn share(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.finished as f64 / self.total as f64
        }
    }
}

/// RAIL-108: a rail's counts.
pub fn footer_counts(rail: &BoardRail, tickets: &Tickets<'_>) -> FooterCounts {
    let moved = places(rail, tickets).len();
    let on = tickets.on_rail(&rail.id);
    let count = |status: TicketStatus| on.iter().filter(|t| t.status == status).count();
    FooterCounts {
        total: on.len() + moved,
        finished: count(TicketStatus::Done) + moved,
        running: count(TicketStatus::Working),
        checking: count(TicketStatus::Checking),
        waiting: count(TicketStatus::Waiting),
        need_you: count(TicketStatus::NeedsYou),
    }
}

/// RAIL-025: the footer's line: `1 of 5 moved on · 2 running · 1 checking
/// · 2 waiting`, `… done` on a rail with no arrow to another rail, `No
/// tickets yet` with none. The `need you` part is drawn in the waiting
/// status colour. 28 CHECK-107: the checking tickets after the running.
pub fn footer_text(counts: &FooterCounts, moves_on: bool) -> String {
    if counts.total == 0 {
        return "No tickets yet".to_owned();
    }
    let mut out = format!(
        "{} of {} {}",
        counts.finished,
        counts.total,
        if moves_on { "moved on" } else { "done" }
    );
    if counts.running > 0 {
        out.push_str(&format!(" · {} running", counts.running));
    }
    if counts.checking > 0 {
        out.push_str(&format!(" · {} checking", counts.checking));
    }
    if counts.waiting > 0 {
        out.push_str(&format!(" · {} waiting", counts.waiting));
    }
    if counts.need_you > 0 {
        out.push_str(&footer_need_you(counts.need_you));
    }
    out
}

/// RAIL-025: the footer's line in the ways it may be said, longest first,
/// each as (the counts, the `need you` part drawn in the waiting colour):
/// all of it; then without the waiting count; then without the checking
/// one (28 CHECK-107); then without the running one; then `3 of 10`; then
/// the `need you` part alone. The window draws the first that fits the
/// lane, so `need you` is the last to go.
pub fn footer_lines(counts: &FooterCounts, moves_on: bool) -> Vec<(String, String)> {
    let need = if counts.need_you > 0 {
        footer_need_you(counts.need_you)
    } else {
        String::new()
    };
    if counts.total == 0 {
        return vec![("No tickets yet".to_owned(), String::new())];
    }
    let without = |running: bool, checking: bool, waiting: bool| FooterCounts {
        running: if running { counts.running } else { 0 },
        checking: if checking { counts.checking } else { 0 },
        waiting: if waiting { counts.waiting } else { 0 },
        need_you: 0,
        ..*counts
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for (running, checking, waiting) in [
        (true, true, true),
        (true, true, false),
        (true, false, false),
        (false, false, false),
    ] {
        let line = (
            footer_text(&without(running, checking, waiting), moves_on),
            need.clone(),
        );
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out.push((format!("{} of {}", counts.finished, counts.total), need.clone()));
    if !need.is_empty() {
        out.push((String::new(), need.trim_start_matches(" · ").to_owned()));
    }
    out
}

/// 27 MOB-180: a rail's counts as the phone heads it with them, each part
/// only when there are some: `2 waiting`, `1 working`, `1 needs you` (`3
/// need you`) and `4 done`, or `4 moved on` on a rail with an arrow to
/// another rail, as the footer says it (RAIL-025, RAIL-108). A checking
/// ticket counts as working. Each comes with whether it's the `need you`
/// part, drawn in the waiting status colour. With no tickets, `No tickets
/// yet`.
pub fn count_parts(counts: &FooterCounts, moves_on: bool) -> Vec<(String, bool)> {
    if counts.total == 0 {
        return vec![("No tickets yet".to_owned(), false)];
    }
    let need = footer_need_you(counts.need_you);
    let finished = if moves_on { "moved on" } else { "done" };
    [
        (counts.waiting, format!("{} waiting", counts.waiting), false),
        (
            counts.running + counts.checking,
            format!("{} working", counts.running + counts.checking),
            false,
        ),
        (counts.need_you, need.trim_start_matches(" · ").to_owned(), true),
        (counts.finished, format!("{} {finished}", counts.finished), false),
    ]
    .into_iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(_, text, need)| (text, need))
    .collect()
}

/// RAIL-025: the footer's last part, ` · 1 needs you` or ` · 3 need you`.
pub fn footer_need_you(n: usize) -> String {
    if n == 1 {
        " · 1 needs you".to_owned()
    } else {
        format!(" · {n} need you")
    }
}

/// RAIL-025, RAIL-091: a paused rail's footer: `Paused`, or `Paused at the
/// usage limit · goes on at 2:00` in local time.
pub fn paused_text(pause: &RailPause, now: f64) -> String {
    paused_lines(pause, now).remove(0)
}

/// RAIL-025: a paused rail's footer in the ways it may be said, longest
/// first: `Paused at the usage limit · goes on at 2:00`, then `Paused ·
/// goes on at 2:00` for a lane too narrow for it.
pub fn paused_lines(pause: &RailPause, now: f64) -> Vec<String> {
    let local = |ms: f64| Local.timestamp_millis_opt(ms as i64).single();
    match (pause.why, pause.until.and_then(local), local(now)) {
        (PauseWhy::You, ..) => vec!["Paused".to_owned()],
        (PauseWhy::Limit, Some(until), Some(now)) => {
            let at = goes_on_at(&until, &now);
            vec![
                format!("Paused at the usage limit · goes on at {at}"),
                format!("Paused · goes on at {at}"),
            ]
        }
        (PauseWhy::Limit, ..) => vec!["Paused at the usage limit".to_owned()],
    }
}

/// RAIL-025, TICKET-020, SRV-227: what a server rail's footer and its
/// ready tickets' cards say while those tickets wait only for a host of
/// another protocol to go.
pub const WAITING_FOR_HOST: &str = "Waiting for nodus-host to restart";

/// RAIL-025: that footer in the ways it may be said, longest first, for a
/// lane too narrow for the first.
pub const WAITING_FOR_HOST_LINES: [&str; 2] = [WAITING_FOR_HOST, "Waiting for nodus-host"];

/// RAIL-025: that footer's tooltip, what to do, then a blank line and the
/// counts it stands in for.
pub fn waiting_for_host_tip(counts: &str) -> String {
    format!(
        "The server’s session host is from another version and hasn’t stopped yet, so no ticket starts. \
         Restart nodus-host on the server (sudo systemctl restart nodus-host), or wait until its sessions end.\n\n{counts}"
    )
}

/// RAIL-091: when a rail goes on: `2:00` today, `tomorrow 2:00`, else
/// `Tue 2:00`.
pub fn goes_on_at<Tz: TimeZone>(until: &DateTime<Tz>, now: &DateTime<Tz>) -> String {
    let time = format!("{}:{:02}", until.hour(), until.minute());
    let days = until.date_naive().num_days_from_ce() - now.date_naive().num_days_from_ce();
    match days {
        ..=0 => time,
        1 => format!("tomorrow {time}"),
        _ => format!("{} {time}", until.weekday()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rails::tests::{rail, ticket};
    use chrono::FixedOffset;
    use nodus_domain::{InkColor, LinkEnd, TicketReport};

    fn link(id: &str, from: &str, to: &str, at: f64) -> BoardLink {
        BoardLink {
            id: id.into(),
            from: LinkEnd::on(from),
            to: LinkEnd::on(to),
            color: InkColor::Graphite,
            label: String::new(),
            by: None,
            transfer: None,
            created_at: at,
            style: Default::default(),
            extra: Map::new(),
        }
    }

    fn board_with_rails(ids: &[&str]) -> BoardState {
        let mut board = BoardState::default();
        for id in ids {
            board.rails.insert((*id).into(), rail(id));
        }
        board
    }

    #[test]
    fn rail_101_an_arrow_keeps_its_transfer_however_many_there_are() {
        let mut board = board_with_rails(&["code", "review", "docs"]);
        board.links.insert("l1".into(), link("l1", "code", "review", 1.0));
        board.links.insert("note".into(), link("note", "code", "n1", 2.0));
        settle_transfers(&mut board);
        let transfer = |b: &BoardState, id: &str| b.links.get(id).unwrap().transfer;
        assert_eq!(transfer(&board, "l1"), Some(Transfer::Move));
        assert_eq!(transfer(&board, "note"), None, "only rail to rail");
        // Made a copy, it stays one.
        board.links.get_mut("l1").unwrap().transfer = Some(Transfer::Copy);
        settle_transfers(&mut board);
        assert_eq!(transfer(&board, "l1"), Some(Transfer::Copy));
        board.links.get_mut("l1").unwrap().transfer = Some(Transfer::Move);
        // A second arrow to a rail moves too, and the first stays `move`.
        board.links.insert("l2".into(), link("l2", "code", "docs", 3.0));
        settle_transfers(&mut board);
        assert_eq!(
            (transfer(&board, "l1"), transfer(&board, "l2")),
            (Some(Transfer::Move), Some(Transfer::Move))
        );
        // Either can be a copy beside the other, and both can.
        for both in [Transfer::Copy, Transfer::Move, Transfer::Copy] {
            board.links.get_mut("l2").unwrap().transfer = Some(both);
            settle_transfers(&mut board);
            assert_eq!(transfer(&board, "l2"), Some(both));
        }
        board.links.get_mut("l1").unwrap().transfer = Some(Transfer::Copy);
        settle_transfers(&mut board);
        assert_eq!(
            (transfer(&board, "l1"), transfer(&board, "l2")),
            (Some(Transfer::Copy), Some(Transfer::Copy))
        );
        // Taking one away leaves the other as it is.
        board.links.shift_remove("l2");
        settle_transfers(&mut board);
        assert_eq!(transfer(&board, "l1"), Some(Transfer::Copy));
        // Into a rail from something else has none.
        board.links.insert("in".into(), link("in", "n1", "code", 4.0));
        board.links.get_mut("in").unwrap().transfer = Some(Transfer::Move);
        settle_transfers(&mut board);
        assert_eq!(transfer(&board, "in"), None);
        let after: Vec<&str> = outputs_of(board.links.values(), "code")
            .iter()
            .map(|l| l.id.as_str())
            .collect();
        assert_eq!(after, ["l1", "note"]);
        assert!(leads_to_a_rail(board.links.values(), "code", |id| board
            .rails
            .contains_key(id)));
        assert!(!leads_to_a_rail(board.links.values(), "review", |id| board
            .rails
            .contains_key(id)));
    }

    #[test]
    fn rail_148_send_to_leaves_out_the_rails_it_didnt_pick() {
        let mut board = board_with_rails(&["code", "review", "docs"]);
        board.links.insert("l1".into(), link("l1", "code", "review", 1.0));
        board.links.insert("note".into(), link("note", "code", "n1", 2.0));
        board.links.insert("l2".into(), link("l2", "code", "docs", 3.0));
        board.links.insert("again".into(), link("again", "code", "review", 4.0));
        let is_rail = |id: &str| board.rails.contains_key(id);
        let acting = |send_to: Option<&[String]>| -> Vec<String> {
            routed(board.links.values(), "code", send_to, is_rail)
                .iter()
                .map(|l| l.id.clone())
                .collect()
        };
        assert_eq!(acting(None), ["l1", "note", "l2", "again"]);
        assert_eq!(acting(Some(&["docs".to_owned()])), ["note", "l2"]);
        assert_eq!(acting(Some(&[])), ["note"], "the note's arrow acts whatever was picked");
        let after: Vec<&str> = rails_after(&board, "code").iter().map(|r| r.id.as_str()).collect();
        assert_eq!(after, ["review", "docs"], "each once, by its oldest arrow");
        assert!(rails_after(&board, "docs").is_empty());
    }

    #[test]
    fn rail_149_a_ticket_moves_along_its_one_acting_move_arrow() {
        let mut board = board_with_rails(&["router", "fixer", "building"]);
        let mut add = |id: &str, to: &str, transfer: Option<Transfer>, at: f64| {
            let mut l = link(id, "router", to, at);
            l.transfer = transfer;
            board.links.insert(id.into(), l);
        };
        add("fix", "fixer", Some(Transfer::Move), 1.0);
        add("card", "c1", None, 2.0);
        add("build", "building", Some(Transfer::Move), 3.0);
        let is_rail = |id: &str| board.rails.contains_key(id);
        let mover = |send_to: Option<&[String]>| {
            let acting = routed(board.links.values(), "router", send_to, is_rail);
            moves_along(&acting, is_rail).map(|l| l.id.clone())
        };
        assert_eq!(mover(None), None, "two that move: each copies");
        assert_eq!(mover(Some(&["building".to_owned()])).as_deref(), Some("build"));
        assert_eq!(mover(Some(&[])), None);
        board.links.get_mut("fix").unwrap().transfer = Some(Transfer::Copy);
        let is_rail = |id: &str| board.rails.contains_key(id);
        let acting = routed(board.links.values(), "router", None, is_rail);
        assert_eq!(
            moves_along(&acting, is_rail).map(|l| l.id.as_str()),
            Some("build"),
            "one moves beside a copy"
        );
        board.links.get_mut("build").unwrap().transfer = Some(Transfer::Copy);
        let is_rail = |id: &str| board.rails.contains_key(id);
        let acting = routed(board.links.values(), "router", None, is_rail);
        assert_eq!(moves_along(&acting, is_rail), None);
    }

    #[test]
    fn rail_065_a_done_ticket_keeps_its_report_and_pull_requests() {
        let mut t = ticket("t", 41, "code");
        t.status = TicketStatus::Working;
        t.tries = 2;
        t.reason = Some("x".into());
        t.results.prs = vec!["https://github.com/a/b/pull/90".into()];
        t.report = Some(TicketReport {
            at: 1.0,
            done: true,
            summary: " Built the export. ".into(),
            checks: Vec::new(),
            prs: vec!["https://github.com/a/b/pull/93".into()],
            send_to: None,
        });
        ticket_done(
            &mut t,
            &[
                "https://github.com/a/b/pull/93".into(),
                "https://github.com/a/b/pull/94".into(),
            ],
            50.0,
        );
        assert_eq!(
            (t.status, t.done_at, t.tries, t.reason.clone()),
            (TicketStatus::Done, Some(50.0), 0, None)
        );
        assert_eq!(t.passed, ["code"]);
        assert_eq!(t.results.summary.as_deref(), Some("Built the export."));
        assert_eq!(
            t.results.prs,
            [
                "https://github.com/a/b/pull/90",
                "https://github.com/a/b/pull/93",
                "https://github.com/a/b/pull/94"
            ]
        );
        // Done again on the same rail, it's in `passed` once.
        ticket_done(&mut t, &[], 60.0);
        assert_eq!(t.passed, ["code"]);
    }

    #[test]
    fn rail_103_a_moved_ticket_starts_afresh_on_the_next_rail() {
        let mut board = board_with_rails(&["code", "review"]);
        let mut t = ticket("t", 41, "code");
        t.status = TicketStatus::Done;
        t.passed = vec!["code".into()];
        t.tries = 1;
        t.looked = true;
        t.reason = Some("r".into());
        t.sessions = vec!["s1".into()];
        t.results.summary = Some("Built it.".into());
        t.report = Some(TicketReport {
            at: 1.0,
            done: true,
            summary: "Built it.".into(),
            checks: Vec::new(),
            prs: Vec::new(),
            send_to: None,
        });
        board.tickets.insert("t".into(), t);
        assert_eq!(move_ticket(&mut board, "t", "review", 99.0), Some(Moved::On));
        let t = board.tickets.get("t").unwrap();
        assert_eq!(
            (t.rail.as_str(), t.status, t.since),
            ("review", TicketStatus::Waiting, 99.0)
        );
        assert_eq!(
            (t.tries, t.looked, t.report.is_none(), t.reason.is_none()),
            (0, false, true, true)
        );
        assert_eq!((t.passed.len(), t.sessions.len()), (1, 1));
        assert_eq!(t.results.summary.as_deref(), Some("Built it."));
        assert_eq!(move_ticket(&mut board, "gone", "review", 99.0), None);
        // RAIL-103: twenty moves at most.
        let t = board.tickets.get_mut("t").unwrap();
        t.passed = (0..=MAX_MOVES)
            .map(|i| if i % 2 == 0 { "code" } else { "review" }.to_owned())
            .collect();
        assert_eq!(move_ticket(&mut board, "t", "code", 100.0), Some(Moved::GoneRound));
        let t = board.tickets.get("t").unwrap();
        assert_eq!(
            (t.status, t.reason.as_deref(), t.rail.as_str()),
            (TicketStatus::NeedsYou, Some(GONE_ROUND), "review")
        );
    }

    #[test]
    fn rail_104_a_copy_takes_the_next_number_and_keeps_the_work() {
        let mut board = board_with_rails(&["code", "docs"]);
        board.last_ticket = 41;
        let mut t = ticket("t", 41, "code");
        t.status = TicketStatus::Done;
        t.passed = vec!["code".into()];
        t.needs = vec!["n".into()];
        t.links = vec!["RAIL-104".into()];
        t.sessions = vec!["s1".into()];
        t.results.prs = vec!["https://github.com/a/b/pull/93".into()];
        board.tickets.insert("t".into(), t);
        let copy = copy_ticket(&mut board, "t", "docs", 77.0).unwrap();
        assert_eq!((copy.number, board.last_ticket), (42, 42));
        assert_eq!(copy.copied_from.as_deref(), Some("t"));
        assert_eq!(copy.source, TicketSource::from(TicketSourceKind::Rail, "code", "code"));
        assert_eq!(
            (copy.rail.as_str(), copy.status, copy.since),
            ("docs", TicketStatus::Waiting, 77.0)
        );
        assert_eq!(
            (copy.needs.clone(), copy.links.clone()),
            (vec!["n".to_owned()], vec!["RAIL-104".to_owned()])
        );
        assert!(copy.sessions.is_empty() && copy.passed.is_empty() && copy.worktree.is_none());
        assert_eq!(copy.results.prs.len(), 1);
        assert!(board.tickets.get(&copy.id).is_some());
        assert_eq!(
            board.tickets.get("t").unwrap().status,
            TicketStatus::Done,
            "the original stays done"
        );
    }

    #[test]
    fn rail_106_a_note_gets_a_line_per_finished_ticket() {
        let mut t = ticket("t", 41, "code");
        t.title = "CSV export".into();
        assert_eq!(note_line(&t), "• CSV export");
        t.results.prs = vec!["https://github.com/a/b/pull/93".into()];
        assert_eq!(note_line(&t), "• CSV export (#93)");
        t.results.prs.push("https://github.com/a/b/pull/94/files".into());
        t.results.prs.push("https://example.com/not-a-pr".into());
        assert_eq!(note_line(&t), "• CSV export (#93, #94)");
        assert_eq!(add_line("Shipped", "• A").as_deref(), Some("Shipped\n• A"));
        assert_eq!(add_line("", "• A").as_deref(), Some("• A"));
        assert_eq!(add_line("Shipped\n", "• A").as_deref(), Some("Shipped\n• A"));
        assert_eq!(add_line(&"x".repeat(NOTE_MAX_CHARS), "• A"), None);
    }

    #[test]
    fn rail_025_the_footer_counts_the_rails_tickets() {
        let code = rail("code");
        let mut moved = ticket("m", 1, "review");
        moved.passed = vec!["code".into()];
        let mut running = ticket("r1", 2, "code");
        running.status = TicketStatus::Working;
        let mut running2 = ticket("r2", 3, "code");
        running2.status = TicketStatus::Working;
        let w1 = ticket("w1", 4, "code");
        let w2 = ticket("w2", 5, "code");
        let all = Tickets::new([&moved, &running, &running2, &w1, &w2]);
        let counts = footer_counts(&code, &all);
        assert_eq!(footer_text(&counts, true), "1 of 5 moved on · 2 running · 2 waiting");
        assert_eq!(counts.share(), 0.2);
        // 28 CHECK-005, CHECK-107: a checking ticket is counted apart, and
        // said after the running ones.
        running2.status = TicketStatus::Checking;
        let counts = footer_counts(&code, &Tickets::new([&moved, &running, &running2, &w1, &w2]));
        assert_eq!((counts.running, counts.checking), (1, 1));
        assert_eq!(
            footer_text(&counts, true),
            "1 of 5 moved on · 1 running · 1 checking · 2 waiting"
        );
        running.status = TicketStatus::Checking;
        let counts = footer_counts(&code, &Tickets::new([&moved, &running, &running2, &w1, &w2]));
        assert_eq!(footer_text(&counts, true), "1 of 5 moved on · 2 checking · 2 waiting");
        let mut stuck = ticket("s", 6, "code");
        stuck.status = TicketStatus::NeedsYou;
        let counts = footer_counts(&code, &Tickets::new([&stuck]));
        assert_eq!(footer_text(&counts, false), "0 of 1 done · 1 needs you");
        let two = FooterCounts {
            total: 3,
            finished: 1,
            need_you: 2,
            ..FooterCounts::default()
        };
        assert_eq!(footer_text(&two, false), "1 of 3 done · 2 need you");
        assert_eq!(footer_text(&FooterCounts::default(), true), "No tickets yet");
        assert_eq!(
            paused_text(
                &RailPause {
                    why: PauseWhy::You,
                    until: None
                },
                0.0
            ),
            "Paused"
        );
    }

    /// 27 MOB-180: the phone heads a rail with its counts, those with none
    /// left out, `need you` marked for the waiting colour.
    #[test]
    fn mob_180_a_rails_counts_as_the_phone_says_them() {
        let counts = FooterCounts {
            total: 10,
            finished: 4,
            running: 1,
            checking: 1,
            waiting: 2,
            need_you: 2,
        };
        assert_eq!(
            count_parts(&counts, false),
            [
                ("2 waiting".to_owned(), false),
                ("2 working".to_owned(), false),
                ("2 need you".to_owned(), true),
                ("4 done".to_owned(), false),
            ]
        );
        let one = FooterCounts {
            total: 3,
            finished: 2,
            need_you: 1,
            ..FooterCounts::default()
        };
        assert_eq!(
            count_parts(&one, true),
            [("1 needs you".to_owned(), true), ("2 moved on".to_owned(), false)]
        );
        assert_eq!(
            count_parts(&FooterCounts::default(), true),
            [("No tickets yet".to_owned(), false)]
        );
    }

    #[test]
    fn rail_025_a_narrow_footer_drops_the_other_counts_before_need_you() {
        let counts = FooterCounts {
            total: 10,
            finished: 3,
            running: 1,
            checking: 1,
            waiting: 4,
            need_you: 1,
        };
        let lines = footer_lines(&counts, true);
        let joined: Vec<String> = lines.iter().map(|(a, b)| format!("{a}{b}")).collect();
        assert_eq!(
            joined,
            [
                "3 of 10 moved on · 1 running · 1 checking · 4 waiting · 1 needs you",
                "3 of 10 moved on · 1 running · 1 checking · 1 needs you",
                "3 of 10 moved on · 1 running · 1 needs you",
                "3 of 10 moved on · 1 needs you",
                "3 of 10 · 1 needs you",
                "1 needs you",
            ]
        );
        assert!(lines.iter().all(|(_, need)| need.ends_with("1 needs you")));
        // With nobody needed, the counts alone, each said once.
        let calm = FooterCounts {
            need_you: 0,
            running: 0,
            checking: 0,
            ..counts
        };
        let lines: Vec<String> = footer_lines(&calm, false).into_iter().map(|(a, _)| a).collect();
        assert_eq!(lines, ["3 of 10 done · 4 waiting", "3 of 10 done", "3 of 10"]);
        assert_eq!(
            footer_lines(&FooterCounts::default(), false),
            [("No tickets yet".to_owned(), String::new())]
        );
        let limit = RailPause {
            why: PauseWhy::Limit,
            until: Some(4.0 * 3_600_000.0),
        };
        let paused = paused_lines(&limit, 3.0 * 3_600_000.0);
        assert_eq!(paused.len(), 2);
        assert!(paused[0].starts_with("Paused at the usage limit · goes on at "));
        assert!(paused[1].starts_with("Paused · goes on at "));
    }

    #[test]
    fn rail_091_says_when_a_paused_rail_goes_on() {
        let tz = FixedOffset::east_opt(4 * 3600).unwrap();
        // 2026-11-16 is a Monday.
        let now = tz.with_ymd_and_hms(2026, 11, 16, 10, 30, 0).unwrap();
        let at = |d: u32, h: u32| tz.with_ymd_and_hms(2026, 11, d, h, 0, 0).unwrap();
        assert_eq!(goes_on_at(&at(16, 14), &now), "14:00");
        assert_eq!(goes_on_at(&at(17, 2), &now), "tomorrow 2:00");
        assert_eq!(goes_on_at(&at(17 + 1, 2), &now), "Wed 2:00");
    }
}
