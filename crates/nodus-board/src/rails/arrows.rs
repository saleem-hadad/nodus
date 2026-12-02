//! What a rail's arrows do with a ticket done on it, the board's side
//! (RAIL-100…RAIL-106, RAIL-148, RAIL-149): moved or copied to the next
//! rail its session picked, a line added to a sticky note, and the messages
//! a linked Claude card is to get, which the core delivers.

use nodus_domain::{RailEventKind, SessionKind};

use super::outputs::{GONE_ROUND, Moved, add_line, copy_ticket, move_ticket, moves_along, note_line, routed};
use super::{brain, text};
use crate::board::Board;
use crate::cards::set;

/// A message a rail's arrow sends a Claude card (RAIL-105).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailMessage {
    pub session_id: String,
    pub text: String,
}

impl Board {
    /// RAIL-100: a ticket done on its rail sent along the links that rail
    /// holds at their `from` end, oldest first: to a rail it moves or copies
    /// (RAIL-103, RAIL-104), to a free sticky note it adds a line (RAIL-106),
    /// and to a Claude card on the board it sends a message, given back for
    /// the core to deliver (RAIL-105). Links to anything else do nothing,
    /// and a rail with none keeps the ticket, done. When its session picked
    /// rails with `send_to`, only the links to those rails act (RAIL-148).
    /// It moves along the one `move` link to a rail that acts, after the
    /// copies are made from it, done; with two or more, each copies and it
    /// stays done (RAIL-149). Nothing for a ticket that isn't done.
    pub fn send_along(&self, project_id: &str, ticket_id: &str) -> Vec<RailMessage> {
        let now = self.now();
        let mut changed = false;
        let messages = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let Some(ticket) = board.tickets.get(ticket_id).filter(|t| t.is_done()).cloned() else {
                return Vec::new();
            };
            let Some(rail) = board.rails.get(&ticket.rail).cloned() else {
                return Vec::new();
            };
            let send_to = ticket.report.as_ref().and_then(|r| r.send_to.as_deref());
            let is_rail = |id: &str| board.rails.contains_key(id);
            let acting = routed(board.links.values(), &rail.id, send_to, is_rail);
            let mover = moves_along(&acting, is_rail).map(|l| l.id.clone());
            let links: Vec<_> = acting.into_iter().cloned().collect();
            let mut messages = Vec::new();
            let mut move_to = None;
            for link in links {
                let Some(to) = link.to.node.as_deref() else {
                    continue;
                };
                if board.rails.contains_key(to) {
                    changed = true;
                    if mover.as_ref() == Some(&link.id) {
                        move_to = Some(to.to_owned());
                    } else if let Some(copy) = copy_ticket(board, ticket_id, to, now) {
                        // RAIL-124: the next rail's brain hears what arrived.
                        brain::heard(board, to, &copy.id, RailEventKind::Arrived, "", now);
                    }
                } else if let Some(node) = board.nodes.get(to) {
                    // A card that's archived, a terminal, or gone gets nothing.
                    if !node.archived && node.kind != Some(SessionKind::Terminal) {
                        messages.push(RailMessage {
                            session_id: to.to_owned(),
                            text: text::rail_message(&rail, &ticket),
                        });
                    }
                } else if let Some(note) = board.notes.get_mut(to)
                    && !set(note.session_id.as_deref())
                    && let Some(text) = add_line(&note.text, &note_line(&ticket))
                {
                    note.text = text;
                    changed = true;
                }
            }
            // RAIL-149: it moves last, so the copies are of it done here.
            if let Some(to) = move_to {
                match move_ticket(board, ticket_id, &to, now) {
                    Some(Moved::On) => brain::heard(board, &to, ticket_id, RailEventKind::Arrived, "", now),
                    Some(Moved::GoneRound) => {
                        brain::heard(board, &rail.id, ticket_id, RailEventKind::NeedsYou, GONE_ROUND, now);
                        super::held::heard_needs_you(board, ticket_id, GONE_ROUND, now);
                    }
                    None => {}
                }
            }
            messages
        });
        if changed {
            self.rails_changed(project_id);
        }
        messages
    }
}
