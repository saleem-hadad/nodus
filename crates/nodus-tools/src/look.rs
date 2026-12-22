//! `look_at_board` (TOOL-111): the board as a picture, drawn from what's
//! stored on it rather than taken from the window, so a session sees any
//! part of its board at any size, whether the user has it open or not, on
//! this computer or on a server. It shows what list_board can't put in
//! words: the pictures, the ink and how things sit together.
//!
//! Each thing in the picture carries a short tag (`c1` a card, `n2` a note,
//! `p3` a picture…) that the key maps to its id, so what Claude sees joins
//! up with the ids the other board tools take. The board is written out as
//! SVG and drawn with resvg; text uses the system's fonts.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

use nodus_board::cards::SessionListItem;
use nodus_board::frames::board_frames;
use nodus_board::geometry::{Point, note_size, view_size};
use nodus_board::ink_draw::{LABEL_FONT, LABEL_LINE, PEN_WIDTH, Seg, fallback_width, stroke_box, stroke_path};
use nodus_board::pictures::{picture_kind, picture_size};
use nodus_board::routes::{self, End};
use nodus_board::shapes::{item_rect, outline, words_box};
use nodus_domain::{
    BoardLink, BoardShape, FolderColor, InkColor, InkKind, InkStroke, LinkHead, Rect, ShapeEdge, ShapeFill, ShapeKind,
    TextSize, js,
};
use nodus_store::BoardState;
use resvg::{tiny_skia, usvg};
use serde_json::{Map, Value, json};

/// The longest side of the picture, in pixels: as much as Claude takes in
/// without scaling it down.
const MAX_PX: f64 = 1568.0;
/// The most a small area is blown up.
const MAX_SCALE: f64 = 2.0;
/// Room around the thing `around` names, in board units, by default.
const MARGIN: f64 = 240.0;
/// Room around the whole board.
const PAD: f64 = 80.0;
/// A tag's text, in pixels on the picture.
const TAG_PX: f64 = 14.0;
/// Text never comes out smaller than this, in pixels.
const MIN_TEXT_PX: f64 = 9.0;
/// The most ink strokes tagged in one picture; the newest are.
const MAX_INK_TAGS: usize = 60;
/// A picture bigger than this either way is shown as a box: decoding it
/// would take more memory than it's worth.
const MAX_PICTURE_SIDE: u32 = 8000;

const FONT: &str = "'Helvetica Neue', Helvetica, 'Segoe UI', Arial, 'DejaVu Sans', sans-serif";

// The light board's colours (theme tokens, spec 08).
const BOARD: &str = "#f3f3f1";
const CARD: &str = "#ffffff";
const EDGE: &str = "#d4d4d8";
const TEXT: &str = "#1d1d1f";
const FAINT: &str = "#6e6e73";
const ACCENT: &str = "#007aff";

/// What `look_at_board` answers: the picture, and the key to its tags.
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub png: Vec<u8>,
    pub key: Value,
}

/// A picture's bytes by its file name, from wherever the board keeps them.
pub(crate) type Pictures<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

fn ink_color(color: InkColor) -> &'static str {
    match color {
        InkColor::Graphite => "#1d1d1f",
        InkColor::Red => "#ff3b30",
        InkColor::Orange => "#ff9500",
        InkColor::Green => "#28cd41",
        InkColor::Blue => "#007aff",
        InkColor::Purple => "#af52de",
    }
}

/// A shape's colours on the light board (SHAPE-013): its fill, its edge,
/// and words on their own.
fn shape_tone(color: InkColor) -> (&'static str, &'static str, &'static str) {
    match color {
        InkColor::Graphite => ("#ffffff", "#c4c4ca", "#1d1d1f"),
        InkColor::Red => ("#fde4e1", "#ef7f75", "#d0342a"),
        InkColor::Orange => ("#feecd6", "#f2a94a", "#b86a0a"),
        InkColor::Green => ("#e1f4e4", "#62bd77", "#25893b"),
        InkColor::Blue => ("#e1edfe", "#5f99ef", "#0a66d6"),
        InkColor::Purple => ("#efe4fb", "#b383e4", "#9447c4"),
    }
}

/// A link's colour (LINK-002): grey in Graphite, else its shape edge's.
fn link_color(color: InkColor) -> &'static str {
    match color {
        InkColor::Graphite => "#a3a3aa",
        _ => shape_tone(color).1,
    }
}

/// A note's paper: its colour, light.
fn note_paper(color: FolderColor) -> &'static str {
    match color {
        FolderColor::Blue => "#d6ecfc",
        FolderColor::Purple => "#ebdffb",
        FolderColor::Pink => "#fcdcea",
        FolderColor::Red => "#fcdcda",
        FolderColor::Orange => "#feead2",
        FolderColor::Yellow => "#fff3c4",
        FolderColor::Green => "#dcf3df",
        FolderColor::Graphite => "#e8e8ea",
    }
}

fn status_color(status: &str) -> &'static str {
    match status {
        "working" => "#ff9500",
        "waiting for the user" => "#ff3b30",
        "done" => "#28cd41",
        _ => "#8e8e93",
    }
}

/// The system's fonts, read once.
fn fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

// ---------------------------------------------------------------------------
// What's asked

fn rect_arg(value: &Value) -> Option<Rect> {
    let n = |key: &str| value.get(key).and_then(Value::as_f64).filter(|n| n.is_finite());
    let rect = Rect {
        x: n("x")?,
        y: n("y")?,
        w: n("w")?,
        h: n("h")?,
    };
    (rect.w > 0.0 && rect.h > 0.0).then_some(rect)
}

fn grow(rect: Rect, by: f64) -> Rect {
    Rect {
        x: rect.x - by,
        y: rect.y - by,
        w: rect.w + by * 2.0,
        h: rect.h + by * 2.0,
    }
}

fn union(rects: impl IntoIterator<Item = Rect>) -> Option<Rect> {
    rects.into_iter().reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect {
            x,
            y,
            w: (a.x + a.w).max(b.x + b.w) - x,
            h: (a.y + a.h).max(b.y + b.h) - y,
        }
    })
}

