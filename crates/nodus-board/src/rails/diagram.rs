//! A rail's tickets drawn as a small dependency diagram (RAIL-040…RAIL-048):
//! each a row below what it needs, groups joined by arrows in the leftmost
//! columns, loners filling the free places, and the places of tickets that
//! moved on kept where they were, then the chips of tickets Claude is
//! preparing for it (TICKET-066). Positions are in board units from the
//! rail's top-left corner.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use nodus_domain::{BoardRail, BoardTicket, Rect};

use super::order::Tickets;
use crate::geometry::Point;

/// RAIL-022: the header's height; the diagram starts 8 below it.
pub const HEADER_H: f64 = 56.0;
pub const DIAGRAM_TOP: f64 = HEADER_H + 8.0;
/// RAIL-043: a ticket's chip, and the room between them: wide between rows,
/// where the arrows run across.
pub const CHIP_W: f64 = 124.0;
pub const CHIP_H: f64 = 44.0;
pub const COL_GAP: f64 = 16.0;
pub const ROW_GAP: f64 = 40.0;
pub const ROW_STEP: f64 = CHIP_H + ROW_GAP;
/// RAIL-047: arrows running side by side across a row's gap are this far
/// apart, kept this far from the chips over and under it (room for a bend
/// and an arrowhead); those down a column's gap are this far apart, and
/// this far from the chips beside it.
pub const TRACK: f64 = 8.0;
const TRACK_MARGIN: f64 = 12.0;
pub const LANE: f64 = 6.0;
const LANE_MARGIN: f64 = 3.0;
/// RAIL-047: an arrow that comes in from the side ends this far from the
/// middle of the ticket's top, on that side, clear of the straight one.
pub const ARRIVE: f64 = 12.0;
/// RAIL-048: a place is the ID pill the chip folds down to (RAIL-110), in
/// the middle of its slot.
pub const PLACE_W: f64 = 40.0;
pub const PLACE_H: f64 = 20.0;
/// RAIL-022, RAIL-043: how far in from the lane's left the header and the
/// first column are.
pub const INSET: f64 = 14.0;
/// How far in from the lane's right the last column may come: less than
/// the left's, so the default rail (286 wide) holds two columns (RAIL-042).
pub const RIGHT_INSET_MIN: f64 = 8.0;
/// RAIL-043: the footer is this far under the last row.
pub const FOOTER_GAP: f64 = 16.0;
/// RAIL-025: the footer's height, from its progress bar's top to the
/// lane's bottom.
pub const FOOTER_H: f64 = 36.0;
/// RAIL-029: a rail's height without rows; each row adds a step, keeping
/// the footer 16 under the last row.
pub const BASE_H: f64 = DIAGRAM_TOP + CHIP_H + FOOTER_GAP + FOOTER_H - ROW_STEP;

/// RAIL-047: a need's arrow: its width, its filled head, and its bends'
/// radius, as the Mac and the phone draw it (27 MOB-209).
pub const ARROW_W: f64 = 1.25;
pub const ARROW_HEAD: f64 = 6.0;
pub const ARROW_BEND: f64 = 6.0;

/// RAIL-047: the line a need's arrow runs along, in the rail's units: its
/// route through the gaps between the chips ([`Arrow::corners`]), its bends
/// rounded.
pub fn arrow_line(corners: &[Point]) -> Vec<Point> {
    crate::routes::rounded(corners, ARROW_BEND)
}

/// RAIL-042: how many columns of chips fit across a rail `w` wide.
pub fn columns(w: f64) -> usize {
    let n = ((w - INSET - RIGHT_INSET_MIN + COL_GAP) / (CHIP_W + COL_GAP)).floor();
    if n.is_finite() && n >= 1.0 { n as usize } else { 1 }
}

/// Where a chip is drawn in a rail's diagram.
#[derive(Debug, Clone, PartialEq)]
pub struct Slot {
    pub id: String,
    /// RAIL-048: for the place of a ticket that moved on, the rail it went
    /// to from here.
    pub moved_to: Option<String>,
    pub row: usize,
    pub col: usize,
    pub rect: Rect,
}

impl Slot {
    /// What's drawn in the slot: the chip, or a place's pill in the middle
    /// of it (RAIL-048).
    pub fn drawn(&self) -> Rect {
        if self.moved_to.is_none() {
            return self.rect;
        }
        Rect {
            x: self.rect.x + (self.rect.w - PLACE_W) / 2.0,
            y: self.rect.y + (self.rect.h - PLACE_H) / 2.0,
            w: PLACE_W,
            h: PLACE_H,
        }
    }
}

/// RAIL-047: an arrow from a need's chip to the ticket that waits for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrow {
    /// The need.
    pub from: String,
    /// The ticket that waits for it.
    pub to: String,
    /// The rail's brain set it (RAIL-128).
    pub brain: bool,
    /// The middle of the bottom of the need's chip (or place), and the top
    /// of the ticket's: its middle, or beside it on the side the arrow
    /// comes in from.
    pub start: Point,
    pub end: Point,
    /// Where it runs, from `start` to `end`, through the gaps between the
    /// chips (RAIL-047): its corners, which the window rounds.
    pub corners: Vec<Point>,
}

/// A rail's diagram.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layout {
    pub cols: usize,
    /// Every row, the preparing chips' too.
    pub rows: usize,
    /// The tickets and places, in the rail's order.
    pub slots: Vec<Slot>,
    pub arrows: Vec<Arrow>,
    /// TICKET-066: where the tickets Claude is preparing will land, in the
    /// order they were sent: after the rail's tickets, as a new ticket goes
    /// (TICKET-017).
    pub preparing: Vec<Rect>,
}

impl Layout {
    pub fn slot(&self, id: &str) -> Option<&Slot> {
        self.slots.iter().find(|s| s.id == id)
    }
}

fn row_y(row: usize) -> f64 {
    DIAGRAM_TOP + row as f64 * ROW_STEP
}

fn col_x(col: usize) -> f64 {
    INSET + col as f64 * (CHIP_W + COL_GAP)
}

/// RAIL-048: the tickets that moved on from this rail whose places it still
/// draws: done on it, on another rail now, and not cleared (RAIL-033).
pub fn places<'a>(rail: &BoardRail, tickets: &Tickets<'a>) -> Vec<&'a BoardTicket> {
    tickets
        .all()
        .iter()
        .copied()
        .filter(|t| t.rail != rail.id && t.passed.contains(&rail.id) && !rail.cleared.contains(&t.id))
        .collect()
}

