//! What the board tools do with rails (RAIL-130…RAIL-133), on the board:
//! `list_rails`, `add_tickets` from any session, and `finish_ticket` from a
//! session working on a ticket. Errors are the words Claude reads.

use std::collections::HashMap;

use nodus_domain::js::{slice_utf16, trim};
use nodus_domain::{
    BoardRail, BoardTicket, PrRef, TicketCheck, TicketReport, TicketSource, TicketSourceKind, label, parse_label,
};
use nodus_store::BoardState;
use serde_json::{Map, Value, json};

use super::NewTicket;
use super::order::Tickets;
use super::outputs::{outputs_of, rails_after};
use crate::BoardError;
use crate::board::Board;

/// RAIL-132: at most this many tickets in one call.
const MAX_AT_ONCE: usize = 50;
/// RAIL-133: what `finish_ticket` says to a session that isn't on a ticket.
pub const NOT_ON_A_TICKET: &str = "finish_ticket is only for a session working on a ticket";
/// RAIL-148: what `finish_ticket` says to a `send_to` that isn't a list of
/// names.
pub const SEND_TO_NAMES: &str = "send_to lists rails by name, as list_rails gives them in after";

/// A text field of a tool's arguments, trimmed; None when it isn't a string.
pub(super) fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(trim)
}

/// A list of strings from a tool's arguments; what isn't a string is left out.
pub(super) fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        _ => Vec::new(),
    }
}

/// `"Code, Review or Release"`.
fn either(names: &[&str]) -> String {
    super::text::joined(names, "or")
}

/// A rail by its id or its name, case and spaces at the ends aside.
fn rail_named<'a>(rails: &[&'a BoardRail], asked: &str) -> Option<&'a BoardRail> {
    rails
        .iter()
        .find(|r| r.id == asked)
        .or_else(|| {
            let lower = asked.to_lowercase();
            rails.iter().find(|r| trim(&r.name).to_lowercase() == lower)
        })
        .copied()
}

/// RAIL-132: the rail a call names, by its id or its name (case and spaces
/// at the ends aside), or the board's only one when it names none.
fn find_rail<'a>(rails: &[&'a BoardRail], asked: Option<&str>) -> Result<&'a BoardRail, String> {
    let names: Vec<&str> = rails.iter().map(|r| r.name.as_str()).collect();
    if rails.is_empty() {
        return Err("This board has no rails yet. The user can add one from New › New rail.".into());
    }
    match asked.filter(|a| !a.is_empty()) {
        Some(asked) => rail_named(rails, asked)
            .ok_or_else(|| format!("There’s no rail called “{asked}”. Its rails: {}.", names.join(", "))),
        None if rails.len() == 1 => Ok(rails[0]),
        None => Err(format!("Say which rail: {}", either(&names))),
    }
}

/// RAIL-148: `finish_ticket`'s `send_to`: None when it's left out (or
/// null), else the names in it, a lone name taken as a list of one.
fn send_to_names(args: &Value) -> Result<Option<Vec<String>>, String> {
    match args.get("send_to") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(one)) => Ok(Some(vec![one.clone()])),
        Some(Value::Array(items)) => items
            .iter()
            .map(|i| i.as_str().map(str::to_owned).ok_or_else(|| SEND_TO_NAMES.to_owned()))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
        Some(_) => Err(SEND_TO_NAMES.into()),
    }
}

/// RAIL-148: the rails `send_to` names, by id or name, as their ids, each
/// once. Each must be one of the rails `rail`'s arrows lead to (`after`).
fn picked_rails(rail: &str, after: &[&BoardRail], asked: &[String]) -> Result<Vec<String>, String> {
    let mut ids: Vec<String> = Vec::new();
    for name in asked {
        let name = trim(name);
        let Some(to) = rail_named(after, name) else {
            let names: Vec<&str> = after.iter().map(|r| r.name.as_str()).collect();
            return Err(if names.is_empty() {
                format!("There’s no arrow from “{rail}” to “{name}”. It sends to no other rail, so leave send_to out.")
            } else {
                format!(
                    "There’s no arrow from “{rail}” to “{name}”. It can send to: {}.",
                    names.join(", ")
                )
            });
        };
        if !ids.contains(&to.id) {
            ids.push(to.id.clone());
        }
    }
    Ok(ids)
}

