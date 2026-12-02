//! What just happened on the board that motion marks (spec 15): something
//! new arriving (MOTION-010), Claude drawing (MOTION-020…MOTION-025), a
//! session stopping to ask (MOTION-013), a long run finishing (MOTION-031)
//! the news running up a lineage edge (MOTION-035) and a message running
//! from one session to another (MOTION-044). The canvas shows it
//! each board it rebuilds from; the nodes, links, edges and the pen ask it
//! where each thing is in its moment.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use nodus_board::geometry::Point;
use nodus_domain::{BoardSnapshot, Rect, SessionStatus, ShapeKind};

use super::cards::present;

/// A pop: scale and fade in (MOTION-010).
pub const POP_MS: f64 = 300.0;
/// The raise of a session that stopped to ask (MOTION-013).
pub const LIFT_MS: f64 = 560.0;
/// How high it raises, in board units.
pub const LIFT_UP: f32 = 6.0;
/// The ring round a card whose long run finished (MOTION-031).
pub const RING_MS: f64 = 1700.0;
/// The pulse up a lineage edge (MOTION-035): along it, then a ring at the parent.
pub const PULSE_TRAVEL_MS: f64 = 900.0;
pub const PULSE_MS: f64 = 1250.0;
/// Messages between the same two sessions set off this far apart (MOTION-044).
const MESSAGE_GAP_MS: u64 = 300;
/// At most this many messages run at once; more just arrive.
const MAX_MESSAGES: usize = 12;
/// RAIL-111: a ticket in transit folds to its pill, rides its rail's arrow
/// and unfolds in the next rail; tickets leaving one rail together set off
/// this far apart.
pub const FOLD_MS: f64 = 160.0;
pub const UNFOLD_MS: f64 = 200.0;
const TRANSIT_GAP_MS: u64 = 120;
/// RAIL-111: the ride takes 1.1 ms a board unit of the arrow, within these.
const RIDE_MIN_MS: f64 = 480.0;
const RIDE_MAX_MS: f64 = 1400.0;
/// A run this long gets the ring when it finishes (MOTION-031).
const LONG_RUN: Duration = Duration::from_secs(30);
/// What Claude made this recently is drawn; older (⌘Z bringing it back, a
/// board opened later) pops like anything else (MOTION-025).
const FRESH_MS: f64 = 15_000.0;
/// More than this many things from Claude at once arrive as the user's do
/// (MOTION-025), and more than this many arriving at once just appear
/// (MOTION-010): a paste or ⌘Z of a crowd shouldn't fade in dozens of layers.
const MAX_DRAWN: usize = 40;
const MAX_POPS: usize = 40;
/// A batch drawn in about this long, at most (MOTION-020).
const BUDGET_MS: f64 = 4000.0;
/// The quickest a batch is drawn, as a share of its own pace.
const FASTEST: f64 = 0.18;
/// The pen's way from the session's card to the first thing, and between things.
const FIRST_TRAVEL_MS: f64 = 420.0;
const TRAVEL_MS: f64 = 300.0;
/// The pen stays after the last thing, then fades.
const LINGER_MS: f64 = 350.0;
const PEN_FADE_MS: f64 = 300.0;

/// What Claude draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum What {
    Shape(ShapeKind),
    Link,
    Note,
    View,
    Doc,
}

/// Where something is in its moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Arrival {
    /// Claude will draw it after what comes before it: not shown yet.
    Waiting,
    /// Claude is drawing it, 0…1 (linear) through it.
    Drawing(f32),
    /// Popping in, 0…1 (linear) through it.
    Pop(f32),
}

/// One thing in a drawing: when the pen travels to it and when it's drawn,
/// in ms from the drawing's start.
#[derive(Debug, Clone)]
pub struct Step {
    pub id: String,
    pub what: What,
    pub travel: (f64, f64),
    pub draw: (f64, f64),
}

/// What one session is drawing, and its pen.
#[derive(Debug, Clone)]
pub struct Drawing {
    pub session: String,
    /// What the pen's label says: the session's title.
    pub title: String,
    /// Where the pen sets off: the session's card, if it's on the board.
    pub origin: Option<Point>,
    pub start: Instant,
    pub steps: Vec<Step>,
}

/// Where a drawing's pen is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PenAt {
    /// On its way to step `to`, from the step before it (or the origin),
    /// 0…1 (eased) of the way.
    Travel { to: usize, p: f32 },
    /// Drawing step `at`, 0…1 through it.
    Draw { at: usize, p: f32 },
    /// Done: resting at the last step's end.
    Rest,
}

impl Drawing {
    fn end_ms(&self) -> f64 {
        self.steps.last().map_or(0.0, |s| s.draw.1) + LINGER_MS + PEN_FADE_MS
    }

    fn ms(&self, now: Instant) -> f64 {
        since(self.start, now)
    }

