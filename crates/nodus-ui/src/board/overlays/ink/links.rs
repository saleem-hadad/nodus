//! Links in the ink layer (spec 14, LINK): drawn above the cards with the
//! ink, under its strokes; their ends, their labels, and the label being
//! written.

use nodus_board::geometry::Point;
use nodus_domain::{BoardLink, LinkHead, LinkLabel, Rect};

use super::draw::paint_dashed_rect;
use super::*;
use crate::board::moments::Arrival;
use crate::board::shapes::{self, LINK_HEAD, LINK_WIDTH};

/// A label's words: the UI font, medium, 13 board units, a line 22 tall
/// with 10 units each side.
pub(crate) const LINK_LABEL_FONT: f64 = 13.0;
pub(crate) const LINK_LABEL_H: f64 = 22.0;
pub(crate) const LINK_LABEL_PAD: f64 = 10.0;

/// How wide words are in a label, in board units.
pub(crate) fn link_label_measure(window: &Window) -> impl Fn(&str) -> f64 + use<> {
    let ts: Rc<WindowTextSystem> = window.text_system().clone();
    move |text: &str| {
        if text.is_empty() {
            return 0.0;
        }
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
        let shaped = ts.shape_line(
            SharedString::from(text.to_owned()),
            px(LINK_LABEL_FONT as f32),
            &[run],
            None,
        );
        f64::from(f32::from(shaped.width))
    }
}

/// A label's box, centred `at` (0…1) of the way along its link.
pub(crate) fn label_rect(line: &[Point], text: &str, at: f64, measure: &dyn Fn(&str) -> f64) -> Rect {
    let mid = shapes::at(line, at);
    let w = measure(text) + 2.0 * LINK_LABEL_PAD;
    Rect {
        x: mid.x - w / 2.0,
        y: mid.y - LINK_LABEL_H / 2.0,
        w,
        h: LINK_LABEL_H,
    }
}

/// A link as painted this frame.
pub(crate) struct LinkPaint {
    pub line: Vec<Point>,
    pub color: Rgba,
    pub dashed: bool,
    /// What's drawn at its start and its end.
    pub start: LinkHead,
    pub end: LinkHead,
    /// The selected link shows its ends, to take elsewhere.
    pub handles: bool,
    /// How much of it Claude has drawn, 0…1 (MOTION-022); 1 when it's there.
    pub grow: f64,
}

impl BoardCanvas {
    /// The label under a board point, top first: its link, and which of
    /// the link's labels it is.
    pub(crate) fn link_label_at(&self, p: Pt, measure: &dyn Fn(&str) -> f64) -> Option<(String, usize)> {
        self.links().iter().rev().find_map(|l| {
            let labels = l.labels();
            if labels.is_empty() {
                return None;
            }
            let line = self.link_line(l)?;
            labels
                .iter()
                .enumerate()
                .rev()
                .find(|(_, label)| {
                    let r = label_rect(&line, &label.text, label.at, measure);
                    p[0] >= r.x && p[0] <= r.x + r.w && p[1] >= r.y && p[1] <= r.y + r.h
                })
                .map(|(i, _)| (l.id.clone(), i))
        })
    }

