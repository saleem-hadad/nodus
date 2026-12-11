//! The order a rail runs its tickets in (RAIL-050…RAIL-054): a ticket waits
//! for what it needs on every rail they both go through, starts when it's
//! ready, oldest first, while the rail's pace leaves a place; and a need
//! that would make a loop is refused (TICKET-024).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use nodus_domain::{BoardNode, BoardRail, BoardTicket, RailMode, RailProcessor, TicketStatus, label};

/// RAIL-062: why a working ticket needs the user while its session waits
/// for them mid-turn. Such a ticket still takes a place (RAIL-052).
pub const WAITING_FOR_YOU: &str = "Its session is waiting for you";

/// A board's tickets, by id, with what each was copied into, and the pull
/// requests known to be merged (30 LAND-011).
pub struct Tickets<'a> {
    all: Vec<&'a BoardTicket>,
    by_id: HashMap<&'a str, &'a BoardTicket>,
    copies: HashMap<&'a str, Vec<&'a BoardTicket>>,
    merged: HashSet<String>,
}

impl<'a> Tickets<'a> {
    /// The tickets of a board, from its state or its snapshot.
    pub fn new(tickets: impl IntoIterator<Item = &'a BoardTicket>) -> Self {
        let all: Vec<&BoardTicket> = tickets.into_iter().collect();
        let by_id = all.iter().map(|t| (t.id.as_str(), *t)).collect();
        let mut copies: HashMap<&str, Vec<&BoardTicket>> = HashMap::new();
        for t in &all {
            if let Some(original) = t.copied_from.as_deref() {
                copies.entry(original).or_default().push(t);
            }
        }
        Self {
            all,
            by_id,
            copies,
            merged: HashSet::new(),
        }
    }

    /// LAND-011: the same, knowing these pull requests (by URL) are merged.
    pub fn knowing_merged(mut self, urls: impl IntoIterator<Item = String>) -> Self {
        self.merged.extend(urls);
        self
    }

    pub fn get(&self, id: &str) -> Option<&'a BoardTicket> {
        self.by_id.get(id).copied()
    }

    /// Every ticket, in the order given.
    pub fn all(&self) -> &[&'a BoardTicket] {
        &self.all
    }

    /// A rail's tickets, in its order (RAIL-041).
    pub fn on_rail(&self, rail_id: &str) -> Vec<&'a BoardTicket> {
        let mut on: Vec<&BoardTicket> = self.all.iter().copied().filter(|t| t.rail == rail_id).collect();
        on.sort_by(|a, b| rail_order(a, b));
        on
    }

    /// A ticket and its copies, and theirs (RAIL-104).
    fn family(&self, id: &'a str) -> Vec<&'a BoardTicket> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut next = vec![id];
        while let Some(id) = next.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(t) = self.get(id) {
                out.push(t);
            }
            for copy in self.copies.get(id).into_iter().flatten() {
                next.push(copy.id.as_str());
            }
        }
        out
    }
}

/// RAIL-041, RAIL-052: a rail's order: when each came onto it, then number.
pub fn rail_order(a: &BoardTicket, b: &BoardTicket) -> Ordering {
    a.since.total_cmp(&b.since).then(a.number.cmp(&b.number))
}

/// RAIL-050: whether the ticket `need` no longer holds up a ticket on
/// `rail_id`: it, or a copy of it, has been done on that rail; or it and
/// all its copies are done, or on no rail, loose on the board (TICKET-033)
/// or held in a view (TICKET-053), wherever they are; or it's no longer on
/// the board.
pub fn need_met(tickets: &Tickets<'_>, need: &str, rail_id: &str) -> bool {
    let Some(need) = tickets.get(need) else {
        return true;
    };
    let family = tickets.family(need.id.as_str());
    family.iter().any(|t| t.passed.iter().any(|r| r == rail_id)) || family.iter().all(|t| t.is_done() || !t.on_rail())
}

/// The ticket's needs that still hold it up on its rail, in its order. A
/// need that's gone isn't one.
pub fn unmet_needs<'a>(tickets: &Tickets<'a>, ticket: &BoardTicket) -> Vec<&'a BoardTicket> {
    ticket
        .needs
        .iter()
        .filter(|n| !need_met(tickets, n, &ticket.rail))
        .filter_map(|n| tickets.get(n))
        .collect()
}

/// RAIL-050, RAIL-046: whether all its needs are met on its rail.
pub fn needs_met(tickets: &Tickets<'_>, ticket: &BoardTicket) -> bool {
    ticket.needs.iter().all(|n| need_met(tickets, n, &ticket.rail))
}