    /// The pen this frame, and how much of it shows.
    pub fn pen(&self, now: Instant) -> (PenAt, f32) {
        let ms = self.ms(now);
        let last = self.steps.last().map_or(0.0, |s| s.draw.1);
        let opacity = if ms < 200.0 {
            (ms / 200.0) as f32
        } else if ms > last + LINGER_MS {
            (1.0 - (ms - last - LINGER_MS) / PEN_FADE_MS).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        for (i, s) in self.steps.iter().enumerate() {
            if ms < s.travel.1 {
                let span = (s.travel.1 - s.travel.0).max(1.0);
                let p = ((ms - s.travel.0) / span).clamp(0.0, 1.0) as f32;
                return (
                    PenAt::Travel {
                        to: i,
                        p: crate::theme::motion::ease_in_out(p),
                    },
                    opacity,
                );
            }
            if ms < s.draw.1 {
                let span = (s.draw.1 - s.draw.0).max(1.0);
                let p = ((ms - s.draw.0) / span).clamp(0.0, 1.0) as f32;
                return (PenAt::Draw { at: i, p }, opacity);
            }
        }
        (PenAt::Rest, opacity)
    }
}

/// How long Claude takes to draw one thing, at its own pace.
fn draw_ms(what: What, text: &str) -> f64 {
    match what {
        What::Shape(
            ShapeKind::Rect
            | ShapeKind::Ellipse
            | ShapeKind::Diamond
            | ShapeKind::Cylinder
            | ShapeKind::Parallelogram
            | ShapeKind::Hexagon,
        ) => 680.0,
        What::Shape(ShapeKind::Text) => (40.0 * text.chars().count() as f64).clamp(260.0, 720.0),
        What::Shape(ShapeKind::Image) => 480.0,
        What::Link | What::Note | What::View | What::Doc => 520.0,
    }
}

/// A session's run: its status, and since when it's been running.
#[derive(Debug, Clone, Copy)]
struct Run {
    status: SessionStatus,
    since: Option<Instant>,
}

/// A message running from one session to another (MOTION-044).
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub from: String,
    pub to: String,
    /// When it sets off: later than now for one queued behind another.
    pub at: Instant,
    /// The first between them: the line between them draws in behind it.
    pub opens: bool,
}

/// RAIL-110: a ticket leaving a rail along an arrow: moved on, or a copy
/// made of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Transit {
    /// The ticket that arrives (a copy's own id).
    pub ticket: String,
    pub from_rail: String,
    pub to_rail: String,
    /// The arrow it rides.
    pub link: String,
    /// A copy: the original stays where it was, so nothing folds there.
    pub copy: bool,
    /// When it sets off.
    pub at: Instant,
    pub ride_ms: f64,
}

/// Where a ticket in transit is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Leg {
    /// Its chip folding to its pill where it was, 0…1 (0 while it waits
    /// to set off).
    Fold(f32),
    /// Its pill along the arrow, 0…1 (linear).
    Ride(f32),
    /// Unfolding into its chip in the next rail, 0…1.
    Unfold(f32),
}

impl Transit {
    fn fold_ms(&self) -> f64 {
        if self.copy { 0.0 } else { FOLD_MS }
    }

    fn end_ms(&self) -> f64 {
        self.fold_ms() + self.ride_ms + UNFOLD_MS
    }

    /// Where it is at `now`; None once it has arrived.
    pub fn leg(&self, now: Instant) -> Option<Leg> {
        if now < self.at {
            return Some(Leg::Fold(0.0));
        }
        let ms = since(self.at, now);
        let fold = self.fold_ms();
        if ms < fold {
            Some(Leg::Fold((ms / fold) as f32))
        } else if ms < fold + self.ride_ms {
            Some(Leg::Ride(((ms - fold) / self.ride_ms) as f32))
        } else if ms < self.end_ms() {
            Some(Leg::Unfold(((ms - fold - self.ride_ms) / UNFOLD_MS) as f32))
        } else {
            None
        }
    }

    /// Milliseconds since its fold ended (negative before), for its place
    /// fading in on the rail it left (RAIL-111).
    pub fn since_fold(&self, now: Instant) -> f64 {
        if now < self.at {
            return -self.fold_ms();
        }
        since(self.at, now) - self.fold_ms()
    }
}

/// Something new from Claude, waiting to be put in its session's drawing.
struct New {
    id: String,
    what: What,
    created_at: f64,
    text: String,
}

/// The board's moments.
#[derive(Default)]
pub struct Moments {
    /// Seen a board yet: what's on the first one was already there.
    seeded: bool,
    known: HashSet<String>,
    pops: HashMap<String, Instant>,
    /// Made by hand: no pop when it comes in (it may come in later, from the store).
    hushed: HashSet<String>,
    runs: HashMap<String, Run>,
    lifts: HashMap<String, Instant>,
    rings: HashMap<String, Instant>,
    pulses: HashMap<String, Instant>,
    /// Scheduled actions' runs that just came out beside their tile
    /// (SCHED-037), and goals' sessions that were just checked in on (GOAL-035).
    starts: HashMap<String, Instant>,
    /// How many check-ins each goal has had, to see a new one.
    check_ins: HashMap<String, u32>,
    pub drawings: Vec<Drawing>,
    /// Messages between sessions seen so far, and the pairs that talked.
    talks: HashSet<String>,
    pairs: HashSet<(String, String)>,
    messages: Vec<Message>,
    /// RAIL-110: the rail each ticket was on in the board seen last (none
    /// before the first), and the tickets in transit.
    ticket_rails: Option<HashMap<String, String>>,
    transits: Vec<Transit>,
}