    /// LINK-001…LINK-005, LINK-010, LINK-014: the links to paint, the one
    /// being drawn or taken elsewhere included, and the box a new end would
    /// hold on to.
    pub(crate) fn link_paints(&self, t: &Tokens) -> (Vec<LinkPaint>, Option<Rect>) {
        let ink = &self.overlays.ink;
        let erasing: &[String] = match &ink.gesture {
            Some(InkGesture::Erase { links, .. }) => links,
            _ => &[],
        };
        let mut out = Vec::new();
        let mut target = None;
        let now = std::time::Instant::now();
        for link in self.links() {
            // MOTION-022: one Claude is drawing grows from its start; one it
            // will draw isn't there yet.
            let grow = match self.moments.arrival(&link.id, now) {
                Some(Arrival::Waiting) => continue,
                Some(Arrival::Drawing(p)) => f64::from(motion::ease_in_out(p)),
                _ => 1.0,
            };
            let mut shown = link.clone();
            if let Some(InkGesture::Reattach {
                id,
                head,
                end,
                target: over,
            }) = &ink.gesture
                && id == &link.id
            {
                let moved = LinkEnd {
                    node: over.clone(),
                    x: end[0],
                    y: end[1],
                };
                if *head {
                    shown.to = moved;
                } else {
                    shown.from = moved;
                }
                target = over.as_deref().and_then(|id| self.attach_rect(id));
            }
            let Some(line) = self.link_line(&shown) else { continue };
            let selected = ink.link.as_deref() == Some(link.id.as_str());
            let mut color = if selected { t.accent } else { link_rgba(t, link.color) };
            if erasing.contains(&link.id) {
                color.a *= 0.25;
            }
            // BOARD-196: one a session's board tool just changed glows in
            // Claude's colour, fading back to its own.
            if let Some(glow) = self.glow_at(&link.id, now) {
                color = theme::ai::lerp(color, theme::ai::SPARKLE, 1.0 - motion::ease_in_out(glow));
            }
            out.push(LinkPaint {
                line,
                color,
                dashed: link.style.dashed,
                start: link.start_head(),
                end: link.end_head(),
                handles: selected,
                grow,
            });
        }
        // SHAPE-062: one drawn from an edge dot, once it's moved.
        let from_edge = match &ink.gesture {
            Some(InkGesture::Edge {
                from,
                end,
                target,
                moved: true,
                ..
            }) => Some((
                LinkEnd::on(from.clone()),
                *end,
                target.clone(),
                false,
                ink.shape_color(),
            )),
            _ => None,
        };
        // RAIL-190: one out of a rail let go on nothing stays where it
        // ended, its end loose, while its menu is up.
        let held = self
            .rails
            .grow
            .menu
            .as_ref()
            .map(|g| (LinkEnd::on(g.rail.clone()), g.end, None, false, g.color));
        let drawn = match &ink.gesture {
            Some(InkGesture::Link {
                from,
                end,
                target: over,
                into,
                ..
            }) => Some((from.clone(), *end, over.clone(), *into, ink.shape_color())),
            _ => from_edge.or(held),
        };
        if let Some((from, end, over, into, color)) = drawn {
            let loose = LinkEnd {
                node: over.clone(),
                x: end[0],
                y: end[1],
            };
            // RAIL-024: from a rail's left port it runs into the rail.
            let (from, to) = if into { (loose, from) } else { (from, loose) };
            let live = BoardLink {
                id: String::new(),
                from,
                to,
                color,
                label: String::new(),
                by: None,
                transfer: None,
                created_at: 0.0,
                style: Default::default(),
                extra: serde_json::Map::new(),
            };
            if let Some(line) = self.link_line(&live) {
                out.push(LinkPaint {
                    line,
                    color: link_rgba(t, live.color),
                    dashed: over.is_none(),
                    start: LinkHead::None,
                    end: LinkHead::Arrow,
                    handles: false,
                    grow: 1.0,
                });
            }
            target = over.as_deref().and_then(|id| self.attach_rect(id));
        }
        (out, target)
    }

