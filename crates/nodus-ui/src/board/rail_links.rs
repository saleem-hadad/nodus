//! An arrow between rails on the board (spec 23): its transfer chip,
//! `moves` or `copies` (RAIL-102), and the tickets riding it as ID pills
//! (RAIL-110…RAIL-112). Both are drawn with the links' labels in the ink
//! layer, placed only along the line `link_line` gives for the link
//! (`routes::at`), so they follow it whatever shape it takes.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, CursorStyle, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, TextRun, Window, WindowTextSystem, div, px,
};
use nodus_board::geometry::{Point, intersects};
use nodus_domain::{BoardLink, BoardSnapshot, Rect, Transfer};

use super::canvas::BoardCanvas;
use super::cards::ticket;
use super::shapes;
use crate::components::tooltip::native_tooltip;
use crate::theme::tokens::Tokens;
use crate::theme::{fonts, motion};

/// RAIL-102: a transfer chip's words: the UI font, medium, 11 on a line 16
/// tall, 8 units each side and a 1-unit edge.
const CHIP_FONT: f64 = 11.0;
const CHIP_H: f64 = 18.0;
const CHIP_PAD: f64 = 8.0;
/// RAIL-102: how far a chip slides along its line at a time, to clear its
/// link's labels and an older arrow's chip by 4 units, and the room it
/// leaves for an arrowhead at either end.
const CHIP_STEP: f64 = 8.0;
const CHIP_GAP: f64 = 4.0;
const CHIP_HEAD: f64 = 10.0;
/// RAIL-110: the ID pill riding an arrow, the one its chip folded down to.
const PILL_W: f64 = ticket::PILL_W as f64;
const PILL_H: f64 = ticket::PILL_H as f64;

/// RAIL-102: where an arrow's transfer chip sits: the middle of its line.
fn chip_point(line: &[Point]) -> Point {
    shapes::at(line, 0.5)
}

fn line_length(line: &[Point]) -> f64 {
    line.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum()
}

/// RAIL-102: the chips' boxes, for their lines, oldest arrow first, each
/// with its words' width and its link's labels' boxes. One that would come
/// within 4 units of one of those labels or of an older chip slides along
/// its line 8 units at a time, back towards its start first, to the
/// nearest place that's clear, short of 10 units from either end. If none
/// is, it stays at the middle.
fn place_chips<'a>(chips: impl IntoIterator<Item = (&'a [Point], f64, Vec<Rect>)>) -> Vec<Rect> {
    let mut placed: Vec<Rect> = Vec::new();
    for (line, text_w, labels) in chips {
        let total = line_length(line);
        let middle = chip_rect(chip_point(line), text_w);
        let reach = total / 2.0 - CHIP_HEAD - middle.w / 2.0;
        let clear = |r: &Rect| !placed.iter().chain(&labels).any(|o| intersects(*o, *r, CHIP_GAP));
        let r = std::iter::once(middle)
            .chain(
                (1..)
                    .map(|k| f64::from(k) * CHIP_STEP)
                    .take_while(|d| *d <= reach)
                    .flat_map(|d| [-d, d])
                    .map(|d| chip_rect(shapes::at(line, 0.5 + d / total), text_w)),
            )
            .find(clear)
            .unwrap_or(middle);
        placed.push(r);
    }
    placed
}

/// RAIL-102: what a chip says.
fn transfer_word(transfer: Transfer) -> &'static str {
    match transfer {
        Transfer::Move => "moves",
        Transfer::Copy => "copies",
    }
}

/// A chip's box round its middle, for words `text_w` wide.
fn chip_rect(c: Point, text_w: f64) -> Rect {
    let w = text_w + 2.0 * CHIP_PAD + 2.0;
    Rect {
        x: c.x - w / 2.0,
        y: c.y - CHIP_H / 2.0,
        w,
        h: CHIP_H,
    }
}

