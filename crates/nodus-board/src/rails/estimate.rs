//! A rail's time to finish (RAIL-055): how long its tickets that aren't
//! done will take. A ticket's work is taken to take as long as tickets'
//! did there lately (or, with none yet, on the board's other rails), laid
//! over the rail's pace and its needs, less what working tickets have run.

use std::collections::{HashMap, HashSet};

use nodus_domain::{BoardRail, BoardTicket, PauseWhy, RailProcessor, TicketStatus};

use super::order::{Tickets, need_met};

/// How many of the latest work times the typical one is taken from.
pub const RECENT: usize = 10;

/// RAIL-055: what a rail's tickets that aren't done have left.
#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    /// How long until the tickets it counts are done (ms); None with no
    /// work time on the board to go by.
    pub left: Option<f64>,
    /// How long a ticket's work is taken to take (ms): the median of the
    /// last 10 done on this rail, else on the board's other rails.
    pub typical: Option<f64>,
    /// `typical` is from the board's other rails: this one has none yet.
    pub from_other_rails: bool,
    /// How many work times `typical` is taken from (up to `RECENT`).
    pub based_on: usize,
    /// The tickets it counts, by id, in the rail's order.
    pub counted: Vec<String>,
    /// The tickets it leaves out, by id, in the rail's order: they need the
    /// user (a failed try, or their session waiting for them)…
    pub needs_you: Vec<String>,
    /// …they're working on a rail paused at the usage limit (RAIL-090)…
    pub at_limit: Vec<String>,
    /// …or they wait here for one of those.
    pub held: Vec<String>,
}

/// The median of some times; None for none.
fn median(mut times: Vec<f64>) -> Option<f64> {
    if times.is_empty() {
        return None;
    }
    times.sort_by(f64::total_cmp);
    let mid = times.len() / 2;
    Some(if times.len().is_multiple_of(2) {
        f64::midpoint(times[mid - 1], times[mid])
    } else {
        times[mid]
    })
}

/// The median of the last `RECENT` work times on the rails `on` picks, and
/// how many it's taken from.
fn typical(tickets: &Tickets<'_>, on: impl Fn(&str) -> bool) -> Option<(f64, usize)> {
    let mut took: Vec<(f64, f64)> = tickets
        .all()
        .iter()
        .flat_map(|t| &t.work.took)
        .filter(|w| on(&w.rail))
        .map(|w| (w.at, w.ms.max(0.0)))
        .collect();
    took.sort_by(|a, b| b.0.total_cmp(&a.0));
    let based_on = took.len().min(RECENT);
    median(took.into_iter().take(RECENT).map(|(_, ms)| ms).collect()).map(|ms| (ms, based_on))
}

/// The tickets on the rail a ticket still waits for there.
fn needs_here<'a>(tickets: &Tickets<'a>, ticket: &'a BoardTicket) -> impl Iterator<Item = &'a str> {
    ticket
        .needs
        .iter()
        .filter(|n| {
            tickets
                .get(n)
                .is_some_and(|need| need.rail == ticket.rail && !need.is_done())
        })
        .filter(|n| !need_met(tickets, n, &ticket.rail))
        .map(String::as_str)
}