    /// LINK-020: writing one of a link's labels (`index`), or a new one
    /// `at` (0…1) of the way along it.
    pub(crate) fn ink_open_link_label(
        &mut self,
        id: String,
        index: Option<usize>,
        at: f64,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.ink_finish_link_label(Some(window), cx);
        let labels = self.link(&id).map(BoardLink::labels).unwrap_or_default();
        let (index, at, text) = match index.and_then(|i| labels.get(i).map(|l| (i, l))) {
            Some((i, label)) => (i, label.at, label.text.clone()),
            None => (labels.len(), at, String::new()),
        };
        let input = cx.new(|cx| {
            let mut state = InputState::new(window, cx).placeholder("Label").context_menu(false);
            state.set_value(text, window, cx);
            state
        });
        let subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Blur => this.ink_finish_link_label(Some(window), cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
        ];
        self.overlays.ink.link_label = Some(LinkLabelDraft {
            id,
            index,
            at,
            input: input.clone(),
            _subscriptions: subscriptions,
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        window.on_next_frame(move |window, _| {
            window.refresh();
            window.on_next_frame(move |window, cx| {
                input.update(cx, |s, cx| {
                    s.focus(window, cx);
                    let end = s.value().len();
                    s.set_selected_range(0..end, cx);
                });
            });
        });
        cx.notify();
    }

    /// Return or leaving the field keeps the label (emptied, it goes).
    pub(crate) fn ink_finish_link_label(&mut self, window: Option<&mut Window>, cx: &mut Context<'_, Self>) {
        let Some(draft) = self.overlays.ink.link_label.take() else {
            return;
        };
        if let Some(window) = window
            && draft.input.read(cx).focus_handle(cx).is_focused(window)
        {
            window.focus(&self.focus, cx);
        }
        let text = js::trim(&draft.input.read(cx).value()).to_owned();
        if let Some(link) = self.link(&draft.id) {
            let mut labels = link.labels();
            match labels.get_mut(draft.index) {
                Some(label) if label.text != text => label.text = text,
                Some(_) => {}
                None if !text.is_empty() => labels.push(LinkLabel { text, at: draft.at }),
                None => {}
            }
            if labels != link.labels() {
                self.set_link_labels(&draft.id, labels, cx);
            }
        }
        cx.notify();
    }

    /// Esc leaves the label as it was.
    pub(crate) fn ink_discard_link_label(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.overlays.ink.link_label.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// A link's labels as they're drawn now: with a new one being written,
    /// and one being slid where it is so far.
    fn labels_drawn(&self, link: &BoardLink) -> Vec<LinkLabel> {
        let mut labels = link.labels();
        if let Some(d) = self.overlays.ink.link_label.as_ref().filter(|d| d.id == link.id)
            && d.index >= labels.len()
        {
            labels.push(LinkLabel {
                text: String::new(),
                at: d.at,
            });
        }
        if let Some(InkGesture::LabelMove { id, index, at, .. }) = &self.overlays.ink.gesture
            && id == &link.id
            && let Some(label) = labels.get_mut(*index)
        {
            label.at = *at;
        }
        labels
    }

    /// RAIL-102: the boxes of a link's labels on its line, as they're drawn
    /// now (`render_link_label`): the one being written fits its words so
    /// far, or `Label`, and 24 px more.
    pub(crate) fn link_label_rects(&self, link: &BoardLink, line: &[Point], window: &Window, cx: &App) -> Vec<Rect> {
        let measure = link_label_measure(window);
        let draft = self.overlays.ink.link_label.as_ref().filter(|d| d.id == link.id);
        self.labels_drawn(link)
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let editing = draft.filter(|d| d.index == i);
                let text = match editing {
                    Some(d) => d.input.read(cx).value().to_string(),
                    None => label.text.clone(),
                };
                let shown = if text.is_empty() { "Label" } else { text.as_str() };
                let mut r = label_rect(line, shown, label.at, &measure);
                if editing.is_some() {
                    r.w += 24.0 / self.viewport.zoom;
                }
                r
            })
            .collect()
    }

    /// The links' labels, and the one being written.
    pub(crate) fn render_link_labels(
        &self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let z = self.viewport.zoom;
        let measure = link_label_measure(window);
        let mut out = Vec::new();
        let now = std::time::Instant::now();
        for link in self.links() {
            let labels = self.labels_drawn(link);
            let draft = self.overlays.ink.link_label.as_ref().filter(|d| d.id == link.id);
            if labels.is_empty() {
                continue;
            }
            let Some(line) = self.link_line(link) else { continue };
            // MOTION-022: a label comes once Claude has drawn its link.
            if self.moments.arrival(&link.id, now).is_some() {
                continue;
            }
            for (i, label) in labels.iter().enumerate() {
                out.push(self.render_link_label(t, link, &line, i, label, draft, z, &measure, cx));
            }
        }
        out
    }

    /// One label on its link: a chip, or the field it's written in.
    #[allow(clippy::too_many_arguments)]
    fn render_link_label(
        &self,
        t: &Tokens,
        link: &BoardLink,
        line: &[Point],
        index: usize,
        label: &LinkLabel,
        draft: Option<&LinkLabelDraft>,
        z: f64,
        measure: &dyn Fn(&str) -> f64,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let vp = self.viewport;
        let editing = draft.filter(|d| d.index == index);
        let is_editing = editing.is_some();
        {
            let text = match editing {
                Some(d) => d.input.read(cx).value().to_string(),
                None => label.text.clone(),
            };
            let shown = if text.is_empty() { "Label" } else { text.as_str() };
            let r = label_rect(line, shown, label.at, measure);
            let selected = self.overlays.ink.link.as_deref() == Some(link.id.as_str());
            // LINK-004: a chip on the line; the selected link's has an
            // accent edge.
            let pill = div()
                .absolute()
                .left(px((vp.x + r.x * z) as f32))
                .top(px((vp.y + r.y * z) as f32))
                .w(px((r.w * z) as f32 + if is_editing { 24.0 } else { 0.0 }))
                .h(px((r.h * z) as f32))
                .px(px((LINK_LABEL_PAD * z) as f32))
                .flex()
                .items_center()
                .rounded(px((LINK_LABEL_H / 2.0 * z) as f32))
                .bg(t.bg_elevated)
                .when(selected || is_editing, |d| {
                    d.border(px((1.0 * z).max(0.5) as f32)).border_color(t.accent)
                })
                .font_family(fonts::UI)
                .font_weight(FontWeight::MEDIUM)
                .text_size(px((LINK_LABEL_FONT * z) as f32))
                .line_height(px((LINK_LABEL_H * z) as f32))
                .text_color(if is_editing { t.text_primary } else { t.text_secondary })
                .whitespace_nowrap();
            match editing {
                Some(draft) => pill
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                        match e.keystroke.key.as_str() {
                            "enter" => {
                                cx.stop_propagation();
                                this.ink_finish_link_label(Some(window), cx);
                            }
                            "escape" => {
                                cx.stop_propagation();
                                this.ink_discard_link_label(window, cx);
                            }
                            _ => {}
                        }
                    }))
                    .child(Styled::h(
                        Input::new(&draft.input)
                            .appearance(false)
                            .px(px(0.))
                            .py(px(0.))
                            .text_size(px((LINK_LABEL_FONT * z) as f32))
                            .line_height(px((LINK_LABEL_H * z) as f32)),
                        px((LINK_LABEL_H * z) as f32),
                    ))
                    .into_any_element(),
                None => pill.child(text).into_any_element(),
            }
        }
    }
}

