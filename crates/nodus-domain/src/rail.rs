//! Rails (spec 23): work queues on the board that run tickets. A rail's
//! record and its tickets' sit on the board (`rails`, `tickets`); how a
//! session works for one is kept with the fields this version doesn't know
//! (`rail`, `ticket` in `extra`), as `inside` is (COORD-002).

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::board::{BoardNode, Rect};
use crate::coordinator::ReportDay;
use crate::hosted::{read, write};

string_enum! {
    /// A rail that only follows its rules, or one with a brain (RAIL-001).
    pub enum RailMode {
        Simple = "simple",
        Brain = "brain",
    }
}

string_enum! {
    /// What works a rail's tickets (RAIL-060, RAIL-068, RAIL-069): a fresh
    /// session for each, one session taking them in turn, or none at all.
    pub enum RailProcessor {
        Fresh = "fresh",
        Session = "session",
        None = "none",
    }
}

string_enum! {
    /// Who paused a rail (RAIL-090, RAIL-094).
    pub enum PauseWhy {
        You = "you",
        Limit = "limit",
    }
}

string_enum! {
    /// What a brain hears about its rail's tickets (RAIL-124).
    pub enum RailEventKind {
        Arrived = "arrived",
        Done = "done",
        Failed = "failed",
        NeedsYou = "needsYou",
    }
}

string_enum! {
    /// Where a ticket stands on its rail (TICKET-001).
    pub enum TicketStatus {
        Waiting = "waiting",
        Working = "working",
        Done = "done",
        NeedsYou = "needsYou",
    }
}

string_enum! {
    /// Where a ticket came from (TICKET-001).
    pub enum TicketSourceKind {
        You = "you",
        Note = "note",
        Session = "session",
        Rail = "rail",
    }
}

string_enum! {
    /// What a link from a rail to another rail does with a finished ticket
    /// (RAIL-004, RAIL-101).
    pub enum Transfer {
        Move = "move",
        Copy = "copy",
    }
}

/// Why a rail is paused, and till when (RAIL-001).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RailPause {
    pub why: PauseWhy,
    /// When the usage limit resets (ms); only for `limit`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
}

/// Something a rail's brain hasn't been told yet (RAIL-124).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RailEvent {
    pub at: f64,
    pub ticket_id: String,
    pub kind: RailEventKind,
    pub text: String,
}

/// A rail on the board (RAIL-001): a work queue that runs tickets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardRail {
    pub id: String,
    pub name: String,
    /// Its box, in board units. It's drawn taller when its diagram needs it
    /// (RAIL-029).
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub mode: RailMode,
    /// How many tickets run at once, 1…8.
    pub pace: u32,
    pub processor: RailProcessor,
    /// What it does with each ticket, in the user's words (RAIL-031).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
    /// The one session of a `session` rail (RAIL-068).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// Its brain's session (RAIL-121).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<RailPause>,
    /// Brain events not yet reported, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<RailEvent>,
    /// How many reports went to its brain on a local day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub today: Option<ReportDay>,
    /// Tickets that moved on whose places `Clear finished` took away
    /// (RAIL-033), oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cleared: Vec<String>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardRail {
    /// RAIL-002: a new rail's size.
    pub const W: f64 = 286.0;
    pub const H: f64 = 470.0;
    /// RAIL-001: the bounds of its box.
    pub const MIN_W: f64 = 200.0;
    pub const MIN_H: f64 = 240.0;
    pub const MAX_SIDE: f64 = 4000.0;
    /// RAIL-002: a new rail's pace; RAIL-001: the most it can have.
    pub const PACE: u32 = 2;
    pub const MAX_PACE: u32 = 8;
    /// RAIL-001: what a rail keeps, at most.
    pub const NAME_MAX: usize = 60;
    pub const JOB_MAX: usize = 2000;
    pub const MAX_PENDING: usize = 50;
    pub const MAX_CLEARED: usize = 2000;
    /// At most this many reports go to a brain on a day (RAIL-124).
    pub const MAX_A_DAY: u32 = 200;
    /// A board keeps at most this many rails.
    pub const MAX: usize = 50;
    /// RAIL-002: a new rail's name, and an empty name's.
    pub const NAME: &str = "Rail";

    /// RAIL-002: a new rail, simple, pace 2, a fresh session for each ticket.
    pub fn new(id: &str, name: &str, x: f64, y: f64, now: f64) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            x,
            y,
            w: Self::W,
            h: Self::H,
            mode: RailMode::Simple,
            pace: Self::PACE,
            processor: RailProcessor::Fresh,
            job: None,
            session_id: None,
            brain_id: None,
            paused: None,
            pending: Vec::new(),
            today: None,
            cleared: Vec::new(),
            created_at: now,
            extra: Map::new(),
        }
    }

    /// The box it was given; it's drawn at least this tall (RAIL-029).
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }
}

