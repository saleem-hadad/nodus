//! A ticket on a rail (spec 23): its chip in the diagram, with the stub,
//! status mark and perforated edge (RAIL-044…RAIL-046), a checking one's
//! ring and checks bar (28 CHECK-108, CHECK-109), the place a ticket that
//! moved on leaves (RAIL-048), the chip folding to its ID pill and back
//! (RAIL-110), and what its card says when the pointer rests on it
//! (TICKET-020, CHECK-111). Lengths are board units ([`fu`]) inside a rail,
//! and screen pixels on the card, which floats over the board.

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement, PathBuilder,
    PathStyle, Pixels, Rgba, StatefulInteractiveElement, Styled, Window, canvas, div, point, px,
};
use lyon::tessellation::StrokeOptions;
use nodus_board::rails::checks;
use nodus_board::rails::diagram::{CHIP_H, CHIP_W, PLACE_H, PLACE_W};
use nodus_board::rails::landing;
use nodus_board::rails::order::{self, Tickets};
use nodus_board::rails::outputs;
use nodus_domain::{
    BoardNode, BoardRail, BoardTicket, CheckState, CreatedBy, PauseWhy, RailMode, SessionStatus, SetupState,
    TicketSourceKind, TicketStatus, label,
};

use super::status_dot::status_dot;
use super::{Shade, Shadow, Z, anim, fade};
use crate::board::units::fu;
use crate::components::icon::{Icon, icon};
use crate::components::status_dot::breathe_at;
use crate::theme::fonts;
use crate::theme::tokens::Tokens;

/// RAIL-044: the stub, and where the perforation runs down it.
pub const STUB_W: f32 = 44.0;
const PERF_FROM: f32 = 6.0;
const PERF_TO: f32 = 38.0;
/// RAIL-110: the ID pill a chip folds down to, which its place is (RAIL-048).
pub const PILL_W: f32 = PLACE_W as f32;
pub const PILL_H: f32 = PLACE_H as f32;
/// RAIL-044: the title's room: 8 in from the perforation and the right edge.
const TITLE_W: f32 = CHIP_W as f32 - STUB_W - 16.0;
/// RAIL-044: its font size, and how many lines it may take.
const TITLE_SIZE: f32 = 12.0;
const TITLE_LINES: usize = 2;

/// How wide a text is drawn in the UI font, `size` units big: in board
/// units, the same at any zoom.
pub fn measurer(window: &Window, size: f32, weight: FontWeight, tabular: bool) -> impl Fn(&str) -> f64 + use<> {
    let ts: std::rc::Rc<gpui::WindowTextSystem> = window.text_system().clone();
    move |text: &str| {
        if text.is_empty() {
            return 0.0;
        }
        let font = gpui::Font {
            weight,
            features: if tabular {
                fonts::tabular()
            } else {
                gpui::FontFeatures::default()
            },
            ..gpui::font(fonts::UI)
        };
        let run = gpui::TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = ts.shape_line(gpui::SharedString::from(text.to_owned()), px(size), &[run], None);
        f64::from(f32::from(shaped.width))
    }
}

/// The longest start of `text`, cut at a character, that `fits`.
fn longest_start(text: &str, fits: &dyn Fn(&str) -> bool) -> usize {
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(i, _)| i)
        .skip(1)
        .chain([text.len()])
        .collect();
    // Binary search over where it ends: the shortest never fits less.
    let (mut lo, mut hi) = (0usize, ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&text[..ends[mid - 1]]) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    if lo == 0 { 0 } else { ends[lo - 1] }
}

/// A text cut with `…` where it doesn't fit `width`.
pub fn ellipsized(text: &str, width: f64, measure: &dyn Fn(&str) -> f64) -> String {
    if measure(text) <= width {
        return text.to_owned();
    }
    let end = longest_start(text, &|s| measure(&format!("{}…", s.trim_end())) <= width);
    format!("{}…", text[..end].trim_end())
}

/// RAIL-044: a title as a chip draws it, `width` wide in at most `lines`
/// lines: words that fit on a line together; a word too long for a whole
/// line broken across it with a hyphen; and the last line cut with `…`
/// when the rest doesn't fit it. `measure` says how wide a text is.
pub fn title_lines(title: &str, width: f64, lines: usize, measure: &dyn Fn(&str) -> f64) -> Vec<String> {
    let mut words: std::collections::VecDeque<String> = title.split_whitespace().map(str::to_owned).collect();
    let mut out: Vec<String> = Vec::new();
    while !words.is_empty() && out.len() < lines {
        if out.len() + 1 == lines {
            let rest: Vec<String> = words.drain(..).collect();
            out.push(ellipsized(&rest.join(" "), width, measure));
            break;
        }
        let mut line = String::new();
        while let Some(word) = words.front() {
            let candidate = if line.is_empty() {
                word.clone()
            } else {
                format!("{line} {word}")
            };
            if measure(&candidate) <= width {
                line = candidate;
                words.pop_front();
                continue;
            }
            if line.is_empty() {
                // As much of it as fits with a hyphen, at least a letter,
                // leaving at least three for the next line where it can.
                let fit = longest_start(word, &|s| measure(&format!("{s}-")) <= width);
                let at: Vec<usize> = word.char_indices().map(|(i, _)| i).chain([word.len()]).collect();
                let chars = at.len() - 1;
                let taken = at.iter().position(|&i| i == fit).unwrap_or(0).max(1);
                let taken = if chars - taken < 3 && chars >= 6 {
                    taken.min(chars - 3).max(3)
                } else {
                    taken
                };
                let (head, tail) = word.split_at(at[taken.min(chars)]);
                line = if tail.is_empty() {
                    head.to_owned()
                } else {
                    format!("{head}-")
                };
                if tail.is_empty() {
                    words.pop_front();
                } else {
                    words[0] = tail.to_owned();
                }
            }
            break;
        }
        out.push(line);
    }
    out
}

