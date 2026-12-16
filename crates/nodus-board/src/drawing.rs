//! The board's undo history (⌘Z, ⇧⌘Z; BOARD-159, BOARD-191…BOARD-195):
//! every change the user makes to the board is a step, whatever it changed.
//! Ink goes back as whole lists of strokes, as 0.9.4's did (INKUI-021); on
//! a server board, where others draw at the same time, a step's ink goes
//! back only as far as that step changed it (SRV-184): see
//! [`Step::ink_change`] and [`rebase_ink`]. Everything else goes back thing
//! by thing, each kept as it was before the change and after it
//! ([`Change`]), and put onto the board as it is when the step is taken
//! back or done again ([`Change::onto`]): only what the step changed on
//! each thing goes back, so what a session, or someone else on a server
//! board, changed in the meantime is left alone (BOARD-193). What a
//! session's board tools change in one turn is one step too (BOARD-196,
//! BOARD-197): [`BoardHistory::commit_turn`]. Making and deleting a button
//! change the project's actions, not only the board, so they're steps of
//! their own ([`Button`], BTN-026).

use std::collections::HashMap;

use nodus_domain::{
    BoardDoc, BoardGoal, BoardGroup, BoardLink, BoardNode, BoardNote, BoardRail, BoardSection, BoardShape,
    BoardSnapshot, BoardTicket, BoardTile, BoardView, ConsultantCard, InkStroke, ProjectAction, Rect,
};
use nodus_store::BoardState;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ink_draw::HISTORY;

/// Something on the board a step can change, known by its id.
pub trait Thing: Clone + PartialEq + Serialize + DeserializeOwned {
    fn key(&self) -> &str;
}

macro_rules! things {
    ($($t:ty => $id:ident),* $(,)?) => {
        $(impl Thing for $t {
            fn key(&self) -> &str {
                &self.$id
            }
        })*
    };
}

things!(
    BoardShape => id,
    BoardLink => id,
    BoardNote => id,
    BoardNode => session_id,
    BoardView => id,
    BoardDoc => id,
    BoardSection => id,
    BoardGroup => id,
    BoardTicket => id,
    BoardTile => id,
    BoardGoal => id,
    BoardRail => id,
    ConsultantCard => id,
);

/// A button as a step keeps it (BTN-026): its action and its place, which
/// come and go together. Moving one is its place's edit (`Change::tiles`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Button {
    pub action: ProjectAction,
    pub tile: BoardTile,
}

impl Thing for Button {
    fn key(&self) -> &str {
        &self.action.id
    }
}

impl Button {
    /// The button `id` on a board, with its place; none when it has no
    /// place yet.
    pub fn of(board: &BoardSnapshot, id: &str) -> Option<Self> {
        let action = board.project.actions.iter().flatten().find(|a| a.id == id)?;
        let tile = board.tiles.iter().find(|t| t.id == id)?;
        Some(Self {
            action: action.clone(),
            tile: tile.clone(),
        })
    }

    /// Every button on a board that has a place.
    pub fn all(board: &BoardSnapshot) -> Vec<Self> {
        board
            .project
            .actions
            .iter()
            .flatten()
            .filter_map(|a| Self::of(board, &a.id))
            .collect()
    }

    /// What `actions:save` is sent to bring it back: the action, with its
    /// place as it was (`tile`).
    pub fn raw(&self) -> Value {
        let mut raw = serde_json::to_value(&self.action).unwrap_or(Value::Null);
        if let (Some(o), Ok(tile)) = (raw.as_object_mut(), serde_json::to_value(&self.tile)) {
            o.insert("tile".into(), tile);
        }
        raw
    }
}

/// A thing as a change found it, and as it left it: none where it wasn't,
/// or went.
pub type Edit<T> = (Option<T>, Option<T>);

