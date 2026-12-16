//! A project's board: its session cards, sections, sticky notes, ink, shapes and links.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::project::{FolderColor, Project};
use crate::session::{SessionCard, SessionEffort, SessionKind, SessionModel};
use crate::view::BoardView;

/// A rectangle in board coordinates. Like [`Viewport`], a closed shape with
/// nothing more it could hold, so unlike the board's records it keeps no
/// fields it doesn't know.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Where the board is scrolled to, and how far it's zoomed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

/// Board-level state the app owns for a session card.
///
/// Fields are in the order the TypeScript first writes them, so state.json
/// keeps its shape.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardNode {
    pub session_id: String,
    /// Absent on cards saved before terminals existed; those are Claude sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<SessionKind>,
    pub x: f64,
    pub y: f64,
    pub archived: bool,
    /// User-provided title; overrides the transcript title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Session ids whose context was merged to create this one (drawn as edges).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parents: Option<Vec<String>>,
    /// True when the session was started from Nodus (vs. imported).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_by_app: Option<bool>,
    /// The action this session is a run of. Runs aren't drawn on the board, and
    /// go when their turn ends; one the user takes over joins the board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_of: Option<String>,
    /// The card is expanded in place, showing its terminal on the board. Active cards only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    /// The view this session is the brain of: it builds the view and keeps it up
    /// to date. A brain isn't drawn on the board; its view shows what it's doing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_of: Option<String>,
    /// Runs in auto mode, as sessions started on the board do, and resumes in it too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_mode: Option<bool>,
    /// The view whose page started this session, drawn as a dashed line from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_view: Option<String>,
    pub created_at: f64,
    /// Size of the expanded card, once it has been resized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    /// When the card was last archived; puts it on top of the archive stack.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<f64>,
    /// Section the card is grouped under. Archived cards never belong to one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_id: Option<String>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardNode {
    /// The model it was started on, and resumes on too: a [`SessionModel`]
    /// alias in `model`. None is Claude
    /// Code's own default. It's kept with the fields this version doesn't
    /// know, so a `model` of another shape, from a newer version, is kept as
    /// it was rather than making state.json unreadable.
    pub fn model(&self) -> Option<&str> {
        self.extra.get("model").and_then(Value::as_str)
    }

    pub fn set_model(&mut self, model: Option<SessionModel>) {
        match model {
            Some(model) => {
                self.extra.insert("model".into(), Value::from(model.as_str()));
            }
            None => {
                self.extra.remove("model");
            }
        }
    }

    /// The effort level it was started on, or switched to, and resumes on:
    /// a [`SessionEffort`] in `effort`, kept as [`Self::model`] is. None is
    /// Claude Code's default for the model.
    pub fn effort(&self) -> Option<&str> {
        self.extra.get("effort").and_then(Value::as_str)
    }

    pub fn set_effort(&mut self, effort: Option<SessionEffort>) {
        match effort {
            Some(effort) => {
                self.extra.insert("effort".into(), Value::from(effort.as_str()));
            }
            None => {
                self.extra.remove("effort");
            }
        }
    }

    /// The session whose conversation it was forked from (SESS-222), in
    /// `forkedFrom`; it's also its one parent, for the line between them.
    pub fn forked_from(&self) -> Option<&str> {
        self.extra.get("forkedFrom").and_then(Value::as_str)
    }

    pub fn set_forked_from(&mut self, session_id: Option<&str>) {
        match session_id {
            Some(id) => {
                self.extra.insert("forkedFrom".into(), Value::from(id));
            }
            None => {
                self.extra.remove("forkedFrom");
            }
        }
    }
}

/// A frame on the board (spec 17): a named, tinted box. Whatever lies in it
/// moves with it; it keeps its size as they move. x/y is its top-left corner.
///
/// Stored as a section, its name before frames: a section saved before then
/// has no size, and is drawn around the cards that name it in `sectionId`
/// (BOARD-081) until the board gives it the size it has there (FRAME-003).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSection {
    pub id: String,
    /// Empty until the user names it.
    pub name: String,
    pub color: FolderColor,
    pub x: f64,
    pub y: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Things on the board glued together (spec 17): they're selected, and
