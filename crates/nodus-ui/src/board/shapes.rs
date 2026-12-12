//! Shapes and links on the board (spec 14): the canvas's side of them.
//! Changes made here show at once and are saved, and ⌘Z takes them back
//! with the ink (SHAPE-040). Links run between the boxes the canvas draws,
//! so they follow a card, note, view or shape as it moves.

use nodus_board::drawing::{Change, Outcome};
use nodus_board::geometry::Point;
use nodus_domain::{BoardLink, BoardShape, InkColor, LinkEnd, LinkLabel, Rect, ShapeKind};

use super::canvas::BoardCanvas;
use super::layout::{SECTION_HEADER_H, contains_point};
use super::scene::{FlowNode, NodeKind};
use crate::usage::{Feature, Via};
use gpui::Context;

/// How close the pointer must come to a link to take it, in screen px, on
/// or beside a node, which keeps the rest of a press there for itself
/// (LINK-012). A selected link's ends take presses 1.5 times as far.
pub const LINK_HIT_PX: f64 = 6.0;
/// As close on the open board, where nothing else wants the press.
pub const LINK_REACH_PX: f64 = 10.0;
/// How far out of a node's box, in board units, its grab zones may reach
/// (an expanded card's corners are 18 across): presses there are beside it.
const NODE_ZONE: f64 = 9.0;
/// A link drawn shorter than this on screen, both ends loose, is a slip.
pub const MIN_LINK_PX: f64 = 8.0;

/// How thick a link is drawn, and its arrowhead, in board units, and what
/// its ends draw, shared with the phone's board (27 MOB-209).
pub use nodus_board::routes::{
    End, HeadMark, LINK_BAR_W, LINK_WIDTH, at, distance, head_mark, line_part, nearest, reversed, route_as,
    stroked_line,
};

/// How much of a rectangle, ellipse or diamond Claude has drawn `p` (0…1)
/// through it (MOTION-021): its outline first, then its fill and words.
pub fn drawn_share(p: f32) -> (f32, f32, f32) {
    use crate::theme::motion::{ease_in_out, ease_out};
    let outline = ease_in_out((p / 0.7).min(1.0));
    let fill = ease_out(((p - 0.45) / 0.4).clamp(0.0, 1.0));
    let words = ((p - 0.55) / 0.45).clamp(0.0, 1.0);
    (outline, fill, words)
}

/// A shape's outline as a line, clockwise from where Claude starts it: the
/// top-left corner's end of the top edge, or the top.
pub fn outline_line(kind: ShapeKind, r: Rect) -> Vec<Point> {
    nodus_board::shapes::outline(kind, r).0
}

/// Whether a link can hold on to a node: an active card, a free note, a
/// view, a shape or a doc (DOC-023), drawn.
pub(crate) fn attachable(node: &FlowNode) -> bool {
    !node.hidden
        && match node.kind {
            NodeKind::Card { stack, .. } => stack.is_none(),
            NodeKind::Note { index } => index.is_some(),
            // RAIL-020: links hold a rail as a whole box.
            NodeKind::View { .. } | NodeKind::Shape { .. } | NodeKind::Rail { .. } | NodeKind::Doc { .. } => true,
            // TICKET-030: not a loose ticket, for now.
            NodeKind::Archive { .. }
            | NodeKind::Pad
            | NodeKind::Section { .. }
            | NodeKind::Tile { .. }
            | NodeKind::Goal { .. }
            | NodeKind::Ticket { .. }
            | NodeKind::Consultant { .. } => false,
        }
}

