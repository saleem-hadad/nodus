//! ⌘Z and ⇧⌘Z on the board (BOARD-159, BOARD-191…BOARD-195): what the
//! user changes is recorded as steps, the board as the store has it
//! compared before and after each gesture, and a step is taken back, or
//! made again, on the board as it is then.

use gpui::{App, Context};
use nodus_board::docs::DocPatch;
use nodus_board::drawing::{Change, Edit, Step, rebase_ink};
use nodus_board::geometry::{EXPANDED_H, EXPANDED_W, Point, VIEW_H, VIEW_W};
use nodus_board::rails::RailPatch;
use nodus_domain::{BoardDoc, BoardNode, BoardSnapshot, BoardView, NodePatch, ViewPatch};

use super::canvas::BoardCanvas;
use super::ticket_drag::Landing;

/// What a step leaves: the things to put on the board as they are to be,
/// and the ids of those to take off.
fn split<T: Clone>(edits: &[Edit<T>], id: impl Fn(&T) -> String) -> (Vec<T>, Vec<String>) {
    let mut put = Vec::new();
    let mut gone = Vec::new();
    for edit in edits {
        match edit {
            (_, Some(t)) => put.push(t.clone()),
            (Some(t), None) => gone.push(id(t)),
            (None, None) => {}
        }
    }
    (put, gone)
}

/// `Some(to)` where it differs from `from`.
fn differs<T: PartialEq + Clone>(from: &T, to: &T) -> Option<T> {
    (from != to).then(|| to.clone())
}

/// BOARD-194: a card from `now` to `next` as one patch: where it is, its
/// size, archived or restored (as the archive's Restore does it), its name
/// and its frame. A size it never had is the expanded card's.
fn card_patch(now: &BoardNode, next: &BoardNode) -> NodePatch {
    let size = |n: &BoardNode| (n.w.unwrap_or(EXPANDED_W), n.h.unwrap_or(EXPANDED_H));
    let (w, h) = size(next);
    let resized = size(now) != (w, h);
    NodePatch {
        session_id: next.session_id.clone(),
        x: differs(&now.x, &next.x),
        y: differs(&now.y, &next.y),
        archived: differs(&now.archived, &next.archived),
        title: differs(&now.title, &next.title).map(Option::unwrap_or_default),
        section_id: differs(&now.section_id, &next.section_id),
        w: resized.then_some(w),
        h: resized.then_some(h),
        ..NodePatch::default()
    }
}

fn view_patch(now: &BoardView, next: &BoardView) -> ViewPatch {
    let size = |v: &BoardView| (v.w.unwrap_or(VIEW_W), v.h.unwrap_or(VIEW_H));
    let (w, h) = size(next);
    let resized = size(now) != (w, h);
    ViewPatch {
        id: next.id.clone(),
        x: differs(&now.x, &next.x),
        y: differs(&now.y, &next.y),
        w: resized.then_some(w),
        h: resized.then_some(h),
        title: differs(&now.title, &next.title),
        starts_sessions: None,
    }
}

fn doc_patch(now: &BoardDoc, next: &BoardDoc) -> DocPatch {
    let (w, h) = next.open_size();
    let resized = now.open_size() != (w, h);
    DocPatch {
        x: differs(&now.x, &next.x),
        y: differs(&now.y, &next.y),
        w: resized.then_some(w),
        h: resized.then_some(h),
        expanded: None,
    }
}