/// 30 LAND-011: what a ticket on a rail that lands on main waits to see
/// merged: the pull requests of its needs that ended with pull requests
/// rather than landing, not known to be merged, each once. A need that (or
/// a copy of which) landed holds nothing up, and nor does one with none.
pub fn unmerged(tickets: &Tickets<'_>, ticket: &BoardTicket) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for need in ticket.needs.iter().filter_map(|n| tickets.get(n)) {
        let family = tickets.family(need.id.as_str());
        if family.iter().any(|t| t.results.landed.is_some()) {
            continue;
        }
        for url in family.iter().flat_map(|t| &t.results.prs) {
            if !tickets.merged.contains(url) && !out.contains(url) {
                out.push(url.clone());
            }
        }
    }
    out
}

/// RAIL-051: whether a ticket may start: waiting, its needs met, its rail
/// not paused, and, on a rail whose brain is on the board, looked at by
/// it (RAIL-123). 30 LAND-011: on a rail that lands on main, its needs'
/// pull requests are merged too, so it starts from a main that has them.
pub fn is_ready(tickets: &Tickets<'_>, ticket: &BoardTicket, rail: &BoardRail, brain_on_board: bool) -> bool {
    ticket.status == TicketStatus::Waiting
        && rail.paused.is_none()
        && (rail.mode != RailMode::Brain || !brain_on_board || ticket.looked)
        && needs_met(tickets, ticket)
        && (!rail.lands_on_main() || unmerged(tickets, ticket).is_empty())
}

/// RAIL-052, RAIL-062: whether a ticket is in the middle of a try: working,
/// or needing the user because its session waits for them mid-turn. One
/// that needs the user after failing isn't, and nor is one whose rail's
/// checks run: its try is over (28 CHECK-011).
fn mid_try(ticket: &BoardTicket) -> bool {
    match ticket.status {
        TicketStatus::Working => true,
        TicketStatus::NeedsYou => ticket.reason.as_deref() == Some(WAITING_FOR_YOU),
        TicketStatus::Waiting | TicketStatus::Done | TicketStatus::Checking => false,
    }
}

/// RAIL-052: whether a ticket takes one of its rail's places: in the middle
/// of a try. One on no rail, loose or in a view, never does: the rails
/// leave it and its session alone (TICKET-032, TICKET-053).
pub fn takes_a_place(ticket: &BoardTicket) -> bool {
    ticket.on_rail() && mid_try(ticket)
}

/// TICKET-036: whether a session is the one a loose ticket's ▶ started: on
/// the board, working for no rail, on that ticket. A rail's sessions keep
/// their `rail`, so one a ticket had there before it went loose isn't.
pub fn own_session(ticket: &BoardTicket, node: &BoardNode) -> bool {
    !node.archived && node.rail().is_none() && node.ticket().as_deref() == Some(ticket.id.as_str())
}

/// RAIL-062…RAIL-067, TICKET-037: whether a ticket's session is at work on
/// it, so how that session's turns end moves the ticket: on a rail, while
/// the ticket takes a place there; loose, while its ▶'s session is in the
/// middle of a try, or has been archived or taken off the board then (it
/// needs the user, as a rail's does). `node` finds a session on the board.
pub fn at_work<'a>(ticket: &BoardTicket, node: impl Fn(&str) -> Option<&'a BoardNode>) -> bool {
    if ticket.on_rail() {
        return takes_a_place(ticket);
    }
    mid_try(ticket)
        && ticket
            .latest_session()
            .is_some_and(|s| node(s).is_none_or(|n| n.archived || own_session(ticket, n)))
}

/// How many of a rail's places are taken.
pub fn places_taken(tickets: &Tickets<'_>, rail_id: &str) -> usize {
    tickets
        .on_rail(rail_id)
        .into_iter()
        .filter(|t| takes_a_place(t))
        .count()
}

/// RAIL-052…RAIL-054, RAIL-068, RAIL-069: the tickets to start on a rail
/// now, oldest first. A paused rail starts none. A rail with one session
/// starts one at a time whatever its pace; one with no session passes on
/// every ready ticket at once.
pub fn to_start<'a>(tickets: &Tickets<'a>, rail: &BoardRail, brain_on_board: bool) -> Vec<&'a BoardTicket> {
    if rail.paused.is_some() {
        return Vec::new();
    }
    let on = tickets.on_rail(&rail.id);
    let mut ready: Vec<&BoardTicket> = on
        .iter()
        .copied()
        .filter(|t| is_ready(tickets, t, rail, brain_on_board))
        .collect();
    // 30 LAND-033: one fixing CI on main forward goes ahead of the rest.
    ready.sort_by_key(|t| !t.fixing_forward());
    let ready = ready.into_iter();
    let taken = on.iter().filter(|t| takes_a_place(t)).count();
    let pace = match rail.processor {
        RailProcessor::None => return ready.collect(),
        RailProcessor::Session => 1,
        RailProcessor::Fresh => rail.pace.max(1) as usize,
    };
    ready.take(pace.saturating_sub(taken)).collect()
}