/// Where a ticket came from (TICKET-001): a session's id and title, or a
/// rail's id and name for a copy or a brain's split.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketSource {
    pub kind: TicketSourceKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

impl TicketSource {
    /// A source with nothing but its kind: the user's, a sticky note's.
    pub fn of(kind: TicketSourceKind) -> Self {
        Self {
            kind,
            id: None,
            title: None,
        }
    }

    /// A session's or a rail's, with its id and title.
    pub fn from(kind: TicketSourceKind, id: &str, title: &str) -> Self {
        Self {
            kind,
            id: Some(id.to_owned()),
            title: Some(title.to_owned()),
        }
    }
}

/// How one of a ticket's checks went, as its session reported (RAIL-133).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketCheck {
    pub check: String,
    pub passed: bool,
}

/// What a ticket's session last reported with `finish_ticket` (RAIL-063).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketReport {
    pub at: f64,
    pub done: bool,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<TicketCheck>,
    /// Its pull requests' URLs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<String>,
}

/// What a ticket has come to so far, kept as it moves (TICKET-001).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TicketResults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Its pull requests' URLs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prs: Vec<String>,
}

impl TicketResults {
    pub fn is_empty(&self) -> bool {
        self.summary.is_none() && self.prs.is_empty()
    }
}

/// How long a ticket worked on a rail it was done on (RAIL-055).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkTime {
    pub rail: String,
    /// How long it worked there (ms).
    pub ms: f64,
    /// When it was done there (ms).
    pub at: f64,
}

/// A ticket's time at work, apart from its time waiting (RAIL-055).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketWork {
    /// While it works: when it started working on its rail, or went on
    /// after waiting for the user (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<f64>,
    /// How long it worked on its rail before that (ms).
    #[serde(default, skip_serializing_if = "is_no_time")]
    pub worked: f64,
    /// How long its work took on each rail it was done on, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub took: Vec<WorkTime>,
}

fn is_no_time(ms: &f64) -> bool {
    *ms <= 0.0
}

impl TicketWork {
    /// At most this many of `took` are kept, the oldest dropped first.
    pub const MAX_TOOK: usize = 20;

    pub fn is_empty(&self) -> bool {
        self.started_at.is_none() && is_no_time(&self.worked) && self.took.is_empty()
    }

    /// It starts working on its rail, or goes on: its clock runs from `now`.
    pub fn start(&mut self, now: f64) {
        self.started_at = Some(now);
    }

    /// It works on: its clock runs from `now` unless it runs already.
    pub fn go_on(&mut self, now: f64) {
        self.started_at.get_or_insert(now);
    }

    /// It stops working to wait for the user: the time since it started is
    /// added to `worked`.
    pub fn stop(&mut self, now: f64) {
        if let Some(at) = self.started_at.take() {
            self.worked += (now - at).max(0.0);
        }
    }

    /// How long it has worked on its rail by `now`.
    pub fn so_far(&self, now: f64) -> f64 {
        self.worked + self.started_at.map_or(0.0, |at| (now - at).max(0.0))
    }

    /// Done on `rail` at `now`: how long it worked there goes into `took`,
    /// when it worked there at all, and its clock is cleared.
    pub fn done(&mut self, rail: &str, now: f64) {
        if self.started_at.is_some() || !is_no_time(&self.worked) {
            self.took.push(WorkTime {
                rail: rail.to_owned(),
                ms: self.so_far(now),
                at: now,
            });
            let over = self.took.len().saturating_sub(Self::MAX_TOOK);
            self.took.drain(..over);
        }
        self.clear();
    }

    /// Its time on the rail it's on is forgotten, as it moves on; what it
    /// took on rails it was done on stays.
    pub fn clear(&mut self) {
        self.started_at = None;
        self.worked = 0.0;
    }
}