/// LINK-012: how near a link's line, in board units at `zoom`, a press at
/// `p` must come to take it: [`LINK_REACH_PX`] on screen on the open board,
/// [`LINK_HIT_PX`] on or beside a node (within its grab zones, or that
/// many screen px), so the node keeps the presses it always had. Only a
/// frame's header and edges are its own; inside it is the board.
pub(crate) fn link_reach(nodes: &[FlowNode], p: Point, zoom: f64) -> f64 {
    let m = (LINK_REACH_PX / zoom).max(NODE_ZONE);
    let by_node = nodes.iter().filter(|n| !n.hidden).any(|n| {
        let r = n.rect();
        let grown = Rect {
            x: r.x - m,
            y: r.y - m,
            w: r.w + 2.0 * m,
            h: r.h + 2.0 * m,
        };
        let inside = Rect {
            x: r.x + m,
            y: r.y + SECTION_HEADER_H,
            w: r.w - 2.0 * m,
            h: r.h - SECTION_HEADER_H - m,
        };
        contains_point(grown, p) && !(matches!(n.kind, NodeKind::Section { .. }) && contains_point(inside, p))
    });
    (if by_node { LINK_HIT_PX } else { LINK_REACH_PX }) / zoom
}

/// A square-ish box from two corners; Shift keeps it square (a circle).
pub fn box_between(a: Point, b: Point, square: bool) -> Rect {
    let (mut w, mut h) = (b.x - a.x, b.y - a.y);
    if square {
        let side = w.abs().max(h.abs());
        w = side.copysign(if w == 0.0 { 1.0 } else { w });
        h = side.copysign(if h == 0.0 { 1.0 } else { h });
    }
    Rect {
        x: a.x.min(a.x + w),
        y: a.y.min(a.y + h),
        w: w.abs(),
        h: h.abs(),
    }
}

/// A new shape's size when it's placed with a click (27 MOB-209: the
/// iPad's toolbar places them at the same size).
pub use nodus_board::shapes::default_size;

impl BoardCanvas {
    // ---- what's on the board ---------------------------------------------------------

    pub(crate) fn shapes(&self) -> &[BoardShape] {
        self.board.as_ref().map_or(&[], |b| &b.shapes)
    }

    pub(crate) fn links(&self) -> &[BoardLink] {
        self.board.as_ref().map_or(&[], |b| &b.links)
    }

    pub(crate) fn shape(&self, id: &str) -> Option<&BoardShape> {
        self.shapes().iter().find(|s| s.id == id)
    }

    pub(crate) fn link(&self, id: &str) -> Option<&BoardLink> {
        self.links().iter().find(|l| l.id == id)
    }

    pub(crate) fn selected_shapes(&self) -> Vec<String> {
        self.selected_ids(|k| matches!(k, NodeKind::Shape { .. }))
    }

    // ---- changes ---------------------------------------------------------------------

    /// What a change leaves goes on the board at once and is saved.
    pub(crate) fn apply_outcome(&mut self, out: Outcome, cx: &mut Context<'_, Self>) {
        for board in [self.board.as_mut(), self.source.as_mut()].into_iter().flatten() {
            for s in &out.save_shapes {
                match board.shapes.iter_mut().find(|x| x.id == s.id) {
                    Some(existing) => *existing = s.clone(),
                    None => board.shapes.push(s.clone()),
                }
            }
            board.shapes.retain(|s| !out.remove_shapes.contains(&s.id));
            for l in &out.save_links {
                match board.links.iter_mut().find(|x| x.id == l.id) {
                    Some(existing) => *existing = l.clone(),
                    None => board.links.push(l.clone()),
                }
            }
            board
                .links
                .retain(|l| !out.remove_links.contains(&l.id) && !out.remove_shapes.iter().any(|id| l.touches(id)));
        }
        if let Some(link) = &self.overlays.ink.link
            && (out.remove_links.contains(link) || self.link(link).is_none())
        {
            self.overlays.ink.link = None;
        }
        let Outcome {
            save_shapes,
            remove_shapes,
            save_links,
            remove_links,
        } = out;
        self.state.update(cx, |s, cx| {
            s.save_shapes(save_shapes, cx);
            s.save_links(save_links, cx);
            s.remove_links(remove_links, cx);
            s.remove_shapes(remove_shapes, cx);
        });
        self.rebuild(cx);
    }

