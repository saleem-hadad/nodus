//! Tickets held in views (TICKET-050…TICKET-058): real tickets of the
//! board that a view keeps instead of a rail, where they don't run. A
//! view's page makes them from what it shows (`nodus.tickets.sync` and
//! `add`, 04 VIEW-165), each by a key of the page's own, and the user drags
//! one out onto a rail or the board, which numbers it then (TICKET-052).
//! The page hears where its tickets went through its list (04 VIEW-164).
//!
//! A view that takes tickets has them dropped into it (TICKET-060…
//! TICKET-064), and its brain hears, in view reports, what went into it and
//! came out of it, and how the tickets made in it are doing (04 VIEW-178).

use std::collections::HashSet;

use nodus_domain::js::{slice_utf16, trim};
use nodus_domain::{
    BoardTicket, BoardView, ReportDay, TicketSource, TicketSourceKind, TicketStatus, ViewTicketEvent,
    ViewTicketEventKind,
};
use nodus_store::BoardState;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{STILL_WORKING, TICKET_GONE, clean_list, clip, delete_ticket, first_line, let_go, loose, take_number};
use crate::board::Board;
use crate::coordinator::{local_day, time_label};
use crate::{BoardError, Effects};

/// TICKET-053: why a held ticket isn't retried, marked done or started.
pub const IN_A_VIEW: &str = "It’s in a view. Drag it onto a rail first.";
/// TICKET-062: `rails:ticket-to-view`'s errors.
pub const VIEW_GONE: &str = "That view is gone";
pub const TAKES_NO_TICKETS: &str = "That view doesn’t take tickets";
/// VIEW-178: the first line of a report to a view's brain.
pub const REPORT_LEAD: &str = "[Nodus] View report";
/// VIEW-178: events wait this long for others to come with them.
pub const SETTLE_MS: f64 = 3_000.0;
/// VIEW-165's errors, in the order they're checked.
pub const ITEMS_SHAPE: &str = "items must be a list of { key, title, brief, doneWhen, links, url }";
pub const AT_ONCE: &str = "At most 200 tickets at once";
pub const KEY_AND_TITLE: &str = "Each ticket needs a key and a title";
pub const WEB_URL: &str = "A ticket’s url must start with http:// or https://";
pub const VIEW_FULL: &str = "A view holds at most 200 tickets";
pub const BOARD_FULL: &str = "The board keeps at most 2000 tickets";
pub const REFS_SHAPE: &str = "refs must be a list of keys or ids";
/// VIEW-165: a call names at most this many tickets.
const AT_ONCE_MAX: usize = 200;
/// VIEW-164: how many tickets made in a view that are elsewhere its list
/// carries, newest first.
const ELSEWHERE_MAX: usize = 200;

/// VIEW-165, VIEW-169: a ref that isn't one of the view's tickets.
pub fn not_held(r: &str) -> String {
    format!("“{r}” isn’t a ticket this view holds")
}

fn view_gone() -> BoardError {
    BoardError::Invalid("There’s no view with that id on this board".into())
}

/// A ticket a page wants its view to hold (VIEW-165), checked and clipped
/// to TICKET-001's limits.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewItem {
    pub key: String,
    pub title: String,
    /// The item's, or its title when it has none (TICKET-051).
    pub brief: String,
    pub done_when: Vec<String>,
    pub links: Vec<String>,
    pub url: Option<String>,
}

/// What `syncTickets` and `addTickets` did (VIEW-165).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    /// The keys of items whose ticket has left the view, or that the view
    /// holds but didn't make (TICKET-054).
    pub skipped: Vec<String>,
}

/// Where a view's ticket is now (VIEW-164).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Place {
    /// This view holds it.
    Here,
    Rail {
        name: String,
    },
    /// Loose on the board (TICKET-030).
    Board,
    /// Another view, by its title.
    View {
        name: String,
    },
}

/// A ticket as a page sees it (`PageTicket`, VIEW-164).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageTicket {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// `T-52`, or null while it has no number (TICKET-052).
    pub number: Option<String>,
    pub title: String,
    pub brief: String,
    pub done_when: Vec<String>,
    pub links: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    pub status: TicketStatus,
    pub place: Place,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pull_requests: Vec<String>,
}