/// A ticket's own checkout (RAIL-071): `base` is the branch its pull
/// request goes into.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketWorktree {
    pub path: String,
    pub branch: String,
    pub base: String,
}

/// A ticket on a rail (TICKET-001): the work, and how it has gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardTicket {
    pub id: String,
    /// Its number on the board, shown `T-41` (TICKET-002).
    pub number: u32,
    pub title: String,
    /// The prompt.
    pub brief: String,
    /// The checks that say it's done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub done_when: Vec<String>,
    /// The tickets it waits for, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The needs a rail's brain set, each with its reason.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub brain_needs: IndexMap<String, String>,
    /// Spec IDs and file paths it's about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    pub source: TicketSource,
    /// The rail it's on.
    pub rail: String,
    pub status: TicketStatus,
    /// When it came onto its rail (ms).
    pub since: f64,
    /// On a rail with a brain, the brain has looked at it (RAIL-123).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub looked: bool,
    /// Its tries on this rail, 0…2.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tries: u32,
    /// Why it needs the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<TicketReport>,
    #[serde(default, skip_serializing_if = "TicketResults::is_empty")]
    pub results: TicketResults,
    /// Every session that has worked on it, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sessions: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<TicketWorktree>,
    /// The ticket it's a copy of (RAIL-104).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copied_from: Option<String>,
    /// The rails it has been done on, in order, each once in a row.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<String>,
    /// A dropped session's next step (TICKET-015).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// When it was last done (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<f64>,
    /// How long it has worked, apart from waiting (RAIL-055).
    #[serde(default, skip_serializing_if = "TicketWork::is_empty")]
    pub work: TicketWork,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

impl BoardTicket {
    /// TICKET-001: what a ticket keeps, at most, in UTF-16 units.
    pub const TITLE_MAX: usize = 80;
    pub const BRIEF_MAX: usize = 8000;
    pub const CHECKS_MAX: usize = 20;
    pub const CHECK_MAX: usize = 300;
    pub const NEEDS_MAX: usize = 20;
    pub const BRAIN_REASON_MAX: usize = 200;
    pub const LINKS_MAX: usize = 20;
    pub const LINK_MAX: usize = 300;
    pub const REASON_MAX: usize = 300;
    pub const SUMMARY_MAX: usize = 2000;
    /// A board keeps at most this many tickets.
    pub const MAX: usize = 2000;

    /// TICKET-002: `T-41`.
    pub fn label(&self) -> String {
        label(self.number)
    }

    pub fn is_done(&self) -> bool {
        self.status == TicketStatus::Done
    }

    /// The session that worked on it last.
    pub fn latest_session(&self) -> Option<&str> {
        self.sessions.last().map(String::as_str)
    }
}

/// TICKET-002: a ticket's number as it's shown everywhere: `T-41`.
pub fn label(number: u32) -> String {
    format!("T-{number}")
}