/// RAIL-055: how long a rail's tickets that aren't done will take, at `now`.
pub fn time_left(tickets: &Tickets<'_>, rail: &BoardRail, now: f64) -> Estimate {
    let at_limit = rail.paused.as_ref().is_some_and(|p| p.why == PauseWhy::Limit);
    let on: Vec<&BoardTicket> = tickets.on_rail(&rail.id).into_iter().filter(|t| !t.is_done()).collect();
    let mut out: HashSet<&str> = HashSet::new();
    let mut estimate = Estimate {
        left: None,
        typical: None,
        from_other_rails: false,
        based_on: 0,
        counted: Vec::new(),
        needs_you: Vec::new(),
        at_limit: Vec::new(),
        held: Vec::new(),
    };
    for t in &on {
        if t.status == TicketStatus::NeedsYou {
            estimate.needs_you.push(t.id.clone());
        } else if at_limit && t.status == TicketStatus::Working {
            estimate.at_limit.push(t.id.clone());
        } else {
            continue;
        }
        out.insert(&t.id);
    }
    // Held, through any chain of needs here.
    let mut held: HashSet<&str> = HashSet::new();
    loop {
        let more: Vec<&str> = on
            .iter()
            .filter(|t| !out.contains(t.id.as_str()))
            .filter(|t| needs_here(tickets, t).any(|n| out.contains(n)))
            .map(|t| t.id.as_str())
            .collect();
        if more.is_empty() {
            break;
        }
        out.extend(&more);
        held.extend(more);
    }
    estimate.held = on
        .iter()
        .filter(|t| held.contains(t.id.as_str()))
        .map(|t| t.id.clone())
        .collect();
    let counted: Vec<&BoardTicket> = on.into_iter().filter(|t| !out.contains(t.id.as_str())).collect();
    estimate.counted = counted.iter().map(|t| t.id.clone()).collect();

    let mut from = typical(tickets, |r| r == rail.id);
    if from.is_none() {
        from = typical(tickets, |r| r != rail.id);
        estimate.from_other_rails = from.is_some();
    }
    if let Some((ms, n)) = from {
        estimate.typical = Some(ms);
        estimate.based_on = n;
    }
    // RAIL-068: a rail's one session takes its tickets one at a time.
    let pace = match rail.processor {
        RailProcessor::Session => 1,
        _ => rail.pace.max(1) as usize,
    };
    estimate.left = match rail.processor {
        // RAIL-069: tickets pass through a rail with no session at once.
        RailProcessor::None => Some(0.0),
        _ => estimate
            .typical
            .map(|typical| lay_out(tickets, &counted, pace, typical, now)),
    };
    estimate
}

/// When the last of `counted` (a rail's tickets, in its order) is done, from
/// now: working ones go on, each with what's left of `typical`; waiting ones
/// start oldest first once what they need here is done, while fewer than
/// `pace` run (RAIL-052).
fn lay_out(tickets: &Tickets<'_>, counted: &[&BoardTicket], pace: usize, typical: f64, now: f64) -> f64 {
    let mut ends: HashMap<&str, f64> = HashMap::new();
    let mut running: Vec<f64> = Vec::new();
    let mut queue: Vec<&BoardTicket> = Vec::new();
    for t in counted {
        if t.status == TicketStatus::Working {
            let end = (typical - t.work.so_far(now)).max(0.0);
            ends.insert(&t.id, end);
            running.push(end);
        } else {
            queue.push(t);
        }
    }
    let mut clock = 0.0;
    while !queue.is_empty() {
        running.retain(|end| *end > clock);
        let mut i = 0;
        while i < queue.len() && running.len() < pace {
            let ready = needs_here(tickets, queue[i]).all(|n| ends.get(n).is_some_and(|end| *end <= clock));
            if ready {
                let t = queue.remove(i);
                ends.insert(&t.id, clock + typical);
                running.push(clock + typical);
            } else {
                i += 1;
            }
        }
        if queue.is_empty() {
            break;
        }
        match running.iter().copied().min_by(f64::total_cmp) {
            Some(next) => clock = next,
            // What it waits for can't be done here first: it goes next.
            None => {
                let t = queue.remove(0);
                ends.insert(&t.id, clock + typical);
                running.push(clock + typical);
            }
        }
    }
    ends.into_values().fold(0.0, f64::max)
}

/// RAIL-025: the footer's part for the time left, ` · about 1h 20m left`;
/// None with no estimate or nothing left.
pub fn footer_part(estimate: &Estimate) -> Option<String> {
    let left = estimate.left.filter(|ms| *ms > 0.0 && !estimate.counted.is_empty())?;
    Some(format!(" · about {} left", roughly(left)))
}