    /// A change ⌘Z can take back.
    pub(crate) fn commit_change(&mut self, change: Change, cx: &mut Context<'_, Self>) {
        if change.is_empty() {
            return;
        }
        let out = change.outcome();
        self.history.commit(None, change);
        self.apply_outcome(out, cx);
    }

    /// SHAPE-002: a new shape, selected, its words open for writing;
    /// counted `via` where it was asked (29 USAGE-092).
    pub(crate) fn add_shape(&mut self, kind: ShapeKind, rect: Rect, via: Via, cx: &mut Context<'_, Self>) -> String {
        self.used(Feature::ShapeAdd, via, None, cx);
        self.put_shape(kind, rect, None, true, cx)
    }

    /// A new shape, selected; with `edit`, its words open for writing. A
    /// picture's holds its `image`, and is counted where it was asked for
    /// (29 USAGE-094), not here.
    pub(crate) fn put_shape(
        &mut self,
        kind: ShapeKind,
        rect: Rect,
        image: Option<String>,
        edit: bool,
        cx: &mut Context<'_, Self>,
    ) -> String {
        let id = uuid::Uuid::new_v4().to_string();
        let shape = BoardShape {
            id: id.clone(),
            kind,
            x: nodus_domain::js::round(rect.x),
            y: nodus_domain::js::round(rect.y),
            w: nodus_domain::js::round(rect.w.max(nodus_board::shapes::SHAPE_MIN)),
            h: nodus_domain::js::round(rect.h.max(nodus_board::shapes::SHAPE_MIN)),
            color: self.overlays.ink.shape_color(),
            text: String::new(),
            image,
            by: None,
            created_at: crate::parity::now_ms(cx),
            style: Default::default(),
            extra: serde_json::Map::new(),
        };
        let mut change = Change::default();
        change.shape(None, Some(shape));
        self.commit_change(change, cx);
        self.overlays.ink.link = None;
        for n in &mut self.nodes {
            n.selected = n.id == id;
        }
        self.selection_rect = false;
        self.sync_selection(cx);
        if edit {
            self.set_renaming(Some(id.clone()), cx);
        }
        cx.notify();
        id
    }

    /// SHAPE-020: shapes off the board, and every link they held, as one change.
    pub(crate) fn delete_shapes(&mut self, ids: &[String], cx: &mut Context<'_, Self>) {
        let mut change = Change::default();
        for id in ids {
            if let Some(s) = self.shape(id).cloned() {
                change.shape(Some(s), None);
            }
        }
        for l in self.links().to_vec() {
            if ids.iter().any(|id| l.touches(id)) {
                change.link(Some(l), None);
            }
        }
        self.commit_change(change, cx);
    }

    pub(crate) fn delete_link(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        let mut change = Change::default();
        change.link(self.link(id).cloned(), None);
        self.overlays.ink.link = None;
        self.commit_change(change, cx);
    }

    /// SHAPE-012: the words written in a shape. Words on their own that
    /// were emptied go. SHAPE-050: it keeps the height it grew to for them.
    pub(crate) fn set_shape_text(&mut self, id: &str, text: &str, cx: &mut Context<'_, Self>) {
        let Some(before) = self.shape(id).cloned() else { return };
        let grown = self.fitting.remove(id).then(|| self.held.remove(id)).flatten();
        let text = nodus_domain::js::trim_end(text).to_owned();
        if before.kind == ShapeKind::Text && nodus_domain::js::trim(&text).is_empty() {
            self.delete_shapes(&[id.to_owned()], cx);
            return;
        }
        let (y, h) = grown.map_or((before.y, before.h), |r| (r.y, r.h));
        let mut change = Change::default();
        change.shape(Some(before.clone()), Some(BoardShape { text, y, h, ..before }));
        self.commit_change(change, cx);
    }