/// A ticket's number from `T-41` (any case, spaces at the ends aside).
pub fn parse_label(text: &str) -> Option<u32> {
    let text = text.trim();
    let digits = text.strip_prefix("T-").or_else(|| text.strip_prefix("t-"))?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

impl BoardNode {
    /// RAIL-003: the rail it works for. Such a node isn't drawn.
    pub fn rail(&self) -> Option<String> {
        read::<String>(&self.extra, "rail").filter(|id| !id.is_empty())
    }

    pub fn set_rail(&mut self, rail: Option<&str>) {
        write(&mut self.extra, "rail", rail.map(str::to_owned).as_ref());
    }

    /// RAIL-003: the ticket it works on now.
    pub fn ticket(&self) -> Option<String> {
        read::<String>(&self.extra, "ticket").filter(|id| !id.is_empty())
    }

    pub fn set_ticket(&mut self, ticket: Option<&str>) {
        write(&mut self.extra, "ticket", ticket.map(str::to_owned).as_ref());
    }

    /// RAIL-140: kept in the board's cards but not drawn there: inside the
    /// coordinator (COORD-004) or working for a rail.
    pub fn off_board(&self) -> bool {
        self.inside() || self.rail().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn node() -> BoardNode {
        serde_json::from_value(json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0 })).unwrap()
    }

    /// As state.json has it, numbers written as JSON.stringify writes them.
    fn text(value: &impl Serialize) -> String {
        crate::json::to_string(value).unwrap()
    }

    #[test]
    fn rail_003_a_node_says_which_rail_and_ticket_it_works_for() {
        let mut node = node();
        assert!(node.rail().is_none() && node.ticket().is_none() && !node.off_board());
        node.set_rail(Some("r1"));
        node.set_ticket(Some("t1"));
        assert!(node.off_board());
        assert_eq!(
            crate::json::to_string(&node).unwrap(),
            r#"{"sessionId":"s","x":0,"y":0,"archived":false,"createdAt":0,"rail":"r1","ticket":"t1"}"#
        );
        node.set_rail(None);
        node.set_ticket(None);
        assert!(!node.off_board());
        assert_eq!(
            crate::json::to_string(&node).unwrap(),
            r#"{"sessionId":"s","x":0,"y":0,"archived":false,"createdAt":0}"#
        );
        // Inside the coordinator is off the board too.
        node.set_inside(true);
        assert!(node.off_board());
    }

    #[test]
    fn rail_001_writes_a_new_rail_with_only_what_it_has() {
        let rail = BoardRail::new("r1", "Rail", 10.0, 20.0, 5.0);
        assert_eq!(
            crate::json::to_string(&rail).unwrap(),
            r#"{"id":"r1","name":"Rail","x":10,"y":20,"w":286,"h":470,"mode":"simple","pace":2,"processor":"fresh","createdAt":5}"#
        );
    }

    #[test]
    fn rail_001_reads_a_rail_and_writes_it_back() {
        let raw = json!({
            "id": "r1", "name": "Review", "x": 0, "y": 0, "w": 300, "h": 500,
            "mode": "brain", "pace": 1, "processor": "none", "job": "Review the PR.",
            "sessionId": "s1", "brainId": "b1", "paused": { "why": "limit", "until": 9.0 },
            "pending": [{ "at": 1.0, "ticketId": "t1", "kind": "needsYou", "text": "needs the user: x" }],
            "today": { "day": 739000, "count": 2 }, "cleared": ["t0"], "createdAt": 1.0, "later": [1, 2]
        });
        let rail: BoardRail = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(
            (rail.mode, rail.processor, rail.pending[0].kind),
            (RailMode::Brain, RailProcessor::None, RailEventKind::NeedsYou)
        );
        assert_eq!(rail.paused.as_ref().unwrap().why, PauseWhy::Limit);
        assert_eq!(text(&rail), text(&raw));
    }

    #[test]
    fn ticket_001_reads_a_ticket_and_writes_it_back() {
        let raw = json!({
            "id": "t1", "number": 41, "title": "Export", "brief": "Add CSV export.",
            "doneWhen": ["the export test passes"], "needs": ["t0"], "brainNeeds": { "t0": "same file" },
            "links": ["RAIL-061"], "source": { "kind": "session", "id": "s1", "title": "Plan" },
            "rail": "r1", "status": "needsYou", "since": 2.0, "looked": true, "tries": 2,
            "reason": "Not done: tests fail",
            "report": { "at": 3.0, "done": false, "summary": "tests fail",
                        "checks": [{ "check": "the export test passes", "passed": false }],
                        "prs": ["https://github.com/a/b/pull/93"] },
            "results": { "summary": "Built it.", "prs": ["https://github.com/a/b/pull/93"] },
            "sessions": ["s2"], "worktree": { "path": "/r/.claude/worktrees/nodus-12345678", "branch": "nodus/t-41-export", "base": "main" },
            "copiedFrom": "t9", "passed": ["r0"], "step": "Finish it", "doneAt": 4.0,
            "work": { "startedAt": 5.0, "worked": 60000, "took": [{ "rail": "r0", "ms": 90000, "at": 4.0 }] },
            "createdAt": 1.0, "later": true
        });
        let ticket: BoardTicket = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(ticket.label(), "T-41");
        assert_eq!(ticket.status, TicketStatus::NeedsYou);
        assert_eq!(ticket.brain_needs["t0"], "same file");
        assert_eq!(text(&ticket), text(&raw));
    }

    #[test]
    fn ticket_001_leaves_out_what_a_ticket_doesnt_have() {
        let raw = json!({
            "id": "t1", "number": 1, "title": "T", "brief": "B", "source": { "kind": "you" },
            "rail": "r1", "status": "waiting", "since": 2.0, "createdAt": 1.0
        });
        let ticket: BoardTicket = serde_json::from_value(raw.clone()).unwrap();
        assert!(!ticket.looked && ticket.tries == 0 && ticket.results.is_empty());
        // RAIL-055: one saved before tickets kept their work time.
        assert_eq!(ticket.work, TicketWork::default());
        assert_eq!(text(&ticket), text(&raw));
        // `looked: false` and `tries: 0` are the same as none.
        let mut zeros = raw.clone();
        zeros["looked"] = json!(false);
        zeros["tries"] = json!(0);
        zeros["results"] = json!({});
        zeros["work"] = json!({ "worked": 0 });
        let ticket: BoardTicket = serde_json::from_value(zeros).unwrap();
        assert_eq!(text(&ticket), text(&raw));
    }

    #[test]
    fn rail_055_a_tickets_clock_runs_only_while_it_works() {
        let mut work = TicketWork::default();
        work.start(1000.0);
        assert_eq!(work.so_far(4000.0), 3000.0);
        // Waiting for the user from 4000 to 9000 isn't work.
        work.stop(4000.0);
        assert_eq!((work.started_at, work.so_far(9000.0)), (None, 3000.0));
        work.start(9000.0);
        work.done("code", 10_000.0);
        assert_eq!(
            work.took,
            [WorkTime {
                rail: "code".into(),
                ms: 4000.0,
                at: 10_000.0
            }]
        );
        assert_eq!((work.started_at, work.worked), (None, 0.0));
        // Done on a rail it never worked on (one with no session, or `Mark
        // done` before it started), it took nothing there.
        work.done("release", 11_000.0);
        assert_eq!(work.took.len(), 1);
        // Moving on forgets the rail it left; only the last 20 are kept.
        work.start(12_000.0);
        work.clear();
        assert_eq!(work.so_far(20_000.0), 0.0);
        for n in 0..25 {
            work.start(f64::from(n));
            work.done("code", f64::from(n) + 1.0);
        }
        assert_eq!(work.took.len(), TicketWork::MAX_TOOK);
        assert_eq!(work.took[0].at, 6.0);
    }

    #[test]
    fn rail_004_a_links_transfer_is_a_field_of_its_own() {
        let raw = json!({
            "id": "l", "from": { "node": "r1", "x": 0, "y": 0 }, "to": { "node": "r2", "x": 0, "y": 0 },
            "color": "graphite", "createdAt": 1
        });
        let mut link: crate::BoardLink = serde_json::from_value(raw.clone()).unwrap();
        assert_eq!(link.transfer, None);
        assert_eq!(text(&link), text(&raw));
        link.transfer = Some(Transfer::Copy);
        link.by = Some("s".into());
        let text = crate::json::to_string(&link).unwrap();
        assert!(text.contains(r#""by":"s","transfer":"copy","createdAt":1"#), "{text}");
        let read: crate::BoardLink = serde_json::from_str(&text).unwrap();
        assert_eq!((read.transfer, read.label.as_str()), (Some(Transfer::Copy), ""));
    }

    #[test]
    fn rail_005_a_snapshot_leaves_out_rails_and_tickets_while_empty() {
        let project = json!({ "id": "p", "name": "p", "repoPath": "/r", "color": "blue", "createdAt": 1 });
        let raw = json!({
            "project": project, "cards": [], "archive": { "x": 0, "y": 0, "w": 1, "h": 1 },
            "sections": [], "notes": [], "views": [], "ink": []
        });
        let snapshot: crate::BoardSnapshot = serde_json::from_value(raw.clone()).unwrap();
        assert!(snapshot.rails.is_empty() && snapshot.tickets.is_empty());
        assert_eq!(text(&snapshot), text(&raw));
        // A rail this version can't read is left out, not the board.
        let mut with = raw;
        with["rails"] = json!([
            serde_json::to_value(BoardRail::new("r1", "Rail", 0.0, 0.0, 1.0)).unwrap(),
            { "id": "r2", "mode": "telepathy" }
        ]);
        let snapshot: crate::BoardSnapshot = serde_json::from_value(with).unwrap();
        assert_eq!(snapshot.rails.len(), 1);
    }

    #[test]
    fn ticket_002_labels_tickets() {
        assert_eq!(label(7), "T-7");
        assert_eq!(parse_label(" T-41 "), Some(41));
        assert_eq!(parse_label("t-3"), Some(3));
        for bad in ["T-", "T41", "T-4a", "41", "T--1"] {
            assert_eq!(parse_label(bad), None, "{bad}");
        }
    }
}