/// RAIL-048: where a ticket went from `rail_id`: the rail after it in its
/// `passed`, else the one it's on.
pub fn moved_to<'a>(ticket: &'a BoardTicket, rail_id: &str) -> &'a str {
    ticket
        .passed
        .iter()
        .rposition(|r| r == rail_id)
        .and_then(|i| ticket.passed.get(i + 1))
        .unwrap_or(&ticket.rail)
}

/// TICKET-030: a loose ticket's chip on the board, the size it is on a rail.
pub fn loose_rect(ticket: &BoardTicket) -> Option<Rect> {
    let (x, y) = ticket.loose_at()?;
    Some(Rect {
        x,
        y,
        w: CHIP_W,
        h: CHIP_H,
    })
}

/// RAIL-029: how tall a rail is drawn: the height it was given, or taller,
/// down to its diagram's end.
pub fn drawn_height(rail: &BoardRail, layout: &Layout) -> f64 {
    rail.h.max(BASE_H + ROW_STEP * layout.rows as f64)
}

/// The box a rail is drawn in, which links hold and other things keep clear
/// of (RAIL-020, RAIL-029).
pub fn drawn_rect(rail: &BoardRail, tickets: &Tickets<'_>) -> Rect {
    Rect {
        h: drawn_height(rail, &layout(rail, tickets)),
        ..rail.rect()
    }
}

/// One chip to lay out, with when it came onto the rail.
struct Item<'a> {
    ticket: &'a BoardTicket,
    moved_to: Option<String>,
}

impl Item<'_> {
    /// The rail's order (RAIL-041). A place's ticket has left, so it goes
    /// by when it was made, which keeps it where it was for a ticket that
    /// started on this rail.
    fn order(&self, other: &Self) -> Ordering {
        let since = |i: &Self| {
            if i.moved_to.is_some() {
                i.ticket.created_at
            } else {
                i.ticket.since
            }
        };
        since(self)
            .total_cmp(&since(other))
            .then(self.ticket.number.cmp(&other.ticket.number))
    }
}

/// The places taken in each row of the diagram: a row with no room left
/// goes on in more rows under it.
struct Grid {
    cols: usize,
    /// For each row of needs, its lines of columns.
    rows: Vec<Vec<Vec<bool>>>,
}

impl Grid {
    /// The leftmost free column in row `row`, in a new line under it when
    /// it's full. Returns (row, line, column).
    fn take_in_row(&mut self, row: usize) -> (usize, usize, usize) {
        while self.rows.len() <= row {
            self.rows.push(Vec::new());
        }
        let cols = self.cols;
        let lines = &mut self.rows[row];
        for (line, taken) in lines.iter_mut().enumerate() {
            if let Some(col) = taken.iter().position(|t| !t) {
                taken[col] = true;
                return (row, line, col);
            }
        }
        let mut taken = vec![false; cols];
        taken[0] = true;
        lines.push(taken);
        (row, lines.len() - 1, 0)
    }

    /// The first free place from the top, left to right, in a new row at
    /// the bottom when there's none.
    fn take_anywhere(&mut self) -> (usize, usize, usize) {
        for (row, lines) in self.rows.iter_mut().enumerate() {
            for (line, taken) in lines.iter_mut().enumerate() {
                if let Some(col) = taken.iter().position(|t| !t) {
                    taken[col] = true;
                    return (row, line, col);
                }
            }
        }
        let row = self.rows.len();
        self.take_in_row(row)
    }

    /// The drawn row of each (row, line), counting every line.
    fn drawn_rows(&self) -> HashMap<(usize, usize), usize> {
        let mut out = HashMap::new();
        let mut at = 0;
        for (row, lines) in self.rows.iter().enumerate() {
            for line in 0..lines.len() {
                out.insert((row, line), at);
                at += 1;
            }
        }
        out
    }

    fn line_count(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }
}

/// A rail's tickets and the places of those that moved on, in the rail's
/// order (RAIL-041, RAIL-048).
fn items<'a>(rail: &BoardRail, tickets: &Tickets<'a>) -> Vec<Item<'a>> {
    let mut items: Vec<Item<'a>> = tickets
        .on_rail(&rail.id)
        .into_iter()
        .map(|ticket| Item { ticket, moved_to: None })
        .chain(places(rail, tickets).into_iter().map(|ticket| Item {
            ticket,
            moved_to: Some(moved_to(ticket, &rail.id).to_owned()),
        }))
        .collect();
    items.sort_by(Item::order);
    items
}

/// Each item's needs drawn on this rail, by index (RAIL-040: only they get
/// arrows), and its row: one below the lowest of them (RAIL-041).
fn need_rows(items: &[Item<'_>]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let index: HashMap<&str, usize> = items
        .iter()
        .enumerate()
        .map(|(i, t)| (t.ticket.id.as_str(), i))
        .collect();
    let needs: Vec<Vec<usize>> = items
        .iter()
        .map(|item| {
            let mut out: Vec<usize> = Vec::new();
            for n in &item.ticket.needs {
                if let Some(&i) = index.get(n.as_str())
                    && !out.contains(&i)
                {
                    out.push(i);
                }
            }
            out
        })
        .collect();
    let mut rows: Vec<Option<usize>> = vec![None; items.len()];
    for i in 0..items.len() {
        row_of(i, &needs, &mut rows, &mut HashSet::new());
    }
    let rows = rows.into_iter().map(|r| r.unwrap_or(0)).collect();
    (needs, rows)
}

/// One line of a rail read as a list (27 MOB-180): a ticket on it, or the
/// place of one that moved on, with the rail it went to from here.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed<'a> {
    pub ticket: &'a BoardTicket,
    pub moved_to: Option<String>,
}