fn meets(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

fn ink_rect(stroke: &InkStroke) -> Rect {
    let b = stroke_box(stroke, &fallback_width);
    Rect {
        x: b.x,
        y: b.y,
        w: b.w,
        h: b.h,
    }
}

/// The box of the thing an id names: a card, note, view or shape drawn on
/// the board, an ink stroke, or a frame.
pub(crate) fn box_of(board: &BoardState, id: &str) -> Option<Rect> {
    if let Some(rect) = item_rect(board, id) {
        return Some(rect);
    }
    if let Some(stroke) = board.ink.as_deref().unwrap_or_default().iter().find(|s| s.id == id) {
        return Some(ink_rect(stroke));
    }
    board_frames(board)
        .into_iter()
        .find(|(s, _)| s.id == id)
        .map(|(_, r)| r)
}

/// Everything there is to see on the board, as boxes.
fn everything(board: &BoardState, cards: &[SessionListItem]) -> Vec<Rect> {
    let mut rects: Vec<Rect> = cards.iter().filter_map(|c| item_rect(board, &c.id)).collect();
    rects.extend(board.notes.keys().filter_map(|id| item_rect(board, id)));
    rects.extend(board.views.keys().filter_map(|id| item_rect(board, id)));
    rects.extend(board.shapes.values().map(BoardShape::rect));
    rects.extend(board.ink.as_deref().unwrap_or_default().iter().map(ink_rect));
    rects.extend(board_frames(board).into_iter().map(|(_, r)| r));
    rects
}

/// The area to show: the one asked for, around something, or the whole board.
fn area(board: &BoardState, self_id: &str, cards: &[SessionListItem], args: &Value) -> Result<Rect, String> {
    let given = |key: &str| args.get(key).filter(|v| !v.is_null());
    let margin = match given("margin") {
        None => MARGIN,
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0)
            .ok_or("margin must be a number of board units, 0 or more")?
            .min(4000.0),
    };
    match (given("area"), given("around")) {
        (Some(_), Some(_)) => Err("give area or around, not both".into()),
        (Some(area), None) => rect_arg(area).ok_or_else(|| {
            "area must be {\"x\": …, \"y\": …, \"w\": …, \"h\": …} in board coordinates as list_board gives them, w and h above 0".into()
        }),
        (None, Some(around)) => {
            let ids: Vec<&str> = match around {
                Value::String(id) => vec![id.as_str()],
                Value::Array(ids) => ids.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            if ids.is_empty() {
                return Err("around must be an id from list_board, a list of them, or \"self\"".into());
            }
            let mut rects = Vec::new();
            for id in ids {
                if id == "self" {
                    rects.push(item_rect(board, self_id).ok_or("this session has no card on the board to look around")?);
                    continue;
                }
                rects.push(box_of(board, id).ok_or_else(|| {
                    format!("“{id}” isn’t drawn on this board; list_board lists what’s there")
                })?);
            }
            Ok(grow(union(rects).expect("at least one box"), margin))
        }
        (None, None) => Ok(union(everything(board, cards)).map_or(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 1200.0,
                h: 800.0,
            },
            |all| grow(all, PAD),
        )),
    }
}

// ---------------------------------------------------------------------------
// Writing the SVG

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            // XML 1.0 has no place for most control characters.
            c if (c as u32) < 0x20 && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

fn n(v: f64) -> String {
    nodus_domain::json::number_to_string((v * 100.0).round() / 100.0)
}

/// Lines of `text` that fit `width` at `size`, by a rough measure of the
/// font (`width_of` ems a character), broken at spaces where it can be.
fn wrap(text: &str, width: f64, size: f64, width_of: f64) -> Vec<String> {
    let per_line = ((width / (size * width_of)).floor() as usize).max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ') {
            let mut word: Vec<char> = word.chars().collect();
            loop {
                let room = per_line.saturating_sub(line.chars().count() + usize::from(!line.is_empty()));
                if word.len() <= room {
                    if !line.is_empty() {
                        line.push(' ');
                    }
                    line.extend(word.iter());
                    break;
                }
                if line.is_empty() {
                    // A word longer than the line breaks where it must.
                    lines.push(word.drain(..per_line).collect());
                    continue;
                }
                lines.push(std::mem::take(&mut line));
            }
        }
        lines.push(line);
    }
    lines
}

/// The first `max` of `lines`, the last of them ending in … when some are left out.
fn clamp_lines(mut lines: Vec<String>, max: usize) -> Vec<String> {
    if lines.len() > max {
        lines.truncate(max.max(1));
        if let Some(last) = lines.last_mut() {
            last.push('…');
        }
    }
    lines
}

#[derive(Clone, Copy)]
enum Align {
    Start,
    Middle,
}

struct Text<'a> {
    text: &'a str,
    size: f64,
    weight: u16,
    fill: &'a str,
    align: Align,
}

struct Svg {
    out: String,
    /// Pixels per board unit.
    scale: f64,
}

impl Svg {
    /// A text size in board units that comes out at least [`MIN_TEXT_PX`].
    fn size(&self, units: f64) -> f64 {
        units.max(MIN_TEXT_PX / self.scale)
    }

    /// A line width in board units that comes out at least a pixel.
    fn line(&self, units: f64) -> f64 {
        units.max(1.0 / self.scale)
    }

    /// Words wrapped into the box, as many lines as fit; the height they took.
    fn words(&mut self, x: f64, y: f64, w: f64, h: f64, t: &Text<'_>) -> f64 {
        self.words_spaced(x, y, w, h, t, t.size * 1.3)
    }