/// What a change did to the board, thing by thing (BOARD-191). A thing
/// changed twice in one change is kept once: as it was first, and as it
/// was left. A board tool's goes to the window as JSON, in
/// `ev:board-tool-change` (BOARD-196).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Change {
    pub shapes: Vec<Edit<BoardShape>>,
    pub links: Vec<Edit<BoardLink>>,
    pub notes: Vec<Edit<BoardNote>>,
    /// Cards, by their nodes: moved, resized, archived or restored,
    /// renamed, or put in or out of a frame. A card that came or went
    /// isn't kept: starting or removing a session isn't a step.
    pub cards: Vec<Edit<BoardNode>>,
    pub views: Vec<Edit<BoardView>>,
    pub docs: Vec<Edit<BoardDoc>>,
    pub frames: Vec<Edit<BoardSection>>,
    pub groups: Vec<Edit<BoardGroup>>,
    pub tickets: Vec<Edit<BoardTicket>>,
    pub tiles: Vec<Edit<BoardTile>>,
    pub goals: Vec<Edit<BoardGoal>>,
    pub rails: Vec<Edit<BoardRail>>,
    pub consultants: Vec<Edit<ConsultantCard>>,
    /// Buttons made or deleted (BTN-026), which no snapshot of the board
    /// shows: they're committed as they're made or deleted.
    pub buttons: Vec<Edit<Button>>,
    /// The archive frame, moved: where it was, and where it went.
    pub archive: Option<(Rect, Rect)>,
}

/// Keeps `before` → `after` among `edits`: joined to the edit the thing
/// has already, if any, and dropped once the thing is back as it was.
fn keep<T: Thing>(edits: &mut Vec<Edit<T>>, before: Option<T>, after: Option<T>) {
    let Some(key) = before.as_ref().or(after.as_ref()).map(|t| t.key().to_owned()) else {
        return;
    };
    match edits.iter().position(|edit| edit_key(edit) == Some(key.as_str())) {
        Some(i) => {
            edits[i].1 = after;
            if edits[i].0 == edits[i].1 {
                edits.remove(i);
            }
        }
        None if before != after => edits.push((before, after)),
        None => {}
    }
}

fn edit_key<T: Thing>(edit: &Edit<T>) -> Option<&str> {
    edit.0.as_ref().or(edit.1.as_ref()).map(Thing::key)
}

fn reverse<T: Clone>(edits: &[Edit<T>]) -> Vec<Edit<T>> {
    edits.iter().map(|(a, b)| (b.clone(), a.clone())).collect()
}

fn join<T: Thing>(edits: &mut Vec<Edit<T>>, later: Vec<Edit<T>>) {
    for (before, after) in later {
        keep(edits, before, after);
    }
}

/// `now` with what changed from `from` to `to` made on it, field by field,
/// and its other fields as they are (BOARD-193).
pub fn rebase<T: Thing>(now: &T, from: &T, to: &T) -> T {
    let (Ok(Value::Object(mut out)), Ok(Value::Object(was)), Ok(Value::Object(is))) = (
        serde_json::to_value(now),
        serde_json::to_value(from),
        serde_json::to_value(to),
    ) else {
        return to.clone();
    };
    for key in was.keys().chain(is.keys()) {
        if was.get(key) == is.get(key) {
            continue;
        }
        match is.get(key) {
            Some(value) => out.insert(key.clone(), value.clone()),
            None => out.remove(key),
        };
    }
    serde_json::from_value(Value::Object(out)).unwrap_or_else(|_| to.clone())
}

/// Each edit put onto the things as they are now: from the thing now (none
/// if it's gone) to it as the edit leaves it. A thing gone in the meantime
/// stays gone, unless the edit brings it back; edits that change nothing
/// now are dropped.
fn settle<'a, T: Thing + 'a>(edits: &[Edit<T>], now: impl IntoIterator<Item = &'a T>) -> Vec<Edit<T>> {
    let now: HashMap<&str, &T> = now.into_iter().map(|t| (t.key(), t)).collect();
    edits
        .iter()
        .filter_map(|edit| {
            let current = now.get(edit_key(edit)?).map(|t| (*t).clone());
            let next = match (edit, &current) {
                ((_, None), _) => None,
                ((None, Some(to)), _) => Some(to.clone()),
                ((Some(_), Some(_)), None) => return None,
                ((Some(from), Some(to)), Some(current)) => Some(rebase(current, from, to)),
            };
            (current != next).then_some((current, next))
        })
        .collect()
}