/// A page's text field: absent or null is none; anything but a string is
/// the wrong shape.
fn text_field<'a>(item: &'a Map<String, Value>, key: &str) -> Result<Option<&'a str>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(ITEMS_SHAPE.into()),
    }
}

/// A page's list of texts: absent or null is empty.
fn list_field(item: &Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(list)) => list
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| ITEMS_SHAPE.to_owned()))
            .collect(),
        Some(_) => Err(ITEMS_SHAPE.into()),
    }
}

/// TICKET-050: a url a ticket keeps: `http://` or `https://`, any case.
fn is_web(url: &str) -> bool {
    let starts = |p: &str| url.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p));
    starts("http://") || starts("https://")
}

/// VIEW-165: a page's `items`, checked in VIEW-165's order before anything
/// changes: their shape, how many, each with a key and a title, no key
/// twice, then each url.
pub fn items(value: Option<&Value>) -> Result<Vec<ViewItem>, String> {
    items_with(value, "doneWhen")
}

/// VIEW-176: `create_view`'s and `update_view`'s `tickets`, as a page's
/// items with their checks in `done_when`, checked as VIEW-165's are.
pub fn tool_items(value: Option<&Value>) -> Result<Vec<ViewItem>, String> {
    items_with(value, "done_when")
}

fn items_with(value: Option<&Value>, checks: &str) -> Result<Vec<ViewItem>, String> {
    let Some(Value::Array(list)) = value else {
        return Err(ITEMS_SHAPE.into());
    };
    struct Raw<'a> {
        key: Option<&'a str>,
        title: Option<&'a str>,
        brief: Option<&'a str>,
        done_when: Vec<String>,
        links: Vec<String>,
        url: Option<&'a str>,
    }
    let mut raw: Vec<Raw<'_>> = Vec::new();
    for item in list {
        let Value::Object(item) = item else {
            return Err(ITEMS_SHAPE.into());
        };
        raw.push(Raw {
            key: text_field(item, "key")?,
            title: text_field(item, "title")?,
            brief: text_field(item, "brief")?,
            done_when: list_field(item, checks)?,
            links: list_field(item, "links")?,
            url: text_field(item, "url")?,
        });
    }
    if raw.len() > AT_ONCE_MAX {
        return Err(AT_ONCE.into());
    }
    let mut out: Vec<ViewItem> = Vec::new();
    for r in &raw {
        let key = clip(r.key.unwrap_or_default(), BoardTicket::KEY_MAX);
        let title = first_line(r.title.unwrap_or_default());
        if key.is_empty() || title.is_empty() {
            return Err(KEY_AND_TITLE.into());
        }
        let brief = clip(r.brief.unwrap_or_default(), BoardTicket::BRIEF_MAX);
        out.push(ViewItem {
            key,
            brief: if brief.is_empty() { title.clone() } else { brief },
            title,
            done_when: clean_list(&r.done_when, BoardTicket::CHECK_MAX, BoardTicket::CHECKS_MAX),
            links: clean_list(&r.links, BoardTicket::LINK_MAX, BoardTicket::LINKS_MAX),
            url: None,
        });
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for item in &out {
        if !seen.insert(item.key.as_str()) {
            return Err(format!("There are two tickets with the key “{}”", item.key));
        }
    }
    for (item, r) in out.iter_mut().zip(&raw) {
        let url = trim(r.url.unwrap_or_default());
        if url.is_empty() {
            continue;
        }
        if !is_web(url) {
            return Err(WEB_URL.into());
        }
        item.url = Some(slice_utf16(url, 0, BoardTicket::URL_MAX));
    }
    Ok(out)
}

/// VIEW-165: a page's `refs`, keys or ids.
pub fn refs(value: Option<&Value>) -> Result<Vec<String>, String> {
    let Some(Value::Array(list)) = value else {
        return Err(REFS_SHAPE.into());
    };
    list.iter()
        .map(|v| v.as_str().map(str::to_owned).ok_or_else(|| REFS_SHAPE.to_owned()))
        .collect()
}