thread_local! {
    /// Titles as they were laid out, so a chip isn't measured every frame.
    static TITLES: std::cell::RefCell<std::collections::HashMap<String, Vec<String>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// RAIL-044: a chip's title lines, measured once.
fn chip_title(title: &str, window: &Window) -> Vec<String> {
    if let Some(lines) = TITLES.with(|t| t.borrow().get(title).cloned()) {
        return lines;
    }
    let measure = measurer(window, TITLE_SIZE, FontWeight::MEDIUM, false);
    let lines = title_lines(title, f64::from(TITLE_W), TITLE_LINES, &measure);
    TITLES.with(|t| {
        let mut t = t.borrow_mut();
        if t.len() > 4000 {
            t.clear();
        }
        t.insert(title.to_owned(), lines.clone());
    });
    lines
}

/// How long ago, as the card says it (TICKET-020): `just now`, `5m ago`,
/// `2h ago`, `3d ago`.
pub fn ago(now: f64, then: f64) -> String {
    let s = ((now - then) / 1000.0).max(0.0);
    if s < 60.0 {
        "just now".to_owned()
    } else if s < 3600.0 {
        format!("{}m ago", (s / 60.0).floor())
    } else if s < 86_400.0 {
        format!("{}h ago", (s / 3600.0).floor())
    } else {
        format!("{}d ago", (s / 86_400.0).floor())
    }
}

/// TICKET-020: where a ticket came from and how long ago: `From you · 5m
/// ago`, `From a sticky note`, `From “<session title>”`, `From
/// “<rail>”’s brain`, `From T-38` for a copy, `From “<view>”` (`From a
/// view` once it's gone, TICKET-056). SRV-228, RAIL-164: on a server's
/// board, `From @<login>` for one another member made; `me` is this
/// person's login there.
pub fn source_line(
    ticket: &BoardTicket,
    tickets: &Tickets<'_>,
    rail_name: &dyn Fn(&str) -> Option<String>,
    view_name: &dyn Fn(&str) -> Option<String>,
    me: Option<&str>,
    now: f64,
) -> String {
    let from = match ticket.source.kind {
        TicketSourceKind::You => match ticket.created_by().filter(|by| Some(*by) != me) {
            Some(by) => format!("From @{by}"),
            None => "From you".to_owned(),
        },
        TicketSourceKind::View => match ticket.source.id.as_deref().and_then(view_name) {
            Some(title) => format!("From “{title}”"),
            None => "From a view".to_owned(),
        },
        TicketSourceKind::Note => "From a sticky note".to_owned(),
        TicketSourceKind::Session => match ticket.source.title.as_deref().filter(|t| !t.trim().is_empty()) {
            Some(title) => format!("From “{title}”"),
            None => "From a session".to_owned(),
        },
        TicketSourceKind::Rail => {
            let original = ticket.copied_from.as_deref().and_then(|id| tickets.get(id));
            match (original, &ticket.copied_from) {
                (Some(o), _) => format!("From {}", o.label()),
                // A copy whose original was deleted, or a brain's split.
                (None, copied) => {
                    let name = ticket
                        .source
                        .id
                        .as_deref()
                        .and_then(rail_name)
                        .or_else(|| ticket.source.title.clone())
                        .unwrap_or_default();
                    if copied.is_some() {
                        format!("From “{name}”")
                    } else {
                        format!("From “{name}”’s brain")
                    }
                }
            }
        }
    };
    format!("{from} · {}", ago(now, ticket.created_at))
}

/// How a ticket's state line is coloured (TICKET-020).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    /// `Needs you: …`, in the waiting status colour.
    NeedsYou,
}

/// RAIL-163, RAIL-166: what a working ticket says of its session on a
/// server, in place of `Working`: that it waits for a Claude account, in
/// the pool's words, or that its worktree is being set up, with the setup's
/// last line. None otherwise.
pub fn session_line(session: &BoardNode) -> Option<String> {
    if let Some(note) = session
        .account_note()
        .filter(|note| note.starts_with("Waiting for a Claude account"))
    {
        return Some(note);
    }
    let setup = session.setup().filter(|s| s.state == SetupState::Running)?;
    Some(if setup.line.trim().is_empty() {
        "Working · setting up".to_owned()
    } else {
        format!("Working · setting up: {}", setup.line.trim())
    })
}

/// TICKET-031, TICKET-036: what a loose ticket that's waiting says it's doing.
pub const NOT_ON_A_RAIL: &str = "Not on a rail. ▶ runs it here, or drop it on one to queue it.";

/// TICKET-056: what a ticket a view holds says it's doing.
pub fn in_view_line(view: &str) -> String {
    format!("In “{view}”. Drag it onto a rail to queue it.")
}

/// TICKET-057: what a ticket's url chip reads: its key, or else the url's
/// host (`linear.app`).
pub fn url_label(ticket: &BoardTicket) -> String {
    if let Some(key) = ticket.key.as_deref().filter(|k| !k.is_empty()) {
        return key.to_owned();
    }
    let url = ticket.url.as_deref().unwrap_or_default();
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map_or(host, |(_, h)| h).to_owned()
}