/// The board's rails, oldest first.
fn rails_of(board: &BoardState) -> Vec<&BoardRail> {
    let mut rails: Vec<&BoardRail> = board.rails.values().collect();
    rails.sort_by(|a, b| a.created_at.total_cmp(&b.created_at));
    rails
}

/// RAIL-131: a rail as `list_rails` gives it.
fn rail_json(board: &BoardState, rail: &BoardRail, tickets: &Tickets<'_>) -> Value {
    let after: Vec<Value> = outputs_of(board.links.values(), &rail.id)
        .into_iter()
        .filter_map(|l| {
            let to = board.rails.get(l.to.node.as_deref()?)?;
            Some(json!({ "rail": to.name, "transfer": l.transfer.map(nodus_domain::Transfer::as_str) }))
        })
        .collect();
    let listed: Vec<Value> = tickets
        .on_rail(&rail.id)
        .into_iter()
        .map(|t| ticket_json(t, tickets))
        .collect();
    let mut out = Map::new();
    out.insert("id".into(), json!(rail.id));
    out.insert("name".into(), json!(rail.name));
    out.insert("mode".into(), json!(rail.mode.as_str()));
    out.insert("pace".into(), json!(rail.pace));
    out.insert("processor".into(), json!(rail.processor.as_str()));
    if let Some(paused) = &rail.paused {
        out.insert("paused".into(), serde_json::to_value(paused).unwrap_or(Value::Null));
    }
    if let Some(job) = &rail.job {
        out.insert("job".into(), json!(job));
    }
    out.insert("after".into(), Value::Array(after));
    out.insert("tickets".into(), Value::Array(listed));
    Value::Object(out)
}

/// RAIL-131: a ticket as `list_rails` gives it.
fn ticket_json(ticket: &BoardTicket, tickets: &Tickets<'_>) -> Value {
    let needs: Vec<String> = ticket
        .needs
        .iter()
        .filter_map(|n| tickets.get(n))
        .map(BoardTicket::label)
        .collect();
    let mut out = Map::new();
    out.insert("id".into(), json!(ticket.id));
    out.insert("number".into(), json!(ticket.label()));
    out.insert("title".into(), json!(ticket.title));
    out.insert("status".into(), json!(ticket.status.as_str()));
    out.insert("needs".into(), json!(needs));
    out.insert("brief".into(), json!(ticket.brief));
    out.insert("done_when".into(), json!(ticket.done_when));
    if !ticket.links.is_empty() {
        out.insert("links".into(), json!(ticket.links));
    }
    if let Some(summary) = &ticket.results.summary {
        out.insert("summary".into(), json!(summary));
    }
    if !ticket.results.prs.is_empty() {
        out.insert("pull_requests".into(), json!(ticket.results.prs));
    }
    if let Some(reason) = &ticket.reason {
        out.insert("reason".into(), json!(reason));
    }
    Value::Object(out)
}

/// RAIL-132: a need as a call names it: `T-41`, a ticket's id, or the key
/// of a ticket earlier in the call. Its id.
fn find_need(board: &BoardState, need: &str, keys: &HashMap<String, String>) -> Option<String> {
    let need = trim(need);
    if let Some(id) = keys.get(need) {
        return Some(id.clone());
    }
    if board.tickets.contains_key(need) {
        return Some(need.to_owned());
    }
    let number = parse_label(need)?;
    board
        .tickets
        .values()
        .find(|t| t.number == number)
        .map(|t| t.id.clone())
}