/// TICKET-051: a view's tickets in its order: when each came into it, then
/// its number.
pub fn held<'a>(tickets: impl IntoIterator<Item = &'a BoardTicket>, view_id: &str) -> Vec<&'a BoardTicket> {
    let mut out: Vec<&BoardTicket> = tickets.into_iter().filter(|t| t.held_by() == Some(view_id)).collect();
    out.sort_by(|a, b| super::order::rail_order(a, b));
    out
}

/// VIEW-165: a ref names one of the view's tickets by its key or its id.
pub fn find_held<'a>(
    tickets: impl IntoIterator<Item = &'a BoardTicket>,
    view_id: &str,
    r: &str,
) -> Option<&'a BoardTicket> {
    let mut held = tickets.into_iter().filter(|t| t.held_by() == Some(view_id));
    held.find(|t| t.id == r || t.key.as_deref() == Some(r))
}

/// VIEW-164: a ticket as the page of `view_id` sees it.
pub fn page_ticket(
    ticket: &BoardTicket,
    view_id: &str,
    rail_name: &dyn Fn(&str) -> Option<String>,
    view_name: &dyn Fn(&str) -> Option<String>,
) -> PageTicket {
    let place = match ticket.held_by() {
        Some(v) if v == view_id => Place::Here,
        Some(v) => Place::View {
            name: view_name(v).unwrap_or_default(),
        },
        None if ticket.on_rail() => Place::Rail {
            name: rail_name(&ticket.rail).unwrap_or_default(),
        },
        None => Place::Board,
    };
    PageTicket {
        id: ticket.id.clone(),
        key: ticket.key.clone(),
        number: (ticket.number > 0).then(|| nodus_domain::label(ticket.number)),
        title: ticket.title.clone(),
        brief: ticket.brief.clone(),
        done_when: ticket.done_when.clone(),
        links: ticket.links.clone(),
        url: ticket.url.clone(),
        status: ticket.status,
        place,
        summary: ticket.results.summary.clone(),
        pull_requests: ticket.results.prs.clone(),
    }
}

/// VIEW-164: a view's list: the tickets it holds, in its order, then up to
/// 200 of those made in it that are elsewhere on the board, newest first.
pub fn page_list(
    tickets: &[&BoardTicket],
    view_id: &str,
    rail_name: &dyn Fn(&str) -> Option<String>,
    view_name: &dyn Fn(&str) -> Option<String>,
) -> Vec<PageTicket> {
    let mut out: Vec<PageTicket> = held(tickets.iter().copied(), view_id)
        .into_iter()
        .map(|t| page_ticket(t, view_id, rail_name, view_name))
        .collect();
    let mut elsewhere: Vec<&BoardTicket> = tickets
        .iter()
        .copied()
        .filter(|t| t.made_in(view_id) && t.held_by() != Some(view_id))
        .collect();
    elsewhere.sort_by(|a, b| b.created_at.total_cmp(&a.created_at).then(b.number.cmp(&a.number)));
    out.extend(
        elsewhere
            .into_iter()
            .take(ELSEWHERE_MAX)
            .map(|t| page_ticket(t, view_id, rail_name, view_name)),
    );
    out
}

/// A view's list as the board has it now (VIEW-164).
pub fn view_list(board: &BoardState, view_id: &str) -> Vec<PageTicket> {
    page_list(
        &board.tickets.values().collect::<Vec<_>>(),
        view_id,
        &|id| board.rails.get(id).map(|r| r.name.clone()),
        &|id| board.views.get(id).map(|v| v.title.clone()),
    )
}

/// Where a ticket went as it left a view, for its brain (VIEW-178's `left`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went<'a> {
    /// Onto the rail of this name.
    Rail(&'a str),
    /// Loose onto the board.
    Board,
    /// Into the view of this title.
    View(&'a str),
}

impl Went<'_> {
    /// VIEW-178: what the event says after the ticket's title.
    pub fn text(self) -> String {
        match self {
            Went::Rail(name) => format!("went onto “{name}”"),
            Went::Board => "went onto the board".to_owned(),
            Went::View(title) => format!("went into “{title}”"),
        }
    }
}