impl Moments {
    /// Forgets the board: the next one's things were already there.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Takes in the board as rebuilt. `now_ms` is the wall clock things are
    /// stamped with; `still` (parity shots, reduced motion) notes what's
    /// there without marking anything; `rect_of` finds a node's box.
    pub fn observe(
        &mut self,
        board: &BoardSnapshot,
        now: Instant,
        now_ms: f64,
        still: bool,
        rect_of: &dyn Fn(&str) -> Option<Rect>,
    ) {
        let mut ids: HashSet<String> = HashSet::new();
        ids.extend(board.cards.iter().map(|c| c.node.session_id.clone()));
        ids.extend(board.shapes.iter().map(|s| s.id.clone()));
        ids.extend(board.links.iter().map(|l| l.id.clone()));
        ids.extend(board.notes.iter().map(|n| n.id.clone()));
        ids.extend(board.views.iter().map(|v| v.id.clone()));
        ids.extend(board.docs.iter().map(|d| d.id.clone()));
        ids.extend(board.consultants.iter().map(|c| c.id.clone()));
        let first = !self.seeded;
        self.seeded = true;
        if !first && !still {
            self.arrivals(board, &ids, now, now_ms, rect_of);
            // GOAL-035: a light runs from a goal to its session at a check-in.
            for goal in &board.goals {
                if self.check_ins.get(&goal.id).is_some_and(|n| *n < goal.check_ins) {
                    self.starts.insert(goal.session_id.clone(), now);
                }
            }
            // SCHED-037: a light runs from a tile to its new run.
            for card in &board.cards {
                let id = &card.node.session_id;
                let tiled = card
                    .node
                    .run_of
                    .as_ref()
                    .is_some_and(|r| board.tiles.iter().any(|t| &t.id == r));
                if tiled && !self.known.contains(id) {
                    self.starts.insert(id.clone(), now);
                }
            }
        }
        self.known = ids;
        self.check_ins = board.goals.iter().map(|g| (g.id.clone(), g.check_ins)).collect();
        self.statuses(board, now, first || still);
        self.talks(board, now, now_ms, first || still);
    }

    /// MOTION-044: a message one session just sent another runs from its
    /// card to the other's. Only ones sent in the last 15s: older ones were
    /// there before (a board opened later, a transcript read late).
    fn talks(&mut self, board: &BoardSnapshot, now: Instant, now_ms: f64, still: bool) {
        for talk in &board.talks {
            let pair = if talk.from < talk.to {
                (talk.from.clone(), talk.to.clone())
            } else {
                (talk.to.clone(), talk.from.clone())
            };
            let opens = self.pairs.insert(pair.clone());
            if !self.talks.insert(talk.id.clone())
                || still
                || (now_ms - talk.at).abs() >= FRESH_MS
                || self.messages.len() >= MAX_MESSAGES
            {
                continue;
            }
            // One after another between the same two, after any still running.
            let at = self
                .messages
                .iter()
                .filter(|m| (m.from == pair.0 && m.to == pair.1) || (m.from == pair.1 && m.to == pair.0))
                .map(|m| m.at + Duration::from_millis(MESSAGE_GAP_MS))
                .max()
                .map_or(now, |next| next.max(now));
            self.messages.push(Message {
                from: talk.from.clone(),
                to: talk.to.clone(),
                at,
                opens,
            });
        }
    }