/// Paints a link: its line, its head, dashes while it's loose, and the
/// selected one's ends as handles.
pub(crate) fn paint_link(
    link: &LinkPaint,
    zoom: f64,
    handle_fill: Rgba,
    at: &dyn Fn(Pt) -> GPoint<Pixels>,
    window: &mut Window,
) {
    let p = |q: Point| at([q.x, q.y]);
    let width = (LINK_WIDTH * zoom) as f32;
    if link.grow <= 0.0 || link.line.len() < 2 {
        return;
    }
    let grown;
    let line: &[Point] = if link.grow < 1.0 {
        grown = shapes::line_part(&link.line, link.grow).0;
        &grown
    } else {
        &link.line
    };
    let options = StrokeOptions::default()
        .with_line_width(width)
        .with_line_cap(LineCap::Round)
        .with_line_join(LineJoin::Round);
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    if link.dashed {
        path = path.dash_array(&[px(6.0 * zoom as f32), px(4.0 * zoom as f32)]);
    }
    // The line stops short of an arrowhead's tip, under it, when the run
    // into it is long enough to.
    let back = shapes::reversed(line);
    let tucked = |run: &[Point], head: LinkHead| -> Option<Point> {
        if head != LinkHead::Arrow {
            return None;
        }
        let (last, before) = (run[run.len() - 1], run[run.len() - 2]);
        if (last.x - before.x).hypot(last.y - before.y) <= LINK_HEAD {
            return None;
        }
        let h = shapes::head(run, LINK_HEAD);
        Some(Point {
            x: (h[1].x + h[2].x) / 2.0,
            y: (h[1].y + h[2].y) / 2.0,
        })
    };
    let (start_at, end_at) = (tucked(&back, link.start), tucked(line, link.end));
    path.move_to(p(start_at.unwrap_or(line[0])));
    for (i, &q) in line.iter().enumerate().skip(1) {
        path.line_to(p(if i == line.len() - 1 { end_at.unwrap_or(q) } else { q }));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, link.color);
    }
    paint_head(link.end, line, link.color, zoom, at, window);
    paint_head(link.start, &back, link.color, zoom, at, window);
    if link.handles {
        for end in [line[0], line[line.len() - 1]] {
            let centre = p(end);
            let r = px(5.0);
            let b = Bounds::new(point(centre.x - r, centre.y - r), gpui::size(r * 2.0, r * 2.0));
            window.paint_quad(gpui::fill(b, link.color).corner_radii(r));
            let inner = px(3.5);
            let b = Bounds::new(
                point(centre.x - inner, centre.y - inner),
                gpui::size(inner * 2.0, inner * 2.0),
            );
            window.paint_quad(gpui::fill(b, handle_fill).corner_radii(inner));
        }
    }
}