/// TICKET-052, TICKET-055: a held ticket leaving its view: numbered the
/// first time it leaves one, and held no more, its view's brain hearing
/// where it `went` (VIEW-178). Anything else is the move's.
pub fn leave_view(board: &mut BoardState, ticket: &mut BoardTicket, went: Went<'_>, now: f64) {
    let Some(view_id) = ticket.view.take() else {
        return;
    };
    if ticket.number == 0 {
        ticket.number = take_number(board);
    }
    heard(
        board,
        &view_id,
        &ticket.id,
        ViewTicketEventKind::Left,
        &went.text(),
        now,
    );
}

/// VIEW-178: whether a view has a brain node on its board (VIEW-088), which
/// alone hears about its tickets.
pub fn has_brain(board: &BoardState, view: &BoardView) -> bool {
    view.session_id.as_deref().is_some_and(|s| board.nodes.contains_key(s))
}

/// VIEW-178: something that happened to one of a view's tickets, kept in
/// its `pending` for its brain's next report: only on a view with a brain
/// node, at most 50, the oldest dropped first.
pub fn heard(board: &mut BoardState, view_id: &str, ticket_id: &str, kind: ViewTicketEventKind, text: &str, now: f64) {
    if !board.views.get(view_id).is_some_and(|v| has_brain(board, v)) {
        return;
    }
    let Some(view) = board.views.get_mut(view_id) else {
        return;
    };
    view.pending.push(ViewTicketEvent {
        at: now,
        ticket_id: ticket_id.to_owned(),
        kind,
        text: text.to_owned(),
    });
    let over = view.pending.len().saturating_sub(BoardView::MAX_PENDING);
    view.pending.drain(..over);
}

/// VIEW-178: the view a ticket was made in, if it was made in one.
fn maker(ticket: &BoardTicket) -> Option<&str> {
    (ticket.source.kind == TicketSourceKind::View)
        .then_some(ticket.source.id.as_deref())
        .flatten()
}

/// VIEW-178 `done`: a ticket made in a view, just done, as its view's
/// brain hears it: on its rail, or where it is (TICKET-037), with its
/// summary, then its pull requests.
pub fn heard_done(board: &mut BoardState, ticket: &BoardTicket, now: f64) {
    let Some(view_id) = maker(ticket) else {
        return;
    };
    let mut text = match board.rails.get(&ticket.rail) {
        Some(rail) if ticket.on_rail() => format!("is done on “{}”", rail.name),
        _ => "is done".to_owned(),
    };
    let summary = ticket.results.summary.as_deref().map(trim).unwrap_or_default();
    if !summary.is_empty() {
        text.push_str(": ");
        text.push_str(summary);
    }
    if !ticket.results.prs.is_empty() {
        text.push_str(" Pull requests: ");
        text.push_str(&ticket.results.prs.join(", "));
    }
    let view_id = view_id.to_owned();
    heard(board, &view_id, &ticket.id, ViewTicketEventKind::Done, &text, now);
}

/// VIEW-178 `needsYou`: a ticket made in a view needing the user, with
/// why. Not while its session waits for the user mid-turn (RAIL-062),
/// which doesn't come here.
pub fn heard_needs_you(board: &mut BoardState, ticket_id: &str, reason: &str, now: f64) {
    let Some(view_id) = board.tickets.get(ticket_id).and_then(maker).map(str::to_owned) else {
        return;
    };
    let text = match trim(reason) {
        "" => "needs the user".to_owned(),
        reason => format!("needs the user: {reason}"),
    };
    heard(board, &view_id, ticket_id, ViewTicketEventKind::NeedsYou, &text, now);
}

/// VIEW-178: a report's line for an event: `- 16:02 · T-52 · ENG-123 ·
/// “<title>” <text>`, all on one line, without the number while the
/// ticket has none and without the key when it has none.
pub fn report_line(time: &str, ticket: &BoardTicket, text: &str) -> String {
    let one = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut parts = vec![format!("- {time}")];
    if ticket.number > 0 {
        parts.push(nodus_domain::label(ticket.number));
    }
    if let Some(key) = ticket.key.as_deref() {
        parts.push(one(key));
    }
    parts.push(format!("“{}” {}", one(&ticket.title), one(text)));
    parts.join(" · ")
}