    fn arrivals(
        &mut self,
        board: &BoardSnapshot,
        ids: &HashSet<String>,
        now: Instant,
        now_ms: f64,
        rect_of: &dyn Fn(&str) -> Option<Rect>,
    ) {
        let fresh = |created_at: f64| (now_ms - created_at).abs() < FRESH_MS;
        let mut batches: Vec<(String, Vec<New>)> = Vec::new();
        let mut add = |session: &str, new: New| match batches.iter_mut().find(|(s, _)| s == session) {
            Some((_, items)) => items.push(new),
            None => batches.push((session.to_owned(), vec![new])),
        };
        let mut pops: Vec<String> = Vec::new();
        let is_new = |id: &str| ids.contains(id) && !self.known.contains(id);
        for s in board.shapes.iter().filter(|s| is_new(&s.id)) {
            match &s.by {
                Some(by) if fresh(s.created_at) => add(
                    by,
                    New {
                        id: s.id.clone(),
                        what: What::Shape(s.kind),
                        created_at: s.created_at,
                        text: s.text.clone(),
                    },
                ),
                _ => pops.push(s.id.clone()),
            }
        }
        // A link the user drew is drawn by their hand; one Claude drew is drawn.
        for l in board.links.iter().filter(|l| is_new(&l.id)) {
            if let Some(by) = &l.by
                && fresh(l.created_at)
            {
                add(
                    by,
                    New {
                        id: l.id.clone(),
                        what: What::Link,
                        created_at: l.created_at,
                        text: String::new(),
                    },
                );
            }
        }
        for n in board.notes.iter().filter(|n| is_new(&n.id)) {
            match &n.from {
                Some(from) if fresh(n.created_at) => add(
                    from,
                    New {
                        id: n.id.clone(),
                        what: What::Note,
                        created_at: n.created_at,
                        text: String::new(),
                    },
                ),
                _ => pops.push(n.id.clone()),
            }
        }
        for v in board.views.iter().filter(|v| is_new(&v.id)) {
            match &v.from {
                Some(from) if fresh(v.created_at) => add(
                    from,
                    New {
                        id: v.id.clone(),
                        what: What::View,
                        created_at: v.created_at,
                        text: String::new(),
                    },
                ),
                // A live page can't scale with its card (D3): one pops only before it has a page.
                _ if v.version == 0 => pops.push(v.id.clone()),
                _ => {}
            }
        }
        // DOC-026: a doc a session put up is put down as a note is; any
        // other pops in.
        for d in board.docs.iter().filter(|d| is_new(&d.id)) {
            match &d.from {
                Some(from) if fresh(d.created_at) => add(
                    from,
                    New {
                        id: d.id.clone(),
                        what: What::Doc,
                        created_at: d.created_at,
                        text: String::new(),
                    },
                ),
                _ => pops.push(d.id.clone()),
            }
        }
        for c in board
            .cards
            .iter()
            .filter(|c| !c.node.archived && is_new(&c.node.session_id))
        {
            pops.push(c.node.session_id.clone());
        }
        // CONS-055: a consultant's card pops in as a card does.
        pops.extend(board.consultants.iter().filter(|c| is_new(&c.id)).map(|c| c.id.clone()));
        for (session, mut items) in batches {
            if items.len() > MAX_DRAWN {
                pops.extend(items.into_iter().filter(|n| n.what != What::Link).map(|n| n.id));
                continue;
            }
            // Oldest first; things before the links that join them.
            items.sort_by(|a, b| {
                a.created_at
                    .partial_cmp(&b.created_at)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then((a.what == What::Link).cmp(&(b.what == What::Link)))
            });
            let card = board.cards.iter().find(|c| c.node.session_id == session);
            let title = card.map_or_else(
                || {
                    board
                        .notes
                        .iter()
                        .find(|n| n.from.as_deref() == Some(session.as_str()))
                        .and_then(|n| n.from_title.clone())
                        .unwrap_or_else(|| "Claude".to_owned())
                },
                present::title,
            );
            let origin = card
                .filter(|c| !c.node.archived)
                .and_then(|c| rect_of(&c.node.session_id))
                .map(|r| Point {
                    x: r.x + 24.0,
                    y: r.y + 20.0,
                });
            self.draw(&session, title, origin, items, now);
        }
        let crowd = pops.len() > MAX_POPS;
        for id in pops {
            if !self.hushed.remove(&id) && !crowd {
                self.pops.insert(id, now);
            }
        }
    }

    /// Puts things in `session`'s drawing: after what it's drawing now, or
    /// in a new one from its card.
    fn draw(&mut self, session: &str, title: String, origin: Option<Point>, items: Vec<New>, now: Instant) {
        let pace: f64 = items
            .iter()
            .enumerate()
            .map(|(i, n)| if i == 0 { FIRST_TRAVEL_MS } else { TRAVEL_MS } + draw_ms(n.what, &n.text))
            .sum();
        let k = (BUDGET_MS / pace.max(1.0)).clamp(FASTEST, 1.0);
        let running = self
            .drawings
            .iter()
            .position(|d| d.session == session && d.ms(now) < d.end_ms());
        let (index, mut at, mut first) = match running {
            Some(i) => {
                let d = &self.drawings[i];
                let last = d.steps.last().map_or(0.0, |s| s.draw.1);
                (i, last.max(d.ms(now)), false)
            }
            None => {
                self.drawings.retain(|d| d.session != session);
                self.drawings.push(Drawing {
                    session: session.to_owned(),
                    title,
                    origin,
                    start: now,
                    steps: Vec::new(),
                });
                (self.drawings.len() - 1, 0.0, true)
            }
        };
        let drawing = &mut self.drawings[index];
        for n in items {
            let travel = k * if first { FIRST_TRAVEL_MS } else { TRAVEL_MS };
            first = false;
            let draw = k * draw_ms(n.what, &n.text);
            drawing.steps.push(Step {
                id: n.id,
                what: n.what,
                travel: (at, at + travel),
                draw: (at + travel, at + travel + draw),
            });
            at += travel + draw;
        }
    }

    fn statuses(&mut self, board: &BoardSnapshot, now: Instant, still: bool) {
        let mut seen = HashSet::new();
        for card in board.cards.iter().filter(|c| !c.node.archived) {
            let id = &card.node.session_id;
            seen.insert(id.clone());
            let status = card.status;
            let Some(run) = self.runs.get(id).copied() else {
                let since = (status != SessionStatus::Done).then_some(now);
                self.runs.insert(id.clone(), Run { status, since });
                continue;
            };
            if run.status == status {
                continue;
            }
            let ran = run.since.is_some_and(|s| now.duration_since(s) >= LONG_RUN);
            if !still {
                match (run.status, status) {
                    (SessionStatus::Working, SessionStatus::Waiting) => {
                        self.lifts.insert(id.clone(), now);
                    }
                    (_, SessionStatus::Done) => {
                        if ran && !present::is_expanded(card) {
                            self.rings.insert(id.clone(), now);
                        }
                        self.pulses.insert(id.clone(), now);
                    }
                    _ => {}
                }
            }
            let since = match status {
                SessionStatus::Done => None,
                _ => run.since.or(Some(now)),
            };
            self.runs.insert(id.clone(), Run { status, since });
        }
        self.runs.retain(|id, _| seen.contains(id));
    }