/// move, as one. Unlike a frame it isn't drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardGroup {
    pub id: String,
    /// What's in it: cards by session id, and notes, views and shapes by id.
    pub members: Vec<String>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A sticky note on the board: a reminder or scratch text, with no session behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardNote {
    pub id: String,
    pub text: String,
    pub color: FolderColor,
    pub x: f64,
    pub y: f64,
    /// Size of the note, once it has been resized.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    /// The session started from the note. It's drawn as a sticker on that
    /// session's card, rather than on the board, until the card leaves.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The session that wrote the note with its board tools, when Claude wrote it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// That session's project, when it wrote from another project's board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_project: Option<String>,
    /// That session's title as it wrote, since its card isn't on this board.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from_title: Option<String>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

string_enum! {
    /// Ink colours. Graphite is dark ink on the light board and light ink on
    /// the dark one. `ALL` is the TypeScript's INK_COLORS.
    pub enum InkColor {
        Graphite = "graphite",
        Red = "red",
        Orange = "orange",
        Green = "green",
        Blue = "blue",
        Purple = "purple",
    }
}

string_enum! {
    /// What an ink mark is. `ALL` is the TypeScript's INK_KINDS, and the
    /// rectangle added since (INKUI-027).
    pub enum InkKind {
        Pen = "pen",
        Arrow = "arrow",
        Text = "text",
        Rect = "rect",
    }
}

/// A mark drawn on the board with the ink tools, in board coordinates: a pen
/// stroke's path, an arrow's tail and head, a rectangle's two opposite
/// corners, or the top-left corner of a label.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InkStroke {
    pub id: String,
    pub kind: InkKind,
    pub color: InkColor,
    /// Flat x, y pairs.
    pub points: Vec<f64>,
    /// How thick it's drawn, as a multiple of the default: ink keeps the size it had on screen when drawn.
    pub size: f64,
    /// A label's words.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The key an ink stroke keeps the session that drew it under, among the
/// fields older versions don't know (TOOL-113).
pub const INK_BY: &str = "by";

impl InkStroke {
    /// The session that drew it with its board tools, if one did.
    pub fn by(&self) -> Option<&str> {
        self.extra
            .get(INK_BY)
            .and_then(Value::as_str)
            .filter(|by| !by.is_empty())
    }
}

string_enum! {
    /// What a shape on the board is: a box, an ellipse, a diamond, a
    /// database, an input/output or a hexagon with words in it, words on
    /// their own, or a picture. Emoji stickers (`"sticker"`, from 1.0.9) were
    /// taken out; a board's are kept unread (SHAPE-030), as an older
    /// version keeps a kind it doesn't know.
    pub enum ShapeKind {
        Rect = "rect",
        Ellipse = "ellipse",
        Diamond = "diamond",
        Cylinder = "cylinder",
        Parallelogram = "parallelogram",
        Hexagon = "hexagon",
        Text = "text",
        Image = "image",
    }
}

impl ShapeKind {
    /// The kinds that hold words the user writes in them.
    pub fn has_text(self) -> bool {
        !matches!(self, Self::Image)
    }

    /// The kinds drawn as an outlined body with words in it, which the
    /// shape menus offer, in their order there.
    pub const BODIES: &'static [Self] = &[
        Self::Rect,
        Self::Ellipse,
        Self::Diamond,
        Self::Cylinder,
        Self::Parallelogram,
        Self::Hexagon,
    ];

    /// Whether it's drawn as an outlined body with words in it.
    pub fn is_body(self) -> bool {
        Self::BODIES.contains(&self)
    }
}

string_enum! {
    /// A shape's fill: its colour's soft tint, or none.
    pub enum ShapeFill {
        Soft = "soft",
        None = "none",
    }
}

string_enum! {
    /// A shape's edge.
    pub enum ShapeEdge {
        Solid = "solid",
        Dashed = "dashed",
        None = "none",
    }
}

string_enum! {
    /// How big a shape's words are.
    pub enum TextSize {
        Small = "s",
        Medium = "m",
        Large = "l",
    }
}