/// VIEW-178: the report for some events, each with its ticket; events of
/// tickets no longer on the board are left out. None when none are left.
pub fn report(events: &[ViewTicketEvent], ticket: impl Fn(&str) -> Option<BoardTicket>) -> Option<String> {
    let lines: Vec<String> = events
        .iter()
        .filter_map(|e| Some(report_line(&time_label(e.at), &ticket(&e.ticket_id)?, &e.text)))
        .collect();
    (!lines.is_empty()).then(|| format!("{REPORT_LEAD}\n{}", lines.join("\n")))
}

/// What a sync would do, worked out before anything changes.
#[derive(Debug, Default)]
struct Plan {
    /// New tickets: the item and its index in the call (TICKET-051).
    new: Vec<(usize, ViewItem)>,
    /// Held tickets the view made, with the item they take the fields of.
    update: Vec<(String, ViewItem)>,
    remove: Vec<String>,
    skipped: Vec<String>,
}

impl Plan {
    fn changes(&self) -> bool {
        !self.new.is_empty() || !self.update.is_empty() || !self.remove.is_empty()
    }
}

/// TICKET-054: the item's fields differ from the ticket's.
fn differs(ticket: &BoardTicket, item: &ViewItem) -> bool {
    ticket.title != item.title
        || ticket.brief != item.brief
        || ticket.done_when != item.done_when
        || ticket.links != item.links
        || ticket.url != item.url
}

/// TICKET-054, VIEW-165: what syncing (or, with `sync` false, adding)
/// `items` into the view would do, and whether the view and the board have
/// room for it.
fn plan(board: &BoardState, view_id: &str, items: &[ViewItem], sync: bool) -> Result<Plan, String> {
    let mut plan = Plan::default();
    for (i, item) in items.iter().enumerate() {
        // The view's keys: the tickets it holds and those made in it.
        let known: Vec<&BoardTicket> = board
            .tickets
            .values()
            .filter(|t| t.key.as_deref() == Some(item.key.as_str()))
            .filter(|t| t.held_by() == Some(view_id) || t.made_in(view_id))
            .collect();
        match known
            .iter()
            .find(|t| t.held_by() == Some(view_id) && t.made_in(view_id))
        {
            Some(t) if differs(t, item) => plan.update.push((t.id.clone(), item.clone())),
            Some(_) => {}
            None if known.is_empty() => plan.new.push((i, item.clone())),
            None => plan.skipped.push(item.key.clone()),
        }
    }
    if sync {
        let keys: HashSet<&str> = items.iter().map(|i| i.key.as_str()).collect();
        plan.remove = held(board.tickets.values(), view_id)
            .into_iter()
            .filter(|t| t.made_in(view_id) && !t.key.as_deref().is_some_and(|k| keys.contains(k)))
            .map(|t| t.id.clone())
            .collect();
    }
    let holds = held(board.tickets.values(), view_id).len();
    if holds + plan.new.len() - plan.remove.len() > BoardTicket::IN_A_VIEW_MAX {
        return Err(VIEW_FULL.into());
    }
    if board.tickets.values().count() + plan.new.len() - plan.remove.len() > BoardTicket::MAX {
        return Err(BOARD_FULL.into());
    }
    Ok(plan)
}

/// TICKET-051: a ticket made in a view from a page's item.
fn made(view_id: &str, view_title: &str, index: usize, item: &ViewItem, now: f64) -> BoardTicket {
    BoardTicket {
        id: uuid::Uuid::new_v4().to_string(),
        number: 0,
        title: item.title.clone(),
        brief: item.brief.clone(),
        done_when: item.done_when.clone(),
        needs: Vec::new(),
        brain_needs: Default::default(),
        links: item.links.clone(),
        key: Some(item.key.clone()),
        url: item.url.clone(),
        source: TicketSource::from(TicketSourceKind::View, view_id, view_title),
        rail: String::new(),
        x: None,
        y: None,
        view: Some(view_id.to_owned()),
        status: TicketStatus::Waiting,
        since: now + index as f64,
        looked: false,
        tries: 0,
        reason: None,
        report: None,
        results: Default::default(),
        sessions: Vec::new(),
        worktree: None,
        copied_from: None,
        passed: Vec::new(),
        step: None,
        done_at: None,
        start_commit: None,
        check_run: None,
        passes: Vec::new(),
        conflicts: 0,
        main_ci: None,
        created_at: now,
        extra: Map::new(),
    }
}