    /// SHAPE-050: a shape as tall as its words need (`need`, never less
    /// than it was made), grown about its middle: held so while they're
    /// written in, and kept once they aren't.
    pub(crate) fn fit_shape(&mut self, id: &str, need: f64, cx: &mut Context<'_, Self>) {
        let Some(s) = self.shape(id).cloned() else { return };
        // A resize under way decides its size.
        if self.held.contains_key(id) && !self.fitting.contains(id) {
            return;
        }
        let need = nodus_domain::js::round(need.max(s.h));
        let grown = Rect {
            x: s.x,
            y: nodus_domain::js::round(s.y + s.h / 2.0 - need / 2.0),
            w: s.w,
            h: need,
        };
        if self.renaming.as_deref() == Some(id) {
            if need <= s.h {
                if self.fitting.remove(id) {
                    self.hold_rect(id.to_owned(), None, cx);
                }
            } else if self.held.get(id) != Some(&grown) {
                self.fitting.insert(id.to_owned());
                self.hold_rect(id.to_owned(), Some(grown), cx);
            }
            return;
        }
        if self.fitting.remove(id) {
            self.held.remove(id);
        }
        if need > s.h {
            let after = BoardShape {
                y: grown.y,
                h: grown.h,
                ..s
            };
            self.apply_outcome(
                Outcome {
                    save_shapes: vec![after],
                    ..Outcome::default()
                },
                cx,
            );
        } else {
            self.rebuild(cx);
        }
    }

    /// LINK-020: a link's labels, each with its words and its place along
    /// it; one emptied goes.
    pub(crate) fn set_link_labels(&mut self, id: &str, labels: Vec<LinkLabel>, cx: &mut Context<'_, Self>) {
        let Some(before) = self.link(id).cloned() else { return };
        let labels = labels
            .into_iter()
            .map(|l| LinkLabel {
                text: nodus_domain::js::trim(&l.text).to_owned(),
                ..l
            })
            .collect();
        let after = before.clone().with_labels(labels);
        if after == before {
            return;
        }
        let mut change = Change::default();
        change.link(Some(before), Some(after));
        self.commit_change(change, cx);
    }

    /// A link with its style changed, as one step ⌘Z takes back.
    pub(crate) fn restyle_link(&mut self, id: &str, f: impl FnOnce(&mut BoardLink), cx: &mut Context<'_, Self>) {
        let Some(before) = self.link(id).cloned() else { return };
        let mut after = before.clone();
        f(&mut after);
        if after == before {
            return;
        }
        let mut change = Change::default();
        change.link(Some(before), Some(after));
        self.commit_change(change, cx);
    }

    /// SHAPE-015, LINK-021: the palette's colour on the selected shapes and link.
    pub(crate) fn recolor_selected(&mut self, color: InkColor, cx: &mut Context<'_, Self>) {
        let mut change = Change::default();
        for id in self.selected_shapes() {
            if let Some(s) = self.shape(&id).cloned()
                && s.color != color
            {
                change.shape(Some(s.clone()), Some(BoardShape { color, ..s }));
            }
        }
        if let Some(l) = self.overlays.ink.link.as_deref().and_then(|id| self.link(id)).cloned()
            && l.color != color
        {
            change.link(Some(l.clone()), Some(BoardLink { color, ..l }));
        }
        self.commit_change(change, cx);
    }

    /// SHAPE-010: shapes dragged to where they were dropped.
    pub(crate) fn move_shapes(&mut self, moved: &[(String, Point)], cx: &mut Context<'_, Self>) {
        let mut change = Change::default();
        for (id, to) in moved {
            if let Some(s) = self.shape(id).cloned() {
                let x = nodus_domain::js::round(to.x);
                let y = nodus_domain::js::round(to.y);
                change.shape(Some(s.clone()), Some(BoardShape { x, y, ..s }));
            }
        }
        self.commit_change(change, cx);
    }