/// TICKET-020: what a ticket is doing: `Waiting for T-40` (`… and 2
/// more`), `Waiting for the brain`, `Waiting for nodus-host to restart`
/// (SRV-227), `Waiting for its turn`, `Working` (`Working · second try`),
/// `Checking · …` (28 CHECK-111, at `now`), `Done`, `Needs you: <reason>`,
/// or `Paused at the usage limit`; loose and waiting, [`NOT_ON_A_RAIL`]
/// (TICKET-031). 30 LAND-052: on a landing rail, `Landing…`, `Waiting to
/// land · after T-42`, `Conflicts with main · back to its session`,
/// `Couldn’t land` and `CI on main failed · fixing`.
pub fn state_line(
    ticket: &BoardTicket,
    rail: Option<&BoardRail>,
    tickets: &Tickets<'_>,
    brain_on_board: bool,
    now: f64,
) -> (String, Tone) {
    let limited = rail
        .and_then(|r| r.paused.as_ref())
        .is_some_and(|p| p.why == PauseWhy::Limit);
    let paused = limited && ticket.status == TicketStatus::Working;
    if !paused && let Some((words, needs_you)) = landing::state_line(ticket, tickets.all().iter().copied()) {
        return (words, if needs_you { Tone::NeedsYou } else { Tone::Plain });
    }
    match ticket.status {
        TicketStatus::Done => ("Done".to_owned(), Tone::Plain),
        TicketStatus::NeedsYou => match ticket.reason.as_deref().filter(|r| !r.trim().is_empty()) {
            Some(reason) => (format!("Needs you: {reason}"), Tone::NeedsYou),
            None => ("Needs you".to_owned(), Tone::NeedsYou),
        },
        TicketStatus::Working if limited => ("Paused at the usage limit".to_owned(), Tone::Plain),
        TicketStatus::Working if ticket.tries >= 2 => ("Working · second try".to_owned(), Tone::Plain),
        TicketStatus::Working => ("Working".to_owned(), Tone::Plain),
        // 28 CHECK-111: which of its rail's checks run.
        TicketStatus::Checking => (
            checks::checking_line(ticket, tickets.all().iter().copied(), now),
            Tone::Plain,
        ),
        TicketStatus::Waiting if ticket.is_loose() => (NOT_ON_A_RAIL.to_owned(), Tone::Plain),
        // SRV-227: ready, it waits only for the server's host to restart.
        TicketStatus::Waiting if rail.is_some_and(|r| r.holds_for_host(&ticket.id)) => {
            (outputs::WAITING_FOR_HOST.to_owned(), Tone::Plain)
        }
        TicketStatus::Waiting => {
            let unmet = order::unmet_needs(tickets, ticket);
            if let Some(first) = unmet.first() {
                let more = unmet.len() - 1;
                if more == 0 {
                    (format!("Waiting for {}", first.label()), Tone::Plain)
                } else {
                    (format!("Waiting for {} and {more} more", first.label()), Tone::Plain)
                }
            } else if rail.is_some_and(|r| r.mode == RailMode::Brain) && brain_on_board && !ticket.looked {
                ("Waiting for the brain".to_owned(), Tone::Plain)
            } else {
                ("Waiting for its turn".to_owned(), Tone::Plain)
            }
        }
    }
}

/// TICKET-020: `Been through`: the rails it has been done on, then the one
/// it's on, joined by ` → `. None when it has been on no other.
pub fn been_through(ticket: &BoardTicket, rail_name: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let mut names: Vec<String> = ticket.passed.iter().filter_map(|id| rail_name(id)).collect();
    if ticket.passed.last() != Some(&ticket.rail)
        && let Some(here) = rail_name(&ticket.rail)
    {
        names.push(here);
    }
    (names.len() > 1).then(|| names.join(" → "))
}

/// A pull request's chip: `#93`, or the link's last part.
pub fn pr_label(url: &str) -> String {
    let last = url.trim_end_matches('/').rsplit('/').next().unwrap_or(url);
    if !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit()) {
        format!("#{last}")
    } else {
        last.to_owned()
    }
}

/// RAIL-048: what a place says when the pointer rests on it: `T-41 →
/// Review`, or `T-41 → the board` when it went from here to sit loose
/// there (TICKET-030), the name of no rail.
pub fn place_text(ticket: &BoardTicket, to: &str) -> String {
    let to = if to.is_empty() && ticket.is_loose() {
        "the board"
    } else {
        to
    };
    format!("{} → {to}", label(ticket.number))
}

/// RAIL-045: a ticket's status mark: a 7-unit dot, breathing while it
/// works and pulsing while it needs the user, a hollow ring while it's
/// checked (28 CHECK-108), or a 10-unit check once done.
pub fn status_mark(
    id: &str,
    status: TicketStatus,
    z: f32,
    t: &Tokens,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = ElementId::Name(format!("ticket-mark-{id}").into());
    match status {
        TicketStatus::Done => icon(Icon::Check, 10.0 * z, 2.5, t.status_done).into_any_element(),
        TicketStatus::Waiting => div()
            .flex_none()
            .size(fu(7.))
            .rounded_full()
            .bg(t.text_tertiary)
            .into_any_element(),
        TicketStatus::Working => status_dot(key, SessionStatus::Working, true, Z(z), window, cx).into_any_element(),
        TicketStatus::Checking => checking_ring(key, t.status_working, z, window, cx).into_any_element(),
        TicketStatus::NeedsYou => status_dot(key, SessionStatus::Waiting, true, Z(z), window, cx).into_any_element(),
    }
}