impl BoardCanvas {
    /// The board as the store has it, while it's this one.
    fn stored<'a>(&self, cx: &'a App) -> Option<&'a BoardSnapshot> {
        self.state
            .read(cx)
            .board
            .as_ref()
            .filter(|b| b.project.id == self.project_id)
    }

    /// BOARD-192: what the user changes from here to the matching
    /// [`BoardCanvas::end_step`] is one step ⌘Z takes back.
    pub(crate) fn begin_step(&mut self, cx: &mut Context<'_, Self>) {
        let now = self.stored(cx).cloned();
        self.recording.push(now);
        self.history.begin();
    }

    /// The end of a step begun with [`BoardCanvas::begin_step`]: what the
    /// board changed since goes into the history (BOARD-191).
    pub(crate) fn end_step(&mut self, cx: &mut Context<'_, Self>) {
        let Some(before) = self.recording.pop() else {
            return;
        };
        let change = before
            .zip(self.stored(cx))
            .map(|(before, after)| Change::between(&before, after));
        if let Some(change) = change {
            self.history.commit(None, change);
        }
        self.history.end();
    }

    /// `f`, one of the user's gestures, as one step (BOARD-192).
    pub(crate) fn recorded<R>(
        &mut self,
        cx: &mut Context<'_, Self>,
        f: impl FnOnce(&mut Self, &mut Context<'_, Self>) -> R,
    ) -> R {
        self.begin_step(cx);
        let out = f(self, cx);
        self.end_step(cx);
        out
    }

    /// BOARD-192: `f` writes in the thing `key` (a note, a frame's name):
    /// one step with what's written in it until writing in it ends
    /// ([`BoardCanvas::set_renaming`]).
    pub(crate) fn recorded_as(
        &mut self,
        key: &str,
        cx: &mut Context<'_, Self>,
        f: impl FnOnce(&mut Self, &mut Context<'_, Self>),
    ) {
        let before = self.stored(cx).cloned();
        f(self, cx);
        let change = before
            .zip(self.stored(cx))
            .map(|(before, after)| Change::between(&before, after));
        if let Some(change) = change {
            self.history.commit_to(key, change);
        }
    }

    /// BOARD-159 (INKUI-021, SHAPE-040): ⌘Z. False when there's nothing
    /// to undo.
    pub(crate) fn undo(&mut self, cx: &mut Context<'_, Self>) -> bool {
        self.ink_finish_label(None, cx);
        self.ink_finish_link_label(None, cx);
        let current = self.ink_strokes();
        let Some(step) = self.history.undo(&current) else {
            return false;
        };
        self.overlays.ink.selected = None;
        self.apply_step(step, cx);
        true
    }

    /// BOARD-159: ⇧⌘Z.
    pub(crate) fn redo(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let current = self.ink_strokes();
        let Some(step) = self.history.redo(&current) else {
            return false;
        };
        self.overlays.ink.selected = None;
        self.apply_step(step, cx);
        true
    }

    /// A step back or forward: its ink, then the things it changed, put
    /// onto the board as it is now (BOARD-193).
    fn apply_step(&mut self, step: Step, cx: &mut Context<'_, Self>) {
        // SRV-184, INKUI-029: only what the step itself changed.
        match (&step.ink_change, step.ink) {
            (Some((from, to)), _) => {
                let next = rebase_ink(&self.ink_strokes(), from, to);
                self.set_ink(next, cx);
            }
            (_, Some(ink)) => self.set_ink(ink, cx),
            _ => {}
        }
        if step.change.is_empty() {
            return;
        }
        let Some(change) = self.stored(cx).map(|board| step.change.onto(board)) else {
            return;
        };
        self.put_change(change, cx);
    }

    /// BOARD-194: a change settled on the board as it is (each thing from
    /// how it is now to how it's to be) made at once, and saved, each kind
    /// as the user's own gesture saves it. Views and docs coming back come
    /// from the core (VIEW-181, DOC-139); the links and groups that hold
    /// them wait for them, since the core keeps none to things not there.
    fn put_change(&mut self, mut change: Change, cx: &mut Context<'_, Self>) {
        let views: Vec<String> = change
            .views
            .iter()
            .filter_map(|edit| match edit {
                (None, Some(view)) => Some(view.id.clone()),
                _ => None,
            })
            .collect();
        let docs: Vec<BoardDoc> = change
            .docs
            .iter()
            .filter_map(|edit| match edit {
                (None, Some(doc)) => Some(doc.clone()),
                _ => None,
            })
            .collect();
        if views.is_empty() && docs.is_empty() {
            self.put_now(&change, cx);
            return;
        }
        let later = Change {
            links: std::mem::take(&mut change.links),
            groups: std::mem::take(&mut change.groups),
            ..Change::default()
        };
        self.put_now(&change, cx);
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let mut back_views = Vec::new();
            for id in views {
                let (nodus, project_id) = (nodus.clone(), project_id.clone());
                back_views.push(
                    crate::board::on_core(&rt, async move { nodus.views().restore(&project_id, &id).await }).await,
                );
            }
            let back_docs = if docs.is_empty() {
                Ok(Vec::new())
            } else {
                crate::board::on_core(&rt, async move { nodus.docs().restore(&project_id, &docs).await }).await
            };
            let _ = this.update(cx, |c, cx| {
                for back in back_views {
                    match back {
                        Ok(view) => c.state.update(cx, |s, cx| s.upsert_view(view, cx)),
                        Err(err) => c.show_toast(format!("Couldn’t bring the view back: {}", err.ipc_message()), cx),
                    }
                }
                match back_docs {
                    Ok(docs) => c.state.update(cx, |s, cx| {
                        for doc in docs {
                            s.upsert_doc(doc, cx);
                        }
                    }),
                    Err(err) => c.show_toast(format!("Couldn’t bring the doc back: {}", err.ipc_message()), cx),
                }
                let later = c.stored(cx).map(|board| later.onto(board)).unwrap_or_default();
                c.put_now(&later, cx);
            });
        })
        .detach();
    }

    /// What [`BoardCanvas::put_change`] makes at once.
    fn put_now(&mut self, change: &Change, cx: &mut Context<'_, Self>) {
        let (frames, frames_gone) = split(&change.frames, |f| f.id.clone());
        let (groups, groups_gone) = split(&change.groups, |g| g.id.clone());
        let (notes, notes_gone) = split(&change.notes, |n| n.id.clone());
        let cards: Vec<NodePatch> = change
            .cards
            .iter()
            .filter_map(|(now, next)| Some(card_patch(now.as_ref()?, next.as_ref()?)))
            .collect();
        let mut views = Vec::new();
        let mut views_gone = Vec::new();
        for edit in &change.views {
            match edit {
                (Some(now), Some(next)) => views.push(view_patch(now, next)),
                (Some(now), None) => views_gone.push(now.id.clone()),
                _ => {}
            }
        }
        let mut docs = Vec::new();
        let mut docs_gone = Vec::new();
        for edit in &change.docs {
            match edit {
                (Some(now), Some(next)) => docs.push((next.id.clone(), doc_patch(now, next))),
                (Some(now), None) => docs_gone.push(now.id.clone()),
                _ => {}
            }
        }
        self.state.update(cx, |s, cx| {
            // Frames first, so the cards going back into one find it.
            for frame in frames {
                s.save_section(frame, cx);
            }
            // Groups that go first, so those coming back keep their things.
            s.remove_groups(groups_gone, cx);
            s.save_groups(groups, cx);
            s.patch_cards(cards, cx);
            for note in notes {
                s.save_note(note, cx);
            }
            s.remove_notes(notes_gone, cx);
            for view in views {
                s.patch_view(view, cx);
            }
            for view in views_gone {
                s.remove_view(&view, cx).detach();
            }
            for (id, patch) in docs {
                s.change_doc(&id, patch, cx);
            }
            s.remove_docs(docs_gone, cx);
            if let Some((_, to)) = change.archive {
                s.set_archive(to, cx);
            }
        });
        let shapes = Change {
            shapes: change.shapes.clone(),
            links: change.links.clone(),
            ..Change::default()
        };
        if !shapes.is_empty() {
            self.apply_outcome(shapes.outcome(), cx);
        }
        let to_point = |x: f64, y: f64| Point { x, y };
        for (_, next) in &change.tickets {
            if let Some(ticket) = next
                && ticket.is_loose()
                && let (Some(x), Some(y)) = (ticket.x, ticket.y)
            {
                self.land_ticket(ticket, &Landing::Board(to_point(x, y)), cx).detach();
            }
        }
        let tiles: Vec<(String, Point)> = change
            .tiles
            .iter()
            .filter_map(|(_, t)| t.as_ref().map(|t| (t.id.clone(), to_point(t.x, t.y))))
            .collect();
        self.move_tiles(&tiles, cx);
        let goals: Vec<(String, Point)> = change
            .goals
            .iter()
            .filter_map(|(_, g)| g.as_ref().map(|g| (g.id.clone(), to_point(g.x, g.y))))
            .collect();
        self.move_goals(&goals, cx);
        let consultants: Vec<(String, Point)> = change
            .consultants
            .iter()
            .filter_map(|(_, c)| c.as_ref().map(|c| (c.id.clone(), to_point(c.x, c.y))))
            .collect();
        self.move_consultants(&consultants, cx);
        for (now, next) in &change.rails {
            let (Some(now), Some(next)) = (now, next) else { continue };
            let patch = RailPatch {
                name: differs(&now.name, &next.name),
                x: differs(&now.x, &next.x),
                y: differs(&now.y, &next.y),
                w: differs(&now.w, &next.w),
                h: differs(&now.h, &next.h),
                ..RailPatch::default()
            };
            self.change_rail(&next.id, patch, cx);
        }
        for id in frames_gone {
            self.state.update(cx, |s, cx| s.remove_section(&id, cx));
        }
        self.rebuild(cx);
    }
}