    /// SHAPE-011: a shape resized from its edges.
    pub(crate) fn resize_shape(&mut self, id: &str, rect: Rect, cx: &mut Context<'_, Self>) {
        let Some(s) = self.shape(id).cloned() else { return };
        let mut change = Change::default();
        change.shape(
            Some(s.clone()),
            Some(BoardShape {
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                ..s
            }),
        );
        self.commit_change(change, cx);
    }

    // ---- where links run -------------------------------------------------------------

    /// The box a link holds on to, as drawn now; none while it isn't drawn
    /// (an archived card, a note stuck on a card).
    pub(crate) fn attach_rect(&self, id: &str) -> Option<Rect> {
        self.node(id).filter(|n| attachable(n)).map(FlowNode::rect)
    }

    /// The top thing at a board point a link can hold on to, but `except`.
    pub(crate) fn attachable_at(&self, p: Point, except: Option<&str>) -> Option<String> {
        super::scene::paint_order(&self.nodes)
            .into_iter()
            .rev()
            .map(|i| &self.nodes[i])
            .filter(|n| attachable(n) && Some(n.id.as_str()) != except)
            .find(|n| {
                let r = n.rect();
                p.x >= r.x && p.x <= r.x + r.w && p.y >= r.y && p.y <= r.y + r.h
            })
            .map(|n| n.id.clone())
    }

    fn end(&self, end: &LinkEnd) -> Option<End> {
        match end.node.as_deref() {
            Some(id) => self.attach_rect(id).map(End::Node),
            None => Some(End::Point(Point { x: end.x, y: end.y })),
        }
    }

    /// LINK-001: where a link runs now, as a line; none while either end
    /// isn't drawn.
    pub(crate) fn link_line(&self, link: &BoardLink) -> Option<Vec<Point>> {
        Some(route_as(link.route(), self.end(&link.from)?, self.end(&link.to)?))
    }