    /// Something the user is making by hand, which shows as they make it:
    /// no pop (a shape drawn corner to corner, a sheet dragged off the pad).
    pub fn hush(&mut self, id: &str) {
        if self.pops.remove(id).is_none() && !self.known.contains(id) {
            self.hushed.insert(id.to_owned());
        }
    }

    /// Drops what's over.
    pub fn tick(&mut self, now: Instant) {
        let within = |at: &Instant, ms: f64| since(*at, now) < ms;
        self.pops.retain(|_, at| within(at, POP_MS));
        self.lifts.retain(|_, at| within(at, LIFT_MS));
        self.rings.retain(|_, at| within(at, RING_MS));
        self.pulses.retain(|_, at| within(at, PULSE_MS));
        self.starts.retain(|_, at| within(at, PULSE_MS));
        self.messages.retain(|m| within(&m.at, PULSE_MS));
        self.drawings.retain(|d| d.ms(now) < d.end_ms());
        self.transits.retain(|t| t.leg(now).is_some());
    }

    /// Something is moving: the board wants the next frame.
    pub fn active(&self) -> bool {
        !(self.pops.is_empty()
            && self.lifts.is_empty()
            && self.rings.is_empty()
            && self.pulses.is_empty()
            && self.starts.is_empty()
            && self.messages.is_empty()
            && self.drawings.is_empty()
            && self.transits.is_empty())
    }

    /// RAIL-110: tickets that left a rail along an arrow since the board
    /// seen last: one whose rail changed, or a new copy, where an arrow
    /// runs from the rail it (or its original) was on to the one it's on.
    /// With no arrow between them it just appears (RAIL-113), and what was
    /// already there when the board opened stays put. `link_len` is how
    /// long an arrow is drawn, in board units.
    pub fn observe_transits(
        &mut self,
        board: &BoardSnapshot,
        now: Instant,
        still: bool,
        link_len: &dyn Fn(&str) -> Option<f64>,
    ) {
        let rails: HashMap<String, String> = board.tickets.iter().map(|t| (t.id.clone(), t.rail.clone())).collect();
        let Some(before) = self.ticket_rails.replace(rails) else {
            return;
        };
        if still {
            return;
        }
        for ticket in &board.tickets {
            let left = match before.get(&ticket.id) {
                Some(old) => (old != &ticket.rail).then(|| (old.clone(), false)),
                None => ticket
                    .copied_from
                    .as_deref()
                    .and_then(|o| board.tickets.iter().find(|t| t.id == o))
                    .map(|o| (o.rail.clone(), true)),
            };
            let Some((from, copy)) = left.filter(|(from, _)| from != &ticket.rail) else {
                continue;
            };
            let Some(link) = board.links.iter().find(|l| {
                l.from.node.as_deref() == Some(from.as_str()) && l.to.node.as_deref() == Some(ticket.rail.as_str())
            }) else {
                continue;
            };
            let ride_ms = (link_len(&link.id).unwrap_or(0.0) * 1.1).clamp(RIDE_MIN_MS, RIDE_MAX_MS);
            let at = self
                .transits
                .iter()
                .filter(|t| t.from_rail == from)
                .map(|t| t.at + Duration::from_millis(TRANSIT_GAP_MS))
                .max()
                .map_or(now, |next| next.max(now));
            self.transits.retain(|t| t.ticket != ticket.id);
            self.transits.push(Transit {
                ticket: ticket.id.clone(),
                from_rail: from,
                to_rail: ticket.rail.clone(),
                link: link.id.clone(),
                copy,
                at,
                ride_ms,
            });
        }
    }

    /// TICKET-027: a ticket the user carried to `rail` by hand, which
    /// glides there itself: it doesn't ride an arrow (RAIL-110).
    pub fn carried(&mut self, ticket: &str, rail: &str) {
        if let Some(rails) = self.ticket_rails.as_mut() {
            rails.insert(ticket.to_owned(), rail.to_owned());
        }
        self.transits.retain(|t| t.ticket != ticket);
    }

    /// RAIL-110: the ticket's transit, while it's under way.
    pub fn transit(&self, ticket: &str) -> Option<&Transit> {
        self.transits.iter().find(|t| t.ticket == ticket)
    }

    /// RAIL-112: the tickets in transit and where each is.
    pub fn transits(&self, now: Instant) -> impl Iterator<Item = (&Transit, Leg)> {
        self.transits.iter().filter_map(move |t| t.leg(now).map(|l| (t, l)))
    }

    /// Where `id` is in its arrival; None once it's simply there.
    pub fn arrival(&self, id: &str, now: Instant) -> Option<Arrival> {
        for d in &self.drawings {
            if let Some(s) = d.steps.iter().find(|s| s.id == id) {
                let ms = d.ms(now);
                if ms < s.draw.0 {
                    return Some(Arrival::Waiting);
                }
                if ms < s.draw.1 {
                    let p = (ms - s.draw.0) / (s.draw.1 - s.draw.0).max(1.0);
                    return Some(Arrival::Drawing(p as f32));
                }
                return None;
            }
        }
        let at = self.pops.get(id)?;
        let p = since(*at, now) / POP_MS;
        (p < 1.0).then_some(Arrival::Pop(p as f32))
    }

    /// How far a card is raised (board units, up negative): a quick raise,
    /// then down on the spring (MOTION-013).
    pub fn lift(&self, id: &str, now: Instant) -> f32 {
        let Some(at) = self.lifts.get(id) else { return 0.0 };
        let t = (since(*at, now) / LIFT_MS) as f32;
        lift_at(t)
    }