/// What's drawn at the end of `line`, its tip there: a filled arrowhead,
/// an open one, a dot or a bar across it.
pub(crate) fn paint_head(
    head: LinkHead,
    line: &[Point],
    color: Rgba,
    zoom: f64,
    at: &dyn Fn(Pt) -> GPoint<Pixels>,
    window: &mut Window,
) {
    if line.len() < 2 {
        return;
    }
    let p = |q: Point| at([q.x, q.y]);
    let stroke = |pts: &[Point], w: f64, window: &mut Window| {
        let width = (w * zoom) as f32;
        let options = StrokeOptions::default()
            .with_line_width(width)
            .with_line_cap(LineCap::Round)
            .with_line_join(LineJoin::Round);
        let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
        path.move_to(p(pts[0]));
        for &q in &pts[1..] {
            path.line_to(p(q));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    };
    match head {
        LinkHead::None => {}
        LinkHead::Arrow => {
            let h = shapes::head(line, LINK_HEAD);
            let mut tri = PathBuilder::fill();
            tri.move_to(p(h[0]));
            tri.line_to(p(h[1]));
            tri.line_to(p(h[2]));
            tri.close();
            if let Ok(tri) = tri.build() {
                window.paint_path(tri, color);
            }
        }
        LinkHead::Open => {
            let h = shapes::head(line, LINK_HEAD);
            stroke(&[h[1], h[0], h[2]], LINK_WIDTH, window);
        }
        LinkHead::Dot => {
            let h = shapes::head(line, 8.0);
            let centre = Point {
                x: (h[0].x + (h[1].x + h[2].x) / 2.0) / 2.0,
                y: (h[0].y + (h[1].y + h[2].y) / 2.0) / 2.0,
            };
            let c = p(centre);
            let r = px((4.0 * zoom) as f32);
            let b = Bounds::new(point(c.x - r, c.y - r), gpui::size(r * 2.0, r * 2.0));
            window.paint_quad(gpui::fill(b, color).corner_radii(r));
        }
        LinkHead::Bar => {
            let h = shapes::head(line, 12.0);
            let (bx, by) = ((h[1].x + h[2].x) / 2.0, (h[1].y + h[2].y) / 2.0);
            let (dx, dy) = (h[0].x - bx, h[0].y - by);
            let across = [
                Point {
                    x: h[1].x + dx,
                    y: h[1].y + dy,
                },
                Point {
                    x: h[2].x + dx,
                    y: h[2].y + dy,
                },
            ];
            stroke(&across, 2.0, window);
        }
    }
}

/// The dashed accent box around what a new end would hold on to.
pub(crate) fn paint_target(r: Rect, zoom: f64, color: Rgba, at: &dyn Fn(Pt) -> GPoint<Pixels>, window: &mut Window) {
    let pad = 6.0;
    let origin = at([r.x - pad / zoom, r.y - pad / zoom]);
    let (w, h) = ((r.w * zoom + 2.0 * pad) as f32, (r.h * zoom + 2.0 * pad) as f32);
    paint_dashed_rect(origin, w, h, 10.0, 2.0, (6.0, 4.0), color, window);
}

/// A shape being drawn, as an outline (SHAPE-002).
pub(crate) fn paint_shape_outline(
    kind: ShapeKind,
    r: Rect,
    zoom: f64,
    color: Rgba,
    at: &dyn Fn(Pt) -> GPoint<Pixels>,
    window: &mut Window,
) {
    let width = (2.0 * zoom) as f32;
    let options = StrokeOptions::default()
        .with_line_width(width)
        .with_line_join(LineJoin::Round);
    let mut path = PathBuilder::stroke(px(width)).with_style(PathStyle::Stroke(options));
    shape_path(&mut path, kind, r, at);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// A shape's outline, for a path builder.
pub(crate) fn shape_path(path: &mut PathBuilder, kind: ShapeKind, r: Rect, at: &dyn Fn(Pt) -> GPoint<Pixels>) {
    let (line, lid) = nodus_board::shapes::outline(kind, r);
    for part in std::iter::once(&line).chain(lid.as_ref()) {
        let mut pts = part.iter();
        if let Some(first) = pts.next() {
            path.move_to(at([first.x, first.y]));
            for q in pts {
                path.line_to(at([q.x, q.y]));
            }
        }
    }
}