/// 28 CHECK-108: a checking ticket's mark: a hollow 7-unit ring with a
/// 1.5-unit edge, breathing as a working dot does (CARD-012): its breath a
/// fainter ring round it. The card's row for a check that runs has it too
/// (CHECK-110).
pub fn checking_ring(key: ElementId, color: Rgba, z: f32, window: &mut Window, cx: &mut App) -> Div {
    let z = Z(z);
    let (spread, share) = breathe_at(anim::cycle(window, cx, key, Duration::from_millis(1600)), true);
    div()
        .flex_none()
        .relative()
        .size(z.px(7.))
        .when(spread > 0.0 && share > 0.0, |d| {
            d.child(
                div()
                    .absolute()
                    .left(z.px(-spread))
                    .top(z.px(-spread))
                    .size(z.px(7.0 + 2.0 * spread))
                    .rounded_full()
                    .border(z.px(spread))
                    .border_color(fade(color, share)),
            )
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .border(z.px(1.5))
                .border_color(color),
        )
}

/// 28 CHECK-109: the checks bar: 2 units tall, 3 above the chip's bottom
/// edge, 8 in from either side, a segment each 2 apart.
const BAR_H: f32 = 2.0;
const BAR_ABOVE: f32 = 3.0;
const BAR_IN: f32 = 8.0;
const BAR_GAP: f32 = 2.0;

/// CHECK-109: a segment's colour: `border_strong` pending, `status_working`
/// while running (`breath` its share), as the ring is, `status_done` passed,
/// `status_waiting` failed, each at 45% when it couldn't run or was skipped.
pub fn segment_color(state: CheckState, breath: f32, t: &Tokens) -> Rgba {
    match state {
        CheckState::Pending => t.border_strong,
        CheckState::Running => fade(t.status_working, breath),
        CheckState::Passed => t.status_done,
        CheckState::Failed => t.status_waiting,
        CheckState::CouldntRun => fade(t.status_waiting, 0.45),
        CheckState::Skipped => fade(t.status_done, 0.45),
    }
}

/// CHECK-109: the checks bar along a checking chip's bottom, a segment a
/// check of its run, while it's checked and while it needs the user after
/// a run that didn't pass.
fn checks_bar(ticket: &BoardTicket, t: &Tokens, window: &mut Window, cx: &mut App) -> Option<Div> {
    if !checks::shows_bar(ticket) {
        return None;
    }
    let states = checks::bar_states(ticket.check_run.as_ref()?);
    if states.is_empty() {
        return None;
    }
    // Breathing as the ring does: down to 55% and back.
    let breath = if states.contains(&CheckState::Running) {
        let key = ElementId::Name(format!("ticket-bar-{}", ticket.id).into());
        let at = anim::cycle(window, cx, key, Duration::from_millis(1600));
        1.0 - 0.45 * anim::half_way(at, crate::theme::motion::ease_in_out)
    } else {
        1.0
    };
    let n = states.len() as f32;
    let width = CHIP_W as f32 - 2.0 * BAR_IN;
    let each = (width - BAR_GAP * (n - 1.0)) / n;
    Some(
        div()
            .absolute()
            .left(fu(BAR_IN))
            .top(fu(CHIP_H as f32 - BAR_ABOVE - BAR_H))
            .w(fu(width))
            .h(fu(BAR_H))
            .flex()
            .gap(fu(BAR_GAP))
            .children(states.into_iter().map(|s| {
                div()
                    .flex_none()
                    .w(fu(each))
                    .h_full()
                    .rounded_full()
                    .bg(segment_color(s, breath, t))
            })),
    )
}

/// How a chip is drawn this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ChipLook {
    /// RAIL-046: waiting for needs not met yet: 45%.
    pub faded: bool,
    /// RAIL-048: 0…1 through the accent ring after a place was clicked.
    pub ring: Option<f32>,
    /// RAIL-110: 0 a chip, 1 its ID pill, eased.
    pub fold: f32,
    /// TICKET-026: lifted off its rail, with the large shadow.
    pub lifted: bool,
    /// TICKET-031: loose on the board, with the small shadow a thing on the
    /// board has.
    pub loose: bool,
    /// TICKET-031: a loose one selected, ringed in `accent`.
    pub selected: bool,
}

/// RAIL-044: a ticket's chip, 124×44, at the top-left of its slot.
pub fn chip(ticket: &BoardTicket, look: ChipLook, z: f32, t: &Tokens, window: &mut Window, cx: &mut App) -> Div {
    let e = look.fold.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * e;
    let (cw, ch) = (CHIP_W as f32, CHIP_H as f32);
    let (w, h) = (lerp(cw, PILL_W), lerp(ch, PILL_H));
    let mark = status_mark(&ticket.id, ticket.status, z, t, window, cx);
    let bar = checks_bar(ticket, t, window, cx);
    // The stub's middle, sliding to the pill's as it folds.
    let label_cx = lerp(STUB_W / 2.0, cw / 2.0);
    let label_top = lerp(22.0, (ch - 14.0) / 2.0);
    let rest = (1.0 - 2.0 * e).max(0.0);
    // RAIL-048's ring fades out over its second; a selected chip's stays.
    let ring_alpha = if look.selected {
        Some(1.0)
    } else {
        look.ring.map(|p| 1.0 - crate::theme::motion::ease_out(p))
    };
    let ring = ring_alpha.map(|a| {
        div()
            .absolute()
            .left(fu(-3.))
            .top(fu(-3.))
            .w(fu(cw + 6.))
            .h(fu(ch + 6.))
            .rounded(fu(11.))
            .border(fu(2.))
            .border_color(Rgba {
                a: t.accent.a * a,
                ..t.accent
            })
    });
    let perforation = (0..((PERF_TO - PERF_FROM) / 4.0) as usize).map(|i| {
        div()
            .absolute()
            .left(fu(STUB_W))
            .top(fu(PERF_FROM + 4.0 * i as f32))
            .w(fu(1.))
            .h(fu(2.))
            .bg(t.border_strong)
    });
    div()
        .absolute()
        .size(fu(0.))
        .left_0()
        .top_0()
        .when(look.faded, |d| d.opacity(0.45))
        .child(
            div()
                .absolute()
                .left(fu((cw - w) / 2.0))
                .top(fu((ch - h) / 2.0))
                .w(fu(w))
                .h(fu(h))
                .rounded(fu(lerp(8.0, PILL_H / 2.0)))
                .bg(t.bg_elevated)
                .border(fu(1.))
                .border_color(t.border)
                .when(look.loose && !look.lifted, |d| d.shadow(t.sm()))
                .when(look.lifted, |d| d.shadow(t.lg())),
        )
        .children(ring)
        .when(rest > 0.0, |d| {
            d.child(
                div()
                    .absolute()
                    .left(fu(STUB_W / 2.0 - 5.0))
                    .top(fu(10.))
                    .size(fu(10.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(rest)
                    .child(mark),
            )
            .children(perforation.map(|p| p.opacity(rest)))
            .children(bar.map(|b| b.opacity(rest)))
            .child(
                div()
                    .absolute()
                    .left(fu(STUB_W + 8.0))
                    .top_0()
                    .w(fu(cw - STUB_W - 16.0))
                    .h(fu(ch))
                    .flex()
                    .items_center()
                    .opacity(rest)
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .text_size(fu(TITLE_SIZE))
                            .line_height(fu(16.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text_primary)
                            .whitespace_nowrap()
                            .children(
                                chip_title(&ticket.title, window)
                                    .into_iter()
                                    .map(|line| div().child(line)),
                            ),
                    ),
            )
        })
        .child(
            div()
                .absolute()
                .left(fu(label_cx - 22.0))
                .top(fu(label_top))
                .w(fu(44.))
                .h(fu(14.))
                .flex()
                .justify_center()
                .text_size(fu(if ticket.number == 0 { 10. } else { 11. }))
                .line_height(fu(14.))
                .font_weight(FontWeight::MEDIUM)
                .font_features(fonts::tabular())
                .text_color(t.text_secondary)
                .whitespace_nowrap()
                .child(stub_label(ticket, window)),
        )
}

/// RAIL-044: what a chip's stub reads: `T-41`, or, with no number yet, its
/// key at 10 units, cut with `…` to fit (VIEW-168).
fn stub_label(ticket: &BoardTicket, window: &Window) -> String {
    if ticket.number > 0 {
        return ticket.label();
    }
    let measure = measurer(window, 10.0, FontWeight::MEDIUM, true);
    ellipsized(&ticket.label(), STUB_W as f64 - 4.0, &measure)
}

/// The lane's own colour in a chip's box, so arrows passing under a faded
/// chip don't show through it.
pub fn underlay(t: &Tokens) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .w(fu(CHIP_W as f32))
        .h(fu(CHIP_H as f32))
        .rounded(fu(8.))
        .bg(t.bg_canvas)
        .child(div().size_full().rounded(fu(8.)).bg(t.bg_sunken))
}

/// RAIL-048: where a ticket that moved on was: the ID pill its chip folded
/// down to (RAIL-110), no fill, a dashed edge, `T-41`.
pub fn place(text: String, opacity: f32, z: f32, t: &Tokens) -> Div {
    let color = t.border_strong;
    div()
        .absolute()
        .left_0()
        .top_0()
        .w(fu(PILL_W))
        .h(fu(PILL_H))
        .opacity(opacity)
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    dashed_rect(bounds.origin, w, h, h / 2.0, z, (4.0 * z, 3.0 * z), color, window);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(fu(11.))
                .line_height(fu(14.))
                .font_features(fonts::tabular())
                .text_color(t.text_tertiary)
                .whitespace_nowrap()
                .child(text),
        )
}