/// The things that differ between two lists, each kept when `kept` says
/// so for it before and after.
fn differ<'a, T: Thing + 'a>(
    before: impl IntoIterator<Item = &'a T>,
    after: impl IntoIterator<Item = &'a T>,
    kept: impl Fn(Option<&T>, Option<&T>) -> bool,
) -> Vec<Edit<T>> {
    let before: Vec<&T> = before.into_iter().collect();
    let after: Vec<&T> = after.into_iter().collect();
    let was: HashMap<&str, &T> = before.iter().map(|t| (t.key(), *t)).collect();
    let is: HashMap<&str, &T> = after.iter().map(|t| (t.key(), *t)).collect();
    let mut out = Vec::new();
    for b in &before {
        let a = is.get(b.key()).copied();
        if Some(*b) != a && kept(Some(b), a) {
            out.push((Some((*b).clone()), a.cloned()));
        }
    }
    for a in &after {
        if !was.contains_key(a.key()) && kept(None, Some(a)) {
            out.push((None, Some((*a).clone())));
        }
    }
    out
}

/// Every change to it kept.
fn always<T>(_: Option<&T>, _: Option<&T>) -> bool {
    true
}

/// Both there, and `f` of them differs.
fn changed<T, K: PartialEq>(before: Option<&T>, after: Option<&T>, f: impl Fn(&T) -> K) -> bool {
    matches!((before, after), (Some(b), Some(a)) if f(b) != f(a))
}

/// A card kept in a step: moved, resized, archived or restored, renamed,
/// or put in or out of a frame.
fn card_kept(before: Option<&BoardNode>, after: Option<&BoardNode>) -> bool {
    changed(before, after, |n: &BoardNode| {
        (n.x, n.y, n.w, n.h, n.archived, n.title.clone(), n.section_id.clone())
    })
}

/// A view kept in a step: moved, resized, renamed or taken off the board.
fn view_kept(before: Option<&BoardView>, after: Option<&BoardView>) -> bool {
    matches!((before, after), (Some(_), None))
        || changed(before, after, |v: &BoardView| (v.x, v.y, v.w, v.h, v.title.clone()))
}

/// A doc card kept in a step: moved, resized or taken off the board.
fn doc_kept(before: Option<&BoardDoc>, after: Option<&BoardDoc>) -> bool {
    matches!((before, after), (Some(_), None)) || changed(before, after, |d: &BoardDoc| (d.x, d.y, d.w, d.h))
}