/// VIEW-165 `syncTickets` (`sync`) and `addTickets`: the view's tickets by
/// key, as TICKET-054 says. Nothing changes when there's no room.
pub fn sync_view(
    board: &mut BoardState,
    view_id: &str,
    items: &[ViewItem],
    sync: bool,
    now: f64,
    effects: &mut Effects,
) -> Result<Synced, String> {
    let plan = plan(board, view_id, items, sync)?;
    let title = board.views.get(view_id).map(|v| v.title.clone()).unwrap_or_default();
    for (index, item) in &plan.new {
        let ticket = made(view_id, &title, *index, item, now);
        board.tickets.insert(ticket.id.clone(), ticket);
    }
    for (id, item) in &plan.update {
        if let Some(t) = board.tickets.get_mut(id) {
            t.title.clone_from(&item.title);
            t.brief.clone_from(&item.brief);
            t.done_when.clone_from(&item.done_when);
            t.links.clone_from(&item.links);
            t.url.clone_from(&item.url);
        }
    }
    for id in &plan.remove {
        delete_ticket(board, id, now, effects);
    }
    Ok(Synced {
        added: plan.new.len(),
        updated: plan.update.len(),
        removed: plan.remove.len(),
        skipped: plan.skipped,
    })
}

/// VIEW-165 `removeTickets`: the view's tickets named by `refs`, each as
/// `Delete ticket` deletes it. Every ref must be one the view holds.
pub fn remove_refs(
    board: &mut BoardState,
    view_id: &str,
    refs: &[String],
    now: f64,
    effects: &mut Effects,
) -> Result<usize, String> {
    let mut ids: Vec<String> = Vec::new();
    for r in refs {
        let ticket = find_held(board.tickets.values(), view_id, r).ok_or_else(|| not_held(r))?;
        if !ids.contains(&ticket.id) {
            ids.push(ticket.id.clone());
        }
    }
    for id in &ids {
        delete_ticket(board, id, now, effects);
    }
    Ok(ids.len())
}

/// TICKET-058: a view going takes the tickets it holds with it, each as
/// `Delete ticket` does. Those that came out of it stay.
pub fn delete_held(board: &mut BoardState, view_id: &str, now: f64, effects: &mut Effects) -> usize {
    let ids: Vec<String> = held(board.tickets.values(), view_id)
        .into_iter()
        .map(|t| t.id.clone())
        .collect();
    for id in &ids {
        delete_ticket(board, id, now, effects);
    }
    ids.len()
}

/// TICKET-060…TICKET-062: why a ticket can't go into a view, checked in
/// that order; `Ok(false)` when the view holds it already, which does
/// nothing.
fn check_into(board: &BoardState, ticket_id: &str, view_id: &str) -> Result<bool, String> {
    let ticket = board.tickets.get(ticket_id).ok_or(TICKET_GONE)?;
    let view = board.views.get(view_id).ok_or(VIEW_GONE)?;
    if ticket.held_by() == Some(view_id) {
        return Ok(false);
    }
    if !view.takes_tickets() {
        return Err(TAKES_NO_TICKETS.into());
    }
    // TICKET-061: on a rail or loose, working where it is.
    if ticket.status == TicketStatus::Working {
        return Err(STILL_WORKING.into());
    }
    // 28 CHECK-011: nor while its rail's checks run.
    if ticket.status == TicketStatus::Checking {
        return Err(super::BEING_CHECKED.into());
    }
    if holds(board, view_id) >= BoardTicket::IN_A_VIEW_MAX {
        return Err(VIEW_FULL.into());
    }
    Ok(true)
}