/// How a shape looks beyond its colour, added after 1.0.37. Each is left
/// out of `state.json` while it's the usual one, and a value this version
/// can't read is taken as the usual one.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeStyle {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub fill: Option<ShapeFill>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub edge: Option<ShapeEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub text_size: Option<TextSize>,
    /// Semibold words unless it's `false`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub bold: Option<bool>,
}

impl ShapeStyle {
    pub fn fill(&self) -> ShapeFill {
        self.fill.unwrap_or(ShapeFill::Soft)
    }

    pub fn edge(&self) -> ShapeEdge {
        self.edge.unwrap_or(ShapeEdge::Solid)
    }

    pub fn text_size(&self) -> TextSize {
        self.text_size.unwrap_or(TextSize::Medium)
    }

    pub fn bold(&self) -> bool {
        self.bold.unwrap_or(true)
    }

    /// The same, with the usual values left out, as `state.json` keeps it.
    pub fn normalized(self) -> Self {
        Self {
            fill: self.fill.filter(|f| *f != ShapeFill::Soft),
            edge: self.edge.filter(|e| *e != ShapeEdge::Solid),
            text_size: self.text_size.filter(|s| *s != TextSize::Medium),
            bold: self.bold.filter(|b| !b),
        }
    }
}

/// A value this version can read, or none: an older or newer version's
/// value doesn't make the record holding it unreadable.
fn lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// A shape on the board, drawn by the user with the dock's tools or by a
/// session with its board tools. Like a note it moves, resizes and can be
/// linked; unlike ink it's a thing on the board, not a mark over it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardShape {
    pub id: String,
    pub kind: ShapeKind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub color: InkColor,
    /// The words in it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// A picture's file, by name, in the app's board images folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The session that drew it with its board tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub created_at: f64,
    /// Its fill, edge and words, beyond its colour.
    #[serde(flatten)]
    pub style: ShapeStyle,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardShape {
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: self.w,
            h: self.h,
        }
    }
}

/// A button's place on its project's board (BTN-001): where it sits, the
/// room its pill takes and, for a scheduled one, how its schedule has gone
/// (spec 20). Its id is the action's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardTile {
    pub id: String,
    pub x: f64,
    pub y: f64,
    /// BTN-006: its pill's reckoned size ([`pill_size`]), kept as its name
    /// and last run change, so the core keeps clear of it without the
    /// action. Added after 1.0.67: 0 until its board brings it in line.
    #[serde(default)]
    pub w: f64,
    #[serde(default)]
    pub h: f64,
    /// SCHED-020: the schedule is handled up to here (ms): the last time it
    /// ran for, or when the schedule was set or resumed. Only a scheduled
    /// action's place has it (BTN-001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handled: Option<f64>,
    /// The last run it started, by its schedule or its button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<TileRun>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardTile {
    /// SCHED-030: the tile card phones draw in a button's place (BTN-061);
    /// the Mac's board draws its pill (BTN-010) in [`BoardTile::rect`].
    pub const W: f64 = 288.0;
    pub const H: f64 = 136.0;

    /// BTN-006: the room its pill takes; the smallest pill's while it
    /// hasn't been sized.
    pub fn rect(&self) -> Rect {
        let or = |v: f64, smallest: f64| if v > 0.0 { v } else { smallest };
        Rect {
            x: self.x,
            y: self.y,
            w: or(self.w, PILL_MIN_W),
            h: or(self.h, PILL_H),
        }
    }

    /// BTN-006: sizes it as the pill of a button named `name`, with its last
    /// run. Whether that changed it.
    pub fn fit(&mut self, name: &str) -> bool {
        let size = pill_size(name, self.last.as_ref());
        let changed = size != (self.w, self.h);
        (self.w, self.h) = size;
        changed
    }
}

/// BTN-006: a pill's height, and its height with the last-run line under it.
pub const PILL_H: f64 = 32.0;
pub const PILL_LAST_H: f64 = 52.0;
/// BTN-006: the narrowest and widest pill, and the widest with its last-run
/// line.
pub const PILL_MIN_W: f64 = 96.0;
pub const PILL_MAX_W: f64 = 240.0;
pub const PILL_LAST_MAX_W: f64 = 280.0;