/// A rail's diagram read as a list, top to bottom (27 MOB-180): its
/// tickets row by row, each a row below what it needs on the rail and in
/// the rail's order within a row (RAIL-041); then the places of the
/// tickets that moved on (RAIL-048), in the rail's order. Unlike the
/// diagram's columns, it doesn't depend on the rail's width.
pub fn listed<'a>(rail: &BoardRail, tickets: &Tickets<'a>) -> Vec<Listed<'a>> {
    let items = items(rail, tickets);
    let (_, rows) = need_rows(&items);
    let mut order: Vec<usize> = (0..items.len()).collect();
    order.sort_by_key(|&i| (items[i].moved_to.is_some(), rows[i], i));
    order
        .into_iter()
        .map(|i| Listed {
            ticket: items[i].ticket,
            moved_to: items[i].moved_to.clone(),
        })
        .collect()
}

/// RAIL-040…RAIL-043, RAIL-048: a rail's tickets and the places of those
/// that moved on, laid out in rows by what they need and in as many columns
/// as fit across it.
pub fn layout(rail: &BoardRail, tickets: &Tickets<'_>) -> Layout {
    layout_with(rail, tickets, 0)
}

/// [`layout`] with `preparing` chips after the tickets (TICKET-066), each
/// in the place a new ticket would take: the first free one, as a loner's.
pub fn layout_with(rail: &BoardRail, tickets: &Tickets<'_>, preparing: usize) -> Layout {
    let items = items(rail, tickets);
    let (needs, rows) = need_rows(&items);

    // RAIL-042: tickets joined by arrows, a group at a time.
    let mut group: Vec<usize> = (0..items.len()).collect();
    fn root(group: &mut [usize], i: usize) -> usize {
        let mut i = i;
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for (i, ns) in needs.iter().enumerate() {
        for &n in ns {
            let (a, b) = (root(&mut group, i), root(&mut group, n));
            if a != b {
                group[a.max(b)] = a.min(b);
            }
        }
    }
    let roots: Vec<usize> = (0..items.len()).map(|i| root(&mut group, i)).collect();
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, &r) in roots.iter().enumerate() {
        members.entry(r).or_default().push(i);
    }

    let cols = columns(rail.w);
    let mut grid = Grid { cols, rows: Vec::new() };
    let mut at: Vec<(usize, usize, usize)> = vec![(0, 0, 0); items.len()];
    // Groups in the order of their first ticket, which is their root.
    let mut groups: Vec<&Vec<usize>> = members.values().filter(|m| m.len() > 1).collect();
    groups.sort_by_key(|m| m[0]);
    for m in groups {
        let mut m = m.clone();
        m.sort_by_key(|&i| (rows[i], i));
        for i in m {
            at[i] = grid.take_in_row(rows[i]);
        }
    }
    // Then the loners, in the free places.
    for i in 0..items.len() {
        if members[&roots[i]].len() == 1 {
            at[i] = grid.take_anywhere();
        }
    }
    // TICKET-066: and the tickets being prepared, which come as loners.
    let preparing: Vec<(usize, usize, usize)> = (0..preparing).map(|_| grid.take_anywhere()).collect();

    let drawn = grid.drawn_rows();
    let preparing: Vec<Rect> = preparing
        .into_iter()
        .map(|(row, line, col)| Rect {
            x: col_x(col),
            y: row_y(drawn[&(row, line)]),
            w: CHIP_W,
            h: CHIP_H,
        })
        .collect();
    let slots: Vec<Slot> = items
        .iter()
        .zip(&at)
        .map(|(item, &(row, line, col))| {
            let row = drawn[&(row, line)];
            Slot {
                id: item.ticket.id.clone(),
                moved_to: item.moved_to.clone(),
                row,
                col,
                rect: Rect {
                    x: col_x(col),
                    y: row_y(row),
                    w: CHIP_W,
                    h: CHIP_H,
                },
            }
        })
        .collect();
    let pairs: Vec<(usize, usize)> = needs
        .iter()
        .enumerate()
        .flat_map(|(i, ns)| ns.iter().map(move |&n| (n, i)))
        .collect();
    let arrows = routes(&slots, &pairs)
        .into_iter()
        .zip(&pairs)
        .map(|(corners, &(n, i))| Arrow {
            from: slots[n].id.clone(),
            to: slots[i].id.clone(),
            brain: items[i].ticket.brain_needs.contains_key(&slots[n].id),
            start: corners[0],
            end: corners[corners.len() - 1],
            corners,
        })
        .collect();
    Layout {
        cols,
        rows: grid.line_count(),
        slots,
        arrows,
        preparing,
    }
}

/// RAIL-047: how an arrow goes, before its runs across the gaps are given
/// their tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    /// Straight down in one column.
    Straight,
    /// Down, across the gap under the need's row, and down into the ticket.
    Bend,
    /// Round the chips in its way: across the gap under the need's row to
    /// the gap between columns left of column `gap`, down that to the gap
    /// over the ticket's row, and across to the ticket.
    Round { gap: usize },
}

/// Which part of an arrow a run across a row's gap is: where it leaves the
/// need, a bend's one run (both), or where it comes to the ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Part {
    Leaves,
    Both,
    Comes,
}

/// A run along a gap waiting for its track: across a row's gap from x to
/// x, or down a column's gap from row to row.
struct Run {
    arrow: usize,
    part: Part,
    span: (f64, f64),
}

impl Run {
    fn lo_hi(&self) -> (f64, f64) {
        (self.span.0.min(self.span.1), self.span.0.max(self.span.1))
    }
}

/// RAIL-047: gives each run the first track where it overlaps (within
/// `apart`) only runs it `shares` with, those that leave a need first,
/// then left to right. Returns each run's track, and how many there are.
fn assign(runs: &[Run], apart: f64, shares: impl Fn(&Run, &Run) -> bool) -> (Vec<usize>, usize) {
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by(|&a, &b| {
        let ((alo, ahi), (blo, bhi)) = (runs[a].lo_hi(), runs[b].lo_hi());
        runs[a]
            .part
            .cmp(&runs[b].part)
            .then(alo.total_cmp(&blo))
            .then(ahi.total_cmp(&bhi))
            .then(runs[a].arrow.cmp(&runs[b].arrow))
    });
    let mut on: Vec<Vec<usize>> = Vec::new();
    let mut track = vec![0; runs.len()];
    for r in order {
        let (lo, hi) = runs[r].lo_hi();
        let fits = |there: &Vec<usize>| {
            there.iter().all(|&o| {
                let (olo, ohi) = runs[o].lo_hi();
                hi + apart < olo || ohi + apart < lo || shares(&runs[r], &runs[o])
            })
        };
        let t = on.iter().position(fits).unwrap_or_else(|| {
            on.push(Vec::new());
            on.len() - 1
        });
        on[t].push(r);
        track[r] = t;
    }
    (track, on.len())
}

