//! Dragging a ticket to another rail (spec 23, TICKET-026…TICKET-028): its
//! chip pressed and lifted, following the pointer over the board, the rail
//! under it lit (RAIL-034), and let go: moved there (`rails:move-ticket`),
//! loose on the board when it's let go over open board
//! (`rails:ticket-to-board`, TICKET-030), or back to its place with the
//! board's glide. A working ticket only gives a little, and says why it
//! can't go. A loose ticket is dragged as any thing on the board is, and
//! lands the same way (TICKET-034).

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, IntoElement, MouseDownEvent, ParentElement, Pixels, Point as GPoint, Styled, Window, div, px,
};
use nodus_board::geometry::Point;
use nodus_board::rails::diagram::{CHIP_H, CHIP_W};
use nodus_board::rails::{STILL_WORKING, outputs};
use nodus_domain::{BoardTicket, Rect, TicketStatus};

use super::canvas::{BoardCanvas, Gesture};
use super::cards::ticket::{self, ChipLook};
use super::scene::NodeKind;
use super::units::zoomed;
use crate::theme::{self, fonts, motion};

/// TICKET-028: how far a working ticket gives as it's pulled, at most, in
/// board units, and over how long a pull it gets there.
const HELD_GIVE: f64 = 14.0;
const HELD_PULL: f64 = 80.0;
/// TICKET-028: how long its hint stays once it's let go.
const HINT_MS: u64 = 1500;
/// TICKET-027, TICKET-028: the board's glide (a note's, a tile's).
const SETTLE_MS: u64 = 420;
/// TICKET-026: a lifted chip's own place shows it at this.
pub const GHOST: f32 = 0.3;

/// A chip gliding into its place once it's let go: back where it was, or
/// into the rail it moved to (wherever that place is drawn now).
#[derive(Debug, Clone)]
pub(crate) struct Settle {
    pub ticket: String,
    /// Going back to where it was lifted from: its place shows it as it
    /// did while it was lifted, until it's there.
    pub back: bool,
    pub from: Rect,
    pub start: Instant,
    pub duration: Duration,
}

impl Settle {
    /// How far it has come, 0…1, eased; None once it's there.
    fn progress(&self, now: Instant) -> Option<f32> {
        let t = now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32().max(1e-6);
        (t < 1.0).then(|| motion::ease_out(t))
    }
}

/// TICKET-028: the hint under a working ticket that was dragged: shown
/// while it's held, and until `until` once it's let go.
#[derive(Debug, Clone)]
pub(crate) struct HeldHint {
    pub ticket: String,
    pub until: Option<Instant>,
}

/// TICKET-028: how far a working ticket gives when the pointer has gone
/// (`dx`, `dy`) board units from where it was pressed: a little, ever
/// less, never more than [`HELD_GIVE`].
pub fn held_give(dx: f64, dy: f64) -> (f64, f64) {
    let d = dx.hypot(dy);
    if d < 1e-9 {
        return (0.0, 0.0);
    }
    let give = HELD_GIVE * (1.0 - (-d / HELD_PULL).exp());
    (dx / d * give, dy / d * give)
}

/// What a let-go chip's centre is over.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Under {
    /// A rail, the topmost thing there, by id.
    Rail(String),
    /// The archive or the note pad, where nothing is put down.
    Away,
    /// Open board, or a thing on it that isn't a rail.
    Board,
}

/// Where a ticket that's let go lands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Landing {
    /// Onto another rail, into its queue (TICKET-027, TICKET-034).
    Rail(String),
    /// Loose on the board, its chip's top-left here (TICKET-030).
    Board(Point),
    /// Back where it was (TICKET-028).
    Back,
}

/// TICKET-027, TICKET-028, TICKET-030, TICKET-034: where a ticket let go
/// with its chip at `chip`, its centre over `under`, lands: on another rail
/// (any rail, for a loose one), loose where it is over open board (rounded),
/// or back from its own rail, the archive or the pad. A working one goes
/// back, unless it's loose, working where it is: that one moves on the
/// board, and only onto a rail goes back (TICKET-038).
pub(crate) fn landing(ticket: &BoardTicket, chip: Rect, under: Under) -> Landing {
    if ticket.status == TicketStatus::Working && !(ticket.is_loose() && under == Under::Board) {
        return Landing::Back;
    }
    match under {
        Under::Rail(rail) if rail != ticket.rail => Landing::Rail(rail),
        Under::Rail(_) | Under::Away => Landing::Back,
        Under::Board => Landing::Board(Point {
            x: nodus_domain::js::round(chip.x),
            y: nodus_domain::js::round(chip.y),
        }),
    }
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let t = f64::from(t);
    let mix = |x: f64, y: f64| x + (y - x) * t;
    Rect {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        w: mix(a.w, b.w),
        h: mix(a.h, b.h),
    }
}