/// BTN-006: a pill's size, `(w, h)`, reckoned without measuring text: 7.5
/// units a character of the name plus BTN-010's fixed parts (paddings of 10
/// and 12, the 16-unit icon and the 6 after it), 96 to 240 wide and 32
/// tall. Once a run has ended there's a last-run line (BTN-013): it's 52
/// tall and at least as wide as the line, which starts level with the name,
/// up to 280.
pub fn pill_size(name: &str, last: Option<&TileRun>) -> (f64, f64) {
    /// Where the name starts, in from the pill's left.
    const NAME_X: f64 = 10.0 + 16.0 + 6.0;
    let chars = |s: &str| s.chars().count() as f64;
    let w = (chars(name) * 7.5 + NAME_X + 12.0).clamp(PILL_MIN_W, PILL_MAX_W);
    let Some(last) = last.filter(|l| l.done_at.is_some()) else {
        return (w, PILL_H);
    };
    // In 11-unit text: the unread dot and its gap, the words (`Finished`
    // with none), and ` · ` and when it ran at its longest.
    let words = last.message.as_deref().map_or(8.0, chars);
    let when = chars(" · yesterday 23:59")
        + if last.late == Some(true) {
            chars(" · ran late")
        } else {
            0.0
        };
    let line = NAME_X + 10.0 + (words + when) * 6.5;
    (w.max(line.min(PILL_LAST_MAX_W)), PILL_LAST_H)
}

string_enum! {
    /// Where a goal stands (GOAL-001).
    pub enum GoalStatus {
        Active = "active",
        Paused = "paused",
        Done = "done",
        Failed = "failed",
    }
}

/// A goal on the board (spec 21): one session pursued over days or weeks,
/// woken for a check-in every so often, that remembers what it tried. Its
/// tile shows how far along it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardGoal {
    pub id: String,
    /// A few words for it; Claude names it at the first check-in.
    pub title: String,
    /// What the user wants, as they said it.
    pub mission: String,
    /// The one session that pursues it.
    pub session_id: String,
    pub x: f64,
    pub y: f64,
    pub status: GoalStatus,
    /// The number it moves, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<GoalMetric>,
    /// How far along Claude says it is, 0…100, for a goal without a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
    /// The steps to it, for a goal without a number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<GoalStep>,
    /// What it's doing now, in a few words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub phase: String,
    /// When it checks in next (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_at: Option<f64>,
    /// The fewest minutes between check-ins.
    pub every: f64,
    #[serde(default)]
    pub check_ins: u32,
    /// It pauses after this many check-ins, so it can't run on forever.
    pub max_check_ins: u32,
    /// When it last checked in (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_at: Option<f64>,
    /// The number at each check-in it was measured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<GoalPoint>,
    /// What it learned and did, a line a time, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub journal: Vec<GoalEntry>,
    /// Why it was paused, reached or given up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub created_at: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// The number a goal moves: signup conversion from 3.1% to 4%.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GoalMetric {
    pub name: String,
    /// `%`, `ms`, `users`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<f64>,
    /// Where it stands now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalStep {
    pub text: String,
    #[serde(default)]
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalPoint {
    pub at: f64,
    pub value: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GoalEntry {
    pub at: f64,
    pub text: String,
}

impl BoardGoal {
    /// GOAL-030: goal tiles are all one size.
    pub const W: f64 = 320.0;
    pub const H: f64 = 212.0;

    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: Self::W,
            h: Self::H,
        }
    }

    /// GOAL-002: how far along it is, 0…100: from the number's start to its
    /// target, else what Claude says, else the share of steps done.
    pub fn percent(&self) -> Option<f64> {
        let clamp = |p: f64| p.clamp(0.0, 100.0);
        if let Some(GoalMetric {
            start: Some(start),
            target: Some(target),
            value: Some(value),
            ..
        }) = &self.metric
            && (target - start).abs() > f64::EPSILON
        {
            return Some(clamp((value - start) / (target - start) * 100.0));
        }
        if let Some(p) = self.progress.filter(|p| p.is_finite()) {
            return Some(clamp(p));
        }
        if !self.steps.is_empty() {
            let done = self.steps.iter().filter(|s| s.done).count() as f64;
            return Some(clamp(done / self.steps.len() as f64 * 100.0));
        }
        None
    }
}

