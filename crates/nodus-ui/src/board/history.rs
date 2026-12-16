//! ⌘Z and ⇧⌘Z on the board (BOARD-159, BOARD-191…BOARD-195): what the
//! user changes is recorded as steps, the board as the store has it
//! compared before and after each gesture, and a step is taken back, or
//! made again, on the board as it is then. What sessions change with their
//! board tools glows, and each session's turn is a step of its own
//! (BOARD-196, BOARD-197).

use std::time::{Duration, Instant};

use gpui::{App, Context};
use nodus_board::docs::DocPatch;
use nodus_board::drawing::{Button, Change, Edit, Step, rebase_ink};
use nodus_board::geometry::{EXPANDED_H, EXPANDED_W, Point, VIEW_H, VIEW_W};
use nodus_board::rails::RailPatch;
use nodus_board::rails::setup::{rail_patch, settle_step};
use nodus_domain::{BoardDoc, BoardNode, BoardRail, BoardSnapshot, BoardView, CreatedBy as _, NodePatch, ViewPatch};

use super::canvas::BoardCanvas;
use super::ticket_drag::Landing;
use crate::usage::{Feature, Kind, Via};

/// BOARD-196: how long what a session's board tool changed glows, in ms.
pub(crate) const GLOW_MS: f64 = 1500.0;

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
    pub(super) fn stored<'a>(&self, cx: &'a App) -> Option<&'a BoardSnapshot> {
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

    /// 23 RAIL-186, BOARD-191: `f` changes the rail `id` from its menus or
    /// its sentence (who works the tickets, the pace, the job, the brain):
    /// one step, which ⌘Z takes back through `rails:change`. A rail's
    /// settings aren't in [`Change::between`]'s steps, which leave what
    /// runs (a brain setting the pace) out.
    pub(crate) fn rail_step(
        &mut self,
        id: &str,
        cx: &mut Context<'_, Self>,
        f: impl FnOnce(&mut Self, &mut Context<'_, Self>),
    ) {
        let rail = |c: &Self, cx: &App| c.stored(cx).and_then(|b| b.rails.iter().find(|r| r.id == id)).cloned();
        let before = rail(self, cx);
        f(self, cx);
        if let (Some(before), Some(after)) = (before, rail(self, cx))
            && before != after
        {
            self.history.commit(
                None,
                Change {
                    rails: vec![(Some(before), Some(after))],
                    ..Change::default()
                },
            );
        }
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

    /// BOARD-196: what a session's board tool just changed on this board
    /// lights up, and, for the person who started the session, goes into
    /// ⌘Z's history as part of the session's turn (BOARD-197).
    pub(crate) fn tool_changed(&mut self, session_id: &str, change: &serde_json::Value, cx: &mut Context<'_, Self>) {
        let Ok(change) = serde_json::from_value::<Change>(change.clone()) else {
            return;
        };
        self.light_up(change.touched(), cx);
        if self.started_here(session_id, cx) {
            let off = super::ask_change::taken_off(&change);
            self.history.commit_turn(session_id, change);
            self.change_marked(session_id, &off);
        }
    }

    /// 23 RAIL-177, RAIL-186: a rail's draft that was applied glows as a
    /// session's changes do, and is one step of the user's, where their
    /// next one would go, so one ⌘Z takes it all back. RAIL-192: a rail
    /// the arrow out made has its step already, which the draft joins.
    pub(crate) fn draft_landed(&mut self, rail: &str, change: Change, cx: &mut Context<'_, Self>) {
        self.light_up(change.touched(), cx);
        if let Some(change) = self.join_grown_step(rail, Some(change)) {
            self.history.commit(None, change);
        }
    }

    /// 28 CHECK-087, CHECK-104, CHECK-107: Claude's checks for a rail
    /// landed (`rails:draft-checks`' or `rails:change-checks`' answer), or
    /// Claude fixed its Before line (CHECK-088, `ev:rail-setup-fixed`): the
    /// rail glows, and when the step is `mine` it goes into ⌘Z's history as
    /// one of the user's.
    pub(crate) fn checks_landed(&mut self, change: Change, mine: bool, cx: &mut Context<'_, Self>) {
        self.light_up(change.touched(), cx);
        if mine && !change.is_empty() {
            self.history.commit(None, change);
        }
    }

    /// SRV-183: on a server board, a session's changes are its starter's
    /// to take back, not every member's; on this machine's, they're all the
    /// user's.
    fn started_here(&self, session_id: &str, cx: &App) -> bool {
        let state = self.state.read(cx);
        let server = state
            .projects
            .iter()
            .find(|p| p.id == self.project_id)
            .and_then(|p| state.server_of(p));
        let Some(server) = server else {
            return true;
        };
        let starter = self
            .cards()
            .iter()
            .find(|c| c.node.session_id == session_id)
            .and_then(|c| c.node.created_by());
        starter.is_some() && starter == server.login.as_deref()
    }

    /// BOARD-196: these things glow in Claude's colour, fading out over
    /// [`GLOW_MS`].
    fn light_up(&mut self, ids: Vec<String>, cx: &mut Context<'_, Self>) {
        if ids.is_empty() {
            return;
        }
        let now = Instant::now();
        for id in ids {
            self.glows.insert(id, now);
        }
        cx.notify();
        self.glow_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(GLOW_MS as u64 + 50))
                .await;
            let _ = this.update(cx, |c, cx| {
                c.glows.retain(|_, at| at.elapsed().as_secs_f64() * 1000.0 < GLOW_MS);
                cx.notify();
            });
        }));
    }

    /// BOARD-196: how far through its glow `id` is, 0…1, while it glows.
    pub(crate) fn glow_at(&self, id: &str, now: Instant) -> Option<f32> {
        let at = self.glows.get(id)?;
        let t = now.saturating_duration_since(*at).as_secs_f64() * 1000.0 / GLOW_MS;
        (t < 1.0).then_some(t as f32)
    }

    /// Whether anything glows now.
    pub(crate) fn glowing(&self, now: Instant) -> bool {
        self.glows.keys().any(|id| self.glow_at(id, now).is_some())
    }

    /// BOARD-159 (INKUI-021, SHAPE-040): ⌘Z. False when there's nothing
    /// to undo. A step taken back is counted `via` where it was asked (29
    /// USAGE-100).
    pub(crate) fn undo(&mut self, via: Via, cx: &mut Context<'_, Self>) -> bool {
        self.ink_finish_label(None, cx);
        self.ink_finish_link_label(None, cx);
        let current = self.ink_strokes();
        let Some(step) = self.history.undo(&current) else {
            return false;
        };
        self.used(Feature::Undo, via, Some(Kind::Undo), cx);
        self.overlays.ink.selected = None;
        let turn = step.turn;
        self.apply_step(step, cx);
        // ASK-087: an ask's change taken back says so.
        self.ask_step_moved(turn, true, cx);
        true
    }

    /// BOARD-159: ⇧⌘Z, counted as `undo` is.
    pub(crate) fn redo(&mut self, via: Via, cx: &mut Context<'_, Self>) -> bool {
        let current = self.ink_strokes();
        let Some(step) = self.history.redo(&current) else {
            return false;
        };
        self.used(Feature::Undo, via, Some(Kind::Redo), cx);
        self.overlays.ink.selected = None;
        let turn = step.turn;
        self.apply_step(step, cx);
        self.ask_step_moved(turn, false, cx);
        true
    }

    /// A step back or forward: its ink, then the things it changed, put
    /// onto the board as it is now (BOARD-193; rails as 23 RAIL-186 has
    /// them).
    pub(super) fn apply_step(&mut self, step: Step, cx: &mut Context<'_, Self>) {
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
        let Some(change) = self.stored(cx).map(|board| settle_step(&step.change, board)) else {
            return;
        };
        self.put_change(change, cx);
    }

    /// BOARD-194: a change settled on the board as it is (each thing from
    /// how it is now to how it's to be) made at once, and saved, each kind
    /// as the user's own gesture saves it. Views, docs and rails coming
    /// back come from the core (VIEW-181, DOC-139, 23 RAIL-186), and
    /// buttons are saved again with their places (BTN-026); the links and
    /// groups that hold them wait for them, since the core keeps none to
    /// things not there.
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
        let rails: Vec<BoardRail> = change
            .rails
            .iter()
            .filter_map(|edit| match edit {
                (None, Some(rail)) => Some(rail.clone()),
                _ => None,
            })
            .collect();
        let buttons: Vec<Button> = change
            .buttons
            .iter()
            .filter_map(|edit| match edit {
                (None, Some(button)) => Some(button.clone()),
                _ => None,
            })
            .collect();
        if views.is_empty() && docs.is_empty() && rails.is_empty() && buttons.is_empty() {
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
                let (nodus, project_id) = (nodus.clone(), project_id.clone());
                crate::board::on_core(&rt, async move { nodus.docs().restore(&project_id, &docs).await }).await
            };
            let mut back_rails = Vec::new();
            for rail in rails {
                let (nodus, project_id) = (nodus.clone(), project_id.clone());
                back_rails.push(
                    crate::board::on_core(&rt, async move { nodus.rails().restore(&project_id, &rail).await }).await,
                );
            }
            let mut back_buttons = Vec::new();
            for button in buttons {
                let (nodus, project_id, raw) = (nodus.clone(), project_id.clone(), button.raw());
                back_buttons.push(
                    crate::board::on_core(&rt, async move { nodus.actions().save(&project_id, &raw).await }).await,
                );
            }
            let _ = this.update(cx, |c, cx| {
                for back in back_buttons {
                    match back {
                        Ok(lists) => c.state.update(cx, |s, cx| crate::actions::set_actions(s, lists, cx)),
                        Err(err) => c.show_toast(format!("Couldn’t bring the button back: {}", err.ipc_message()), cx),
                    }
                }
                for back in back_rails {
                    if let Err(err) = back {
                        c.show_toast(format!("Couldn’t bring the rail back: {}", err.ipc_message()), cx);
                    }
                }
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
            // BTN-026: buttons coming back show at once (`put_change` saves
            // them); those the step takes off go.
            let (back, gone) = split(&change.buttons, |b| b.action.id.clone());
            let back: Vec<Button> = back
                .into_iter()
                .filter(|b| {
                    !s.board
                        .as_ref()
                        .is_some_and(|board| board.tiles.iter().any(|t| t.id == b.tile.id))
                })
                .collect();
            s.show_buttons(&back, cx);
            s.remove_buttons(gone, cx);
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
        // 23 RAIL-186: a rail's settings through `rails:change`, and one
        // the step took away through `rails:remove` (one coming back came
        // from `rails:restore`, in `put_change`).
        for (now, next) in &change.rails {
            match (now, next) {
                (Some(now), Some(next)) => {
                    let patch = rail_patch(now, next);
                    if patch != RailPatch::default() {
                        self.change_rail(&next.id, patch, cx);
                    }
                }
                (Some(now), None) => {
                    let id = now.id.clone();
                    self.rails_do(
                        cx,
                        move |n, p| async move { n.rails().remove(&p, &id).await },
                        |_, (), _| {},
                    );
                }
                _ => {}
            }
        }
        for id in frames_gone {
            self.state.update(cx, |s, cx| s.remove_section(&id, cx));
        }
        self.rebuild(cx);
    }
}