impl Board {
    /// RAIL-131 `list_rails`: the board's rails, oldest first, each with
    /// where its arrows lead and its tickets in its order.
    pub fn list_rails(&self, project_id: &str) -> Value {
        self.read_board(project_id, |_, board| {
            let tickets = Tickets::new(board.tickets.values());
            let rails: Vec<Value> = rails_of(board)
                .into_iter()
                .map(|r| rail_json(board, r, &tickets))
                .collect();
            json!({ "rails": rails })
        })
    }

    /// RAIL-132 `add_tickets`: tickets on a rail of the session's board, in
    /// the order given, from the session. A need is `T-41`, a ticket's id,
    /// or the `key` of one earlier in the call.
    pub fn add_tickets_from(&self, project_id: &str, self_id: &str, args: &Value) -> Result<Value, String> {
        let asked = text(args, "rail");
        let given: Vec<Value> = match args.get("tickets") {
            Some(Value::Array(items)) => items.clone(),
            _ => return Err("Each ticket needs a title and a brief".into()),
        };
        if given.len() > MAX_AT_ONCE {
            return Err(format!("At most {MAX_AT_ONCE} tickets at once"));
        }
        let title = self
            .session_title(project_id, self_id)
            .unwrap_or_else(|_| "A session".into());
        let source = TicketSource::from(TicketSourceKind::Session, self_id, &title);
        let (rail, new, keys) = self.read_board(project_id, |_, board| {
            let rail = find_rail(&rails_of(board), asked)?.clone();
            let mut keys: HashMap<String, String> = HashMap::new();
            let mut new: Vec<NewTicket> = Vec::new();
            let mut wanted_keys: Vec<Option<String>> = Vec::new();
            for item in &given {
                let (Some(title), Some(brief)) = (text(item, "title"), text(item, "brief")) else {
                    return Err("Each ticket needs a title and a brief".to_owned());
                };
                if title.is_empty() || brief.is_empty() {
                    return Err("Each ticket needs a title and a brief".into());
                }
                let id = uuid::Uuid::new_v4().to_string();
                let mut needs = Vec::new();
                for need in strings(item, "needs") {
                    let found = find_need(board, &need, &keys)
                        .ok_or_else(|| format!("There’s no ticket {} on this board", trim(&need)))?;
                    needs.push(found);
                }
                let key = text(item, "key").filter(|k| !k.is_empty()).map(str::to_owned);
                if let Some(key) = &key {
                    keys.insert(key.clone(), id.clone());
                }
                wanted_keys.push(key);
                new.push(NewTicket {
                    id: Some(id),
                    title: Some(title.to_owned()),
                    brief: brief.to_owned(),
                    done_when: strings(item, "done_when"),
                    needs,
                    links: strings(item, "links"),
                    source: source.clone(),
                });
            }
            Ok((rail, new, wanted_keys))
        })?;
        let added = self.add_tickets(project_id, &rail.id, &new).map_err(|err| match err {
            BoardError::Invalid(why) => why,
            err => err.to_string(),
        })?;
        let listed: Vec<Value> = added
            .iter()
            .zip(keys)
            .map(|(t, key)| {
                let mut out = Map::new();
                if let Some(key) = key {
                    out.insert("key".into(), json!(key));
                }
                out.insert("id".into(), json!(t.id));
                out.insert("number".into(), json!(t.label()));
                Value::Object(out)
            })
            .collect();
        Ok(json!({ "rail": rail.name, "tickets": listed }))
    }

    /// RAIL-130: whether a session works on a ticket it was started for,
    /// and so has `finish_ticket`. A session dropped on a rail wasn't
    /// (RAIL-137).
    pub fn is_ticket_session(&self, session_id: &str) -> bool {
        self.store.read(|state| {
            let Some(project_id) = state.project_id_for_session(session_id) else {
                return false;
            };
            let Some(board) = state.board(project_id) else {
                return false;
            };
            let Some(ticket) = board.nodes.get(session_id).and_then(nodus_domain::BoardNode::ticket) else {
                return false;
            };
            board.tickets.get(&ticket).is_some_and(|t| {
                !(t.source.kind == TicketSourceKind::Session && t.source.id.as_deref() == Some(session_id))
            })
        })
    }