impl BoardCanvas {
    /// TICKET-021, TICKET-026: a press on a ticket's chip: a click, or a
    /// drag once it moves.
    pub(crate) fn press_ticket(
        &mut self,
        id: &str,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(chip) = self.ticket_box(id) else { return };
        window.focus(&self.focus, cx);
        let p = self.to_flow(e.position);
        self.pointer = Some(e.position);
        self.gesture = Gesture::TicketPress {
            ticket: id.to_owned(),
            start: e.position,
            grab: Point {
                x: p.x - chip.x,
                y: p.y - chip.y,
            },
            lift: !self.read_only(),
        };
    }

    /// The ticket lifted now, if any.
    pub(crate) fn lifted_ticket(&self) -> Option<&str> {
        match &self.gesture {
            Gesture::TicketDrag { ticket, .. } => Some(ticket),
            _ => None,
        }
    }

    /// A chip gliding into its place after it was let go: whether it's
    /// going back to where it was.
    pub(crate) fn settling(&self, ticket: &str, now: Instant) -> Option<bool> {
        self.rails
            .settle
            .as_ref()
            .filter(|s| s.ticket == ticket && s.progress(now).is_some())
            .map(|s| s.back)
    }

    /// Where a lifted chip is, in board units: under the pointer where it
    /// was grabbed, or, working, given a little from its place.
    fn lifted_box(&self, ticket: &str, start: GPoint<Pixels>, grab: Point, pointer: GPoint<Pixels>) -> Option<Rect> {
        let working = self.ticket(ticket)?.status == TicketStatus::Working;
        if working {
            let home = self.ticket_box(ticket)?;
            let zoom = self.viewport.zoom.max(0.01);
            let dx = f64::from(f32::from(pointer.x - start.x)) / zoom;
            let dy = f64::from(f32::from(pointer.y - start.y)) / zoom;
            let (gx, gy) = held_give(dx, dy);
            return Some(Rect {
                x: home.x + gx,
                y: home.y + gy,
                ..home
            });
        }
        let p = self.to_flow(pointer);
        Some(Rect {
            x: p.x - grab.x,
            y: p.y - grab.y,
            w: CHIP_W,
            h: CHIP_H,
        })
    }

    /// What a ticket's chip at `chip` is over: the archive or the pad as a
    /// note is (BOARD-061), else the topmost thing under its centre, so a
    /// card over a rail isn't the rail. A loose one's own node isn't it,
    /// nor anything dragged along with it (as `rail_at` skips them).
    pub(crate) fn under(&self, ticket: &str, chip: Rect, dragged: &[(String, Point)]) -> Under {
        let Some(board) = self.board.as_ref() else {
            return Under::Away;
        };
        let (at, size) = (
            Point { x: chip.x, y: chip.y },
            nodus_board::geometry::Size { w: chip.w, h: chip.h },
        );
        let pad = super::layout::note_pad_rect(board.archive);
        if super::layout::is_in_archive(at, self.zone(), size) || super::layout::is_on_pad(at, pad, size) {
            return Under::Away;
        }
        let c = Point {
            x: chip.x + chip.w / 2.0,
            y: chip.y + chip.h / 2.0,
        };
        let top = super::scene::paint_order(&self.nodes)
            .into_iter()
            .rev()
            .map(|i| &self.nodes[i])
            .filter(|n| !n.hidden && n.id != ticket && !dragged.iter().any(|(id, _)| id == &n.id))
            .find(|n| super::layout::contains_point(n.rect(), c));
        match top {
            Some(n) if matches!(n.kind, NodeKind::Rail { .. }) => Under::Rail(n.id.clone()),
            _ => Under::Board,
        }
    }

    /// TICKET-026: the rail a lifted chip's centre is over, if it's not the
    /// ticket's own.
    fn rail_for_ticket(&self, ticket: &BoardTicket, chip: Rect) -> Option<String> {
        match self.under(&ticket.id, chip, &[]) {
            Under::Rail(rail) if rail != ticket.rail => Some(rail),
            _ => None,
        }
    }