/// How wide a chip's words are, in board units.
fn chip_measure(window: &Window) -> impl Fn(&str) -> f64 + use<> {
    let ts: Rc<WindowTextSystem> = window.text_system().clone();
    move |text: &str| {
        let font = gpui::Font {
            weight: FontWeight::MEDIUM,
            ..gpui::font(fonts::UI)
        };
        let run = TextRun {
            len: text.len(),
            font,
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = ts.shape_line(SharedString::from(text.to_owned()), px(CHIP_FONT as f32), &[run], None);
        f64::from(f32::from(shaped.width))
    }
}

impl BoardCanvas {
    /// RAIL-102: the arrows' transfer chips as they're drawn, oldest arrow
    /// first: each one's link, transfer and box (`place_chips`).
    fn transfer_chips<'a>(
        &self,
        board: &'a BoardSnapshot,
        window: &Window,
        cx: &App,
    ) -> Vec<(&'a BoardLink, Transfer, Rect)> {
        let measure = chip_measure(window);
        let mut chips: Vec<(&BoardLink, Transfer, Vec<Point>)> = board
            .links
            .iter()
            .filter_map(|l| Some((l, super::rails::transfer_of(board, l)?, self.link_line(l)?)))
            .collect();
        chips.sort_by(|a, b| a.0.created_at.total_cmp(&b.0.created_at));
        let rects = place_chips(chips.iter().map(|(l, transfer, line)| {
            let labels = self.link_label_rects(l, line, window, cx);
            (line.as_slice(), measure(transfer_word(*transfer)), labels)
        }));
        chips
            .into_iter()
            .zip(rects)
            .map(|((l, transfer, _), r)| (l, transfer, r))
            .collect()
    }

    /// RAIL-102: the arrow whose transfer chip is at a board point.
    pub(crate) fn transfer_chip_at(&self, p: Point, window: &Window, cx: &App) -> Option<String> {
        let board = self.board.as_ref()?;
        self.transfer_chips(board, window, cx)
            .into_iter()
            .rev()
            .find(|(_, _, r)| p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h)
            .map(|(l, _, _)| l.id.clone())
    }

    /// RAIL-102: the arrows' transfer chips, drawn with the links' labels.
    pub(crate) fn render_link_transfers(&self, t: &Tokens, window: &mut Window, cx: &App) -> Vec<AnyElement> {
        let Some(board) = self.board.as_ref() else {
            return Vec::new();
        };
        let vp = self.viewport;
        let z = vp.zoom;
        let now = std::time::Instant::now();
        self.transfer_chips(board, window, cx)
            .into_iter()
            .filter_map(|(l, transfer, r)| {
                if self.moments.arrival(&l.id, now).is_some() {
                    return None;
                }
                let word = transfer_word(transfer);
                let moves_alone = BoardCanvas::moves_alone(board, l);
                Some(
                    div()
                        .id(gpui::ElementId::Name(format!("transfer-{}", l.id).into()))
                        .absolute()
                        .left(px((vp.x + r.x * z) as f32))
                        .top(px((vp.y + r.y * z) as f32))
                        .w(px((r.w * z) as f32))
                        .h(px((r.h * z) as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px((CHIP_H / 2.0 * z) as f32))
                        .bg(t.bg_elevated)
                        .border(px((1.0 * z).max(0.5) as f32))
                        .border_color(t.border)
                        .font_family(fonts::UI)
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(px((CHIP_FONT * z) as f32))
                        .line_height(px((16.0 * z) as f32))
                        .text_color(t.text_secondary)
                        .whitespace_nowrap()
                        .cursor(CursorStyle::PointingHand)
                        .when(moves_alone, |d| {
                            d.tooltip(native_tooltip(nodus_board::rails::MOVES_ALONE.into()))
                        })
                        .child(word)
                        .into_any_element(),
                )
            })
            .collect()
    }

    /// RAIL-110, RAIL-112: tickets riding their arrows as ID pills, placed
    /// along the line the link is drawn on now.
    pub(crate) fn render_transit_pills(&self, t: &Tokens) -> Vec<AnyElement> {
        let Some(board) = self.board.as_ref() else {
            return Vec::new();
        };
        let vp = self.viewport;
        let z = vp.zoom;
        let now = std::time::Instant::now();
        self.moments
            .transits(now)
            .filter_map(|(transit, leg)| {
                let crate::board::moments::Leg::Ride(p) = leg else {
                    return None;
                };
                let link = board.links.iter().find(|l| l.id == transit.link)?;
                let ticket = board.tickets.iter().find(|tk| tk.id == transit.ticket)?;
                let line = self.link_line(link)?;
                let c = shapes::at(&line, f64::from(motion::ease_in_out(p)));
                Some(
                    div()
                        .absolute()
                        .left(px((vp.x + (c.x - PILL_W / 2.0) * z) as f32))
                        .top(px((vp.y + (c.y - PILL_H / 2.0) * z) as f32))
                        .w(px((PILL_W * z) as f32))
                        .h(px((PILL_H * z) as f32))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px((PILL_H / 2.0 * z) as f32))
                        .bg(t.bg_elevated)
                        .border(px((1.0 * z).max(0.5) as f32))
                        .border_color(t.border)
                        .shadow(t.sm())
                        .font_family(fonts::UI)
                        .font_weight(FontWeight::MEDIUM)
                        .font_features(fonts::tabular())
                        .text_size(px((11.0 * z) as f32))
                        .line_height(px((14.0 * z) as f32))
                        .text_color(t.text_secondary)
                        .whitespace_nowrap()
                        .child(ticket.label())
                        .into_any_element(),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box's middle, to a millionth of a unit.
    fn middle(r: &Rect) -> Point {
        let round = |v: f64| (v * 1e6).round() / 1e6;
        Point {
            x: round(r.x + r.w / 2.0),
            y: round(r.y + r.h / 2.0),
        }
    }

    /// LINK-004: a label's box round a point, its words `text_w` wide.
    fn label_box(c: Point, text_w: f64) -> Rect {
        let w = text_w + 20.0;
        Rect {
            x: c.x - w / 2.0,
            y: c.y - 11.0,
            w,
            h: 22.0,
        }
    }

    #[test]
    fn rail_102_the_chip_sits_at_the_middle_of_its_line() {
        let short = [Point { x: 0.0, y: 0.0 }, Point { x: 50.0, y: 0.0 }];
        assert_eq!(chip_point(&short), Point { x: 25.0, y: 0.0 });
        let long = [Point { x: 0.0, y: 40.0 }, Point { x: 600.0, y: 40.0 }];
        assert_eq!(chip_point(&long), Point { x: 300.0, y: 40.0 });
        // An elbow route: out, down, out again, 300 long.
        let elbow = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 50.0, y: 0.0 },
            Point { x: 50.0, y: 200.0 },
            Point { x: 100.0, y: 200.0 },
        ];
        assert_eq!(chip_point(&elbow), Point { x: 50.0, y: 100.0 });
        // Placed alone, its box is round that point, whatever the length.
        for line in [&short[..], &long[..], &elbow[..]] {
            let rects = place_chips([(line, 30.0, Vec::new())]);
            assert_eq!(middle(&rects[0]), chip_point(line));
        }
    }

    #[test]
    fn rail_102_a_chip_slides_clear_of_its_links_label_at_the_middle() {
        let line = [Point { x: 0.0, y: 100.0 }, Point { x: 300.0, y: 100.0 }];
        let label = label_box(shapes::at(&line, 0.5), 40.0);
        let rects = place_chips([(&line[..], 30.0, vec![label])]);
        assert!(!intersects(rects[0], label, CHIP_GAP));
        // Back towards its start, the least it needed to: 8 × 8 before the
        // middle, 4 clear of the label's left end.
        assert_eq!(middle(&rects[0]), Point { x: 86.0, y: 100.0 });
        // On an elbow route, along the line round its corner.
        let elbow = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 50.0, y: 0.0 },
            Point { x: 50.0, y: 200.0 },
            Point { x: 100.0, y: 200.0 },
        ];
        let label = label_box(shapes::at(&elbow, 0.5), 40.0);
        let rects = place_chips([(&elbow[..], 30.0, vec![label])]);
        assert!(!intersects(rects[0], label, CHIP_GAP));
        assert_eq!(middle(&rects[0]), Point { x: 50.0, y: 76.0 });
        // A label elsewhere on its line leaves it at the middle.
        let label = label_box(shapes::at(&line, 0.25), 40.0);
        let rects = place_chips([(&line[..], 30.0, vec![label])]);
        assert_eq!(middle(&rects[0]), Point { x: 150.0, y: 100.0 });
        // With no room either side, it stays at the middle.
        let short = [Point { x: 0.0, y: 0.0 }, Point { x: 50.0, y: 0.0 }];
        let label = label_box(shapes::at(&short, 0.5), 40.0);
        let rects = place_chips([(&short[..], 30.0, vec![label])]);
        assert_eq!(middle(&rects[0]), Point { x: 25.0, y: 0.0 });
    }

    #[test]
    fn rail_102_a_chip_slides_along_its_line_clear_of_an_older_one() {
        // Two arrows each way between the same two ports: the same line.
        let there = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 100.0, y: 0.0 },
            Point { x: 100.0, y: 200.0 },
            Point { x: 200.0, y: 200.0 },
        ];
        let back: Vec<Point> = there.iter().rev().copied().collect();
        let rects = place_chips([(&there[..], 30.0, Vec::new()), (&back[..], 30.0, Vec::new())]);
        assert_eq!(middle(&rects[0]), Point { x: 100.0, y: 100.0 }, "the older stays");
        assert!(!intersects(rects[0], rects[1], CHIP_GAP));
        // Back towards its own start, the end the older one's arrow points
        // to: 8 × 3.
        assert_eq!(middle(&rects[1]), Point { x: 100.0, y: 124.0 });
        // Two arrows leaving the same port have their middles apart.
        let up = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 60.0, y: 0.0 },
            Point { x: 60.0, y: -300.0 },
        ];
        let down = [
            Point { x: 0.0, y: 0.0 },
            Point { x: 60.0, y: 0.0 },
            Point { x: 60.0, y: 300.0 },
        ];
        let rects = place_chips([(&up[..], 30.0, Vec::new()), (&down[..], 30.0, Vec::new())]);
        assert_eq!(middle(&rects[0]), Point { x: 60.0, y: -120.0 });
        assert_eq!(middle(&rects[1]), Point { x: 60.0, y: 120.0 });
    }
}