/// Where track `t` of `n` is across a gap `room` wide: `step` apart round
/// its middle, closer when they'd come nearer its edges than `margin`.
fn spread(t: usize, n: usize, room: f64, step: f64, margin: f64) -> f64 {
    if n <= 1 {
        return room / 2.0;
    }
    let step = step.min((room - 2.0 * margin) / (n - 1) as f64);
    room / 2.0 + (t as f64 - (n - 1) as f64 / 2.0) * step
}

/// RAIL-047: how an arrow from `from` to `to` (in a row below it) goes,
/// never through another chip (`taken` holds every slot's row and column).
fn way(from: &Slot, to: &Slot, taken: &HashSet<(usize, usize)>) -> Way {
    let blocked = (from.row + 1..to.row).any(|row| taken.contains(&(row, to.col)));
    if !blocked {
        return if from.col == to.col { Way::Straight } else { Way::Bend };
    }
    // Beside the ticket's column on the need's side: left of it in one
    // column, or right of the first column.
    let gap = match from.col.cmp(&to.col) {
        Ordering::Greater => to.col + 1,
        Ordering::Less => to.col,
        Ordering::Equal if to.col > 0 => to.col,
        Ordering::Equal => to.col + 1,
    };
    Way::Round { gap }
}

/// RAIL-047: where each arrow (need, ticket) runs, from the middle of the
/// bottom of the need's chip (or place) to the top of the ticket's, in a
/// row below it, never through another chip and never along another arrow:
/// - straight down in one column, while nothing is drawn between them;
/// - else down, across the gap under the need's row and down into the
///   ticket, while nothing is drawn between them in the ticket's column;
/// - else down, across that gap to the gap between columns beside the
///   ticket's column (on the need's side; left of it in one column, or
///   right of the first column), down that gap to the gap over the
///   ticket's row, across to the ticket and down into it.
///
/// One that comes in from a side ends `ARRIVE` from the middle of the
/// ticket's top on that side. Runs across a row's gap that would overlap
/// take tracks `TRACK` apart round its middle, and runs down a column's gap
/// lanes `LANE` apart, unless they leave the same need or come into the
/// same ticket from the same side, which share theirs.
fn routes(slots: &[Slot], pairs: &[(usize, usize)]) -> Vec<Vec<Point>> {
    let taken: HashSet<(usize, usize)> = slots.iter().map(|s| (s.row, s.col)).collect();
    let ways: Vec<Way> = pairs.iter().map(|&(n, i)| way(&slots[n], &slots[i], &taken)).collect();
    let start = |n: usize| {
        let r = slots[n].drawn();
        Point {
            x: r.x + r.w / 2.0,
            y: r.y + r.h,
        }
    };
    let end_x: Vec<f64> = pairs
        .iter()
        .zip(&ways)
        .map(|(&(n, i), way)| {
            let (from, to) = (&slots[n], &slots[i]);
            let side = match *way {
                Way::Straight => 0.0,
                Way::Bend if from.col < to.col => -1.0,
                Way::Bend => 1.0,
                Way::Round { gap } if gap <= to.col => -1.0,
                Way::Round { .. } => 1.0,
            };
            to.rect.x + to.rect.w / 2.0 + side * ARRIVE
        })
        .collect();
    let shares = |a: &Run, b: &Run| {
        let ((na, ia), (nb, ib)) = (pairs[a.arrow], pairs[b.arrow]);
        let leave = a.part != Part::Comes && b.part != Part::Comes && na == nb;
        let come = a.part != Part::Leaves && b.part != Part::Leaves && ia == ib && end_x[a.arrow] == end_x[b.arrow];
        leave || come
    };

    // Lanes down the columns' gaps, from the gap under the need's row to
    // the one over the ticket's.
    let mut lane_x = vec![0.0; pairs.len()];
    let mut down: HashMap<usize, Vec<Run>> = HashMap::new();
    for (a, way) in ways.iter().enumerate() {
        if let Way::Round { gap } = *way {
            let (n, i) = pairs[a];
            down.entry(gap).or_default().push(Run {
                arrow: a,
                part: Part::Both,
                span: (slots[n].row as f64, (slots[i].row - 1) as f64),
            });
        }
    }
    for (gap, runs) in &down {
        let (lane, count) = assign(runs, 0.0, shares);
        let left = col_x(*gap) - COL_GAP;
        for (run, l) in runs.iter().zip(lane) {
            lane_x[run.arrow] = left + spread(l, count, COL_GAP, LANE, LANE_MARGIN);
        }
    }

    // Tracks across the rows' gaps: for each arrow, its run in the gap
    // under the need's row, and a round one's in the gap over the ticket's.
    let mut across: HashMap<usize, Vec<Run>> = HashMap::new();
    for (a, way) in ways.iter().enumerate() {
        let (n, i) = pairs[a];
        let x = start(n).x;
        let mut run = |row: usize, part: Part, span: (f64, f64)| {
            across.entry(row).or_default().push(Run { arrow: a, part, span });
        };
        match way {
            Way::Straight => {}
            Way::Bend => run(slots[n].row, Part::Both, (x, end_x[a])),
            Way::Round { .. } => {
                run(slots[n].row, Part::Leaves, (x, lane_x[a]));
                run(slots[i].row - 1, Part::Comes, (lane_x[a], end_x[a]));
            }
        }
    }
    let mut under_y = vec![0.0; pairs.len()];
    let mut over_y = vec![0.0; pairs.len()];
    for (row, runs) in &across {
        let (track, count) = assign(runs, 2.0 * TRACK, shares);
        let top = row_y(*row) + CHIP_H;
        for (run, t) in runs.iter().zip(track) {
            let y = top + spread(t, count, ROW_GAP, TRACK, TRACK_MARGIN);
            match run.part {
                Part::Comes => over_y[run.arrow] = y,
                _ => under_y[run.arrow] = y,
            }
        }
    }

    pairs
        .iter()
        .enumerate()
        .map(|(a, &(n, i))| {
            let s = start(n);
            let e = Point {
                x: end_x[a],
                y: slots[i].drawn().y,
            };
            let (under, over, lane) = (under_y[a], over_y[a], lane_x[a]);
            match ways[a] {
                Way::Straight => vec![s, e],
                Way::Bend => vec![s, Point { x: s.x, y: under }, Point { x: e.x, y: under }, e],
                Way::Round { .. } => vec![
                    s,
                    Point { x: s.x, y: under },
                    Point { x: lane, y: under },
                    Point { x: lane, y: over },
                    Point { x: e.x, y: over },
                    e,
                ],
            }
        })
        .collect()
}