    /// The top link a press at a board point takes (LINK-012).
    pub(crate) fn link_at(&self, p: Point) -> Option<String> {
        let tol = link_reach(&self.nodes, p, self.viewport.zoom);
        self.links()
            .iter()
            .rev()
            .find(|l| self.link_line(l).is_some_and(|line| distance(&line, p) <= tol))
            .map(|l| l.id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::LinkRoute;

    #[test]
    fn boxes_from_corners_either_way() {
        let r = box_between(Point { x: 100.0, y: 80.0 }, Point { x: 20.0, y: 10.0 }, false);
        assert_eq!(
            r,
            Rect {
                x: 20.0,
                y: 10.0,
                w: 80.0,
                h: 70.0
            }
        );
        let sq = box_between(Point { x: 0.0, y: 0.0 }, Point { x: -30.0, y: 10.0 }, true);
        assert_eq!(
            sq,
            Rect {
                x: -30.0,
                y: 0.0,
                w: 30.0,
                h: 30.0
            }
        );
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect { x, y, w, h }
    }

    fn pt(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn node(kind: NodeKind, r: Rect) -> FlowNode {
        FlowNode {
            id: "n".into(),
            kind,
            position: pt(r.x, r.y),
            size: nodus_board::geometry::Size { w: r.w, h: r.h },
            hidden: false,
            z: 0,
            draggable: true,
            selectable: true,
            selected: false,
            dragging: false,
            clip: None,
        }
    }

    /// Whether a press at `p` takes the link drawn along `line`, as
    /// `link_at` has it.
    fn takes(nodes: &[FlowNode], line: &[Point], p: Point, zoom: f64) -> bool {
        distance(line, p) <= link_reach(nodes, p, zoom)
    }

    #[test]
    fn a_press_a_few_px_off_a_link_takes_it() {
        // LINK-012: a link between two shapes in a row runs along y = 40,
        // whichever way it's routed.
        let (a, b) = (rect(0.0, 0.0, 120.0, 80.0), rect(520.0, 0.0, 120.0, 80.0));
        let nodes = [
            node(NodeKind::Shape { index: 0 }, a),
            node(NodeKind::Shape { index: 1 }, b),
        ];
        let off = |dy: f64| pt(320.0, 40.0 + dy);
        for how in [LinkRoute::Curved, LinkRoute::Elbow, LinkRoute::Straight] {
            let line = route_as(how, End::Node(a), End::Node(b));
            assert!(takes(&nodes, &line, off(0.0), 1.0));
            // Off the line, past the 6px it once took, either side.
            assert!(distance(&line, off(8.0)) > LINK_HIT_PX);
            assert!(takes(&nodes, &line, off(8.0), 1.0));
            assert!(takes(&nodes, &line, off(-9.5), 1.0));
            assert!(!takes(&nodes, &line, off(10.5), 1.0));
            // Screen px: zoomed in twice, half as many units; out, twice.
            assert!(takes(&nodes, &line, off(4.5), 2.0));
            assert!(!takes(&nodes, &line, off(5.5), 2.0));
            assert!(takes(&nodes, &line, off(19.0), 0.5));
            assert!(!takes(&nodes, &line, off(21.0), 0.5));
        }
    }

    #[test]
    fn a_node_keeps_the_presses_it_had_by_a_link() {
        // A link across a note and along a rectangle's top edge, 10 above it.
        let note = node(NodeKind::Note { index: Some(0) }, rect(200.0, 0.0, 160.0, 160.0));
        let shape = node(NodeKind::Shape { index: 0 }, rect(500.0, 90.0, 100.0, 60.0));
        let nodes = [note, shape];
        let line = route_as(
            LinkRoute::Straight,
            End::Point(pt(0.0, 80.0)),
            End::Point(pt(800.0, 80.0)),
        );
        // On the note: 5px off is the link's and 8px the note's, as before.
        assert!(takes(&nodes, &line, pt(280.0, 85.0), 1.0));
        assert!(!takes(&nodes, &line, pt(280.0, 88.0), 1.0));
        // Just outside the rectangle, where its edge is grabbed, the same.
        assert!(takes(&nodes, &line, pt(550.0, 85.0), 1.0));
        assert!(!takes(&nodes, &line, pt(550.0, 88.0), 1.0));
        // Clear of both, and between them, the link's.
        assert!(takes(&nodes, &line, pt(100.0, 88.0), 1.0));
        assert!(takes(&nodes, &line, pt(430.0, 72.0), 1.0));
        // A node hidden isn't there.
        let hidden = [FlowNode {
            hidden: true,
            ..nodes[0].clone()
        }];
        assert!(takes(&hidden, &line, pt(280.0, 88.0), 1.0));
    }

    #[test]
    fn inside_a_frame_is_the_board() {
        let frame = rect(0.0, 0.0, 600.0, 400.0);
        let nodes = [node(
            NodeKind::Section {
                index: 0,
                count: 0,
                status: None,
            },
            frame,
        )];
        let across = route_as(
            LinkRoute::Straight,
            End::Point(pt(-100.0, 200.0)),
            End::Point(pt(700.0, 200.0)),
        );
        assert!(takes(&nodes, &across, pt(300.0, 208.0), 1.0));
        // Its header and its edges are the frame's.
        let header = route_as(
            LinkRoute::Straight,
            End::Point(pt(-100.0, 10.0)),
            End::Point(pt(700.0, 10.0)),
        );
        assert!(!takes(&nodes, &header, pt(300.0, 18.0), 1.0));
        let edge = route_as(
            LinkRoute::Straight,
            End::Point(pt(592.0, -100.0)),
            End::Point(pt(592.0, 500.0)),
        );
        assert!(!takes(&nodes, &edge, pt(600.0, 200.0), 1.0));
        assert!(takes(&nodes, &edge, pt(584.0, 200.0), 1.0));
    }
}