/// A rail kept in a step: moved, resized or renamed.
fn rail_kept(before: Option<&BoardRail>, after: Option<&BoardRail>) -> bool {
    changed(before, after, |r: &BoardRail| (r.x, r.y, r.w, r.h, r.name.clone()))
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
            && self.links.is_empty()
            && self.notes.is_empty()
            && self.cards.is_empty()
            && self.views.is_empty()
            && self.docs.is_empty()
            && self.frames.is_empty()
            && self.groups.is_empty()
            && self.tickets.is_empty()
            && self.tiles.is_empty()
            && self.goals.is_empty()
            && self.rails.is_empty()
            && self.consultants.is_empty()
            && self.buttons.is_empty()
            && self.archive.is_none()
    }

    /// The same change the other way round.
    pub fn reversed(&self) -> Self {
        Self {
            shapes: reverse(&self.shapes),
            links: reverse(&self.links),
            notes: reverse(&self.notes),
            cards: reverse(&self.cards),
            views: reverse(&self.views),
            docs: reverse(&self.docs),
            frames: reverse(&self.frames),
            groups: reverse(&self.groups),
            tickets: reverse(&self.tickets),
            tiles: reverse(&self.tiles),
            goals: reverse(&self.goals),
            rails: reverse(&self.rails),
            consultants: reverse(&self.consultants),
            buttons: reverse(&self.buttons),
            archive: self.archive.map(|(a, b)| (b, a)),
        }
    }

    /// A later change made on top of this one: one change for both
    /// (BOARD-192).
    pub fn join(&mut self, later: Self) {
        join(&mut self.shapes, later.shapes);
        join(&mut self.links, later.links);
        join(&mut self.notes, later.notes);
        join(&mut self.cards, later.cards);
        join(&mut self.views, later.views);
        join(&mut self.docs, later.docs);
        join(&mut self.frames, later.frames);
        join(&mut self.groups, later.groups);
        join(&mut self.tickets, later.tickets);
        join(&mut self.tiles, later.tiles);
        join(&mut self.goals, later.goals);
        join(&mut self.rails, later.rails);
        join(&mut self.consultants, later.consultants);
        join(&mut self.buttons, later.buttons);
        self.archive = match (self.archive, later.archive) {
            (Some((from, _)), Some((_, to))) => Some((from, to)).filter(|(a, b)| a != b),
            (a, b) => a.or(b),
        };
    }

    /// Shapes added or changed.
    pub fn shape(&mut self, before: Option<BoardShape>, after: Option<BoardShape>) -> &mut Self {
        keep(&mut self.shapes, before, after);
        self
    }

    pub fn link(&mut self, before: Option<BoardLink>, after: Option<BoardLink>) -> &mut Self {
        keep(&mut self.links, before, after);
        self
    }

    pub fn note(&mut self, before: Option<BoardNote>, after: Option<BoardNote>) -> &mut Self {
        keep(&mut self.notes, before, after);
        self
    }

    /// BTN-026: a button made (`None` → it) or deleted (it → `None`).
    pub fn button(&mut self, before: Option<Button>, after: Option<Button>) -> &mut Self {
        keep(&mut self.buttons, before, after);
        self
    }

    /// BTN-026: the buttons `ids` deleted from `board`, and the groups they
    /// leave (GROUP-032), so taking it back brings them back into them.
    pub fn buttons_deleted(board: &BoardSnapshot, ids: &[String]) -> Self {
        let mut change = Self::default();
        for id in ids {
            change.button(Button::of(board, id), None);
        }
        let gone: Vec<&str> = change.buttons.iter().filter_map(edit_key).collect();
        for group in board
            .groups
            .iter()
            .filter(|g| g.members.iter().any(|m| gone.contains(&m.as_str())))
        {
            let members: Vec<String> = group
                .members
                .iter()
                .filter(|m| !gone.contains(&m.as_str()))
                .cloned()
                .collect();
            let left = (members.len() >= 2).then(|| BoardGroup {
                members,
                ..group.clone()
            });
            keep(&mut change.groups, Some(group.clone()), left);
        }
        change
    }

    /// What the user changed on the board from `before` to `after`, two
    /// snapshots of it taken around one of their gestures (BOARD-191). Ink
    /// is left out: the ink tools keep their own. Cards only moved,
    /// resized, archived or restored, renamed, or put in or out of a frame;
    /// views and docs moved, resized, renamed or taken off the board; loose
    /// tickets moved about the board; tiles, goals and consultants' cards
    /// moved, and rails moved, resized or renamed. What came onto the
    /// board in those, or went from it otherwise, isn't kept: a button
    /// made or deleted is its own step ([`Change::button`]).
    pub fn between(before: &BoardSnapshot, after: &BoardSnapshot) -> Self {
        Self {
            shapes: differ(&before.shapes, &after.shapes, always),
            links: differ(&before.links, &after.links, always),
            notes: differ(&before.notes, &after.notes, always),
            cards: differ(
                before.cards.iter().map(|c| &c.node),
                after.cards.iter().map(|c| &c.node),
                card_kept,
            ),
            views: differ(&before.views, &after.views, view_kept),
            docs: differ(&before.docs, &after.docs, doc_kept),
            frames: differ(&before.sections, &after.sections, always),
            groups: differ(&before.groups, &after.groups, always),
            tickets: differ(&before.tickets, &after.tickets, |b, a| {
                b.zip(a)
                    .is_some_and(|(b, a)| b.is_loose() && a.is_loose() && (b.x, b.y) != (a.x, a.y))
            }),
            tiles: differ(&before.tiles, &after.tiles, |b, a| {
                changed(b, a, |t: &BoardTile| (t.x, t.y))
            }),
            goals: differ(&before.goals, &after.goals, |b, a| {
                changed(b, a, |g: &BoardGoal| (g.x, g.y))
            }),
            rails: differ(&before.rails, &after.rails, rail_kept),
            consultants: differ(&before.consultants, &after.consultants, |b, a| {
                changed(b, a, |c: &ConsultantCard| (c.x, c.y))
            }),
            buttons: Vec::new(),
            archive: (before.archive != after.archive).then_some((before.archive, after.archive)),
        }
    }

    /// What a session's board tool changed on a stored board, from
    /// `before` to `after` (BOARD-196): shapes, links, notes, frames and
    /// groups, whatever happened to them; cards, views, docs and rails as
    /// [`Change::between`] keeps them.
    pub fn between_states(before: &BoardState, after: &BoardState) -> Self {
        Self {
            shapes: differ(before.shapes.values(), after.shapes.values(), always),
            links: differ(before.links.values(), after.links.values(), always),
            notes: differ(before.notes.values(), after.notes.values(), always),
            cards: differ(before.nodes.values(), after.nodes.values(), card_kept),
            views: differ(before.views.values(), after.views.values(), view_kept),
            docs: differ(before.docs.values(), after.docs.values(), doc_kept),
            frames: differ(before.sections.values(), after.sections.values(), always),
            groups: differ(before.groups.values(), after.groups.values(), always),
            rails: differ(before.rails.values(), after.rails.values(), rail_kept),
            ..Self::default()
        }
    }

    /// A rail's step (23 RAIL-186): what setting rails up changed on a
    /// stored board, from `before` to `after`: rails and links, whatever
    /// happened to them, and the frames that grew to hold rails. Cards
    /// aren't kept: a brain is the core's to start or archive, as
    /// `rails:change` does.
    pub fn rails_between(before: &BoardState, after: &BoardState) -> Self {
        Self {
            rails: differ(before.rails.values(), after.rails.values(), always),
            links: differ(before.links.values(), after.links.values(), always),
            frames: differ(before.sections.values(), after.sections.values(), always),
            ..Self::default()
        }
    }

    /// The ids of what the change leaves on the board: what a board tool's
    /// change lights up (BOARD-196).
    pub fn touched(&self) -> Vec<String> {
        fn left<T: Thing>(edits: &[Edit<T>], out: &mut Vec<String>) {
            out.extend(edits.iter().filter_map(|(_, a)| a.as_ref().map(|t| t.key().to_owned())));
        }
        let mut out = Vec::new();
        left(&self.shapes, &mut out);
        left(&self.links, &mut out);
        left(&self.notes, &mut out);
        left(&self.cards, &mut out);
        left(&self.views, &mut out);
        left(&self.docs, &mut out);
        left(&self.frames, &mut out);
        left(&self.rails, &mut out);
        out
    }

    /// This change put onto `board` as it is now (BOARD-193): for each
    /// thing, from how it is now to how the change leaves it, with only the
    /// fields the change changed changed. A thing it changed that has gone
    /// in the meantime stays gone; one it takes off goes however it is now;
    /// one it brings back comes back as it was.
    pub fn onto(&self, board: &BoardSnapshot) -> Self {
        Self {
            shapes: settle(&self.shapes, &board.shapes),
            links: settle(&self.links, &board.links),
            notes: settle(&self.notes, &board.notes),
            cards: settle(&self.cards, board.cards.iter().map(|c| &c.node)),
            views: settle(&self.views, &board.views),
            docs: settle(&self.docs, &board.docs),
            frames: settle(&self.frames, &board.sections),
            groups: settle(&self.groups, &board.groups),
            tickets: settle(&self.tickets, &board.tickets),
            tiles: settle(&self.tiles, &board.tiles),
            goals: settle(&self.goals, &board.goals),
            rails: settle(&self.rails, &board.rails),
            consultants: settle(&self.consultants, &board.consultants),
            buttons: settle(&self.buttons, &Button::all(board)),
            archive: self
                .archive
                .map(|(_, to)| (board.archive, to))
                .filter(|(now, to)| now != to),
        }
    }

    /// What the change leaves of the shapes and links: those to save, and
    /// the ids to take off the board.
    pub fn outcome(&self) -> Outcome {
        let mut out = Outcome::default();
        for (before, after) in &self.shapes {
            match (before, after) {
                (_, Some(s)) => out.save_shapes.push(s.clone()),
                (Some(s), None) => out.remove_shapes.push(s.id.clone()),
                (None, None) => {}
            }
        }
        for (before, after) in &self.links {
            match (before, after) {
                (_, Some(l)) => out.save_links.push(l.clone()),
                (Some(l), None) => out.remove_links.push(l.id.clone()),
                (None, None) => {}
            }
        }
        out
    }
}