    /// The ring round a card whose long run just finished: 0…1 through it.
    pub fn ring(&self, id: &str, now: Instant) -> Option<f32> {
        let at = self.rings.get(id)?;
        let t = since(*at, now) / RING_MS;
        (t < 1.0).then_some(t as f32)
    }

    /// The pulse from a session that just finished up its lineage edges, in
    /// ms since it set off.
    pub fn pulse(&self, child: &str, now: Instant) -> Option<f64> {
        let at = self.pulses.get(child)?;
        let ms = since(*at, now);
        (ms < PULSE_MS).then_some(ms)
    }

    /// The light from a tile to the run that just came out beside it, in ms
    /// since it set off (SCHED-037).
    pub fn start(&self, run: &str, now: Instant) -> Option<f64> {
        let at = self.starts.get(run)?;
        let ms = since(*at, now);
        (ms < PULSE_MS).then_some(ms)
    }

    /// The messages running between sessions now (MOTION-044), each with
    /// the ms since it set off.
    pub fn messages(&self, now: Instant) -> impl Iterator<Item = (&Message, f64)> {
        self.messages
            .iter()
            .filter(move |m| m.at <= now)
            .map(move |m| (m, since(m.at, now)))
            .filter(|(_, ms)| *ms < PULSE_MS)
    }
}

/// Milliseconds from `at` to `now` on the moments' clock.
pub fn since(at: Instant, now: Instant) -> f64 {
    now.saturating_duration_since(at).as_secs_f64() * 1000.0
}

/// The lift at `t` (0…1): up in the first fifth on `--ease-out`, then back
/// down on `--ease-spring`, which overshoots below rest and settles.
pub fn lift_at(t: f32) -> f32 {
    use crate::theme::motion::{ease_out, ease_spring};
    if t >= 1.0 {
        0.0
    } else if t < 0.2 {
        -LIFT_UP * ease_out(t / 0.2)
    } else {
        -LIFT_UP * (1.0 - ease_spring((t - 0.2) / 0.8))
    }
}

/// The ring's turn (degrees) and opacity at `t` (0…1): once round, in over
/// the first 15%, out over the last 35%.
pub fn ring_at(t: f32) -> (f64, f32) {
    use crate::theme::motion::{ease_in_out, ease_out};
    let angle = 360.0 * f64::from(ease_in_out(t));
    let opacity = if t < 0.15 {
        ease_out(t / 0.15)
    } else if t > 0.65 {
        1.0 - ease_in_out((t - 0.65) / 0.35)
    } else {
        1.0
    };
    (angle, opacity)
}