/// TICKET-024: refuses needs for `ticket_id` that would make a loop: one
/// that already waits, through its own needs, for the ticket. A ticket
/// can't need itself. Needs that aren't on the board are left to the
/// caller.
pub fn check_loops(tickets: &Tickets<'_>, ticket_id: &str, needs: &[String]) -> Result<(), String> {
    for need in needs {
        if need == ticket_id {
            return Err("A ticket can’t need itself".into());
        }
        if waits_for(tickets, need, ticket_id) {
            let name = |id: &str| tickets.get(id).map_or_else(|| id.to_owned(), |t| label(t.number));
            return Err(format!(
                "That would make a loop: {} already waits for {}",
                name(need),
                name(ticket_id)
            ));
        }
    }
    Ok(())
}

/// Whether `from` waits for `to`, through any chain of needs.
fn waits_for(tickets: &Tickets<'_>, from: &str, to: &str) -> bool {
    let mut seen = HashSet::new();
    let mut next = vec![from.to_owned()];
    while let Some(id) = next.pop() {
        if !seen.insert(id.clone()) {
            continue;
        }
        let Some(t) = tickets.get(&id) else {
            continue;
        };
        for need in &t.needs {
            if need == to {
                return true;
            }
            next.push(need.clone());
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rails::tests::{rail, ticket};
    use nodus_domain::RailPause;

    #[test]
    fn rail_050_a_need_is_met_once_done_on_the_same_rail() {
        let mut a = ticket("a", 1, "code");
        let b = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("b", 2, "code")
        };
        assert!(!need_met(&Tickets::new([&a, &b]), "a", "code"));
        a.status = TicketStatus::Done;
        a.passed = vec!["code".into()];
        assert!(need_met(&Tickets::new([&a, &b]), "a", "code"));
        assert!(needs_met(&Tickets::new([&a, &b]), &b));
    }

    #[test]
    fn rail_050_across_a_line_a_need_waits_for_each_rail() {
        // T-41 was done on Code and is in Review; T-42 in Release waits for it.
        let t41 = BoardTicket {
            passed: vec!["code".into()],
            status: TicketStatus::Working,
            ..ticket("t41", 41, "review")
        };
        let t42 = BoardTicket {
            needs: vec!["t41".into()],
            passed: vec!["code".into(), "review".into()],
            ..ticket("t42", 42, "release")
        };
        let all = Tickets::new([&t41, &t42]);
        assert!(need_met(&all, "t41", "code"));
        assert!(!need_met(&all, "t41", "review"));
        assert!(!needs_met(&all, &t42), "Release merges in the order Code built");
        let done = BoardTicket {
            passed: vec!["code".into(), "review".into(), "release".into()],
            status: TicketStatus::Done,
            rail: "release".into(),
            ..t41.clone()
        };
        assert!(needs_met(&Tickets::new([&done, &t42]), &t42));
    }

    #[test]
    fn rail_050_a_copy_done_on_the_rail_meets_the_need() {
        let original = BoardTicket {
            status: TicketStatus::Done,
            passed: vec!["code".into()],
            ..ticket("o", 1, "code")
        };
        let copy = BoardTicket {
            copied_from: Some("o".into()),
            passed: vec!["docs".into()],
            ..ticket("c", 2, "docs")
        };
        let waiting = BoardTicket {
            needs: vec!["o".into()],
            ..ticket("w", 3, "docs")
        };
        let all = Tickets::new([&original, &copy, &waiting]);
        assert!(need_met(&all, "o", "docs"), "its copy was done on Docs");
        assert!(!need_met(&all, "o", "release"));
    }

    #[test]
    fn rail_050_a_need_done_everywhere_or_gone_is_met() {
        let a = BoardTicket {
            status: TicketStatus::Done,
            passed: vec!["code".into()],
            ..ticket("a", 1, "code")
        };
        let copy = BoardTicket {
            copied_from: Some("a".into()),
            ..ticket("c", 2, "docs")
        };
        let all = Tickets::new([&a, &copy]);
        assert!(!need_met(&all, "a", "release"), "its copy isn't done yet");
        let copy = BoardTicket {
            status: TicketStatus::Done,
            ..copy
        };
        assert!(need_met(&Tickets::new([&a, &copy]), "a", "release"));
        assert!(need_met(&Tickets::new([&a]), "gone", "code"));
    }

    #[test]
    fn ticket_033_a_loose_ticket_holds_nothing_up_on_the_rails() {
        let a = ticket("a", 1, "code");
        let b = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("b", 2, "code")
        };
        assert!(!needs_met(&Tickets::new([&a, &b]), &b));
        // Off its rail, it no longer holds `b` up; `b` keeps the need.
        let loose = BoardTicket {
            rail: String::new(),
            x: Some(0.0),
            y: Some(0.0),
            ..a.clone()
        };
        let all = Tickets::new([&loose, &b]);
        assert!(needs_met(&all, &b) && b.needs == ["a"]);
        assert!(unmet_needs(&all, &b).is_empty());
        // A copy of it still on a rail, not done, still does.
        let copy = BoardTicket {
            copied_from: Some("a".into()),
            ..ticket("c", 3, "docs")
        };
        assert!(!need_met(&Tickets::new([&loose, &copy, &b]), "a", "code"));
        // Back on a rail, it holds `b` up again.
        assert!(!needs_met(&Tickets::new([&a, &b]), &b));
    }

    #[test]
    fn ticket_032_a_loose_ticket_takes_no_place_on_the_rails() {
        let stuck = BoardTicket {
            status: TicketStatus::NeedsYou,
            reason: Some(WAITING_FOR_YOU.into()),
            ..ticket("a", 1, "code")
        };
        assert!(takes_a_place(&stuck));
        let loose = BoardTicket {
            rail: String::new(),
            ..stuck
        };
        assert!(!takes_a_place(&loose));
        let all = [loose.clone()];
        let tickets = Tickets::new(&all);
        assert!(tickets.on_rail("code").is_empty() && to_start(&tickets, &rail("code"), false).is_empty());
    }

    #[test]
    fn ticket_037_a_loose_ticket_is_at_work_only_in_its_own_session() {
        let node = |id: &str, more: serde_json::Value| -> BoardNode {
            let mut n = serde_json::json!({ "sessionId": id, "x": 0, "y": 0, "archived": false, "createdAt": 0 });
            n.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value(n).unwrap()
        };
        let working = BoardTicket {
            rail: String::new(),
            x: Some(0.0),
            y: Some(0.0),
            status: TicketStatus::Working,
            sessions: vec!["s".into()],
            ..ticket("a", 1, "")
        };
        // Its ▶'s session: on the board, on no rail, on it.
        let own = node("s", serde_json::json!({ "ticket": "a" }));
        assert!(own_session(&working, &own));
        assert!(at_work(&working, |_| Some(&own)));
        // Waiting for the user mid-turn, too; not once its try failed.
        let waits = BoardTicket {
            status: TicketStatus::NeedsYou,
            reason: Some(WAITING_FOR_YOU.into()),
            ..working.clone()
        };
        assert!(at_work(&waits, |_| Some(&own)));
        let failed = BoardTicket {
            reason: Some("Ended its turn without saying it’s done".into()),
            ..waits.clone()
        };
        assert!(!at_work(&failed, |_| Some(&own)));
        // A session it had on a rail before it went loose is left alone.
        let rails = node("s", serde_json::json!({ "rail": "code", "ticket": "a" }));
        assert!(!own_session(&waits, &rails) && !at_work(&waits, |_| Some(&rails)));
        // One archived or gone while it works: the ticket hears of it.
        let archived = node("s", serde_json::json!({ "archived": true }));
        assert!(at_work(&working, |_| Some(&archived)));
        assert!(at_work(&working, |_| None));
        // Its turn ended: not at work, whatever its session does next.
        let done = BoardTicket {
            status: TicketStatus::Done,
            ..working.clone()
        };
        assert!(!at_work(&done, |_| Some(&own)));
        // On a rail, it's its place that says.
        let on = BoardTicket {
            status: TicketStatus::Working,
            sessions: vec!["s".into()],
            ..ticket("b", 2, "code")
        };
        assert!(at_work(&on, |_| None) && takes_a_place(&on));
    }

    #[test]
    fn rail_052_ready_tickets_start_oldest_first_within_the_pace() {
        let rail = rail("code");
        let mut t1 = ticket("t1", 1, "code");
        t1.since = 30.0;
        let mut t2 = ticket("t2", 2, "code");
        t2.since = 10.0;
        let mut t3 = ticket("t3", 3, "code");
        t3.since = 10.0;
        let t4 = ticket("t4", 4, "code");
        let all = Tickets::new([&t1, &t2, &t3, &t4]);
        let ids = |v: Vec<&BoardTicket>| v.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(
            ids(to_start(&all, &rail, false)),
            ["t2", "t3"],
            "pace 2, since then number"
        );
        // A working ticket and one waiting for the user mid-turn take places;
        // one that failed doesn't.
        t2.status = TicketStatus::Working;
        t3.status = TicketStatus::NeedsYou;
        t3.reason = Some(WAITING_FOR_YOU.into());
        assert!(to_start(&Tickets::new([&t1, &t2, &t3, &t4]), &rail, false).is_empty());
        t3.reason = Some("Ended its turn without saying it’s done".into());
        assert_eq!(ids(to_start(&Tickets::new([&t1, &t2, &t3, &t4]), &rail, false)), ["t1"]);
        // RAIL-054: a paused rail starts nothing.
        let paused = BoardRail {
            paused: Some(RailPause {
                why: nodus_domain::PauseWhy::You,
                until: None,
            }),
            ..rail.clone()
        };
        assert!(to_start(&Tickets::new([&t1, &t4]), &paused, false).is_empty());
        // RAIL-068, RAIL-069
        let one = BoardRail {
            processor: RailProcessor::Session,
            pace: 8,
            ..rail.clone()
        };
        assert_eq!(ids(to_start(&Tickets::new([&t1, &t4]), &one, false)), ["t1"]);
        let none = BoardRail {
            processor: RailProcessor::None,
            pace: 1,
            ..rail
        };
        assert_eq!(ids(to_start(&Tickets::new([&t1, &t4]), &none, false)), ["t1", "t4"]);
    }

    #[test]
    fn rail_051_a_ticket_waits_for_its_needs_and_for_the_brain() {
        let rail = BoardRail {
            mode: RailMode::Brain,
            ..rail("code")
        };
        let a = ticket("a", 1, "code");
        let mut b = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("b", 2, "code")
        };
        let all = Tickets::new([&a, &b]);
        assert!(!is_ready(&all, &b, &rail, false), "a isn't done");
        assert!(is_ready(&all, &a, &rail, false), "its brain isn't on the board");
        assert!(!is_ready(&all, &a, &rail, true), "the brain hasn't looked");
        b.needs.clear();
        b.looked = true;
        assert!(is_ready(&Tickets::new([&a, &b]), &b, &rail, true));
    }

    #[test]
    fn land_011_a_ticket_on_a_landing_rail_waits_for_its_needs_pull_requests_to_merge() {
        let landing = BoardRail {
            lands: Some(nodus_domain::Lands::Main),
            ..rail("build")
        };
        let pr = "https://github.com/a/b/pull/212";
        // Its need was done on a pull-request rail, whose pull request isn't merged.
        let mut need = ticket("a", 1, "review");
        need.status = TicketStatus::Done;
        need.results.prs = vec![pr.into()];
        let t = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("t", 2, "build")
        };
        let all = Tickets::new([&need, &t]);
        assert_eq!(unmerged(&all, &t), [pr]);
        assert!(!is_ready(&all, &t, &landing, false));
        // A pull-request rail starts it as before.
        assert!(is_ready(&all, &t, &rail("build"), false));
        // Merged, it's ready.
        let all = Tickets::new([&need, &t]).knowing_merged([pr.to_owned()]);
        assert!(unmerged(&all, &t).is_empty() && is_ready(&all, &t, &landing, false));
        // A need that landed holds nothing up, whatever pull requests it had.
        need.results.landed = Some(nodus_domain::Landed {
            commit: "c".into(),
            branch: "main".into(),
            commits: vec!["c".into()],
            at: 1.0,
        });
        assert!(is_ready(&Tickets::new([&need, &t]), &t, &landing, false));
        // So does one with none.
        need.results = Default::default();
        assert!(is_ready(&Tickets::new([&need, &t]), &t, &landing, false));
    }

    #[test]
    fn ticket_024_refuses_a_loop() {
        let a = BoardTicket {
            needs: vec!["b".into()],
            ..ticket("a", 41, "code")
        };
        let b = BoardTicket {
            needs: vec!["c".into()],
            ..ticket("b", 42, "code")
        };
        let c = ticket("c", 43, "code");
        let all = Tickets::new([&a, &b, &c]);
        assert_eq!(
            check_loops(&all, "c", &["a".into()]),
            Err("That would make a loop: T-41 already waits for T-43".into())
        );
        assert_eq!(
            check_loops(&all, "c", &["c".into()]),
            Err("A ticket can’t need itself".into())
        );
        assert_eq!(check_loops(&all, "a", &["c".into(), "gone".into()]), Ok(()));
    }
}