/// What applying a [`Change`] does to the board's shapes and links.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub save_shapes: Vec<BoardShape>,
    pub remove_shapes: Vec<String>,
    pub save_links: Vec<BoardLink>,
    pub remove_links: Vec<String>,
}

/// One step back or forward: the ink to go to (when the step changed the
/// ink), and the things to change.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Step {
    pub ink: Option<Vec<InkStroke>>,
    /// On a server board, the ink the step goes from and to, as the step
    /// itself changed it: apply it to the ink as it is with [`rebase_ink`],
    /// so strokes others drew meanwhile stay (SRV-184).
    pub ink_change: Option<(Vec<InkStroke>, Vec<InkStroke>)>,
    pub change: Change,
    /// BOARD-197: the mark of the session's turn whose board tools made
    /// it, which the turn's later changes join.
    pub turn: Option<u64>,
}

impl Step {
    fn is_empty(&self) -> bool {
        self.ink.is_none() && self.change.is_empty()
    }

    /// A later step made on top of this one, as one: the ink as it was
    /// before the first, and to after the last.
    fn join(&mut self, later: Self) {
        if self.ink.is_none() {
            self.ink = later.ink;
        }
        self.ink_change = match (self.ink_change.take(), later.ink_change) {
            (Some((from, _)), Some((_, to))) => Some((from, to)),
            (a, b) => a.or(b),
        };
        self.change.join(later.change);
    }
}