    /// The same, their lines `line_h` apart.
    fn words_spaced(&mut self, x: f64, y: f64, w: f64, h: f64, t: &Text<'_>, line_h: f64) -> f64 {
        if w <= 0.0 || h < line_h * 0.8 || js::trim(t.text).is_empty() {
            return 0.0;
        }
        let width_of = if t.weight >= 600 { 0.58 } else { 0.53 };
        let max = ((h / line_h).floor() as usize).max(1);
        let lines = clamp_lines(wrap(js::trim(t.text), w, t.size, width_of), max);
        let (anchor, tx) = match t.align {
            Align::Start => ("start", x),
            Align::Middle => ("middle", x + w / 2.0),
        };
        let top = match t.align {
            Align::Start => y,
            Align::Middle => y + (h - line_h * lines.len() as f64) / 2.0,
        };
        let _ = write!(
            self.out,
            r#"<text font-family="{FONT}" font-size="{}" font-weight="{}" fill="{}" text-anchor="{anchor}">"#,
            n(t.size),
            t.weight,
            t.fill
        );
        for (i, line) in lines.iter().enumerate() {
            let baseline = top + line_h * i as f64 + t.size;
            let _ = write!(
                self.out,
                r#"<tspan x="{}" y="{}">{}</tspan>"#,
                n(tx),
                n(baseline),
                esc(line)
            );
        }
        self.out.push_str("</text>");
        line_h * lines.len() as f64
    }

    fn rect(&mut self, r: Rect, radius: f64, fill: &str, stroke: Option<(&str, f64)>, dashed: bool) {
        let _ = write!(
            self.out,
            r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}" fill="{fill}""#,
            n(r.x),
            n(r.y),
            n(r.w),
            n(r.h),
            n(radius)
        );
        if let Some((color, width)) = stroke {
            let _ = write!(self.out, r#" stroke="{color}" stroke-width="{}""#, n(width));
            if dashed {
                let _ = write!(self.out, r#" stroke-dasharray="{} {}""#, n(width * 4.0), n(width * 3.0));
            }
        }
        self.out.push_str("/>");
    }
}

/// A dashed stroke's dashes: 6 on and 5 off for a line 2 wide, in step
/// with its width.
fn dashes(width: f64) -> String {
    format!(r#" stroke-dasharray="{} {}""#, n(width * 3.0), n(width * 2.5))
}

/// A line through points as an SVG path, closed or not.
fn polyline(points: &[Point], closed: bool) -> String {
    let mut d = String::new();
    for (i, p) in points.iter().enumerate() {
        let _ = write!(d, "{}{} {}", if i == 0 { "M" } else { "L" }, n(p.x), n(p.y));
    }
    if closed {
        d.push('Z');
    }
    d
}

fn path_string(segs: &[Seg]) -> String {
    let mut d = String::new();
    for seg in segs {
        let _ = match *seg {
            Seg::Move([x, y]) => write!(d, "M{} {}", n(x), n(y)),
            Seg::Line([x, y]) => write!(d, "L{} {}", n(x), n(y)),
            Seg::Quad([cx, cy], [x, y]) => write!(d, "Q{} {} {} {}", n(cx), n(cy), n(x), n(y)),
        };
    }
    d
}

/// Where the line from `r`'s middle toward `to` leaves `r`.
pub(crate) fn edge_toward(r: Rect, to: (f64, f64)) -> (f64, f64) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (dx, dy) = (to.0 - cx, to.1 - cy);
    if dx == 0.0 && dy == 0.0 {
        return (cx, cy);
    }
    let tx = if dx == 0.0 {
        f64::INFINITY
    } else {
        (r.w / 2.0) / dx.abs()
    };
    let ty = if dy == 0.0 {
        f64::INFINITY
    } else {
        (r.h / 2.0) / dy.abs()
    };
    let t = tx.min(ty).min(1.0);
    (cx + dx * t, cy + dy * t)
}

// ---------------------------------------------------------------------------
// The picture

/// Where a tag goes from the point it's given: just above it, starting
/// there (a box's top left); to its left, level with it (where ink starts);
/// or just below it, centred (a link's middle).
#[derive(Clone, Copy)]
enum Place {
    Above,
    Left,
    Below,
}

/// What the tags stand for.
struct Tags {
    key: Map<String, Value>,
    counts: HashMap<char, usize>,
    /// Where each tag goes: its text, its point and place, whether it's the caller's.
    marks: Vec<(String, (f64, f64), Place, bool)>,
}

impl Tags {
    fn add(&mut self, letter: char, id: &str, kind: &str, name: &str, at: (f64, f64), mine: bool) -> String {
        self.add_at(letter, id, kind, name, at, Place::Above, mine)
    }

    #[allow(clippy::too_many_arguments)]
    fn add_at(
        &mut self,
        letter: char,
        id: &str,
        kind: &str,
        name: &str,
        at: (f64, f64),
        place: Place,
        mine: bool,
    ) -> String {
        let count = self.counts.entry(letter).or_default();
        *count += 1;
        let tag = format!("{letter}{count}");
        let mut item = json!({ "id": id, "kind": kind });
        if !name.is_empty() {
            item["name"] = json!(clip(name, 60));
        }
        if mine {
            item["this_session"] = Value::Bool(true);
        }
        self.key.insert(tag.clone(), item);
        self.marks.push((tag.clone(), at, place, mine));
        tag
    }
}

fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if js::utf16_len(&flat) <= max {
        return flat;
    }
    format!("{}…", js::trim_end(&js::slice_utf16(&flat, 0, max)))
}