/// A dashed rounded rectangle, its dashes `dash` on and off.
#[allow(clippy::too_many_arguments)]
pub fn dashed_rect(
    origin: gpui::Point<Pixels>,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    dash: (f32, f32),
    color: Rgba,
    window: &mut Window,
) {
    // Inset by half the line so it sits inside the box, as a border does.
    let half = width / 2.0;
    let (x, y, w, h) = (
        f32::from(origin.x) + half,
        f32::from(origin.y) + half,
        w - width,
        h - width,
    );
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let options = StrokeOptions::default().with_line_width(width);
    let mut path = PathBuilder::stroke(px(width))
        .with_style(PathStyle::Stroke(options))
        .dash_array(&[px(dash.0), px(dash.1)]);
    let p = |a: f32, b: f32| point(px(a), px(b));
    let k = 0.5523;
    path.move_to(p(x + r, y));
    path.line_to(p(x + w - r, y));
    path.cubic_bezier_to(p(x + w, y + r), p(x + w - r + k * r, y), p(x + w, y + r - k * r));
    path.line_to(p(x + w, y + h - r));
    path.cubic_bezier_to(
        p(x + w - r, y + h),
        p(x + w, y + h - r + k * r),
        p(x + w - r + k * r, y + h),
    );
    path.line_to(p(x + r, y + h));
    path.cubic_bezier_to(p(x, y + h - r), p(x + r - k * r, y + h), p(x, y + h - r + k * r));
    path.line_to(p(x, y + r));
    path.cubic_bezier_to(p(x + r, y), p(x, y + r - k * r), p(x + r - k * r, y));
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

impl crate::board::canvas::BoardCanvas {
    /// TICKET-030, TICKET-031: a loose ticket's chip, as its node draws it:
    /// ringed while selected, with the large shadow while it's dragged, and
    /// its card when the pointer rests on it (TICKET-020). Its node takes
    /// presses, clicks and right-clicks as any thing on the board's does.
    pub(crate) fn render_loose_ticket(
        &mut self,
        ticket: &BoardTicket,
        selected: bool,
        dragging: bool,
        zoom: f32,
        window: &mut Window,
        cx: &mut gpui::Context<'_, Self>,
    ) -> AnyElement {
        let t = crate::theme::tokens(cx);
        let look = ChipLook {
            ring: self.rails.ring(&ticket.id, std::time::Instant::now()),
            lifted: dragging,
            loose: true,
            selected,
            ..ChipLook::default()
        };
        if look.ring.is_some() {
            window.request_animation_frame();
        }
        let id = ticket.id.clone();
        // TICKET-036: its ▶, while the pointer is over it.
        let over = window.use_keyed_state(anim::key(&ticket.id, "loose-over"), cx, |_, _| false);
        let play = self
            .can_start_here(ticket)
            .then(|| self.play(&ticket.id, *over.read(cx) && !dragging, zoom, &t, window, cx));
        div()
            .id(ElementId::Name(format!("loose-ticket-{}", ticket.id).into()))
            .relative()
            .size_full()
            .when(!dragging, |d| d.cursor(gpui::CursorStyle::PointingHand))
            .child(chip(ticket, look, zoom, &t, window, cx))
            .children(play)
            .on_hover(cx.listener(move |this, hovered: &bool, window, cx| {
                over.update(cx, |s, _| *s = *hovered);
                window.refresh();
                this.ticket_hover(&id, *hovered, cx);
            }))
            .into_any_element()
    }

    /// TICKET-036: ▶ on a loose ticket's chip, as a note's (NOTEUI-022,
    /// NOTEUI-023): a 22-unit circle over the chip's right end, centred
    /// down it, in `text_primary` at 82% with a `bg_elevated` ▶; `accent`
    /// with `text_on_accent` on hover, 0.92 pressed. It shows while the
    /// pointer is over the chip (`shown`) and starts a session on it.
    fn play(
        &self,
        ticket: &str,
        shown: bool,
        z: f32,
        t: &Tokens,
        window: &mut Window,
        cx: &mut gpui::Context<'_, Self>,
    ) -> AnyElement {
        use crate::components::tween::transition;
        use crate::theme::motion;
        use std::time::Duration;
        let hover = window.use_keyed_state(anim::key(ticket, "play-hover"), cx, |_, _| false);
        let pressed = window.use_keyed_state(anim::key(ticket, "play-press"), cx, |_, _| false);
        let (on, down) = (*hover.read(cx), *pressed.read(cx));
        let ms = Duration::from_millis;
        let opacity = transition(
            window,
            cx,
            anim::key(ticket, "play-o"),
            if shown { 1.0 } else { 0.0 },
            ms(120),
            motion::ease,
        );
        let scale = transition(
            window,
            cx,
            anim::key(ticket, "play-s"),
            if down && on {
                0.92
            } else if shown {
                1.0
            } else {
                0.85
            },
            ms(220),
            motion::ease_spring,
        );
        let ink = Rgba {
            a: t.text_primary.a * 0.82,
            ..t.text_primary
        };
        let bg = transition(
            window,
            cx,
            anim::key(ticket, "play-bg"),
            if on { t.accent } else { ink },
            ms(120),
            motion::ease,
        );
        let mark = if on { t.text_on_accent } else { t.bg_elevated };
        let shadow = Shadow::of(&[Shade {
            y: 2.0,
            blur: 6.0,
            color: Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.18,
            },
            ..Shade::NONE
        }])
        .gpui(Z(z));
        let (h2, p_down, p_up) = (hover.clone(), pressed.clone(), pressed);
        let id = ticket.to_owned();
        div()
            .id(anim::key(ticket, "play"))
            .aria_label(START_HERE)
            .absolute()
            .right(fu(6.))
            .top(fu((CHIP_H as f32 - 22.0) / 2.0))
            .size(fu(22.))
            .pl(fu(2.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(bg)
            .shadow(shadow)
            .opacity(opacity)
            .when(scale != 1.0, |d| d.scale(scale))
            .cursor(gpui::CursorStyle::Arrow)
            .tooltip(crate::components::tooltip::native_tooltip(START_HERE.into()))
            .on_hover(move |h, window, cx| {
                h2.update(cx, |s, _| *s = *h);
                window.refresh();
            })
            .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                p_down.update(cx, |s, _| *s = true);
                window.refresh();
            })
            .on_mouse_up(gpui::MouseButton::Left, move |_, window, cx| {
                p_up.update(cx, |s, _| *s = false);
                window.refresh();
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.start_ticket_here(&id, cx);
            }))
            .child(super::icons::card_icon(
                super::icons::CardIcon::PlayFilled,
                10.0 * z,
                2.5,
                mark,
            ))
            .into_any_element()
    }
}