    /// The pointer moved while a chip is pressed or lifted.
    pub(crate) fn ticket_pointer_move(&mut self, at: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let (ticket, start, grab) = match self.gesture.clone() {
            Gesture::TicketPress {
                ticket,
                start,
                grab,
                lift,
            } => {
                // BOARD-186: within 4px it's still a click.
                if !lift || super::input::distance(start, at) <= super::input::DRAG_THRESHOLD {
                    return;
                }
                self.close_menu(cx);
                self.rails.hover = None;
                if self.ticket(&ticket).is_some_and(|t| t.status == TicketStatus::Working) {
                    self.rails.held_hint = Some(HeldHint {
                        ticket: ticket.clone(),
                        until: None,
                    });
                    self.rails.hint_timer = None;
                }
                (ticket, start, grab)
            }
            Gesture::TicketDrag {
                ticket, start, grab, ..
            } => (ticket, start, grab),
            _ => return,
        };
        self.gesture = Gesture::TicketDrag {
            ticket: ticket.clone(),
            start,
            grab,
            pointer: at,
        };
        self.ticket_hot(cx);
        cx.notify();
    }

    /// RAIL-034: the rail a lifted chip would land on lights up; none for a
    /// working one (TICKET-028).
    pub(crate) fn ticket_hot(&mut self, cx: &mut Context<'_, Self>) {
        let Gesture::TicketDrag {
            ticket,
            start,
            grab,
            pointer,
        } = &self.gesture
        else {
            return;
        };
        let hot = self.ticket(ticket).cloned().and_then(|tk| {
            if tk.status == TicketStatus::Working {
                return None;
            }
            let chip = self.lifted_box(&tk.id, *start, *grab, *pointer)?;
            self.rail_for_ticket(&tk, chip)
        });
        if self.rails.hot != hot {
            self.rails.hot = hot;
            cx.notify();
        }
    }

    /// Let go: a click on a chip that didn't move (TICKET-021); a lifted
    /// one moves to the rail under it (TICKET-027), sits loose over open
    /// board (TICKET-030), or goes back (TICKET-028).
    pub(crate) fn ticket_pointer_up(&mut self, gesture: Gesture, cx: &mut Context<'_, Self>) {
        match gesture {
            Gesture::TicketPress { ticket, .. } => self.open_ticket(&ticket, cx),
            Gesture::TicketDrag {
                ticket,
                start,
                grab,
                pointer,
            } => self.drop_ticket(&ticket, start, grab, pointer, cx),
            _ => {}
        }
    }