/// The board, or the part of it `args` asks for, as a PNG, and the key to
/// the tags on it (TOOL-111). `cards` are the board's active cards as
/// list_board lists them; `pictures` reads a picture's file by its name.
pub(crate) fn look(
    board: &BoardState,
    self_id: &str,
    cards: &[SessionListItem],
    args: &Value,
    pictures: Pictures<'_>,
) -> Result<Look, String> {
    let area = area(board, self_id, cards, args)?;
    let scale = (MAX_PX / area.w.max(area.h)).min(MAX_SCALE);
    let (px_w, px_h) = (
        (area.w * scale).round().clamp(1.0, MAX_PX * 2.0) as u32,
        (area.h * scale).round().clamp(1.0, MAX_PX * 2.0) as u32,
    );
    let mut svg = Svg {
        out: String::new(),
        scale,
    };
    let mut tags = Tags {
        key: Map::new(),
        counts: HashMap::new(),
        marks: Vec::new(),
    };
    let _ = write!(
        svg.out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{px_w}" height="{px_h}" viewBox="{} {} {} {}">"#,
        n(area.x),
        n(area.y),
        n(area.w),
        n(area.h)
    );
    svg.rect(area, 0.0, BOARD, None, false);
    let corner = |r: Rect| (r.x, r.y);
    let seen = |r: Rect| meets(r, area);

    // Frames, under everything.
    for (section, r) in board_frames(board) {
        if !seen(r) {
            continue;
        }
        let width = svg.line(1.5);
        svg.rect(r, 12.0, "#00000005", Some(("#a1a1a6", width)), true);
        let size = svg.size(16.0);
        svg.words(
            r.x + 12.0,
            r.y + 8.0,
            r.w - 24.0,
            size * 1.4,
            &Text {
                text: &section.name,
                size,
                weight: 600,
                fill: FAINT,
                align: Align::Start,
            },
        );
        tags.add('f', &section.id, "frame", &section.name, corner(r), false);
    }

    // Shapes, in board order, then views and cards.
    let mut picture_files: HashMap<String, Arc<Vec<u8>>> = HashMap::new();
    for shape in board.shapes.values() {
        let r = shape.rect();
        if !seen(r) {
            continue;
        }
        draw_shape(&mut svg, shape, pictures, &mut picture_files);
        let (letter, kind) = if shape.kind == ShapeKind::Image {
            ('p', "picture")
        } else {
            ('s', "shape")
        };
        tags.add(letter, &shape.id, kind, &shape.text, corner(r), false);
    }
    let mut views: Vec<_> = board.views.values().collect();
    views.sort_by(|a, b| {
        a.created_at
            .partial_cmp(&b.created_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for view in views {
        let size = view_size(view);
        let r = Rect {
            x: view.x,
            y: view.y,
            w: size.w,
            h: size.h,
        };
        if !seen(r) {
            continue;
        }
        draw_view(&mut svg, r, &view.title, &view.description);
        tags.add('v', &view.id, "view", &view.title, corner(r), false);
    }
    // This session's card last, as an outline over the rest.
    let mut own = None;
    for card in cards {
        let Some(r) = item_rect(board, &card.id) else { continue };
        if !seen(r) {
            continue;
        }
        if card.id == self_id {
            own = Some((card, r));
            continue;
        }
        draw_card(&mut svg, r, card);
        tags.add('c', &card.id, "card", &card.title, corner(r), false);
    }

    // Free notes, over the cards.
    let mut notes: Vec<_> = board.notes.values().collect();
    notes.sort_by(|a, b| {
        a.created_at
            .partial_cmp(&b.created_at)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for note in notes {
        let Some(r) = item_rect(board, &note.id) else { continue };
        if !seen(r) {
            continue;
        }
        let size = note_size(note);
        draw_note(
            &mut svg,
            Rect {
                w: size.w,
                h: size.h,
                ..r
            },
            &note.text,
            note.color,
        );
        tags.add(
            'n',
            &note.id,
            "note",
            note.text.lines().next().unwrap_or_default(),
            corner(r),
            false,
        );
    }

    // Links, then ink, over the things: each along its route, curved
    // unless it's set to run at right angles or straight (LINK-001,
    // TOOL-115). Rails aren't in the picture, nor their links.
    for link in board.links.values() {
        let end = |e: &nodus_domain::LinkEnd| match e.node.as_deref() {
            Some(id) if board.rails.contains_key(id) => None,
            Some(id) => item_rect(board, id).map(End::Node),
            None => Some(End::Point(Point { x: e.x, y: e.y })),
        };
        let (Some(from), Some(to)) = (end(&link.from), end(&link.to)) else {
            continue;
        };
        let line = routes::route_as(link.route(), from, to);
        let Some(first) = line.first().copied() else {
            continue;
        };
        let (x0, y0, x1, y1) = line
            .iter()
            .fold((first.x, first.y, first.x, first.y), |(a, b, c, d), p| {
                (a.min(p.x), b.min(p.y), c.max(p.x), d.max(p.y))
            });
        if !seen(Rect {
            x: x0,
            y: y0,
            w: (x1 - x0).max(1.0),
            h: (y1 - y0).max(1.0),
        }) {
            continue;
        }
        let under = draw_link(&mut svg, link, &line);
        let name = link.labels().first().map(|l| l.text.clone()).unwrap_or_default();
        tags.add_at('l', &link.id, "link", &name, under, Place::Below, false);
    }

    let ink = board.ink.as_deref().unwrap_or_default();
    let shown: Vec<&InkStroke> = ink.iter().filter(|s| seen(ink_rect(s))).collect();
    let tag_from = shown.len().saturating_sub(MAX_INK_TAGS);
    for (i, stroke) in shown.iter().enumerate() {
        draw_ink(&mut svg, stroke);
        if i >= tag_from {
            // Beside where it starts: an arrow's tail, a label's first line.
            let (x, mut y) = (stroke.points[0], stroke.points[1]);
            if stroke.kind == InkKind::Text {
                y += LABEL_LINE * stroke.size / 2.0;
            }
            let name = stroke.text.as_deref().unwrap_or(stroke.kind.as_str());
            tags.add_at('i', &stroke.id, "ink", name, (x, y), Place::Left, false);
        }
    }

    if let Some((card, r)) = own {
        let width = svg.line(2.0);
        svg.rect(r, 14.0, "none", Some((ACCENT, width)), true);
        let size = svg.size(14.0);
        svg.words(
            r.x + 14.0,
            r.y + 12.0,
            r.w - 28.0,
            size * 1.4,
            &Text {
                text: "this session (you)",
                size,
                weight: 600,
                fill: ACCENT,
                align: Align::Start,
            },
        );
        tags.add('c', &card.id, "card", &card.title, corner(r), true);
    }

    // The tags, on top of it all, a fixed size on the picture: each just
    // above its thing's top left, clear of its words, kept in the picture.
    let size = TAG_PX / scale;
    let marks = std::mem::take(&mut tags.marks);
    let mut placed: Vec<Rect> = Vec::new();
    for (tag, (x, y), place, mine) in marks {
        let w = (tag.chars().count() as f64 * 0.62 * TAG_PX + 8.0) / scale;
        let h = TAG_PX * 1.45 / scale;
        let gap = 3.0 / scale;
        let (left, top) = match place {
            Place::Above => (x, y - h - gap),
            Place::Left => (x - w - gap * 2.0, y - h / 2.0),
            Place::Below => (x - w / 2.0, y + gap),
        };
        let mut r = Rect {
            x: left.clamp(area.x, area.x + area.w - w),
            y: top.clamp(area.y, area.y + area.h - h),
            w,
            h,
        };
        // Clear of the tags already down: moved along to the right.
        for _ in 0..4 {
            match placed.iter().find(|p| meets(**p, r)) {
                Some(p) => r.x = p.x + p.w + gap,
                None => break,
            }
        }
        placed.push(r);
        svg.rect(r, h / 2.0, if mine { ACCENT } else { "#3a3a3c" }, None, false);
        let _ = write!(
            svg.out,
            r##"<text font-family="{FONT}" font-size="{}" font-weight="700" fill="#ffffff" text-anchor="middle" x="{}" y="{}">{}</text>"##,
            n(size),
            n(r.x + w / 2.0),
            n(r.y + h * 0.76),
            esc(&tag)
        );
    }
    svg.out.push_str("</svg>");

    let png = render(&svg.out, px_w, px_h, picture_files)?;
    let mut key = json!({ "area": {
        "x": js::round(area.x),
        "y": js::round(area.y),
        "w": js::round(area.w),
        "h": js::round(area.h),
    }});
    key["scale"] = json!((scale * 1000.0).round() / 1000.0);
    key["tags"] = Value::Object(tags.key);
    if tag_from > 0 {
        key["untagged_ink"] = json!(tag_from);
    }
    Ok(Look { png, key })
}

fn draw_card(svg: &mut Svg, r: Rect, card: &SessionListItem) {
    let width = svg.line(1.5);
    svg.rect(r, 14.0, CARD, Some((EDGE, width)), false);
    let pad = 18.0_f64.min(r.w / 10.0);
    let (x, w) = (r.x + pad, r.w - pad * 2.0);
    let mut y = r.y + pad;
    let title = svg.size(20.0);
    y += svg.words(
        x,
        y,
        w,
        (title * 1.3 * 3.0).min(r.h - pad * 2.0),
        &Text {
            text: &card.title,
            size: title,
            weight: 700,
            fill: TEXT,
            align: Align::Start,
        },
    );
    let small = svg.size(14.0);
    if y + small * 1.5 > r.y + r.h - pad {
        return;
    }
    let dot = small * 0.35;
    let color = status_color(&card.status);
    let _ = write!(
        svg.out,
        r#"<circle cx="{}" cy="{}" r="{}" fill="{color}"/>"#,
        n(x + dot),
        n(y + small * 0.95),
        n(dot)
    );
    y += svg.words(
        x + dot * 3.0,
        y + small * 0.3,
        w - dot * 3.0,
        small * 1.4,
        &Text {
            text: &card.status,
            size: small,
            weight: 500,
            fill: FAINT,
            align: Align::Start,
        },
    ) + small * 0.8;
    if let Some(reply) = card.last_reply.as_deref().filter(|r| !js::trim(r).is_empty()) {
        svg.words(
            x,
            y,
            w,
            r.y + r.h - pad - y,
            &Text {
                text: &reply.replace(['#', '*', '`'], ""),
                size: small,
                weight: 400,
                fill: FAINT,
                align: Align::Start,
            },
        );
    }
}

fn draw_view(svg: &mut Svg, r: Rect, title: &str, description: &str) {
    let width = svg.line(1.5);
    svg.rect(r, 10.0, CARD, Some((EDGE, width)), false);
    let size = svg.size(15.0);
    let head = (size * 2.2).min(r.h);
    svg.rect(Rect { h: head, ..r }, 10.0, "#f5f5f7", None, false);
    let title = if title.is_empty() { "A view" } else { title };
    svg.words(
        r.x + 12.0,
        r.y + (head - size * 1.3) / 2.0,
        r.w - 24.0,
        size * 1.3,
        &Text {
            text: title,
            size,
            weight: 600,
            fill: TEXT,
            align: Align::Start,
        },
    );
    let small = svg.size(13.0);
    let body = format!("A view: a live page. {description}");
    svg.words(
        r.x + 12.0,
        r.y + head + 10.0,
        r.w - 24.0,
        r.h - head - 20.0,
        &Text {
            text: &body,
            size: small,
            weight: 400,
            fill: FAINT,
            align: Align::Start,
        },
    );
}

fn draw_note(svg: &mut Svg, r: Rect, text: &str, color: FolderColor) {
    svg.rect(r, 4.0, note_paper(color), Some(("#00000014", svg.line(1.0))), false);
    let size = svg.size(15.0);
    svg.words(
        r.x + 12.0,
        r.y + 10.0,
        r.w - 24.0,
        r.h - 20.0,
        &Text {
            text,
            size,
            weight: 400,
            fill: TEXT,
            align: Align::Start,
        },
    );
}

fn draw_shape(svg: &mut Svg, shape: &BoardShape, pictures: Pictures<'_>, files: &mut HashMap<String, Arc<Vec<u8>>>) {
    let r = shape.rect();
    let (fill, color, words) = shape_tone(shape.color);
    match shape.kind {
        ShapeKind::Text => {
            // Words on their own, bigger than an outline's (TOOL-115).
            let (size, line_h) = match shape.style.text_size() {
                TextSize::Small => (14.0, 19.0),
                TextSize::Medium => (18.0, 24.0),
                TextSize::Large => (24.0, 31.0),
            };
            let shown = svg.size(size);
            let line_h = line_h * shown / size;
            svg.words_spaced(
                r.x,
                r.y,
                r.w,
                r.h.max(line_h),
                &Text {
                    text: &shape.text,
                    size: shown,
                    weight: if shape.style.bold() { 600 } else { 400 },
                    fill: words,
                    align: Align::Middle,
                },
                line_h,
            );
        }
        ShapeKind::Image => {
            let name = shape.image.as_deref().unwrap_or_default();
            let bytes = files.get(name).cloned().or_else(|| {
                let bytes = pictures(name)?;
                let (w, h) = picture_size(&bytes)?;
                if w > MAX_PICTURE_SIDE || h > MAX_PICTURE_SIDE || picture_kind(&bytes).is_none() {
                    return None;
                }
                let bytes = Arc::new(bytes);
                files.insert(name.to_owned(), Arc::clone(&bytes));
                Some(bytes)
            });
            if bytes.is_some() {
                let _ = write!(
                    svg.out,
                    r#"<image href="pic:{}" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="xMidYMid meet"/>"#,
                    esc(name),
                    n(r.x),
                    n(r.y),
                    n(r.w),
                    n(r.h)
                );
            } else {
                let width = svg.line(2.0);
                svg.rect(r, 8.0, "#e5e5ea", Some((EDGE, width)), false);
                let size = svg.size(14.0);
                svg.words(
                    r.x,
                    r.y,
                    r.w,
                    r.h,
                    &Text {
                        text: "picture",
                        size,
                        weight: 500,
                        fill: FAINT,
                        align: Align::Middle,
                    },
                );
            }
        }
        _ => draw_body(svg, shape, fill, color),
    }
}

/// An outlined shape as the board draws it (SHAPE-013, TOOL-115): the
/// outline `shapes::outline` gives, a database's lid front over it, filled
/// and edged as its style says, and its words in its words box.
fn draw_body(svg: &mut Svg, shape: &BoardShape, fill: &str, color: &str) {
    let r = shape.rect();
    let style = &shape.style;
    let width = svg.line(2.0);
    let fill = match style.fill() {
        ShapeFill::Soft => fill,
        ShapeFill::None => "none",
    };
    let stroke = match style.edge() {
        ShapeEdge::None => String::new(),
        edge => {
            let dash = if edge == ShapeEdge::Dashed {
                dashes(width)
            } else {
                String::new()
            };
            format!(
                r#" stroke="{color}" stroke-width="{}" stroke-linejoin="round"{dash}"#,
                n(width)
            )
        }
    };
    let (line, lid) = outline(shape.kind, r);
    let _ = write!(
        svg.out,
        r#"<path d="{}" fill="{fill}"{stroke}/>"#,
        polyline(&line, true)
    );
    if let Some(lid) = lid.filter(|_| !stroke.is_empty()) {
        let _ = write!(svg.out, r#"<path d="{}" fill="none"{stroke}/>"#, polyline(&lid, false));
    }
    let (size, line_h) = match style.text_size() {
        TextSize::Small => (13.0, 18.0),
        TextSize::Medium => (15.0, 21.0),
        TextSize::Large => (20.0, 27.0),
    };
    let shown = svg.size(size);
    let b = words_box(shape.kind, r);
    svg.words_spaced(
        b.x,
        b.y,
        b.w,
        b.h,
        &Text {
            text: &shape.text,
            size: shown,
            weight: if style.bold() { 600 } else { 400 },
            fill: TEXT,
            align: Align::Middle,
        },
        line_h * shown / size,
    );
}

/// The line without its last `by` units, where a filled arrowhead covers
/// it; all of it when it's short.
fn cut_end(line: &[Point], by: f64) -> Vec<Point> {
    let total: f64 = line.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].y - w[0].y)).sum();
    if total <= by * 1.5 {
        return line.to_vec();
    }
    routes::line_part(line, (total - by) / total).0
}

/// A link along its line (LINK-002…004, TOOL-115): solid or dashed, a head
/// at each end as its style says, and each label in a chip at its own
/// place along it. Returns where its tag goes: under its first label, else
/// at its middle.
fn draw_link(svg: &mut Svg, link: &BoardLink, line: &[Point]) -> (f64, f64) {
    let color = link_color(link.color);
    let width = svg.line(1.75);
    // Heads keep a size that shows when the picture is small.
    let k = (0.8 / svg.scale).max(1.0);
    let (start, end) = (link.start_head(), link.end_head());
    // The line stops under a filled arrowhead, so its round end doesn't
    // show past the tip.
    let mut body = line.to_vec();
    if end == LinkHead::Arrow {
        body = cut_end(&body, 8.0 * k);
    }
    if start == LinkHead::Arrow {
        body = routes::reversed(&cut_end(&routes::reversed(&body), 8.0 * k));
    }
    let dash = if link.style.dashed {
        dashes(width)
    } else {
        String::new()
    };
    let _ = write!(
        svg.out,
        r#"<path d="{}" fill="none" stroke="{color}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"{dash}/>"#,
        polyline(&body, false),
        n(width)
    );
    draw_head(svg, line, end, color, width, k);
    draw_head(svg, &routes::reversed(line), start, color, width, k);
    let mut under = None;
    for label in link.labels() {
        // LINK-004: a chip on the line.
        let at = routes::at(line, label.at);
        let size = svg.size(13.0);
        let w = (js::utf16_len(&label.text).min(40) as f64 * size * 0.58 + 20.0).min(360.0);
        let h = size * 1.7;
        let chip = Rect {
            x: at.x - w / 2.0,
            y: at.y - h / 2.0,
            w,
            h,
        };
        svg.rect(chip, h / 2.0, CARD, None, false);
        svg.words(
            chip.x + 8.0,
            chip.y + (h - size * 1.3) / 2.0,
            w - 16.0,
            size * 1.3,
            &Text {
                text: &label.text,
                size,
                weight: 500,
                fill: FAINT,
                align: Align::Middle,
            },
        );
        under.get_or_insert((at.x, chip.y + chip.h));
    }
    under.unwrap_or_else(|| {
        let mid = routes::at(line, 0.5);
        (mid.x, mid.y)
    })
}

/// What's drawn at a line's end (TOOL-115), `k` times its size at zoom 1:
/// a filled arrowhead 10 long and as wide, an open one of two strokes 9
/// back and 5.5 out, a dot of radius 4 centred 4 back, or a bar 12 across.
fn draw_head(svg: &mut Svg, line: &[Point], head: LinkHead, color: &str, width: f64, k: f64) {
    // The way in to the tip, and across it, each a unit long.
    let [tip, l, r] = routes::head(line, 1.0);
    let (inward, across) = (
        (tip.x - (l.x + r.x) / 2.0, tip.y - (l.y + r.y) / 2.0),
        (l.x - r.x, l.y - r.y),
    );
    // `back` behind the tip and `out` to one side.
    let at = |back: f64, out: f64| {
        (
            n(tip.x - (inward.0 * back - across.0 * out) * k),
            n(tip.y - (inward.1 * back - across.1 * out) * k),
        )
    };
    let stroke = format!(
        r#" fill="none" stroke="{color}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""#,
        n(width)
    );
    let (tx, ty) = (n(tip.x), n(tip.y));
    let _ = match head {
        LinkHead::None => Ok(()),
        LinkHead::Arrow => {
            let ((ax, ay), (bx, by)) = (at(10.0, 5.0), at(10.0, -5.0));
            write!(svg.out, r#"<path d="M{tx} {ty}L{ax} {ay}L{bx} {by}Z" fill="{color}"/>"#)
        }
        LinkHead::Open => {
            let ((ax, ay), (bx, by)) = (at(9.0, 5.5), at(9.0, -5.5));
            write!(svg.out, r#"<path d="M{ax} {ay}L{tx} {ty}L{bx} {by}"{stroke}/>"#)
        }
        LinkHead::Dot => {
            let (cx, cy) = at(4.0, 0.0);
            write!(
                svg.out,
                r#"<circle cx="{cx}" cy="{cy}" r="{}" fill="{color}"/>"#,
                n(4.0 * k)
            )
        }
        LinkHead::Bar => {
            let ((ax, ay), (bx, by)) = (at(0.0, 6.0), at(0.0, -6.0));
            write!(svg.out, r#"<path d="M{ax} {ay}L{bx} {by}"{stroke}/>"#)
        }
    };
}

fn draw_ink(svg: &mut Svg, stroke: &InkStroke) {
    let color = ink_color(stroke.color);
    if stroke.kind == InkKind::Text {
        let [x, y] = [
            stroke.points.first().copied().unwrap_or_default(),
            stroke.points.get(1).copied().unwrap_or_default(),
        ];
        let size = LABEL_FONT * stroke.size;
        let _ = write!(
            svg.out,
            r#"<text font-family="{FONT}" font-size="{}" font-weight="600" fill="{color}" x="{}" y="{}">{}</text>"#,
            n(size),
            n(x),
            n(y + (LABEL_LINE * stroke.size + size) / 2.0 - size * 0.12),
            esc(stroke.text.as_deref().unwrap_or_default())
        );
        return;
    }
    let width = svg.line(PEN_WIDTH * stroke.size);
    let d = path_string(&stroke_path(stroke));
    let _ = write!(
        svg.out,
        r#"<path d="{d}" fill="none" stroke="{color}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
        n(width)
    );
}

/// Draws the SVG into a PNG, its `pic:` pictures from `files`.
fn render(svg: &str, w: u32, h: u32, files: HashMap<String, Arc<Vec<u8>>>) -> Result<Vec<u8>, String> {
    let resolve = move |href: &str, _: &usvg::Options<'_>| {
        let bytes = files.get(href.strip_prefix("pic:")?)?.clone();
        match picture_kind(&bytes)? {
            "png" => Some(usvg::ImageKind::PNG(bytes)),
            "jpg" => Some(usvg::ImageKind::JPEG(bytes)),
            "gif" => Some(usvg::ImageKind::GIF(bytes)),
            "webp" => Some(usvg::ImageKind::WEBP(bytes)),
            _ => None,
        }
    };
    let options = usvg::Options {
        fontdb: fonts(),
        font_family: "Helvetica".into(),
        image_href_resolver: usvg::ImageHrefResolver {
            // Nothing but the board's own pictures: never a file the SVG names.
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(resolve),
        },
        ..usvg::Options::default()
    };
    let tree = usvg::Tree::from_str(svg, &options).map_err(|err| format!("The board couldn’t be drawn: {err}"))?;
    let mut pixmap = tiny_skia::Pixmap::new(w, h).ok_or("The board couldn’t be drawn at that size")?;
    resvg::render(&tree, tiny_skia::Transform::identity(), &mut pixmap.as_mut());
    pixmap
        .encode_png()
        .map_err(|err| format!("The board couldn’t be drawn: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_words_into_lines_that_fit() {
        assert_eq!(wrap("one two three", 100.0, 10.0, 1.0), ["one two", "three"]);
        assert_eq!(wrap("abcdefghijkl", 50.0, 10.0, 1.0), ["abcde", "fghij", "kl"]);
        assert_eq!(wrap("a\nb", 100.0, 10.0, 1.0), ["a", "b"]);
        assert_eq!(clamp_lines(vec!["a".into(), "b".into(), "c".into()], 2), ["a", "b…"]);
    }

    #[test]
    fn escapes_what_xml_would_read_as_markup() {
        assert_eq!(
            esc("<a href=\"x\">&'</a>\u{1}"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&apos;&lt;/a&gt; "
        );
    }

    fn svg() -> Svg {
        Svg {
            out: String::new(),
            scale: 1.0,
        }
    }

    fn shape(kind: ShapeKind, style: nodus_domain::ShapeStyle) -> BoardShape {
        BoardShape {
            id: "s".into(),
            kind,
            x: 0.0,
            y: 0.0,
            w: 150.0,
            h: 100.0,
            color: InkColor::Blue,
            text: "Orders".into(),
            image: None,
            by: None,
            created_at: 1.0,
            style,
            extra: Map::new(),
        }
    }

    #[test]
    fn draws_outlines_as_the_board_does_filled_and_edged_as_their_style_says() {
        // TOOL-115: a database is its outline, then its lid's front.
        let mut s = svg();
        draw_body(
            &mut s,
            &shape(ShapeKind::Cylinder, Default::default()),
            "#e1edfe",
            "#5f99ef",
        );
        assert_eq!(s.out.matches("<path").count(), 2);
        assert!(
            s.out.contains(r##"fill="#e1edfe" stroke="#5f99ef" stroke-width="2""##),
            "{}",
            s.out
        );
        assert!(!s.out.contains("stroke-dasharray"));
        assert!(s.out.contains(r#"font-size="15" font-weight="600""#));
        // A box's corners are the board's, rounded, in its outline.
        let mut s = svg();
        draw_body(
            &mut s,
            &shape(ShapeKind::Rect, Default::default()),
            "#e1edfe",
            "#5f99ef",
        );
        assert!(
            s.out.starts_with(r#"<path d="M6 0L144 0"#) && !s.out.contains("<rect"),
            "{}",
            s.out
        );
        // Unfilled and dashed, its words large and not bold.
        let style = nodus_domain::ShapeStyle {
            fill: Some(ShapeFill::None),
            edge: Some(ShapeEdge::Dashed),
            text_size: Some(TextSize::Large),
            bold: Some(false),
        };
        let mut s = svg();
        draw_body(&mut s, &shape(ShapeKind::Hexagon, style), "#e1edfe", "#5f99ef");
        assert!(s.out.contains(r##"fill="none" stroke="#5f99ef""##), "{}", s.out);
        assert!(s.out.contains(r#"stroke-dasharray="6 5""#));
        assert!(s.out.contains(r#"font-size="20" font-weight="400""#));
        // No edge: no stroke at all, and no lid front.
        let style = nodus_domain::ShapeStyle {
            edge: Some(ShapeEdge::None),
            ..Default::default()
        };
        let mut s = svg();
        draw_body(&mut s, &shape(ShapeKind::Cylinder, style), "#e1edfe", "#5f99ef");
        assert_eq!(s.out.matches("<path").count(), 1);
        assert!(!s.out.contains("stroke="));
        // Words on their own keep their own sizes.
        let style = nodus_domain::ShapeStyle {
            text_size: Some(TextSize::Small),
            ..Default::default()
        };
        let mut s = svg();
        draw_shape(&mut s, &shape(ShapeKind::Text, style), &|_| None, &mut HashMap::new());
        assert!(s.out.contains(r#"font-size="14" font-weight="600""#), "{}", s.out);
    }

    #[test]
    fn draws_each_kind_of_head_at_the_tip() {
        let line = [Point { x: 0.0, y: 0.0 }, Point { x: 100.0, y: 0.0 }];
        let head = |kind| {
            let mut s = svg();
            draw_head(&mut s, &line, kind, "#000", 1.75, 1.0);
            s.out
        };
        let stroke =
            r##"fill="none" stroke="#000" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round""##;
        assert_eq!(head(LinkHead::None), "");
        assert_eq!(head(LinkHead::Arrow), r##"<path d="M100 0L90 5L90 -5Z" fill="#000"/>"##);
        assert_eq!(
            head(LinkHead::Open),
            format!(r#"<path d="M91 5.5L100 0L91 -5.5" {stroke}/>"#)
        );
        assert_eq!(head(LinkHead::Dot), r##"<circle cx="96" cy="0" r="4" fill="#000"/>"##);
        assert_eq!(head(LinkHead::Bar), format!(r#"<path d="M100 6L100 -6" {stroke}/>"#));
    }

    #[test]
    fn draws_a_link_dashed_with_its_heads_and_every_label_in_its_place() {
        let link = BoardLink {
            id: "l".into(),
            from: nodus_domain::LinkEnd::on("a"),
            to: nodus_domain::LinkEnd::on("b"),
            color: InkColor::Graphite,
            label: String::new(),
            by: None,
            transfer: None,
            created_at: 1.0,
            style: nodus_domain::LinkStyle {
                start_head: Some(LinkHead::Dot),
                dashed: true,
                ..Default::default()
            },
            extra: Map::new(),
        }
        .with_labels(vec![
            nodus_domain::LinkLabel {
                text: "one".into(),
                at: 0.25,
            },
            nodus_domain::LinkLabel {
                text: "two".into(),
                at: 0.75,
            },
        ]);
        let line = [Point { x: 0.0, y: 0.0 }, Point { x: 100.0, y: 0.0 }];
        let mut s = svg();
        let tag = draw_link(&mut s, &link, &line);
        // The line stops under the arrowhead, not under the dot.
        assert!(s.out.starts_with(r#"<path d="M0 0L92 0""#), "{}", s.out);
        assert!(s.out.contains(r#"stroke-dasharray="5.25 4.38""#));
        assert!(s.out.contains(r#"<path d="M100 0L90 5L90 -5Z""#));
        assert!(s.out.contains(r#"<circle cx="4" cy="0" r="4""#));
        // A chip each, the tag under the first.
        assert_eq!(s.out.matches("<rect").count(), 2);
        assert!(s.out.contains(">one<") && s.out.contains(">two<"));
        assert_eq!(tag, (25.0, 13.0 * 1.7 / 2.0));
    }

    #[test]
    fn finds_where_a_line_leaves_a_box() {
        let r = Rect {
            x: 0.0,
            y: 0.0,
            w: 100.0,
            h: 50.0,
        };
        assert_eq!(edge_toward(r, (300.0, 25.0)), (100.0, 25.0));
        assert_eq!(edge_toward(r, (50.0, -100.0)), (50.0, 0.0));
    }
}