/// The row of needs item `i` is in; a loop (which is refused, TICKET-024)
/// counts as no need.
fn row_of(i: usize, needs: &[Vec<usize>], rows: &mut [Option<usize>], visiting: &mut HashSet<usize>) -> usize {
    if let Some(r) = rows[i] {
        return r;
    }
    if !visiting.insert(i) {
        return 0;
    }
    let mut row = 0;
    for &n in &needs[i] {
        if !visiting.contains(&n) {
            row = row.max(row_of(n, needs, rows, visiting) + 1);
        }
    }
    visiting.remove(&i);
    rows[i] = Some(row);
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rails::tests::{rail, ticket};
    use nodus_domain::TicketStatus;

    #[test]
    fn rail_047_arrows_go_down_or_bend_across() {
        let a = Point { x: 76.0, y: 108.0 };
        let b = Point { x: 76.0, y: 148.0 };
        assert_eq!(arrow_line(&[a, b]), vec![a, b]);
        let end = Point { x: 204.0, y: 148.0 };
        let bent = arrow_line(&[a, Point { x: 76.0, y: 128.0 }, Point { x: 204.0, y: 128.0 }, end]);
        assert_eq!((bent.first(), bent.last()), (Some(&a), Some(&end)));
        // Down to the middle of the gap before going across, the bends rounded.
        assert!(
            bent.iter()
                .any(|p| (p.y - 128.0).abs() < 1e-9 && p.x > 80.0 && p.x < 200.0)
        );
        assert!(bent.len() > 4);
    }

    fn needing(id: &str, number: u32, needs: &[&str]) -> BoardTicket {
        BoardTicket {
            needs: needs.iter().map(|n| (*n).to_owned()).collect(),
            ..ticket(id, number, "code")
        }
    }

    fn at(layout: &Layout, id: &str) -> (usize, usize) {
        let s = layout.slot(id).unwrap();
        (s.row, s.col)
    }

    #[test]
    fn rail_042_columns_fit_the_lane() {
        assert_eq!(columns(200.0), 1);
        assert_eq!(columns(286.0), 2, "the default rail holds two");
        assert_eq!(columns(420.0), 2);
        assert_eq!(columns(426.0), 3);
        assert_eq!(columns(4000.0), 28);
        assert_eq!(columns(10.0), 1);
    }

    #[test]
    fn rail_041_a_chain_stays_in_the_first_column() {
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let c = needing("c", 3, &["b"]);
        let l = layout(&rail("code"), &Tickets::new([&a, &b, &c]));
        assert_eq!((at(&l, "a"), at(&l, "b"), at(&l, "c")), ((0, 0), (1, 0), (2, 0)));
        assert_eq!((l.rows, l.cols, l.arrows.len()), (3, 2, 2));
        let arrow = &l.arrows[0];
        assert_eq!((arrow.from.as_str(), arrow.to.as_str()), ("a", "b"));
        // RAIL-043: 40 between the rows for the arrows.
        assert_eq!(
            (arrow.start, arrow.end),
            (Point { x: 76.0, y: 108.0 }, Point { x: 76.0, y: 148.0 })
        );
        assert_eq!(
            l.slot("c").unwrap().rect,
            Rect {
                x: 14.0,
                y: 232.0,
                w: 124.0,
                h: 44.0
            }
        );
    }

    #[test]
    fn rail_042_a_diamond_takes_the_first_two_columns() {
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let c = needing("c", 3, &["a"]);
        let d = needing("d", 4, &["b", "c"]);
        let l = layout(&rail("code"), &Tickets::new([&a, &b, &c, &d]));
        assert_eq!(
            (at(&l, "a"), at(&l, "b"), at(&l, "c"), at(&l, "d")),
            ((0, 0), (1, 0), (1, 1), (2, 0))
        );
        assert_eq!(l.arrows.len(), 4);
    }

    #[test]
    fn rail_042_loners_fill_the_free_places_and_full_rows_go_on_under() {
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let loners: Vec<BoardTicket> = (3..=6).map(|n| needing(&format!("l{n}"), n, &[])).collect();
        let mut all = vec![&a, &b];
        all.extend(loners.iter());
        let l = layout(&rail("code"), &Tickets::new(all));
        // The chain takes column 0; the loners fill column 1, then a new row.
        assert_eq!((at(&l, "a"), at(&l, "b")), ((0, 0), (1, 0)));
        assert_eq!((at(&l, "l3"), at(&l, "l4")), ((0, 1), (1, 1)));
        assert_eq!((at(&l, "l5"), at(&l, "l6")), ((2, 0), (2, 1)));
        assert_eq!(l.rows, 3);
        // A row of needs with no room left goes on in a row under it.
        let wide: Vec<BoardTicket> = (2..=4).map(|n| needing(&format!("w{n}"), n, &["a"])).collect();
        let mut all = vec![&a];
        all.extend(wide.iter());
        let l = layout(&rail("code"), &Tickets::new(all));
        assert_eq!((at(&l, "w2"), at(&l, "w3"), at(&l, "w4")), ((1, 0), (1, 1), (2, 0)));
    }

    #[test]
    fn rail_048_a_place_keeps_its_slot_and_arrows() {
        let mut a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let before = layout(&rail("code"), &Tickets::new([&a, &b]));
        a.rail = "review".into();
        a.since = 99.0;
        a.status = TicketStatus::Waiting;
        a.passed = vec!["code".into()];
        let after = layout(&rail("code"), &Tickets::new([&a, &b]));
        assert_eq!(
            before.slots.iter().map(|s| (s.row, s.col)).collect::<Vec<_>>(),
            after.slots.iter().map(|s| (s.row, s.col)).collect::<Vec<_>>()
        );
        assert_eq!(after.slot("a").unwrap().moved_to.as_deref(), Some("review"));
        assert_eq!(after.arrows.len(), 1);
        // Cleared, it isn't drawn.
        let mut cleared = rail("code");
        cleared.cleared = vec!["a".into()];
        let l = layout(&cleared, &Tickets::new([&a, &b]));
        assert_eq!(l.slots.len(), 1);
        assert!(l.arrows.is_empty());
        // It went from Code to the rail after Code in its passed.
        a.passed = vec!["code".into(), "review".into()];
        a.rail = "release".into();
        assert_eq!(moved_to(&a, "code"), "review");
        assert_eq!(moved_to(&a, "review"), "release");
    }

    /// 27 MOB-180: a rail read as a list goes row by row, in the rail's
    /// order within a row, whatever its width; the places of tickets that
    /// moved on come last, with where each went.
    #[test]
    fn mob_180_a_rail_reads_as_a_list_in_needs_order() {
        let mut gone = needing("gone", 1, &[]);
        gone.rail = "review".into();
        gone.passed = vec!["code".into()];
        let a = needing("a", 2, &[]);
        let b = needing("b", 3, &["a"]);
        let c = needing("c", 4, &[]);
        let d = needing("d", 5, &["b", "gone"]);
        let e = needing("e", 6, &[]);
        let all = [&gone, &a, &b, &c, &d, &e];
        let ids = |rail: &BoardRail| {
            listed(rail, &Tickets::new(all))
                .iter()
                .map(|l| (l.ticket.id.clone(), l.moved_to.clone()))
                .collect::<Vec<_>>()
        };
        let want = vec![
            ("a".to_owned(), None),
            ("c".to_owned(), None),
            ("e".to_owned(), None),
            ("b".to_owned(), None),
            ("d".to_owned(), None),
            ("gone".to_owned(), Some("review".to_owned())),
        ];
        assert_eq!(ids(&rail("code")), want);
        let narrow = BoardRail {
            w: BoardRail::MIN_W,
            ..rail("code")
        };
        assert_eq!(ids(&narrow), want, "one column reads the same");
        // On another rail, only its own.
        let review = listed(&rail("review"), &Tickets::new(all));
        assert_eq!(review.len(), 1);
        assert_eq!(
            (review[0].ticket.id.as_str(), review[0].moved_to.as_deref()),
            ("gone", None)
        );
    }

    #[test]
    fn ticket_030_a_loose_ticket_leaves_no_slot_and_no_arrow() {
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let c = needing("c", 3, &[]);
        let loose = |t: &BoardTicket| BoardTicket {
            rail: String::new(),
            x: Some(500.0),
            y: Some(80.0),
            ..t.clone()
        };
        // Waiting, it just leaves: `b` moves up into row 0, with no arrow.
        let l = layout(&rail("code"), &Tickets::new([&loose(&a), &b, &c]));
        assert_eq!(l.slots.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!((at(&l, "b"), at(&l, "c"), l.rows), ((0, 0), (0, 1), 1));
        assert!(l.arrows.is_empty());
        assert_eq!(
            loose_rect(&loose(&a)),
            Some(Rect {
                x: 500.0,
                y: 80.0,
                w: CHIP_W,
                h: CHIP_H
            })
        );
        assert_eq!(loose_rect(&a), None);
        // Done here, it keeps its place (RAIL-048), gone to the board.
        let done = BoardTicket {
            status: TicketStatus::Done,
            passed: vec!["code".into()],
            ..loose(&a)
        };
        let l = layout(&rail("code"), &Tickets::new([&done, &b, &c]));
        assert_eq!(l.slot("a").unwrap().moved_to.as_deref(), Some(""));
        assert_eq!((at(&l, "a"), at(&l, "b"), l.arrows.len()), ((0, 0), (1, 0), 1));
    }

    #[test]
    fn rail_048_a_place_is_drawn_as_a_pill_in_the_middle_of_its_slot() {
        let mut a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        a.rail = "review".into();
        a.passed = vec!["code".into()];
        let l = layout(&rail("code"), &Tickets::new([&a, &b]));
        let place = l.slot("a").unwrap();
        // Its slot is a chip's, as the layout keeps it; what's drawn is small.
        assert_eq!((place.rect.w, place.rect.h), (CHIP_W, CHIP_H));
        assert_eq!(
            place.drawn(),
            Rect {
                x: 56.0,
                y: 76.0,
                w: 40.0,
                h: 20.0
            }
        );
        // A chip on the rail is drawn whole.
        let chip = l.slot("b").unwrap();
        assert_eq!(chip.drawn(), chip.rect);
        // Its arrow leaves from the bottom of the pill.
        assert_eq!(
            l.arrows[0].corners,
            vec![Point { x: 76.0, y: 96.0 }, Point { x: 76.0, y: 148.0 }]
        );
    }

    #[test]
    fn rail_029_a_rail_grows_to_fit_its_diagram() {
        let rail = rail("code");
        let chain = |n: u32| -> Vec<BoardTicket> {
            (1..=n)
                .map(|i| {
                    let needs: Vec<String> = if i == 1 { vec![] } else { vec![format!("t{}", i - 1)] };
                    BoardTicket {
                        needs,
                        ..ticket(&format!("t{i}"), i, "code")
                    }
                })
                .collect()
        };
        // The default rail (470 high) holds 4 rows: `max(h, 76 + 84 × rows)`.
        let four = chain(4);
        assert_eq!(drawn_height(&rail, &layout(&rail, &Tickets::new(&four))), 470.0);
        let five = chain(5);
        assert_eq!(drawn_height(&rail, &layout(&rail, &Tickets::new(&five))), 496.0);
        let six = chain(6);
        assert_eq!(drawn_height(&rail, &layout(&rail, &Tickets::new(&six))), 580.0);
        assert_eq!(drawn_rect(&rail, &Tickets::new(&six)).h, 580.0);
        // RAIL-043: with no add row, the footer's bar is 16 under the last
        // row, and the lane ends 36 under that.
        let l = layout(&rail, &Tickets::new(&five));
        let last = l.slots.iter().map(|s| s.rect.y + s.rect.h).fold(0.0, f64::max);
        assert_eq!(drawn_height(&rail, &l) - last, 16.0 + 36.0);
        // Never shorter than it was given, however few its rows.
        let tall = BoardRail {
            h: 900.0,
            ..rail.clone()
        };
        assert_eq!(drawn_height(&tall, &layout(&tall, &Tickets::new(&six))), 900.0);
        let empty = layout(&rail, &Tickets::new([]));
        assert_eq!((empty.rows, drawn_height(&rail, &empty)), (0, 470.0));
    }

    #[test]
    fn ticket_066_preparing_chips_take_the_next_places_and_grow_the_rail() {
        let rail = rail("code");
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let c = needing("c", 3, &[]);
        let tickets = Tickets::new([&a, &b, &c]);
        let without = layout(&rail, &tickets);
        let l = layout_with(&rail, &tickets, 3);
        // The tickets stay where they were.
        assert_eq!((&l.slots, &l.arrows), (&without.slots, &without.arrows));
        // The chain takes column 0 and the loner the place beside it: the
        // chips go where new loners would, in the order they were sent.
        let at = |r: &Rect| ((r.y - DIAGRAM_TOP) / ROW_STEP, (r.x - INSET) / (CHIP_W + COL_GAP));
        let places: Vec<(f64, f64)> = l.preparing.iter().map(at).collect();
        assert_eq!(places, [(1.0, 1.0), (2.0, 0.0), (2.0, 1.0)]);
        assert_eq!((without.rows, l.rows), (2, 3));
        // The first is where the ticket lands.
        let d = needing("d", 4, &[]);
        let landed = layout(&rail, &Tickets::new([&a, &b, &c, &d]));
        assert_eq!(landed.slot("d").map(|s| s.rect), Some(l.preparing[0]));
        // They grow the rail as tickets do.
        let many = layout_with(&rail, &tickets, 9);
        // One beside the loner, then 4 rows of 2.
        assert_eq!(many.rows, 6);
        assert_eq!(drawn_height(&rail, &many), 76.0 + 84.0 * 6.0);
        // On an empty rail, from the first place.
        let empty = layout_with(&rail, &Tickets::new([]), 1);
        let first = Rect {
            x: INSET,
            y: DIAGRAM_TOP,
            w: CHIP_W,
            h: CHIP_H,
        };
        assert_eq!(empty.preparing, [first]);
    }

    /// The straight runs of a line, each (from, to).
    fn runs(line: &[Point]) -> Vec<(Point, Point)> {
        line.windows(2).map(|w| (w[0], w[1])).collect()
    }

    /// Whether two lines run along each other for more than a hair.
    fn along(a: &[Point], b: &[Point]) -> bool {
        let span = |p: f64, q: f64| (p.min(q), p.max(q));
        let shared = |(lo1, hi1): (f64, f64), (lo2, hi2): (f64, f64)| hi1.min(hi2) - lo1.max(lo2) > 0.5;
        let down = |p: Point, q: Point| (p.x - q.x).abs() < 1e-9;
        let across = |p: Point, q: Point| (p.y - q.y).abs() < 1e-9;
        runs(a).iter().any(|&(p, q)| {
            runs(b).iter().any(|&(r, s)| {
                (down(p, q) && down(r, s) && (p.x - r.x).abs() < 0.5 && shared(span(p.y, q.y), span(r.y, s.y)))
                    || (across(p, q)
                        && across(r, s)
                        && (p.y - r.y).abs() < 0.5
                        && shared(span(p.x, q.x), span(r.x, s.x)))
            })
        })
    }

    /// Whether a polyline crosses a chip's box (a hair inside its edge).
    fn crosses(line: &[Point], r: Rect) -> bool {
        line.windows(2).any(|w| {
            (0..=100).any(|i| {
                let t = f64::from(i) / 100.0;
                let (x, y) = (w[0].x + (w[1].x - w[0].x) * t, w[0].y + (w[1].y - w[0].y) * t);
                x > r.x + 0.5 && x < r.x + r.w - 0.5 && y > r.y + 0.5 && y < r.y + r.h - 0.5
            })
        })
    }

    /// RAIL-047: what every diagram's arrows keep to: from the bottom of the
    /// need to the top of the ticket, going down into it; runs across a
    /// row's gap and down a column's clear of their edges; through no other
    /// chip; and along no other arrow but one from the same need or into the
    /// same point.
    fn assert_readable(l: &Layout, w: f64) {
        for arrow in &l.arrows {
            let (from, to) = (l.slot(&arrow.from).unwrap(), l.slot(&arrow.to).unwrap());
            let (f, t) = (from.drawn(), to.drawn());
            let line = &arrow.corners;
            let name = format!("{} → {}", arrow.from, arrow.to);
            assert_eq!(
                line[0],
                Point {
                    x: f.x + f.w / 2.0,
                    y: f.y + f.h
                },
                "{name}"
            );
            let end = line[line.len() - 1];
            assert_eq!(end.y, t.y, "{name}");
            assert!((end.x - (t.x + t.w / 2.0)).abs() <= ARRIVE + 1e-9, "{name}");
            assert!(line.windows(2).all(|s| s[0].x == s[1].x || s[0].y == s[1].y), "{name}");
            assert_eq!(line[line.len() - 2].x, end.x, "{name} ends going down");
            for (p, q) in runs(line) {
                assert!(p.x > 0.0 && p.x < w, "{name} leaves the lane");
                if p.y == q.y && p.x != q.x {
                    let into = (p.y - DIAGRAM_TOP - CHIP_H).rem_euclid(ROW_STEP);
                    assert!(
                        (TRACK_MARGIN - 1e-9..=ROW_GAP - TRACK_MARGIN + 1e-9).contains(&into),
                        "{name} runs across {into} into a gap"
                    );
                }
                // Down a gap between columns.
                let col_in = (p.x - INSET).rem_euclid(CHIP_W + COL_GAP);
                if p.x == q.x && col_in > CHIP_W {
                    let into = col_in - CHIP_W;
                    assert!(
                        (LANE_MARGIN - 1e-9..=COL_GAP - LANE_MARGIN + 1e-9).contains(&into),
                        "{name} runs down {into} into a gap"
                    );
                }
            }
            for s in &l.slots {
                if s.id != arrow.from && s.id != arrow.to {
                    assert!(!crosses(line, s.rect), "{name} through {}", s.id);
                }
            }
        }
        for (i, a) in l.arrows.iter().enumerate() {
            for b in &l.arrows[i + 1..] {
                let kin = a.from == b.from || (a.to == b.to && a.end == b.end);
                assert!(
                    kin || !along(&a.corners, &b.corners),
                    "{} → {} runs along {} → {}",
                    a.from,
                    a.to,
                    b.from,
                    b.to
                );
            }
        }
    }

    fn arrow<'a>(l: &'a Layout, from: &str, to: &str) -> &'a Arrow {
        l.arrows.iter().find(|a| a.from == from && a.to == to).unwrap()
    }

    #[test]
    fn rail_047_an_arrow_goes_down_or_bends_across_when_nothing_is_in_the_way() {
        let a = needing("a", 1, &[]);
        let b = needing("b", 2, &["a"]);
        let c = needing("c", 3, &["a"]);
        let l = layout(&rail("code"), &Tickets::new([&a, &b, &c]));
        // Straight down in one column.
        assert_eq!(
            arrow(&l, "a", "b").corners,
            vec![Point { x: 76.0, y: 108.0 }, Point { x: 76.0, y: 148.0 }]
        );
        // Down to the middle of the gap, across, then down into the ticket
        // beside its middle, on the side it comes from.
        assert_eq!(
            arrow(&l, "a", "c").corners,
            vec![
                Point { x: 76.0, y: 108.0 },
                Point { x: 76.0, y: 128.0 },
                Point { x: 204.0, y: 128.0 },
                Point { x: 204.0, y: 148.0 },
            ]
        );
        assert_readable(&l, 286.0);
    }

    #[test]
    fn rail_047_arrows_that_cross_take_tracks_of_their_own() {
        // a and x in row 0; b needs x, c needs a and x. a → c and x → b cross
        // the same gap the opposite ways: on one line they'd read as a → b.
        let a = needing("a", 1, &[]);
        let x = needing("x", 2, &[]);
        let b = needing("b", 3, &["x"]);
        let c = needing("c", 4, &["a", "x"]);
        let l = layout(&rail("code"), &Tickets::new([&a, &x, &b, &c]));
        assert_eq!(
            (at(&l, "a"), at(&l, "x"), at(&l, "b"), at(&l, "c")),
            ((0, 0), (0, 1), (1, 0), (1, 1))
        );
        let (ac, xb) = (arrow(&l, "a", "c"), arrow(&l, "x", "b"));
        assert_eq!((ac.corners[1].y, xb.corners[1].y), (124.0, 132.0), "left to right");
        // Each comes in beside the middle, off the other's way out.
        assert_eq!((ac.end.x, xb.end.x), (204.0, 88.0));
        assert_eq!(arrow(&l, "x", "c").end.x, 216.0);
        assert_readable(&l, 286.0);
    }

    #[test]
    fn rail_047_an_arrow_goes_round_the_chips_in_its_way() {
        // The Code rail of the live test: a chain and a diamond, the diamond's
        // second branch put under the first, between the chain's chips.
        let t: Vec<BoardTicket> = vec![
            needing("t1", 1, &[]),
            needing("t2", 2, &["t1"]),
            needing("t3", 3, &["t2"]),
            needing("t4", 4, &[]),
            needing("t5", 5, &["t4"]),
            needing("t6", 6, &["t4"]),
            needing("t7", 7, &["t5", "t6"]),
            needing("t8", 8, &[]),
        ];
        let l = layout(&rail("code"), &Tickets::new(&t));
        assert_eq!(
            (at(&l, "t2"), at(&l, "t6"), at(&l, "t3"), at(&l, "t7")),
            ((1, 0), (2, 0), (3, 0), (3, 1))
        );
        // t4 → t6, t2 → t3 and t5 → t7 all go down the gap between the
        // columns, their rows overlapping: a lane each, closer than 6 to
        // keep 3 from the chips.
        let lanes: Vec<f64> = [("t4", "t6"), ("t2", "t3"), ("t5", "t7")]
            .iter()
            .map(|(from, to)| {
                let line = &arrow(&l, from, to).corners;
                assert_eq!(line.len(), 6);
                line[2].x
            })
            .collect();
        assert_eq!(lanes, vec![141.0, 146.0, 151.0]);
        assert_readable(&l, 286.0);
        // In one column, round a chip between: right of the first column.
        let one: Vec<BoardTicket> = vec![
            needing("a", 1, &[]),
            needing("b", 2, &["a"]),
            needing("c", 3, &["b", "a"]),
        ];
        let narrow = BoardRail {
            w: 200.0,
            ..rail("code")
        };
        let l = layout(&narrow, &Tickets::new(&one));
        let ac = arrow(&l, "a", "c");
        assert_eq!(ac.corners[2].x, col_x(1) - COL_GAP / 2.0);
        assert_eq!(ac.end.x, 76.0 + ARRIVE, "it comes in from the right");
        assert_readable(&l, 200.0);
    }

    #[test]
    fn rail_047_every_diagram_keeps_its_arrows_apart() {
        // Made-up rails: up to 14 tickets, each needing up to two before it,
        // some moved on, at four widths.
        let mut seed: u64 = 7;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for case in 0..400 {
            let count = 3 + next(12) as u32;
            let mut made: Vec<BoardTicket> = Vec::new();
            for i in 1..=count {
                let mut needs: Vec<String> = Vec::new();
                for _ in 0..next(3) {
                    if i > 1 {
                        let n = format!("t{}", 1 + next(u64::from(i - 1)));
                        if !needs.contains(&n) {
                            needs.push(n);
                        }
                    }
                }
                let mut t = BoardTicket {
                    needs,
                    ..ticket(&format!("t{i}"), i, "code")
                };
                if next(5) == 0 {
                    t.rail = "review".into();
                    t.passed = vec!["code".into()];
                }
                made.push(t);
            }
            let w = [200.0, 286.0, 426.0, 566.0][case % 4];
            let shown = BoardRail { w, ..rail("code") };
            assert_readable(&layout(&shown, &Tickets::new(&made)), w);
        }
    }

    #[test]
    fn rail_047_a_need_the_brain_set_is_marked() {
        let a = needing("a", 1, &[]);
        let mut b = needing("b", 2, &["a"]);
        b.brain_needs.insert("a".into(), "same file".into());
        let l = layout(&rail("code"), &Tickets::new([&a, &b]));
        assert!(l.arrows[0].brain);
    }
}