/// RAIL-025: a time said roughly: to the minute under 10 (`5 min`), to 5
/// under an hour (`40 min`), to 10 under 3 hours (`1h 20m`), to the hour
/// under 2 days (`3h`), else in days (`3 days`).
pub fn roughly(ms: f64) -> String {
    let min = ms / 60_000.0;
    let to = |step: f64| ((min / step).round() * step) as u64;
    if min < 9.5 {
        format!("{} min", to(1.0).max(1))
    } else if min < 57.5 {
        format!("{} min", to(5.0))
    } else if min < 175.0 {
        match to(10.0) {
            m if m % 60 == 0 => format!("{}h", m / 60),
            m => format!("{}h {}m", m / 60, m % 60),
        }
    } else if min < 47.5 * 60.0 {
        format!("{}h", to(60.0) / 60)
    } else {
        format!("{} days", to(24.0 * 60.0) / (24 * 60))
    }
}

/// RAIL-025: the time left's tooltip: what it's based on, and the tickets
/// that need the user it leaves out (and those waiting for them). Said
/// only while the rail isn't paused, so none are stopped at the limit.
pub fn footer_tooltip(estimate: &Estimate) -> String {
    let n = estimate.based_on;
    let tickets = if n == 1 {
        "the last ticket".to_owned()
    } else {
        format!("the last {n} tickets")
    };
    let where_ = if estimate.from_other_rails {
        "on this board"
    } else {
        "here"
    };
    let mut out = format!("Based on {tickets} {where_}");
    let (need, held) = (estimate.needs_you.len(), estimate.held.len());
    if need > 0 {
        let verb = if need == 1 { "needs" } else { "need" };
        out.push_str(&format!("\nLeaves out {need} that {verb} you"));
        if held > 0 {
            let them = if need == 1 { "it" } else { "them" };
            out.push_str(&format!(" and {held} waiting for {them}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use nodus_domain::{RailPause, WorkTime};

    use super::*;
    use crate::rails::order::WAITING_FOR_YOU;
    use crate::rails::tests::{rail, ticket};

    const MIN: f64 = 60_000.0;
    const NOW: f64 = 1_000.0 * MIN;

    /// A ticket done on `rail` whose work there took `minutes`, done at `at`.
    fn done(id: &str, number: u32, rail: &str, minutes: f64, at: f64) -> BoardTicket {
        let mut t = ticket(id, number, rail);
        t.status = TicketStatus::Done;
        t.passed = vec![rail.into()];
        t.work.took.push(WorkTime {
            rail: rail.into(),
            ms: minutes * MIN,
            at,
        });
        t
    }

    fn needing(id: &str, number: u32, needs: &[&str]) -> BoardTicket {
        BoardTicket {
            needs: needs.iter().map(|n| (*n).to_owned()).collect(),
            ..ticket(id, number, "code")
        }
    }

    /// History on Code: tickets that took 60 minutes each.
    fn history() -> Vec<BoardTicket> {
        (0..3)
            .map(|n| done(&format!("h{n}"), 90 + n, "code", 60.0, f64::from(n)))
            .collect()
    }

    fn estimate(rail: &BoardRail, tickets: &[BoardTicket]) -> Estimate {
        time_left(&Tickets::new(tickets), rail, NOW)
    }

    fn minutes(e: &Estimate) -> Option<f64> {
        e.left.map(|ms| ms / MIN)
    }

    #[test]
    fn rail_055_no_history_gives_no_estimate() {
        let e = estimate(&rail("code"), &[ticket("a", 1, "code"), ticket("b", 2, "code")]);
        assert_eq!((e.left, e.typical), (None, None));
        assert_eq!(e.counted, ["a", "b"]);
        // Tickets done with no work (Mark done before they started) aren't history.
        let mut marked = ticket("m", 3, "code");
        marked.status = TicketStatus::Done;
        assert_eq!(estimate(&rail("code"), &[ticket("a", 1, "code"), marked]).left, None);
    }

    #[test]
    fn rail_055_a_chain_runs_one_after_another_whatever_the_pace() {
        let mut all = history();
        all.extend([ticket("a", 1, "code"), needing("b", 2, &["a"]), needing("c", 3, &["b"])]);
        let e = estimate(&rail("code"), &all);
        assert_eq!(e.typical, Some(60.0 * MIN));
        assert_eq!(minutes(&e), Some(180.0));
    }

    #[test]
    fn rail_055_independent_tickets_run_in_rounds_of_the_pace() {
        let mut all = history();
        all.extend((1..=4).map(|n| ticket(&format!("t{n}"), n, "code")));
        let code = rail("code");
        assert_eq!(code.pace, 2);
        assert_eq!(minutes(&estimate(&code, &all)), Some(120.0));
        // A fifth makes a third round; a rail's one session takes them in turn.
        all.push(ticket("t5", 5, "code"));
        assert_eq!(minutes(&estimate(&code, &all)), Some(180.0));
        let one = BoardRail {
            processor: RailProcessor::Session,
            ..code.clone()
        };
        assert_eq!(minutes(&estimate(&one, &all)), Some(300.0));
        // RAIL-069: none passes them through at once.
        let none = BoardRail {
            processor: RailProcessor::None,
            ..code
        };
        assert_eq!(minutes(&estimate(&none, &all)), Some(0.0));
    }

    #[test]
    fn rail_055_a_working_tickets_time_so_far_is_taken_off() {
        let mut all = history();
        let mut working = ticket("w", 1, "code");
        working.status = TicketStatus::Working;
        // 10 minutes on a first stretch, then 15 since it went on.
        working.work.worked = 10.0 * MIN;
        working.work.started_at = Some(NOW - 15.0 * MIN);
        all.extend([working.clone(), needing("next", 2, &["w"])]);
        // 35 minutes left of it, then an hour for the one that needs it.
        assert_eq!(minutes(&estimate(&rail("code"), &all)), Some(95.0));
        // One past the typical time is taken to end now.
        working.work.started_at = Some(NOW - 90.0 * MIN);
        all[3] = working;
        assert_eq!(minutes(&estimate(&rail("code"), &all)), Some(60.0));
    }

    #[test]
    fn rail_055_tickets_that_need_you_are_left_out_and_said() {
        let mut all = history();
        let mut failed = ticket("f", 1, "code");
        failed.status = TicketStatus::NeedsYou;
        failed.reason = Some("Checks failed: tests pass".into());
        let mut asking = ticket("q", 2, "code");
        asking.status = TicketStatus::NeedsYou;
        asking.reason = Some(WAITING_FOR_YOU.into());
        all.extend([
            failed,
            asking,
            needing("after", 3, &["f"]),
            needing("after2", 4, &["after"]),
            ticket("free", 5, "code"),
        ]);
        let e = estimate(&rail("code"), &all);
        assert_eq!(e.needs_you, ["f", "q"]);
        assert_eq!(e.held, ["after", "after2"]);
        assert_eq!(e.counted, ["free"]);
        assert!(e.at_limit.is_empty());
        assert_eq!(minutes(&e), Some(60.0));
    }

    #[test]
    fn rail_055_tickets_stopped_at_the_usage_limit_are_left_out_and_said() {
        let mut all = history();
        let mut working = ticket("w", 1, "code");
        working.status = TicketStatus::Working;
        working.work.started_at = Some(NOW - 5.0 * MIN);
        all.extend([working, ticket("next", 2, "code")]);
        let limited = BoardRail {
            paused: Some(RailPause {
                why: PauseWhy::Limit,
                until: Some(NOW + 60.0 * MIN),
            }),
            ..rail("code")
        };
        let e = estimate(&limited, &all);
        assert_eq!(e.at_limit, ["w"]);
        assert_eq!(e.counted, ["next"]);
        assert_eq!(minutes(&e), Some(60.0));
    }

    #[test]
    fn rail_055_the_typical_time_is_the_median_of_the_last_ten_here_else_elsewhere() {
        let mut all: Vec<BoardTicket> = Vec::new();
        // Twelve on Code: two old slow ones, then ten of 10…100 minutes.
        all.push(done("old1", 1, "code", 999.0, 1.0));
        all.push(done("old2", 2, "code", 999.0, 2.0));
        for n in 1..=10 {
            all.push(done(
                &format!("c{n}"),
                2 + n,
                "code",
                f64::from(n) * 10.0,
                10.0 + f64::from(n),
            ));
        }
        all.push(ticket("t", 20, "code"));
        let e = estimate(&rail("code"), &all);
        assert_eq!((e.typical, e.from_other_rails), (Some(55.0 * MIN), false));
        // A ticket done on Code that moved on to Review still counts for
        // Code, and the oldest of the ten (10 minutes) drops out.
        let mut moved = done("m", 21, "code", 200.0, 100.0);
        moved.rail = "review".into();
        moved.status = TicketStatus::Waiting;
        all.push(moved);
        assert_eq!(estimate(&rail("code"), &all).typical, Some(65.0 * MIN));
        // Review has none of its own: it goes by the board's other rails.
        let review = estimate(&rail("review"), &all);
        assert_eq!((review.typical, review.from_other_rails), (Some(65.0 * MIN), true));
        assert_eq!(review.counted, ["m"]);
        assert_eq!((review.based_on, estimate(&rail("code"), &all).based_on), (10, 10));
    }

    #[test]
    fn rail_025_the_time_left_is_said_roughly() {
        let said = |minutes: f64| roughly(minutes * MIN);
        assert_eq!(said(0.2), "1 min");
        assert_eq!(said(4.6), "5 min");
        assert_eq!(said(9.4), "9 min");
        assert_eq!(said(9.6), "10 min");
        assert_eq!(said(38.0), "40 min");
        assert_eq!(said(57.0), "55 min");
        assert_eq!(said(58.0), "1h");
        assert_eq!(said(78.0), "1h 20m");
        assert_eq!(said(150.0), "2h 30m");
        assert_eq!(said(174.0), "2h 50m");
        assert_eq!(said(176.0), "3h");
        assert_eq!(said(200.0), "3h");
        assert_eq!(said(47.0 * 60.0), "47h");
        assert_eq!(said(48.0 * 60.0), "2 days");
        assert_eq!(said(80.0 * 60.0), "3 days");
    }

    #[test]
    fn rail_025_the_footer_says_the_time_left_and_what_its_based_on() {
        let mut all = history();
        all.extend([ticket("a", 1, "code"), needing("b", 2, &["a"])]);
        let e = estimate(&rail("code"), &all);
        assert_eq!(footer_part(&e).as_deref(), Some(" · about 2h left"));
        assert_eq!(footer_tooltip(&e), "Based on the last 3 tickets here");
        // No history: nothing new.
        let fresh = estimate(&rail("code"), &[ticket("a", 1, "code")]);
        assert_eq!(footer_part(&fresh), None);
        // Nothing left: nothing new; a `none` rail has nothing left.
        assert_eq!(footer_part(&estimate(&rail("code"), &history())), None);
        let none = BoardRail {
            processor: RailProcessor::None,
            ..rail("code")
        };
        assert_eq!(footer_part(&estimate(&none, &all)), None);
        // From the board's other rails, from one ticket.
        let mut other = vec![done("h", 9, "code", 30.0, 1.0), ticket("r", 1, "review")];
        let e = estimate(&rail("review"), &other);
        assert_eq!(footer_part(&e).as_deref(), Some(" · about 30 min left"));
        assert_eq!(footer_tooltip(&e), "Based on the last ticket on this board");
        // Those that need you, and those waiting for them, are said.
        let mut failed = ticket("f", 2, "review");
        failed.status = TicketStatus::NeedsYou;
        other.extend([failed.clone(), needing("after", 3, &["f"])]);
        other[3].rail = "review".into();
        let e = estimate(&rail("review"), &other);
        assert_eq!(
            footer_tooltip(&e),
            "Based on the last ticket on this board\nLeaves out 1 that needs you and 1 waiting for it"
        );
        failed.id = "f2".into();
        other.push(failed);
        assert_eq!(
            footer_tooltip(&estimate(&rail("review"), &other)),
            "Based on the last ticket on this board\nLeaves out 2 that need you and 1 waiting for them"
        );
    }
}