/// The history, up to [`HISTORY`] steps back.
#[derive(Debug, Clone, Default)]
pub struct BoardHistory {
    past: Vec<Step>,
    future: Vec<Step>,
    /// How many batches are open (BOARD-195), and the step they're making.
    open: usize,
    batch: Option<Step>,
    /// The thing written in by the last step, whose next writes join it
    /// (BOARD-192), and the one written in by the open batch.
    writing: Option<String>,
    batch_writing: Option<String>,
    /// BOARD-197: each session's turn going on, by session id, as the
    /// mark of the step its changes make; and the last mark given.
    turns: HashMap<String, u64>,
    last_turn: u64,
    /// Goes up each time the history changes (ASK-087).
    version: u64,
}

impl BoardHistory {
    /// A change that can be taken back: the ink as it was (when the change
    /// touched the ink) and the things it changed. The redo list goes.
    pub fn commit(&mut self, ink_before: Option<Vec<InkStroke>>, change: Change) {
        self.commit_ink(ink_before, None, change);
    }

    /// [`BoardHistory::commit`], and on a server board the ink the change
    /// left, so taking it back undoes only what it did (SRV-184). While a
    /// batch is open, the change joins it.
    pub fn commit_ink(
        &mut self,
        ink_before: Option<Vec<InkStroke>>,
        ink_after: Option<Vec<InkStroke>>,
        change: Change,
    ) {
        let ink_change = ink_before.clone().zip(ink_after);
        let step = Step {
            ink: ink_before,
            ink_change,
            change,
            turn: None,
        };
        if step.is_empty() {
            return;
        }
        if self.open > 0 {
            self.join_batch(step);
            return;
        }
        self.push(step);
    }

    fn join_batch(&mut self, step: Step) {
        match &mut self.batch {
            Some(batch) => batch.join(step),
            None => self.batch = Some(step),
        }
    }