/// TICKET-060: a ticket into a view that takes tickets, last in its order:
/// off its rail (a session still on it let go of, as a drag to another
/// rail lets go of one), off the board, or out of another view (numbered
/// then if it had no number). Its tries, report, reason, `looked` and step
/// go; it keeps everything else, its status included. The view's brain
/// hears it was dropped in (VIEW-178). None when the view held it already.
pub fn into_view(
    board: &mut BoardState,
    ticket_id: &str,
    view_id: &str,
    now: f64,
    effects: &mut Effects,
) -> Result<Option<BoardTicket>, String> {
    if !check_into(board, ticket_id, view_id)? {
        return Ok(None);
    }
    let mut ticket = board.tickets.get(ticket_id).cloned().ok_or(TICKET_GONE)?;
    if ticket.on_rail() || loose::runs_here(board, &ticket) {
        let_go(board, &ticket, effects);
    }
    let title = board.views.get(view_id).map(|v| v.title.clone()).unwrap_or_default();
    leave_view(board, &mut ticket, Went::View(&title), now);
    ticket.view = Some(view_id.to_owned());
    ticket.rail = String::new();
    ticket.x = None;
    ticket.y = None;
    ticket.since = now;
    ticket.tries = 0;
    ticket.report = None;
    ticket.reason = None;
    ticket.looked = false;
    ticket.step = None;
    board.tickets.insert(ticket.id.clone(), ticket.clone());
    heard(
        board,
        view_id,
        ticket_id,
        ViewTicketEventKind::In,
        "was dropped in",
        now,
    );
    Ok(Some(ticket))
}