/// A pop at `t` (0…1): scale (on the spring) and opacity.
pub fn pop_at(t: f32) -> (f32, f32) {
    use crate::theme::motion::{ease_out, ease_spring};
    (0.9 + 0.1 * ease_spring(t), ease_out((t / 0.6).min(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::{BoardShape, InkColor};

    fn shape(id: &str, by: Option<&str>, created_at: f64) -> BoardShape {
        BoardShape {
            id: id.into(),
            kind: ShapeKind::Rect,
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 60.0,
            color: InkColor::Red,
            text: String::new(),
            image: None,
            by: by.map(str::to_owned),
            created_at,
            style: Default::default(),
            extra: serde_json::Map::new(),
        }
    }

    fn board(shapes: Vec<BoardShape>) -> BoardSnapshot {
        BoardSnapshot {
            project: nodus_domain::Project {
                id: "p".into(),
                name: "p".into(),
                repo_path: "/r".into(),
                color: nodus_domain::FolderColor::Blue,
                created_at: 0.0,
                opened_at: None,
                group_id: None,
                actions: None,
                focused: None,
                archived: None,
                server: None,
                worktrees: None,
                extra: serde_json::Map::new(),
            },
            cards: vec![],
            archive: Rect::default(),
            sections: vec![],
            notes: vec![],
            views: vec![],
            ink: vec![],
            shapes,
            links: vec![],
            groups: vec![],
            talks: vec![],
            tiles: vec![],
            goals: vec![],
            coordinator: None,
            rails: vec![],
            tickets: vec![],
            docs: vec![],
            consultants: vec![],
            consults: vec![],
            viewport: None,
            offline: false,
        }
    }

    #[test]
    fn what_was_there_first_doesnt_arrive() {
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe(&board(vec![shape("a", Some("s"), 1000.0)]), now, 1000.0, false, &|_| {
            None
        });
        assert_eq!(m.arrival("a", now), None);
        assert!(!m.active());
    }

    #[test]
    fn claude_draws_in_order_and_the_user_pops() {
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe(&board(vec![]), now, 1000.0, false, &|_| None);
        let next = board(vec![
            shape("one", Some("s"), 1000.0),
            shape("two", Some("s"), 1001.0),
            shape("mine", None, 1001.0),
            shape("old", Some("s"), -20_000.0),
        ]);
        m.observe(&next, now, 1002.0, false, &|_| None);
        assert_eq!(m.drawings.len(), 1);
        assert_eq!(m.arrival("one", now), Some(Arrival::Waiting));
        assert_eq!(m.arrival("two", now), Some(Arrival::Waiting));
        assert_eq!(m.arrival("mine", now), Some(Arrival::Pop(0.0)));
        // ⌘Z bringing back something Claude drew long ago pops.
        assert_eq!(m.arrival("old", now), Some(Arrival::Pop(0.0)));
        let d = &m.drawings[0];
        assert!(d.steps[0].draw.1 <= d.steps[1].travel.0);
        let mid = now + Duration::from_millis((d.steps[0].draw.0 + 10.0) as u64);
        assert!(matches!(m.arrival("one", mid), Some(Arrival::Drawing(_))));
        assert_eq!(m.arrival("two", mid), Some(Arrival::Waiting));
        let done = now + Duration::from_secs(10);
        m.tick(done);
        assert!(!m.active());
        assert_eq!(m.arrival("one", done), None);
    }

    #[test]
    fn doc_026_a_sessions_doc_is_put_down_and_the_users_pops() {
        let doc = |id: &str, from: Option<&str>| -> nodus_domain::BoardDoc {
            serde_json::from_value(serde_json::json!({
                "id": id, "path": format!("{id}.md"), "x": 0, "y": 0, "from": from, "createdAt": 1000,
            }))
            .unwrap()
        };
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe(&board(vec![]), now, 1000.0, false, &|_| None);
        let mut next = board(vec![]);
        next.docs = vec![doc("spec", Some("s")), doc("dropped", None)];
        m.observe(&next, now, 1002.0, false, &|_| None);
        assert_eq!(m.drawings.len(), 1);
        assert_eq!(m.drawings[0].steps[0].what, What::Doc);
        assert_eq!(m.arrival("spec", now), Some(Arrival::Waiting));
        assert_eq!(m.arrival("dropped", now), Some(Arrival::Pop(0.0)));
    }

    #[test]
    fn a_big_drawing_keeps_to_its_budget() {
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe(&board(vec![]), now, 0.0, false, &|_| None);
        let many: Vec<BoardShape> = (0..30)
            .map(|i| shape(&format!("s{i}"), Some("s"), f64::from(i)))
            .collect();
        m.observe(&board(many), now, 30.0, false, &|_| None);
        // 30 × (300 + 680) + 120 at its own pace; drawn at the fastest.
        let end = m.drawings[0].steps.last().map(|s| s.draw.1).unwrap_or_default();
        assert!((end - 29_520.0 * FASTEST).abs() < 1.0, "{end}");
        let too_many: Vec<BoardShape> = (0..50).map(|i| shape(&format!("t{i}"), Some("u"), 40.0)).collect();
        m.observe(&board(too_many), now, 40.0, false, &|_| None);
        assert!(m.drawings.iter().all(|d| d.session != "u"));
        // Fifty at once is a crowd: they just appear.
        assert_eq!(m.arrival("t0", now), None);
    }

    #[test]
    fn still_boards_mark_nothing() {
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe(&board(vec![]), now, 0.0, true, &|_| None);
        m.observe(&board(vec![shape("a", Some("s"), 0.0)]), now, 0.0, true, &|_| None);
        assert!(!m.active());
    }

    fn talk(id: &str, from: &str, to: &str, at: f64) -> nodus_domain::BoardTalk {
        nodus_domain::BoardTalk {
            id: id.into(),
            from: from.into(),
            to: to.into(),
            at,
        }
    }

    #[test]
    fn a_message_runs_from_one_session_to_the_other() {
        let mut m = Moments::default();
        let now = Instant::now();
        let old = BoardSnapshot {
            talks: vec![talk("m0", "a", "b", 0.0)],
            ..board(vec![])
        };
        m.observe(&old, now, 100_000.0, false, &|_| None);
        assert_eq!(m.messages(now).count(), 0, "what was said before the board opened");
        let next = BoardSnapshot {
            talks: vec![
                talk("m0", "a", "b", 0.0),
                talk("m1", "b", "a", 99_000.0),
                talk("m2", "b", "a", 99_500.0),
                talk("m3", "a", "c", 99_600.0),
                // Read late: long since sent.
                talk("m4", "c", "b", 10_000.0),
            ],
            ..board(vec![])
        };
        m.observe(&next, now, 100_000.0, false, &|_| None);
        let running: Vec<(&str, &str, bool)> = m
            .messages(now)
            .map(|(msg, _)| (msg.from.as_str(), msg.to.as_str(), msg.opens))
            .collect();
        assert_eq!(running, vec![("b", "a", false), ("a", "c", true)]);
        // The second between a and b waits its turn behind the first.
        let later = now + Duration::from_millis(MESSAGE_GAP_MS);
        assert_eq!(m.messages(later).count(), 3);
        m.observe(&next, later, 100_300.0, false, &|_| None);
        assert_eq!(m.messages(later).count(), 3, "each message runs once");
        let done = now + Duration::from_secs(5);
        m.tick(done);
        assert!(!m.active());
    }

    fn ticket(id: &str, rail: &str, copied_from: Option<&str>) -> nodus_domain::BoardTicket {
        serde_json::from_value(serde_json::json!({
            "id": id, "number": 1, "title": "T", "brief": "B", "source": { "kind": "you" },
            "rail": rail, "status": "waiting", "since": 0, "createdAt": 0, "copiedFrom": copied_from,
        }))
        .unwrap()
    }

    fn arrow(id: &str, from: &str, to: &str) -> nodus_domain::BoardLink {
        serde_json::from_value(serde_json::json!({
            "id": id, "from": { "node": from, "x": 0, "y": 0 }, "to": { "node": to, "x": 0, "y": 0 },
            "color": "graphite", "label": "", "createdAt": 0,
        }))
        .unwrap()
    }

    fn rails(tickets: Vec<nodus_domain::BoardTicket>, links: Vec<nodus_domain::BoardLink>) -> BoardSnapshot {
        BoardSnapshot {
            tickets,
            links,
            ..board(vec![])
        }
    }

    #[test]
    fn ticket_027_a_ticket_carried_by_hand_rides_no_arrow() {
        let mut m = Moments::default();
        let now = Instant::now();
        let links = vec![arrow("l", "code", "review")];
        m.observe_transits(
            &rails(vec![ticket("t", "code", None)], links.clone()),
            now,
            false,
            &|_| None,
        );
        m.carried("t", "review");
        m.observe_transits(&rails(vec![ticket("t", "review", None)], links), now, false, &|_| {
            Some(1000.0)
        });
        assert!(m.transit("t").is_none());
    }

    #[test]
    fn rail_110_a_ticket_moved_along_an_arrow_travels() {
        let mut m = Moments::default();
        let now = Instant::now();
        let link = arrow("l", "code", "review");
        m.observe_transits(
            &rails(vec![ticket("t", "code", None)], vec![link.clone()]),
            now,
            false,
            &|_| None,
        );
        assert!(
            m.transit("t").is_none(),
            "what was there when the board opened stays put"
        );
        let moved = rails(
            vec![ticket("t", "code", None), ticket("u", "code", None)],
            vec![link.clone()],
        );
        m.observe_transits(&moved, now, false, &|_| None);
        let moved = rails(
            vec![ticket("t", "review", None), ticket("u", "review", None)],
            vec![link],
        );
        m.observe_transits(&moved, now, false, &|_| Some(1000.0));
        let t = m.transit("t").cloned().unwrap();
        assert_eq!(
            (t.from_rail.as_str(), t.to_rail.as_str(), t.link.as_str(), t.copy),
            ("code", "review", "l", false)
        );
        assert_eq!(t.ride_ms, 1100.0);
        assert_eq!(t.leg(now), Some(Leg::Fold(0.0)));
        let ride = now + Duration::from_millis(160 + 550);
        assert!(matches!(t.leg(ride), Some(Leg::Ride(p)) if (p - 0.5).abs() < 0.01));
        assert!(matches!(
            t.leg(now + Duration::from_millis(160 + 1100 + 100)),
            Some(Leg::Unfold(_))
        ));
        assert_eq!(t.leg(now + Duration::from_millis(160 + 1100 + 200)), None);
        // RAIL-111: the second leaving the same rail sets off 120 ms later.
        let u = m.transit("u").unwrap();
        assert_eq!(u.at.duration_since(t.at), Duration::from_millis(120));
        assert!(m.active());
        m.tick(now + Duration::from_secs(5));
        assert!(!m.active());
    }

    #[test]
    fn rail_110_a_copy_travels_from_its_originals_rail() {
        let mut m = Moments::default();
        let now = Instant::now();
        let links = vec![arrow("a", "code", "review"), arrow("b", "code", "docs")];
        m.observe_transits(
            &rails(vec![ticket("t", "code", None)], links.clone()),
            now,
            false,
            &|_| None,
        );
        let copied = rails(
            vec![
                ticket("t", "code", None),
                ticket("c1", "review", Some("t")),
                ticket("c2", "docs", Some("t")),
            ],
            links,
        );
        m.observe_transits(&copied, now, false, &|_| Some(10.0));
        let c1 = m.transit("c1").unwrap();
        assert!(c1.copy && c1.link == "a" && c1.ride_ms == 480.0);
        assert_eq!(
            c1.leg(now),
            Some(Leg::Ride(0.0)),
            "a copy doesn't fold: its original stays"
        );
        assert_eq!(m.transit("c2").unwrap().link, "b");
        assert!(m.transit("t").is_none());
    }

    #[test]
    fn rail_113_with_no_arrow_it_just_appears() {
        let mut m = Moments::default();
        let now = Instant::now();
        m.observe_transits(&rails(vec![ticket("t", "code", None)], vec![]), now, false, &|_| None);
        m.observe_transits(&rails(vec![ticket("t", "review", None)], vec![]), now, false, &|_| None);
        assert!(m.transit("t").is_none());
        // Nor while the board is drawn still.
        let link = arrow("l", "review", "release");
        m.observe_transits(
            &rails(vec![ticket("t", "release", None)], vec![link]),
            now,
            true,
            &|_| None,
        );
        assert!(m.transit("t").is_none());
    }

    #[test]
    fn lifts_and_settles() {
        assert_eq!(lift_at(0.0), 0.0);
        assert!((lift_at(0.2) + LIFT_UP).abs() < 1e-4);
        assert!(
            (0..100).any(|i| lift_at(0.2 + i as f32 * 0.008) > 0.0),
            "the spring overshoots"
        );
        assert_eq!(lift_at(1.0), 0.0);
        let (a, o) = ring_at(1.0);
        assert!((a - 360.0).abs() < 1e-6 && o.abs() < 1e-5);
        assert_eq!(pop_at(1.0), (1.0, 1.0));
    }
}