    fn push(&mut self, step: Step) {
        self.writing = None;
        if step.is_empty() {
            return;
        }
        self.version += 1;
        self.past.push(step);
        if self.past.len() > HISTORY {
            self.past.remove(0);
        }
        self.future.clear();
    }

    /// BOARD-192: a change written in one thing, `key`, while it's written
    /// in: joined to the step before when that one was written in the same
    /// thing and nothing has come since, so what's typed from opening a
    /// thing to leaving it is one step. [`BoardHistory::seal`] ends it.
    /// While a batch is open, the change joins it, and writes after it
    /// ends join the step it makes.
    pub fn commit_to(&mut self, key: &str, change: Change) {
        if change.is_empty() {
            return;
        }
        let step = Step {
            change,
            ..Step::default()
        };
        if self.open > 0 {
            self.join_batch(step);
            self.batch_writing = Some(key.to_owned());
            return;
        }
        self.write(key.to_owned(), step);
    }

    /// A step that wrote in `key`: onto the last one when that wrote in it
    /// too, else a new one.
    fn write(&mut self, key: String, step: Step) {
        if self.writing.as_ref() == Some(&key)
            && let Some(last) = self.past.last_mut()
        {
            self.version += 1;
            last.join(step);
            if last.is_empty() {
                self.past.pop();
                self.writing = None;
            }
            return;
        }
        self.push(step);
        if !self.past.is_empty() {
            self.writing = Some(key);
        }
    }

    /// Writing in a thing ends (or starts): its next write is a new step.
    pub fn seal(&mut self) {
        self.writing = None;
    }

    /// BOARD-195: what's committed from here to the matching
    /// [`BoardHistory::end`] is one step. Batches nest: the outermost
    /// makes the step.
    pub fn begin(&mut self) {
        self.open += 1;
    }

    /// The end of a batch: the outermost one's changes go into the history
    /// as one step, if they changed anything.
    pub fn end(&mut self) {
        if self.open == 0 {
            return;
        }
        self.open -= 1;
        if self.open == 0
            && let Some(step) = self.batch.take()
            && !step.is_empty()
        {
            match self.batch_writing.take() {
                Some(key) => self.write(key, step),
                None => self.push(step),
            }
        }
        if self.open == 0 {
            self.batch_writing = None;
        }
    }

    /// Whether a batch is open.
    pub fn in_batch(&self) -> bool {
        self.open > 0
    }

    /// BOARD-197: a change the session `session`'s board tools made, as
    /// one step with the rest of its turn, from its first change to the
    /// turn's end ([`BoardHistory::end_turn`]). The step goes into the
    /// history with the first, so ⌘Z takes it back while the turn goes on;
    /// later ones join it wherever it is in the history, whatever the user
    /// did since, and make a new step once it's been taken back. It's never
    /// part of a batch of the user's.
    pub fn commit_turn(&mut self, session: &str, change: Change) {
        if change.is_empty() {
            return;
        }
        let mark = self.turns.get(session).copied();
        if let Some(i) = mark.and_then(|mark| self.past.iter().rposition(|s| s.turn == Some(mark))) {
            self.version += 1;
            self.past[i].change.join(change);
            if self.past[i].is_empty() {
                self.past.remove(i);
            }
            return;
        }
        self.last_turn += 1;
        self.turns.insert(session.to_owned(), self.last_turn);
        self.push(Step {
            change,
            turn: Some(self.last_turn),
            ..Step::default()
        });
    }

    /// BOARD-197: the session's turn ended, so its next change is a new
    /// step.
    pub fn end_turn(&mut self, session: &str) {
        self.turns.remove(session);
    }

    /// The mark of the session's turn going on, once its board tools
    /// changed something (BOARD-197): what [`BoardHistory::turn_change`]
    /// and [`BoardHistory::take_back`] know the turn's step by (ASK-085).
    pub fn turn_of(&self, session: &str) -> Option<u64> {
        self.turns.get(session).copied()
    }