/// TICKET-036: ▶'s tooltip and accessible name.
pub const START_HERE: &str = "Start a Claude session on this ticket";

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::TicketSource;

    fn ticket(id: &str, number: u32, rail: &str) -> BoardTicket {
        serde_json::from_value(serde_json::json!({
            "id": id, "number": number, "title": format!("Ticket {number}"), "brief": "Do it",
            "source": { "kind": "you" }, "rail": rail, "status": "waiting", "since": 0, "createdAt": 0,
        }))
        .unwrap()
    }

    /// A stand-in for the font: 6 units a letter, 3 a space.
    fn measure(text: &str) -> f64 {
        text.chars().map(|c| if c == ' ' { 3.0 } else { 6.0 }).sum()
    }

    #[test]
    fn rail_044_a_title_wraps_at_words_in_two_lines() {
        // 64 wide holds 10 letters.
        assert_eq!(
            title_lines("Fix flaky login test", 64.0, 2, &measure),
            ["Fix flaky", "login test"]
        );
        assert_eq!(title_lines("Basket totals", 64.0, 2, &measure), ["Basket", "totals"]);
        assert_eq!(title_lines("Short", 64.0, 2, &measure), ["Short"]);
        assert!(title_lines("   ", 64.0, 2, &measure).is_empty());
        // Too long for two lines: the second ends in `…`, within the width.
        let lines = title_lines("Export orders as CSV for the finance team", 64.0, 2, &measure);
        assert_eq!(lines[0], "Export");
        assert!(lines[1].ends_with('…') && measure(&lines[1]) <= 64.0, "{lines:?}");
    }

    #[test]
    fn rail_044_a_word_too_long_for_a_line_breaks_with_a_hyphen() {
        // 11 letters: too long for the first line, so it breaks across it
        // and the rest goes on with the next word.
        // At least three letters go on, so it doesn't read `Onboardin-`, `gs`.
        let lines = title_lines("Onboardings tour", 64.0, 2, &measure);
        assert_eq!(lines, ["Onboardi-", "ngs tour"]);
        assert!(lines.iter().all(|l| measure(l) <= 64.0));
        // On the last line, it's cut with `…` instead.
        assert_eq!(title_lines("Internationalization", 64.0, 1, &measure), ["Internati…"]);
        let lines = title_lines("Internationalization support", 64.0, 2, &measure);
        assert_eq!(lines[0], "Internati-");
        assert!(lines[1].ends_with('…') && measure(&lines[1]) <= 64.0, "{lines:?}");
        assert_eq!(ellipsized("Fits", 64.0, &measure), "Fits");
    }

    #[test]
    fn ticket_020_says_how_long_ago() {
        let min = 60_000.0;
        assert_eq!(ago(10_000.0, 0.0), "just now");
        assert_eq!(ago(5.0 * min, 0.0), "5m ago");
        assert_eq!(ago(130.0 * min, 0.0), "2h ago");
        assert_eq!(ago(3.0 * 1440.0 * min + 5.0, 0.0), "3d ago");
        assert_eq!(ago(0.0, 1000.0), "just now", "a clock behind isn't the future");
    }

    #[test]
    fn ticket_056_ticket_057_a_view_s_ticket_says_where_it_came_from_and_is() {
        let tickets: Vec<BoardTicket> = Vec::new();
        let tickets = Tickets::new(&tickets);
        let mut t = ticket("t", 0, "");
        t.source = TicketSource::from(TicketSourceKind::View, "v1", "Linear then");
        t.view = Some("v1".into());
        t.key = Some("ENG-123".into());
        t.url = Some("https://linear.app/acme/issue/ENG-123/fix".into());
        let named = |id: &str| (id == "v1").then(|| "Linear".to_owned());
        let none = |_: &str| None;
        assert_eq!(
            source_line(&t, &tickets, &none, &named, None, 0.0),
            "From “Linear” · just now"
        );
        assert_eq!(
            source_line(&t, &tickets, &none, &none, None, 0.0),
            "From a view · just now"
        );
        assert_eq!(in_view_line("Linear"), "In “Linear”. Drag it onto a rail to queue it.");
        // The url chip reads its key, or else the url's host.
        assert_eq!(url_label(&t), "ENG-123");
        t.key = None;
        assert_eq!(url_label(&t), "linear.app");
        t.url = Some("http://me@example.com:8080?x".into());
        assert_eq!(url_label(&t), "example.com:8080");
    }

    #[test]
    fn ticket_020_says_where_it_came_from() {
        let original = ticket("o", 38, "code");
        let copy = BoardTicket {
            source: TicketSource::from(TicketSourceKind::Rail, "code", "Code"),
            copied_from: Some("o".into()),
            created_at: 0.0,
            ..ticket("c", 44, "review")
        };
        let all = [original.clone(), copy.clone()];
        let tickets = Tickets::new(&all);
        let names = |id: &str| (id == "code").then(|| "Code".to_owned());
        let two_hours = 2.0 * 3_600_000.0 + 1.0;
        assert_eq!(
            source_line(&copy, &tickets, &names, &|_| None, None, two_hours),
            "From T-38 · 2h ago"
        );
        assert_eq!(
            source_line(&original, &tickets, &names, &|_| None, None, 0.0),
            "From you · just now"
        );
        let split = BoardTicket {
            copied_from: None,
            ..copy.clone()
        };
        assert_eq!(
            source_line(&split, &tickets, &names, &|_| None, None, 0.0),
            "From “Code”’s brain · just now"
        );
        let from_session = BoardTicket {
            source: TicketSource::from(TicketSourceKind::Session, "s", "Fix the export"),
            ..ticket("s1", 2, "code")
        };
        assert_eq!(
            source_line(&from_session, &tickets, &names, &|_| None, None, 0.0),
            "From “Fix the export” · just now"
        );

        // SRV-228, RAIL-164: on a server's board, one another member made.
        let mut bobs = ticket("b1", 3, "code");
        bobs.set_created_by(Some("bob"));
        assert_eq!(
            source_line(&bobs, &tickets, &names, &|_| None, Some("alice"), 0.0),
            "From @bob · just now"
        );
        assert_eq!(
            source_line(&bobs, &tickets, &names, &|_| None, Some("bob"), 0.0),
            "From you · just now"
        );
    }

    // RAIL-163, RAIL-166: a working ticket's server session says it's being
    // set up, or waits for a Claude account.
    #[test]
    fn rail_163_166_say_what_a_servers_session_waits_for() {
        let mut node: BoardNode = serde_json::from_value(
            serde_json::json!({ "sessionId": "s", "x": 0, "y": 0, "archived": false, "createdAt": 0 }),
        )
        .unwrap();
        assert_eq!(session_line(&node), None);
        node.set_setup(Some(&nodus_domain::WorktreeSetup {
            state: SetupState::Running,
            line: "installing".into(),
        }));
        assert_eq!(session_line(&node).as_deref(), Some("Working · setting up: installing"));
        node.set_account_note(Some("Waiting for a Claude account until 14:05 UTC"));
        assert_eq!(
            session_line(&node).as_deref(),
            Some("Waiting for a Claude account until 14:05 UTC")
        );
        node.set_account_note(Some("Moved to Team Max"));
        node.set_setup(None);
        assert_eq!(session_line(&node), None);
    }

    #[test]
    fn ticket_020_says_what_it_waits_for() {
        let a = BoardTicket {
            status: TicketStatus::Working,
            ..ticket("a", 40, "code")
        };
        let b = ticket("b", 41, "code");
        let c = ticket("c", 42, "code");
        let d = BoardTicket {
            needs: vec!["a".into(), "b".into(), "c".into()],
            ..ticket("d", 43, "code")
        };
        let all = [a.clone(), b.clone(), c.clone(), d.clone()];
        let tickets = Tickets::new(&all);
        assert_eq!(
            state_line(&d, None, &tickets, false, 0.0).0,
            "Waiting for T-40 and 2 more"
        );
        let one = BoardTicket {
            needs: vec!["a".into()],
            ..d.clone()
        };
        assert_eq!(state_line(&one, None, &tickets, false, 0.0).0, "Waiting for T-40");
        assert_eq!(state_line(&b, None, &tickets, false, 0.0).0, "Waiting for its turn");
        assert_eq!(state_line(&a, None, &tickets, false, 0.0).0, "Working");
        let second = BoardTicket { tries: 2, ..a.clone() };
        assert_eq!(
            state_line(&second, None, &tickets, false, 0.0).0,
            "Working · second try"
        );
        let stuck = BoardTicket {
            status: TicketStatus::NeedsYou,
            reason: Some("Checks failed: the export test".into()),
            ..b.clone()
        };
        assert_eq!(
            state_line(&stuck, None, &tickets, false, 0.0),
            ("Needs you: Checks failed: the export test".to_owned(), Tone::NeedsYou)
        );
    }

    /// SRV-227: a ready ticket the server's rail holds for the host to
    /// restart says so in place of `Waiting for its turn`; one waiting for
    /// a need, or not held, says what it did.
    #[test]
    fn ticket_020_says_it_waits_for_the_host_to_restart() {
        let a = ticket("a", 40, "code");
        let b = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("b", 41, "code")
        };
        let c = ticket("c", 42, "code");
        let all = [a.clone(), b.clone(), c.clone()];
        let tickets = Tickets::new(&all);
        let mut rail = BoardRail::new("code", "Code", 0.0, 0.0, 1.0);
        assert_eq!(
            state_line(&a, Some(&rail), &tickets, false, 0.0).0,
            "Waiting for its turn"
        );
        rail.set_waits_for_host(&["a".into()]);
        assert_eq!(
            state_line(&a, Some(&rail), &tickets, false, 0.0),
            ("Waiting for nodus-host to restart".to_owned(), Tone::Plain)
        );
        assert_eq!(state_line(&b, Some(&rail), &tickets, false, 0.0).0, "Waiting for T-40");
        assert_eq!(
            state_line(&c, Some(&rail), &tickets, false, 0.0).0,
            "Waiting for its turn"
        );
        let working = BoardTicket {
            status: TicketStatus::Working,
            ..a.clone()
        };
        assert_eq!(state_line(&working, Some(&rail), &tickets, false, 0.0).0, "Working");
    }

    /// 28 CHECK-111: a checking ticket's card says which of its rail's
    /// checks runs; CHECK-109: its bar's colours.
    #[test]
    fn check_109_check_111_a_checking_tickets_state_and_bar() {
        use nodus_domain::{CheckRun, CheckStep, CheckStepKind};
        let mut test = CheckStep::pending("0000000a", CheckStepKind::Command, "cargo test", "cargo test");
        test.state = CheckState::Running;
        let t = BoardTicket {
            status: TicketStatus::Checking,
            check_run: Some(CheckRun {
                rail: "code".into(),
                commit: None,
                at: 0.0,
                before: None,
                steps: vec![test],
                ci: None,
                end: None,
                ended_at: None,
                fixing: false,
            }),
            ..ticket("t", 41, "code")
        };
        let all = [t.clone()];
        let tickets = Tickets::new(&all);
        assert_eq!(
            state_line(&t, None, &tickets, false, 0.0),
            ("Checking · cargo test · 1 of 1".to_owned(), Tone::Plain)
        );
        let tk = Tokens::LIGHT;
        assert_eq!(segment_color(CheckState::Pending, 1.0, &tk), tk.border_strong);
        // Running is the ring's colour, not `status_done`'s blue.
        assert_eq!(segment_color(CheckState::Running, 1.0, &tk), tk.status_working);
        assert_ne!(segment_color(CheckState::Running, 1.0, &tk), tk.status_done);
        assert_eq!(segment_color(CheckState::Passed, 1.0, &tk), tk.status_done);
        assert_eq!(segment_color(CheckState::Failed, 1.0, &tk), tk.status_waiting);
        assert_eq!(
            segment_color(CheckState::CouldntRun, 1.0, &tk).a,
            tk.status_waiting.a * 0.45
        );
        assert_eq!(segment_color(CheckState::Skipped, 1.0, &tk).a, tk.status_done.a * 0.45);
    }

    #[test]
    fn ticket_031_a_loose_ticket_says_it_isnt_on_a_rail() {
        let a = ticket("a", 40, "code");
        let loose = BoardTicket {
            needs: vec!["a".into()],
            ..ticket("t", 41, "")
        };
        let all = [a.clone(), loose.clone()];
        let tickets = Tickets::new(&all);
        assert_eq!(
            state_line(&loose, None, &tickets, false, 0.0),
            (NOT_ON_A_RAIL.to_owned(), Tone::Plain)
        );
        let done = BoardTicket {
            status: TicketStatus::Done,
            ..loose.clone()
        };
        assert_eq!(state_line(&done, None, &tickets, false, 0.0).0, "Done");
        // RAIL-048: a place it left where it was done says where it went.
        let went = BoardTicket {
            passed: vec!["code".into()],
            ..loose.clone()
        };
        assert_eq!(place_text(&went, ""), "T-41 → the board");
        let on = BoardTicket {
            passed: vec!["code".into(), "review".into()],
            ..loose
        };
        assert_eq!(place_text(&on, "Review"), "T-41 → Review");
        assert_eq!(place_text(&a, "Review"), "T-40 → Review");
    }

    #[test]
    fn ticket_020_names_the_rails_it_has_been_through() {
        let names = |id: &str| {
            Some(
                match id {
                    "c" => "Code",
                    "r" => "Review",
                    _ => "Release",
                }
                .to_owned(),
            )
        };
        let moved = BoardTicket {
            passed: vec!["c".into(), "r".into()],
            ..ticket("t", 1, "s")
        };
        assert_eq!(been_through(&moved, &names).as_deref(), Some("Code → Review → Release"));
        let done_here = BoardTicket {
            passed: vec!["c".into()],
            ..ticket("t", 1, "c")
        };
        assert_eq!(been_through(&done_here, &names), None);
        assert_eq!(pr_label("https://github.com/o/r/pull/93"), "#93");
    }
}