    fn drop_ticket(
        &mut self,
        id: &str,
        start: GPoint<Pixels>,
        grab: Point,
        pointer: GPoint<Pixels>,
        cx: &mut Context<'_, Self>,
    ) {
        self.rails.hot = None;
        let Some(ticket) = self.ticket(id).cloned() else {
            cx.notify();
            return;
        };
        let Some(from) = self.lifted_box(id, start, grab, pointer) else {
            return;
        };
        let working = ticket.status == TicketStatus::Working;
        if working {
            self.rails.held_hint = Some(HeldHint {
                ticket: id.to_owned(),
                until: Some(Instant::now() + Duration::from_millis(HINT_MS)),
            });
            self.rails.hint_timer = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(HINT_MS + 20))
                    .await;
                let _ = this.update(cx, |c, cx| {
                    c.rails.held_hint = None;
                    cx.notify();
                });
            }));
        }
        let land = landing(&ticket, from, self.under(id, from, &[]));
        self.land_ticket(&ticket, &land, cx);
        // Over open board it's where it was let go already.
        if !matches!(land, Landing::Board(_)) {
            self.settle_ticket(id, from, land == Landing::Back, cx);
        }
        cx.notify();
    }

    /// TICKET-027, TICKET-028: a let-go chip glides from `from` into its
    /// place: back where it was, or in the rail it moved to.
    pub(crate) fn settle_ticket(&mut self, id: &str, from: Rect, back: bool, cx: &mut Context<'_, Self>) {
        self.rails.settle = Some(Settle {
            ticket: id.to_owned(),
            back,
            from,
            start: Instant::now(),
            duration: motion::duration(cx, Duration::from_millis(SETTLE_MS)),
        });
    }

    /// TICKET-027, TICKET-030, TICKET-034: the ticket on another rail
    /// (`rails:move-ticket`) or loose on the board (`rails:ticket-to-board`),
    /// here at once and then in the core; a failure says why and the board
    /// as the core has it comes back.
    pub(crate) fn land_ticket(&mut self, ticket: &BoardTicket, land: &Landing, cx: &mut Context<'_, Self>) {
        let now = crate::parity::now_ms(cx);
        // The rail it goes to, or the spot on the board with no rail.
        let (to, spot) = match land {
            Landing::Rail(rail) => (rail.clone(), None),
            Landing::Board(at) => (String::new(), Some(*at)),
            Landing::Back => return,
        };
        // It rides no arrow: it glides there itself (RAIL-110).
        self.moments.carried(&ticket.id, &to);
        let here = to.clone();
        self.patch_ticket_here(
            &ticket.id,
            move |t| match spot {
                Some(at) => outputs::went_loose(t, at.x, at.y),
                None => outputs::moved_on(t, &here, now),
            },
            cx,
        );
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let (project_id, id, back) = (self.project_id.clone(), ticket.id.clone(), ticket.rail.clone());
        cx.spawn(async move |this, cx| {
            let pid = project_id.clone();
            let ticket_id = id.clone();
            let done = crate::board::on_core(&rt, async move {
                match spot {
                    Some(at) => nodus.rails().ticket_to_board(&pid, &ticket_id, at).await,
                    None => nodus.rails().move_ticket(&pid, &ticket_id, &to).await,
                }
            })
            .await;
            if let Err(err) = done {
                let _ = this.update(cx, |c, cx| {
                    c.show_toast(err.ipc_message(), cx);
                    c.moments.carried(&id, &back);
                    c.state.update(cx, |s, cx| s.load_board(&project_id, cx));
                });
            }
        })
        .detach();
    }

    /// TICKET-026…TICKET-028: the lifted chip over the board, or the one
    /// gliding into its place, and the hint under a working one.
    pub(crate) fn render_lifted_ticket(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        let now = Instant::now();
        let lifted = match &self.gesture {
            Gesture::TicketDrag {
                ticket,
                start,
                grab,
                pointer,
            } => self
                .lifted_box(ticket, *start, *grab, *pointer)
                .map(|r| (ticket.clone(), r, true)),
            _ => None,
        };
        let drawn = lifted.or_else(|| {
            let settle = self.rails.settle.clone()?;
            let Some(p) = settle.progress(now) else {
                self.rails.settle = None;
                return None;
            };
            let home = self.ticket_box(&settle.ticket)?;
            window.request_animation_frame();
            Some((settle.ticket, lerp_rect(settle.from, home, p), false))
        });
        let t = theme::tokens(cx);
        let vp = self.viewport;
        let z = vp.zoom as f32;
        let mut out: Vec<AnyElement> = Vec::new();
        if let Some((id, r, lifted)) = &drawn
            && let Some(tk) = self.ticket(id).cloned()
        {
            let look = ChipLook {
                lifted: *lifted || self.rails.settle.is_some(),
                ..ChipLook::default()
            };
            let chip = ticket::chip(&tk, look, z, &t, window, cx);
            out.push(
                div()
                    .absolute()
                    .left(px((vp.x + r.x * vp.zoom) as f32))
                    .top(px((vp.y + r.y * vp.zoom) as f32))
                    .w(px((r.w * vp.zoom) as f32))
                    .h(px((r.h * vp.zoom) as f32))
                    .font_family(fonts::UI)
                    .child(zoomed(z, div().relative().size_full().child(chip)))
                    .into_any_element(),
            );
        }
        // TICKET-028: under the chip, wherever it's drawn.
        let hint = self
            .rails
            .held_hint
            .clone()
            .filter(|h| h.until.is_none_or(|until| now < until));
        if let Some(hint) = hint {
            let r = drawn
                .as_ref()
                .filter(|(id, ..)| id == &hint.ticket)
                .map(|(_, r, _)| *r)
                .or_else(|| self.ticket_box(&hint.ticket));
            if let Some(r) = r {
                let (cx_, below) = (vp.x + (r.x + r.w / 2.0) * vp.zoom, vp.y + (r.y + r.h) * vp.zoom + 6.0);
                out.push(
                    div()
                        .absolute()
                        .left(px((cx_ - 160.0) as f32))
                        .top(px(below as f32))
                        .w(px(320.))
                        .flex()
                        .justify_center()
                        .child(crate::components::tooltip::bubble(t.dark, STILL_WORKING))
                        .into_any_element(),
                );
            }
        }
        out
    }

    /// A ticket changed here at once, before the core has it: in what the
    /// board draws, and in the store's board it follows.
    fn patch_ticket_here(&mut self, id: &str, f: impl Fn(&mut BoardTicket), cx: &mut Context<'_, Self>) {
        for board in [self.board.as_mut(), self.source.as_mut()].into_iter().flatten() {
            if let Some(t) = board.tickets.iter_mut().find(|t| t.id == id) {
                f(t);
            }
        }
        self.rebuild(cx);
        self.state.update(cx, |s, cx| {
            if let Some(t) = s.board.as_mut().and_then(|b| b.tickets.iter_mut().find(|t| t.id == id)) {
                f(t);
                cx.notify();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticket_028_a_working_ticket_gives_only_a_little() {
        assert_eq!(held_give(0.0, 0.0), (0.0, 0.0));
        let (x, y) = held_give(30.0, 0.0);
        assert!(x > 0.0 && x < 30.0 && y == 0.0, "{x}");
        let (far, _) = held_give(10_000.0, 0.0);
        assert!(far <= HELD_GIVE && far > HELD_GIVE - 0.01);
        let (x, y) = held_give(-300.0, 400.0);
        assert!(x < 0.0 && y > 0.0 && x.hypot(y) < HELD_GIVE);
        // Pulled further, it gives more, never less.
        assert!(held_give(60.0, 0.0).0 > held_give(30.0, 0.0).0);
    }

    fn ticket(rail: &str, status: &str) -> BoardTicket {
        serde_json::from_value(serde_json::json!({
            "id": "t", "number": 41, "title": "Export", "brief": "Export it.", "source": { "kind": "you" },
            "rail": rail, "status": status, "since": 0, "createdAt": 0,
        }))
        .unwrap()
    }

    const CHIP: Rect = Rect {
        x: 612.4,
        y: -40.6,
        w: CHIP_W,
        h: CHIP_H,
    };

    #[test]
    fn ticket_030_let_go_over_open_board_it_lands_loose_where_it_is() {
        let t = ticket("code", "waiting");
        assert_eq!(
            landing(&t, CHIP, Under::Board),
            Landing::Board(Point { x: 612.0, y: -41.0 })
        );
        // Done or needing the user, it goes too: the same ticket, as it is.
        for status in ["done", "needsYou"] {
            assert!(matches!(
                landing(&ticket("code", status), CHIP, Under::Board),
                Landing::Board(_)
            ));
        }
        // Its own rail, the archive and the pad send it back (TICKET-028).
        assert_eq!(landing(&t, CHIP, Under::Rail("code".into())), Landing::Back);
        assert_eq!(landing(&t, CHIP, Under::Away), Landing::Back);
        // Another rail takes it (TICKET-027).
        assert_eq!(
            landing(&t, CHIP, Under::Rail("review".into())),
            Landing::Rail("review".into())
        );
    }

    #[test]
    fn ticket_028_a_working_ticket_always_goes_back() {
        let t = ticket("code", "working");
        for under in [Under::Board, Under::Away, Under::Rail("review".into())] {
            assert_eq!(landing(&t, CHIP, under), Landing::Back);
        }
    }

    #[test]
    fn ticket_038_a_loose_ticket_working_where_it_is_moves_only_on_the_board() {
        let t = ticket("", "working");
        assert_eq!(
            landing(&t, CHIP, Under::Board),
            Landing::Board(Point { x: 612.0, y: -41.0 })
        );
        for under in [Under::Away, Under::Rail("code".into())] {
            assert_eq!(landing(&t, CHIP, under), Landing::Back);
        }
    }

    #[test]
    fn ticket_034_a_loose_ticket_goes_onto_any_rail() {
        let t = ticket("", "waiting");
        // Into the queue of the rail it came from, or another.
        for rail in ["code", "review"] {
            assert_eq!(landing(&t, CHIP, Under::Rail(rail.into())), Landing::Rail(rail.into()));
        }
        // Moved on the board, it stays loose where it's let go.
        assert_eq!(
            landing(&t, CHIP, Under::Board),
            Landing::Board(Point { x: 612.0, y: -41.0 })
        );
        assert_eq!(landing(&t, CHIP, Under::Away), Landing::Back);
    }

    #[test]
    fn ticket_027_a_settling_chip_eases_into_its_place() {
        let now = Instant::now();
        let s = Settle {
            ticket: "t".into(),
            back: true,
            from: Rect {
                x: 0.0,
                y: 0.0,
                w: CHIP_W,
                h: CHIP_H,
            },
            start: now,
            duration: Duration::from_millis(SETTLE_MS),
        };
        assert_eq!(s.progress(now), Some(0.0));
        let half = s.progress(now + Duration::from_millis(SETTLE_MS / 2)).unwrap();
        assert!(half > 0.5, "ease out: past halfway at half the time ({half})");
        assert_eq!(s.progress(now + Duration::from_millis(SETTLE_MS)), None);
        let to = Rect {
            x: 100.0,
            y: 50.0,
            w: CHIP_W,
            h: CHIP_H,
        };
        assert_eq!(lerp_rect(s.from, to, 1.0), to);
    }
}