    /// What the turn `mark`'s step changed, while it's on the board (in the
    /// history and not taken back).
    pub fn turn_change(&self, mark: u64) -> Option<&Change> {
        self.past.iter().rfind(|s| s.turn == Some(mark)).map(|s| &s.change)
    }

    /// ASK-088: the turn `mark`'s step taken out of the history wherever it
    /// is, whatever the user did since: the step to apply to take it back
    /// (as [`BoardHistory::undo`] gives one), or none when it's been taken
    /// back already (it's dropped from the redo list then, so ⇧⌘Z doesn't
    /// make it again) or isn't there. The turn's later changes, if any,
    /// make a new step.
    pub fn take_back(&mut self, mark: u64) -> Option<Step> {
        self.turns.retain(|_, m| *m != mark);
        if let Some(i) = self.future.iter().rposition(|s| s.turn == Some(mark)) {
            self.future.remove(i);
            self.version += 1;
            return None;
        }
        let i = self.past.iter().rposition(|s| s.turn == Some(mark))?;
        let step = self.past.remove(i);
        self.writing = None;
        self.version += 1;
        Some(Step {
            ink: None,
            ink_change: None,
            change: step.change.reversed(),
            turn: step.turn,
        })
    }

    /// Goes up each time a step goes into the history, joins one, or is
    /// taken back or made again (ASK-087: an ask's pill goes then).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// ⌘Z from `ink` as it stands: the step to apply (its ink to set, its
    /// change turned back, to put onto the board with [`Change::onto`]),
    /// if there's anything to undo. A batch still open isn't in the
    /// history yet.
    pub fn undo(&mut self, ink: &[InkStroke]) -> Option<Step> {
        let step = self.past.pop()?;
        self.version += 1;
        self.writing = None;
        self.future.push(Step {
            ink: step.ink.as_ref().map(|_| ink.to_vec()),
            ink_change: step.ink_change.clone(),
            change: step.change.clone(),
            turn: step.turn,
        });
        Some(Step {
            ink: step.ink,
            ink_change: step.ink_change.map(|(before, after)| (after, before)),
            change: step.change.reversed(),
            turn: step.turn,
        })
    }

    /// ⇧⌘Z: the step undone last, again. Redo pushes onto the undo list
    /// without trimming it, as 0.9.4's ink did.
    pub fn redo(&mut self, ink: &[InkStroke]) -> Option<Step> {
        let step = self.future.pop()?;
        self.version += 1;
        self.writing = None;
        self.past.push(Step {
            ink: step.ink.as_ref().map(|_| ink.to_vec()),
            ink_change: step.ink_change.clone(),
            change: step.change.clone(),
            turn: step.turn,
        });
        Some(step)
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
        self.batch = None;
        self.writing = None;
        self.batch_writing = None;
        self.turns.clear();
        self.version += 1;
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }
}

/// What changed from `from` to `to`, stroke by stroke: the strokes added
/// or changed, and the ids gone (SRV-184).
pub fn ink_diff(from: &[InkStroke], to: &[InkStroke]) -> (Vec<InkStroke>, Vec<String>) {
    let changed = to
        .iter()
        .filter(|stroke| !from.iter().any(|s| s == *stroke))
        .cloned()
        .collect();
    let gone = from
        .iter()
        .filter(|stroke| !to.iter().any(|s| s.id == stroke.id))
        .map(|stroke| stroke.id.clone())
        .collect();
    (changed, gone)
}

/// `ink` with the change from `from` to `to` made on it, and nothing else
/// touched: strokes gone between the two go, those added or changed are put
/// in, in place by id, or on top (SRV-184).
pub fn rebase_ink(ink: &[InkStroke], from: &[InkStroke], to: &[InkStroke]) -> Vec<InkStroke> {
    let (changed, gone) = ink_diff(from, to);
    let mut out: Vec<InkStroke> = ink.iter().filter(|s| !gone.contains(&s.id)).cloned().collect();
    for stroke in changed {
        match out.iter_mut().find(|s| s.id == stroke.id) {
            Some(existing) => *existing = stroke,
            None => out.push(stroke),
        }
    }
    out
}

#[cfg(test)]
mod tests;