/// A scheduled action's run, as its tile remembers it (SCHED-023).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TileRun {
    pub session_id: String,
    /// When it started (ms).
    pub at: f64,
    /// The time it was due for; absent for a press of its button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<f64>,
    /// Only `true`: it started well after its time, as Nodus was closed then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late: Option<bool>,
    /// When its turn ended (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<f64>,
    /// What Claude said last, the one-line summary its prompt asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Only `true` once the user has looked at the result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<bool>,
}

/// One end of a link: held by something on the board (a card's session id,
/// or a note, view or shape id), or loose at a point.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkEnd {
    /// What it's attached to; none for a loose end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// A loose end's point, in board coordinates. An attached end keeps
    /// where it last was.
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl LinkEnd {
    pub fn on(node: impl Into<String>) -> Self {
        Self {
            node: Some(node.into()),
            ..Self::default()
        }
    }

    pub fn at(x: f64, y: f64) -> Self {
        Self { node: None, x, y }
    }
}

string_enum! {
    /// How a link runs: curved (as lineage edges are), in straight runs at
    /// right angles, or straight from end to end.
    pub enum LinkRoute {
        Curved = "curved",
        Elbow = "elbow",
        Straight = "straight",
    }
}

string_enum! {
    /// What's drawn at an end of a link.
    pub enum LinkHead {
        None = "none",
        Arrow = "arrow",
        Open = "open",
        Dot = "dot",
        Bar = "bar",
    }
}

/// Words on a link, `at` (0…1) of the way along it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkLabel {
    pub text: String,
    pub at: f64,
}

/// How a link looks beyond its colour and first label, added after 1.0.37.
/// Each is left out of `state.json` while it's the usual one; older
/// versions keep them, unread, and go on drawing the link as they did.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStyle {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub route: Option<LinkRoute>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub start_head: Option<LinkHead>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub end_head: Option<LinkHead>,
    #[serde(
        default,
        skip_serializing_if = "std::ops::Not::not",
        deserialize_with = "lenient_bool"
    )]
    pub dashed: bool,
    /// Where the first label (`label`) sits; halfway when it's left out.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "lenient")]
    pub label_at: Option<f64>,
    /// The labels after the first.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub more_labels: Vec<LinkLabel>,
}

fn lenient_bool<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(lenient::<D, bool>(deserializer)?.unwrap_or(false))
}

/// An arrow on the board from one thing to another. Its ends follow what
/// they're attached to as it moves; it's drawn while both ends are on the
/// board (an archived card's links wait for it to come back).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardLink {
    pub id: String,
    pub from: LinkEnd,
    /// The end with the arrowhead, unless its style says otherwise.
    pub to: LinkEnd,
    pub color: InkColor,
    /// Its first label's words. 1.0.37 and before drew it at the middle;
    /// `style.label_at` says where, and `style.more_labels` holds the rest.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// The session that drew it with its board tools.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What it does with a ticket finished on the rail it starts from:
    /// only a link from a rail to another rail has one (RAIL-004).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer: Option<crate::rail::Transfer>,
    pub created_at: f64,
    /// How it runs, its ends, its line and its other labels.
    #[serde(flatten)]
    pub style: LinkStyle,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl BoardLink {
    /// Whether either end is held by `node`.
    pub fn touches(&self, node: &str) -> bool {
        self.from.node.as_deref() == Some(node) || self.to.node.as_deref() == Some(node)
    }

    pub fn route(&self) -> LinkRoute {
        self.style.route.unwrap_or(LinkRoute::Curved)
    }

    pub fn start_head(&self) -> LinkHead {
        self.style.start_head.unwrap_or(LinkHead::None)
    }

    pub fn end_head(&self) -> LinkHead {
        self.style.end_head.unwrap_or(LinkHead::Arrow)
    }

    /// Its labels, the first one first, each with words.
    pub fn labels(&self) -> Vec<LinkLabel> {
        let first = (!self.label.is_empty()).then(|| LinkLabel {
            text: self.label.clone(),
            at: self.style.label_at.unwrap_or(0.5),
        });
        first
            .into_iter()
            .chain(self.style.more_labels.iter().filter(|l| !l.text.is_empty()).cloned())
            .collect()
    }

    /// The same link with these labels: the first in `label`, where an
    /// older version shows it, the rest after it.
    pub fn with_labels(mut self, labels: Vec<LinkLabel>) -> Self {
        let mut labels = labels.into_iter().filter(|l| !l.text.is_empty());
        match labels.next() {
            Some(first) => {
                self.label = first.text;
                self.style.label_at = (first.at != 0.5).then_some(first.at);
            }
            None => {
                self.label = String::new();
                self.style.label_at = None;
            }
        }
        self.style.more_labels = labels.collect();
        self
    }
}

