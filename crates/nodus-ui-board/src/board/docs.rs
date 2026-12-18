//! Doc cards, the canvas's side (spec 24): their files as the core last
//! read them, following their changes (`ev:doc-file`), the step that puts a
//! file's card on the board or brings up the one it has, moving them,
//! opening them in place and in the session window, folding them back, and
//! taking them off.

pub use crate::state::docs::*;

use std::path::PathBuf;
use std::time::Duration;

use gpui::{Context, Task};
use nodus_board::docs::{NEW_DOC_CARET_LINE, NOT_ON_SERVERS};
use nodus_core::{CommandError, DocCard, DocPatch, NewDocKind, PutDoc};
use nodus_domain::{BoardDoc, is_markdown};

use super::canvas::BoardCanvas;
use super::images::is_picture;
use super::moments::POP_MS;
use super::scene::NodeKind;
use crate::terminal::panes::{doc_pane, pane_doc};
use crate::usage::{Feature, Via};
use nodus_board::geometry::{Point, Size};

impl BoardCanvas {
    /// The step every way in shares (New doc, drops, the session tools):
    /// puts the file at `path` on the board with its card's top left at
    /// `at` (the middle of the view without one), moved to the nearest free
    /// spot, then selects it and brings it into view. When the file has a
    /// card already, that one is selected and brought into view instead
    /// (DOC-001, DOC-071).
    pub fn put_doc(
        &mut self,
        path: String,
        at: Option<Point>,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<PutDoc, CommandError>> {
        let at = at.unwrap_or_else(|| {
            self.viewport_centre(Size {
                w: BoardDoc::W,
                h: BoardDoc::H,
            })
        });
        let nodus = self.nodus(cx);
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let put = crate::board::on_core(&rt, async move {
                nodus.docs().put(&project_id, &path, at.x, at.y, None).await
            })
            .await?;
            let shown = put.clone();
            let _ = this.update(cx, |c, cx| {
                if shown.card == DocCard::New {
                    c.state.update(cx, |s, cx| s.upsert_doc(shown.doc.clone(), cx));
                }
                c.show_node(&shown.doc.id, cx);
            });
            Ok(put)
        })
    }

    /// DOC-027: `Remove from board` or ⌫: the cards go and their files stay.
    /// Docs with comments ask first, as their comments go with them.
    pub fn remove_docs_asking(&mut self, ids: Vec<String>, cx: &mut Context<'_, Self>) {
        let docs: Vec<(String, usize)> = {
            let s = self.state.read(cx);
            ids.iter()
                .filter_map(|id| self.doc(id))
                .map(|d| {
                    let title = s
                        .docs
                        .read
                        .get(&d.id)
                        .map_or_else(|| nodus_domain::file_stem(&d.path), |r| r.face.title.clone());
                    (title, d.comment_count())
                })
                .collect()
        };
        let Some((title, message)) = remove_question(&docs) else {
            self.state.update(cx, |s, cx| s.remove_docs(ids, cx));
            return;
        };
        let ask = self.confirm(title, message, "Remove", true, cx);
        cx.spawn(async move |this, cx| {
            if ask.await.unwrap_or(false) {
                let _ = this.update(cx, |c, cx| {
                    c.recorded(cx, |c, cx| c.state.update(cx, |s, cx| s.remove_docs(ids, cx)));
                });
            }
        })
        .detach();
    }

    /// DOC-061, DOC-062: the New doc dialog, the card to go with its top
    /// left at `at` (the board menu's spot) or in the middle of the view.
    pub fn open_doc_dialog(&mut self, at: Option<Point>, via: Via, cx: &mut Context<'_, Self>) {
        self.doc_dialog = Some(NewDocAsk { at, via });
        cx.notify();
    }

    pub fn close_doc_dialog(&mut self, cx: &mut Context<'_, Self>) {
        self.doc_dialog = None;
        cx.notify();
    }

    /// DOC-064: New doc's `Create`: the file is written, its card pops in
    /// and the board pans to it; once it's in, it opens with the caret at
    /// the start of its third line, its message line saying so. Counted
    /// `via` where the dialog was opened (29 USAGE-114).
    pub fn create_doc(
        &mut self,
        kind: NewDocKind,
        name: String,
        at: Option<Point>,
        via: Via,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), CommandError>> {
        let at = at.unwrap_or_else(|| {
            self.viewport_centre(Size {
                w: BoardDoc::W,
                h: BoardDoc::H,
            })
        });
        let nodus = self.nodus(cx);
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let doc = crate::board::on_core(&rt, async move {
                nodus.docs().create(&project_id, kind, &name, at.x, at.y).await
            })
            .await?;
            let _ = this.update(cx, |c, cx| {
                c.used(Feature::DocNew, via, None, cx);
                c.show_new_doc(doc, cx);
            });
            Ok(())
        })
    }

    /// DOC-064: a doc New doc made: its card pops in (MOTION-010) and the
    /// board pans to it; once it's in, it opens (DOC-030) with the caret at
    /// the start of its third line, its message line saying it was made.
    fn show_new_doc(&mut self, doc: BoardDoc, cx: &mut Context<'_, Self>) {
        let id = doc.id.clone();
        let message = created_message(&doc.path);
        self.state.update(cx, |s, cx| {
            s.upsert_doc(doc, cx);
            s.say_on_doc(&id, message, cx);
        });
        self.show_node(&id, cx);
        let pop = crate::theme::motion::duration(cx, Duration::from_millis(POP_MS as u64));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(pop).await;
            let _ = this.update(cx, |c, cx| {
                crate::doc_editor::start_caret_on(&id, NEW_DOC_CARET_LINE, cx);
                c.open_doc(&id, cx);
            });
        })
        .detach();
    }

    /// CHAT-064: the chat of the expanded Claude card at a flow point, which
    /// takes files dropped on it in place of the board, or says why it
    /// can't (18 SRV-252).
    pub fn chat_at(&self, at: Point, cx: &gpui::App) -> Option<gpui::Entity<crate::chat::ChatView>> {
        let card = self.cards().get(self.node_at(at)?.card_index()?)?;
        if !super::layout::is_expanded(card) {
            return None;
        }
        crate::terminal::card::card_chat(&card.node.session_id, cx)
    }

    /// SHAPE-008, DOC-070, DOC-071: files dropped from Finder (or Explorer)
    /// at `at`: pictures go up as pictures and markdown files as doc cards;
    /// the rest are left out, which the toast says once. A server's board
    /// takes no docs yet (DOC-006).
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, at: Option<Point>, cx: &mut Context<'_, Self>) {
        let (pictures, rest): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| is_picture(p));
        self.add_images(pictures, at, Via::Drop, cx);
        let (docs, others): (Vec<PathBuf>, Vec<PathBuf>) =
            rest.into_iter().partition(|p| is_markdown(&p.to_string_lossy()));
        if !docs.is_empty() && self.on_server(cx) {
            self.show_toast(NOT_ON_SERVERS.to_owned(), cx);
        } else if !docs.is_empty() {
            let docs = docs.iter().map(|p| p.to_string_lossy().into_owned()).collect();
            self.add_docs(docs, at, !others.is_empty(), cx);
        } else if !others.is_empty() {
            self.show_toast(LEFT_OUT.to_owned(), cx);
        }
    }

    /// DOC-070, DOC-071, DOC-072: files (absolute paths) dropped at `at`
    /// (the middle of the view without one) go up as doc cards there, the
    /// new ones selected; a file with a card already brings that card up
    /// and flashes it. Files left out, here or before (`left_out`), say so
    /// once in the toast. New cards are counted as dropped (29 USAGE-114).
    pub fn add_docs(&mut self, paths: Vec<String>, at: Option<Point>, left_out: bool, cx: &mut Context<'_, Self>) {
        let at = at.unwrap_or_else(|| self.viewport_centre(Size { w: 0.0, h: 0.0 }));
        let nodus = self.nodus(cx);
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let added = crate::board::on_core(
                &rt,
                async move { nodus.docs().add(&project_id, &paths, at.x, at.y).await },
            )
            .await;
            let _ = this.update(cx, |c, cx| {
                let added = match added {
                    Ok(added) => added,
                    Err(err) => {
                        c.show_toast(err.message().to_owned(), cx);
                        return;
                    }
                };
                let new: Vec<String> = added
                    .docs
                    .iter()
                    .filter(|p| p.card == DocCard::New)
                    .map(|p| p.doc.id.clone())
                    .collect();
                if !new.is_empty() {
                    c.used(Feature::DocNew, Via::Drop, None, cx);
                }
                for put in added.docs.iter().filter(|p| p.card == DocCard::New) {
                    c.state.update(cx, |s, cx| s.upsert_doc(put.doc.clone(), cx));
                }
                c.sync(cx);
                if !new.is_empty() {
                    c.select_things(&new, cx);
                }
                // Moved clear of what's there, it may have left the view.
                if let Some(first) = added.docs.iter().find(|p| p.card == DocCard::New) {
                    let r = first.doc.rect();
                    c.ensure_visible(Point { x: r.x, y: r.y }, Size { w: r.w, h: r.h }, cx);
                }
                // DOC-071: as ⌘K's jump shows a card.
                if let Some(there) = added.docs.iter().find(|p| p.card == DocCard::Existing) {
                    c.jump_to_node(&there.doc.id, cx);
                }
                if left_out || !added.left_out.is_empty() {
                    c.show_toast(left_out_toast(&added.left_out), cx);
                }
            });
        })
        .detach();
    }

    /// The selected docs' ids.
    pub fn selected_docs(&self) -> Vec<String> {
        self.selected_ids(|k| matches!(k, NodeKind::Doc { .. }))
    }

    fn doc(&self, doc_id: &str) -> Option<&BoardDoc> {
        self.board.as_ref()?.docs.iter().find(|d| d.id == doc_id)
    }

    /// DOC-024, DOC-030: a click on the card, or ↩ or `E`: it opens in
    /// place, grows to the open doc's size (the glide, `render.rs`), the
    /// board pans just enough to show it whole, and it takes the keyboard.
    /// Open already, it takes the keyboard; in a pane, its pane is focused
    /// (DOC-035).
    pub fn open_doc(&mut self, doc_id: &str, cx: &mut Context<'_, Self>) {
        let Some(doc) = self.doc(doc_id).cloned() else { return };
        if self.state.read(cx).doc_in_window(doc_id) {
            let pane = doc_pane(doc_id);
            self.state.update(cx, |s, cx| s.focus_pane(&pane, cx));
            return;
        }
        if !doc.is_open() {
            let patch = DocPatch {
                expanded: Some(true),
                ..DocPatch::default()
            };
            self.state.update(cx, |s, cx| s.change_doc(doc_id, patch, cx));
            let open = doc.open_rect();
            self.ensure_visible(Point { x: open.x, y: open.y }, Size { w: open.w, h: open.h }, cx);
        }
        focus_doc(doc_id, !doc.is_open(), cx);
    }

    /// DOC-034: `Collapse`, Esc in it, or `E`: it folds back to its card,
    /// any pending save written first (DOC-051). The caller gives the
    /// keyboard back to the board first.
    pub fn collapse_doc(&mut self, doc_id: &str, cx: &mut Context<'_, Self>) {
        crate::doc_editor::flush(doc_id, cx);
        if self.doc(doc_id).is_some_and(BoardDoc::is_open) {
            let patch = DocPatch {
                expanded: Some(false),
                ..DocPatch::default()
            };
            self.state.update(cx, |s, cx| s.change_doc(doc_id, patch, cx));
        }
    }

    /// DOC-031: resized from its edges and corners: its box saved, `w` and
    /// `h` as its text's size. The board takes the new box before letting
    /// go of the live one, or the doc would glide back to its old size.
    pub fn resize_doc(&mut self, doc_id: &str, rect: nodus_domain::Rect, cx: &mut Context<'_, Self>) {
        // DOC-031: its comment margin and its Claude's column aren't its
        // text's.
        let beside = {
            let s = self.state.read(cx);
            let margin = if s.shows_doc_margin(doc_id) {
                nodus_domain::MARGIN_W
            } else {
                0.0
            };
            let claude = if s.shows_doc_claude(doc_id) {
                BoardDoc::CLAUDE_W
            } else {
                0.0
            };
            margin + claude
        };
        let patch = DocPatch {
            x: Some(rect.x),
            y: Some(rect.y),
            w: Some(rect.w - beside),
            h: Some(rect.h),
            expanded: None,
        };
        self.state.update(cx, |s, cx| s.change_doc(doc_id, patch, cx));
        self.sync(cx);
        self.hold_rect(doc_id.to_owned(), None, cx);
    }

    /// DOC-084: `Its Claude`, from the open doc or its menu: a closed doc
    /// opens with it beside its text.
    pub fn toggle_doc_claude(&mut self, doc_id: &str, cx: &mut Context<'_, Self>) {
        let Some(doc) = self.doc(doc_id).cloned() else { return };
        let in_window = self.state.read(cx).doc_in_window(doc_id);
        if !doc.is_open() && !in_window {
            self.open_doc(doc_id, cx);
            self.state.update(cx, |s, cx| s.show_doc_claude(doc_id, cx));
            return;
        }
        self.state.update(cx, |s, cx| s.toggle_doc_claude(doc_id, cx));
    }

    /// DOC-035: `Open in the session window`: in a pane beside the panes on
    /// show while there's room, else the window on it.
    pub fn doc_to_window(&mut self, doc_id: &str, cx: &mut Context<'_, Self>) {
        self.state.update(cx, |s, cx| s.open_doc_window(doc_id, cx));
    }

    /// DOC-024, DOC-034: `E` with docs selected: a closed one among them
    /// opens (the one thing selected), else the open ones fold back. Whether
    /// it did anything.
    pub fn toggle_docs(&mut self, ids: &[String], cx: &mut Context<'_, Self>) -> bool {
        let shown: Vec<(String, bool)> = ids
            .iter()
            .filter_map(|id| self.doc(id).map(|d| (d.id.clone(), d.is_open())))
            .collect();
        match shown.as_slice() {
            [] => false,
            [(id, false)] => {
                let id = id.clone();
                self.open_doc(&id, cx);
                true
            }
            _ => {
                let open: Vec<String> = shown.into_iter().filter(|(_, o)| *o).map(|(id, _)| id).collect();
                for id in &open {
                    self.collapse_doc(id, cx);
                }
                !open.is_empty()
            }
        }
    }

    /// DOC-035, BOARD-103: a doc's pane closed: it's left open on the board,
    /// and the board pans to it.
    pub fn open_after_pane(&mut self, pane_id: &str, cx: &mut Context<'_, Self>) {
        let Some(doc) = pane_doc(pane_id).and_then(|id| self.doc(id)).cloned() else {
            return;
        };
        if !doc.is_open() {
            let (state, id) = (self.state.clone(), doc.id.clone());
            cx.defer(move |cx| {
                let patch = DocPatch {
                    expanded: Some(true),
                    ..DocPatch::default()
                };
                state.update(cx, |s, cx| s.change_doc(&id, patch, cx));
            });
        }
        let open = doc.open_rect();
        self.ensure_visible(Point { x: open.x, y: open.y }, Size { w: open.w, h: open.h }, cx);
    }
}