impl Board {
    /// TICKET-060 `rails:ticket-to-view`: a ticket let go over a view that
    /// takes tickets, moved into it ([`into_view`]); the ticket as it is
    /// after, and whether it moved: the view that holds it already changes
    /// nothing.
    pub fn ticket_to_view(
        &self,
        project_id: &str,
        ticket_id: &str,
        view_id: &str,
    ) -> Result<(BoardTicket, bool), BoardError> {
        let now = self.now();
        let mut effects = Effects::default();
        let moved = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let moved = into_view(board, ticket_id, view_id, now, &mut effects).map_err(BoardError::Invalid)?;
            match moved {
                Some(t) => Ok((t, true)),
                None => board
                    .tickets
                    .get(ticket_id)
                    .map(|t| (t.clone(), false))
                    .ok_or_else(|| BoardError::Invalid(TICKET_GONE.into())),
            }
        })?;
        if moved.1 {
            self.apply(effects);
            self.rails_changed(project_id);
        }
        Ok(moved)
    }

    /// VIEW-164: a ticket as `view_id`'s page sees it now.
    pub fn page_ticket(&self, project_id: &str, ticket_id: &str, view_id: &str) -> Option<PageTicket> {
        self.read_board(project_id, |_, board| {
            let ticket = board.tickets.get(ticket_id)?;
            Some(page_ticket(
                ticket,
                view_id,
                &|id| board.rails.get(id).map(|r| r.name.clone()),
                &|id| board.views.get(id).map(|v| v.title.clone()),
            ))
        })
    }

    /// VIEW-178: the reports due now to a board's views' brains, each
    /// `(view id, text)`, taken out of `pending`: a view whose oldest event
    /// is at least 3 s old, at most 200 a view a day. Events of tickets no
    /// longer on the board are left out, and a view with none left sends
    /// nothing.
    pub fn due_view_reports(&self, project_id: &str, now: f64) -> Vec<(String, String)> {
        let day = local_day(now);
        let sent_today = |v: &BoardView| v.today.filter(|t| t.day == day).map_or(0, |t| t.count);
        // Views with events for their brain now, and those whose brain has
        // gone since, whose events go with it.
        let (due, gone) = self.read_board(project_id, |_, board| {
            let waiting = board.views.values().filter(|v| !v.pending.is_empty());
            let (with, without): (Vec<&BoardView>, Vec<&BoardView>) = waiting.partition(|v| has_brain(board, v));
            let due: Vec<String> = with
                .into_iter()
                .filter(|v| v.pending[0].at <= now - SETTLE_MS && sent_today(v) < BoardView::MAX_A_DAY)
                .map(|v| v.id.clone())
                .collect();
            (due, without.into_iter().map(|v| v.id.clone()).collect::<Vec<_>>())
        });
        if due.is_empty() && gone.is_empty() {
            return Vec::new();
        }
        self.store.update(|state| {
            let board = state.board_mut(project_id);
            for view_id in &gone {
                if let Some(view) = board.views.get_mut(view_id) {
                    view.pending.clear();
                }
            }
            let mut out = Vec::new();
            for view_id in due {
                let Some(view) = board.views.get_mut(&view_id) else {
                    continue;
                };
                let events = std::mem::take(&mut view.pending);
                let count = sent_today(view);
                let Some(text) = report(&events, |id| board.tickets.get(id).cloned()) else {
                    continue;
                };
                if let Some(view) = board.views.get_mut(&view_id) {
                    view.today = Some(ReportDay { day, count: count + 1 });
                }
                out.push((view_id, text));
            }
            out
        })
    }

    /// VIEW-164: a view's list of tickets, as its page gets it.
    pub fn view_tickets(&self, project_id: &str, view_id: &str) -> Vec<PageTicket> {
        self.read_board(project_id, |_, board| view_list(board, view_id))
    }

    /// VIEW-165 `syncTickets` (`sync`) and `addTickets`. A call that changes
    /// nothing saves nothing.
    pub fn sync_view_tickets(
        &self,
        project_id: &str,
        view_id: &str,
        items: &[ViewItem],
        sync: bool,
    ) -> Result<Synced, BoardError> {
        let checked = self.read_board(project_id, |_, board| {
            if !board.views.contains_key(view_id) {
                return Err(view_gone());
            }
            plan(board, view_id, items, sync).map_err(BoardError::Invalid)
        })?;
        if !checked.changes() {
            return Ok(Synced {
                skipped: checked.skipped,
                ..Synced::default()
            });
        }
        let now = self.now();
        let mut effects = Effects::default();
        let synced = self.store.update(|state| {
            let board = state.board_mut(project_id);
            if !board.views.contains_key(view_id) {
                return Err(view_gone());
            }
            sync_view(board, view_id, items, sync, now, &mut effects).map_err(BoardError::Invalid)
        })?;
        self.apply(effects);
        self.rails_changed(project_id);
        Ok(synced)
    }

    /// VIEW-176: whether syncing `items` into the view (one not on the
    /// board yet, for `create_view`) would fit, checked before a tool
    /// changes anything.
    pub fn check_view_tickets(&self, project_id: &str, view_id: &str, items: &[ViewItem]) -> Result<(), BoardError> {
        self.read_board(project_id, |_, board| {
            plan(board, view_id, items, true)
                .map(|_| ())
                .map_err(BoardError::Invalid)
        })
    }

    /// VIEW-165 `removeTickets`: how many went.
    pub fn remove_view_tickets(&self, project_id: &str, view_id: &str, refs: &[String]) -> Result<usize, BoardError> {
        self.read_board(project_id, |_, board| {
            for r in refs {
                find_held(board.tickets.values(), view_id, r).ok_or_else(|| BoardError::Invalid(not_held(r)))?;
            }
            Ok::<_, BoardError>(())
        })?;
        if refs.is_empty() {
            return Ok(0);
        }
        let now = self.now();
        let mut effects = Effects::default();
        let removed = self.store.update(|state| {
            remove_refs(state.board_mut(project_id), view_id, refs, now, &mut effects).map_err(BoardError::Invalid)
        })?;
        self.apply(effects);
        self.rails_changed(project_id);
        Ok(removed)
    }

    /// TICKET-058: the tickets a view holds, deleted as it goes.
    pub fn delete_view_tickets(&self, project_id: &str, view_id: &str) {
        if self.read_board(project_id, |_, board| held(board.tickets.values(), view_id).is_empty()) {
            return;
        }
        let now = self.now();
        let mut effects = Effects::default();
        self.store
            .update(|state| delete_held(state.board_mut(project_id), view_id, now, &mut effects));
        self.apply(effects);
        self.rails_changed(project_id);
    }
}

/// How many tickets a view holds, for `list_board` (VIEW-172).
pub fn holds(board: &BoardState, view_id: &str) -> usize {
    board.tickets.values().filter(|t| t.held_by() == Some(view_id)).count()
}