/// A message one session on the board sent another with Claude Code's
/// SendMessage, read from their transcripts (BOARD-184).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardTalk {
    /// Claude Code's `msg_id`, the same at both ends.
    pub id: String,
    /// The session that sent it.
    pub from: String,
    /// The session it went to.
    pub to: String,
    /// When it was sent, or taken in when the sender's side isn't known (ms).
    pub at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardSnapshot {
    pub project: Project,
    pub cards: Vec<SessionCard>,
    pub archive: Rect,
    pub sections: Vec<BoardSection>,
    pub notes: Vec<BoardNote>,
    pub views: Vec<BoardView>,
    /// Ink drawn on the board, oldest first.
    pub ink: Vec<InkStroke>,
    /// Shapes, oldest first (drawn in this order). One this version can't
    /// read, from a server on another version, is left out (SHAPE-030).
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub shapes: Vec<BoardShape>,
    /// Links, oldest first; one this version can't read is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub links: Vec<BoardLink>,
    /// Groups, oldest first (spec 17).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<BoardGroup>,
    /// Messages between the board's sessions, oldest first (BOARD-184).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub talks: Vec<BoardTalk>,
    /// Buttons' places, oldest first (BTN-001; spec 20's tiles).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiles: Vec<BoardTile>,
    /// Goals, oldest first (spec 21).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<BoardGoal>,
    /// The board's coordinator (spec 22).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinator: Option<crate::coordinator::BoardCoordinator>,
    /// Rails, oldest first (spec 23).
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub rails: Vec<crate::rail::BoardRail>,
    /// Tickets, oldest first (spec 23).
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub tickets: Vec<crate::rail::BoardTicket>,
    /// Doc cards, oldest first (spec 24, DOC-003).
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub docs: Vec<crate::doc::BoardDoc>,
    /// Consultants' cards, oldest first (CONS-050), with what their brains
    /// say. A server's board has none (CONS-017).
    #[serde(default, skip_serializing_if = "Vec::is_empty", deserialize_with = "readable")]
    pub consultants: Vec<crate::consultant::ConsultantCard>,
    /// The consultations going on now on the board (CONS-060).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consults: Vec<crate::consultant::BoardConsult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
    /// A server board's last snapshot, given while the server can't be
    /// reached: show it read-only, under `Reconnecting…` (SRV-028).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub offline: bool,
}

/// The items of a list this version can read, the rest left out, so one
/// shape from another version doesn't make a whole board unreadable.
fn readable<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let items = Vec::<Value>::deserialize(deserializer)?;
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value(item).ok())
        .collect())
}

/// The changes `board.saveNodes` makes to a card.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePatch {
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `Some(None)`, sent as `sectionId: null`, takes the card out of its section.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::nullable")]
    pub section_id: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub h: Option<f64>,
    /// The model it resumes on, a [`SessionModel`] alias (MODEL-010);
    /// `Some(None)`, sent as `model: null`, is Claude Code's default.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::nullable")]
    pub model: Option<Option<String>>,
    /// Its effort, a [`SessionEffort`] level, as `model` is.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "crate::nullable")]
    pub effort: Option<Option<String>>,
}