    /// RAIL-063, RAIL-133 `finish_ticket`: the session's report on the
    /// ticket it works on, kept until its turn ends. Links that aren't pull
    /// requests are left out. `send_to` picks which of its rail's arrows to
    /// other rails act (RAIL-148).
    pub fn finish_ticket_from(&self, session_id: &str, args: &Value) -> Result<Value, String> {
        let Some((project_id, ticket)) = self.ticket_of_session(session_id) else {
            return Err(NOT_ON_A_TICKET.into());
        };
        // TICKET-037: a loose ticket's ▶ session reports as a rail's does.
        let at_work = self.read_board(&project_id, |_, board| super::loose::at_work(board, &ticket));
        if ticket.latest_session() != Some(session_id) || !at_work {
            return Err(NOT_ON_A_TICKET.into());
        }
        let summary = slice_utf16(text(args, "summary").unwrap_or_default(), 0, BoardTicket::SUMMARY_MAX);
        if summary.is_empty() {
            return Err("Say what you did in summary".into());
        }
        let send_to = match send_to_names(args)? {
            Some(asked) => Some(self.read_board(&project_id, |_, board| {
                let name = board.rails.get(&ticket.rail).map_or("this rail", |r| r.name.as_str());
                picked_rails(name, &rails_after(board, &ticket.rail), &asked)
            })?),
            None => None,
        };
        let mut prs: Vec<String> = Vec::new();
        for url in strings(args, "pull_requests") {
            let url = trim(&url).to_owned();
            if PrRef::parse(&url).is_some() && !prs.contains(&url) && prs.len() < BoardTicket::LINKS_MAX {
                prs.push(url);
            }
        }
        let checks: Vec<TicketCheck> = match args.get("checks") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|c| {
                    let check = slice_utf16(text(c, "check")?, 0, BoardTicket::CHECK_MAX);
                    (!check.is_empty()).then(|| TicketCheck {
                        check,
                        passed: c.get("passed") == Some(&Value::Bool(true)),
                    })
                })
                .take(BoardTicket::CHECKS_MAX)
                .collect(),
            _ => Vec::new(),
        };
        let report = TicketReport {
            at: self.now(),
            done: args.get("done") == Some(&Value::Bool(true)),
            summary,
            checks,
            prs,
            send_to,
        };
        self.set_ticket_report(&project_id, &ticket.id, report);
        Ok(json!({ "ok": true, "ticket": label(ticket.number) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_132_names_the_rails_to_choose_from() {
        assert_eq!(either(&["Code"]), "Code");
        assert_eq!(either(&["Code", "Review"]), "Code or Review");
        assert_eq!(either(&["Code", "Review", "Release"]), "Code, Review or Release");
    }

    #[test]
    fn rail_132_finds_a_rail_by_id_or_name() {
        let code = BoardRail::new("r1", "Code", 0.0, 0.0, 1.0);
        let review = BoardRail::new("r2", "Review", 0.0, 0.0, 2.0);
        let rails = [&code, &review];
        assert_eq!(find_rail(&rails, Some("r2")).unwrap().id, "r2");
        assert_eq!(find_rail(&rails, Some("code")).unwrap().id, "r1");
        assert_eq!(
            find_rail(&rails, Some("Ship")).unwrap_err(),
            "There’s no rail called “Ship”. Its rails: Code, Review."
        );
        assert_eq!(find_rail(&rails, None).unwrap_err(), "Say which rail: Code or Review");
        assert_eq!(find_rail(&[&code], None).unwrap().id, "r1");
        assert_eq!(
            find_rail(&[], None).unwrap_err(),
            "This board has no rails yet. The user can add one from New › New rail."
        );
    }
}
