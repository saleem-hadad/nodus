//! The board's side of the overlays (spec 09 § Prompt bar wiring and
//! § Overlays; spec 11 draws them): what the prompt bar sends into or
//! starts, the merge dialog's sources and its new session, ⌘K search's open
//! state and query, and the New view dialog's point. The overlays read this
//! state from the canvas and call these commands.

use gpui::{Context, Task};
use nodus_board::compose::{ContextItem, Kind, Thing, opening, status_word, unless_bare, with_context_and_mentions};
use nodus_board::geometry::Point;
use nodus_board::ink_draw::{fallback_width, stroke_box};
use nodus_board::mention::{self, Mention};
use nodus_domain::{
    AskKind, BoardNote, BubbleRoute, CaptureAttachment, CreateSessionOptions, FolderColor, Rect, SessionEffort,
    SessionModel, SessionStatus, ShapeKind, attached_message, carried_words, file_stem, js,
};

use super::canvas::BoardCanvas;
use super::docs::DocFiles;
use super::layout::{
    NEW_CARD_SIZE, NOTE_SIZE, card_obstacles, card_size, card_title, find_free_spot, is_terminal, spot_below,
    spot_for_new_session, truncate,
};
use super::scene::{FlowNode, NodeKind};
use crate::usage::{Feature, Kind as UsageKind, Via};

/// How much of the board around a bubble's spot a session is pointed at
/// (BUBBLE-033), in board units.
const SPOT_AREA: (f64, f64) = (1400.0, 1000.0);

/// What the prompt bar sends (`Submission`).
#[derive(Debug, Clone, PartialEq)]
pub enum Submission {
    /// A new Claude session on the text, with the selection and the rails
    /// mentioned in it as context (BAR-044), and the pictures and files
    /// attached after it (BAR-047).
    Session {
        text: String,
        mentions: Vec<Mention>,
        attachments: Vec<CaptureAttachment>,
    },
    /// The text, sent into a session on the board, with the rails mentioned
    /// in it (BAR-044) and what's attached (BAR-047).
    Into {
        session_id: String,
        text: String,
        mentions: Vec<Mention>,
        attachments: Vec<CaptureAttachment>,
    },
    /// A view made from the text.
    View { text: String },
    /// A sticky note of the text.
    Note { text: String, color: FolderColor },
}

impl Submission {
    /// 29 USAGE-080: what the bar sent, as `bar_send` counts it.
    pub fn kind(&self) -> UsageKind {
        match self {
            Self::Session { .. } => UsageKind::NewSession,
            Self::Into { .. } => UsageKind::IntoSession,
            Self::View { .. } => UsageKind::View,
            Self::Note { .. } => UsageKind::Note,
        }
    }

    /// The pictures and files it carries (BAR-047).
    fn attachments(&self) -> &[CaptureAttachment] {
        match self {
            Self::Session { attachments, .. } | Self::Into { attachments, .. } => attachments,
            Self::View { .. } | Self::Note { .. } => &[],
        }
    }

    /// The same, carrying `ready` in place of what it carried: what was
    /// uploaded to a server, by its paths there (18 SRV-253).
    fn carrying(mut self, ready: Vec<CaptureAttachment>) -> Self {
        if let Self::Session { attachments, .. } | Self::Into { attachments, .. } = &mut self {
            *attachments = ready;
        }
        self
    }
}

/// A session the merge dialog draws from (`{ sessionId, title }`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeSource {
    pub session_id: String,
    pub title: String,
}

/// What the merge dialog starts its session with (`MergeStartOptions`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeStart {
    pub name: String,
    pub initial_prompt: String,
    pub parents: Vec<String>,
}

/// The selection bar over what's picked (spec 11 SEL, spec 17, spec 26
/// ASK-020…ASK-039): the box round it, and what its actions can do.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SelectionCounts {
    /// The things a group or a frame takes (GROUP-021).
    pub things: usize,
    /// SEL-003: only session cards are picked, a Claude session among them,
    /// so `New session from context` shows.
    pub sessions_only: bool,
    /// The live Claude sessions picked, which `Archive` archives.
    pub active_count: usize,
    /// GROUP-021: the selection is one group: its button takes it apart.
    pub one_group: bool,
    /// ASK-033: the lone shape whose ✦ turned its style bar into the
    /// field; the bar then has the field alone.
    pub shape: Option<String>,
    /// ASK-021: the box round what's picked, in board units.
    pub bounds: Rect,
}

/// What's picked, as an ask from the selection bar reads it (ASK-030).
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    /// BOARD-131: the one live Claude session picked alone, with no written
    /// note or view beside it.
    pub into: Option<String>,
    /// Where a new session's card goes: beside what's picked.
    pub beside: Point,
    /// ASK-069: Claude can pick an answer here; not on a server board yet.
    pub answers: bool,
}

/// What an ask from the selection bar becomes (ASK-030, ASK-040).
#[derive(Debug, Clone, PartialEq)]
pub enum AskOutcome {
    /// The text, sent into the one live session picked alone.
    Into { session_id: String, text: String },
    /// ASK-040, ASK-080: Claude picks whether it's an answer in a bubble, a
    /// change to the board or a new session, its card at `at`, and the chip
    /// shows the pick.
    Pick { text: String, at: Point },
    /// ASK-069: a new session on the text, given what's picked, its card at
    /// `at`, where Claude can't answer in a bubble (a server board).
    Session { text: String, at: Point },
}

impl AskOutcome {
    /// 29 USAGE-101: the ask, as `selection_ask` counts it when it's sent;
    /// none for Claude's pick, counted once it has picked
    /// ([`ask_kind`]).
    pub fn kind(&self) -> Option<UsageKind> {
        match self {
            AskOutcome::Into { .. } => Some(UsageKind::Into),
            AskOutcome::Pick { .. } => None,
            AskOutcome::Session { .. } => Some(UsageKind::Session),
        }
    }
}

/// 29 USAGE-101: what Claude's pick (or a click on the chip while it
/// picks) ran an ask as, as `selection_ask` counts it.
pub fn ask_kind(kind: AskKind) -> UsageKind {
    match kind {
        AskKind::Answer => UsageKind::Answer,
        AskKind::Change => UsageKind::Change,
        AskKind::Session => UsageKind::Session,
    }
}

/// ASK-030, ASK-040: what an ask becomes, from its text and what's picked:
/// the one live session picked alone gets the text; anything else goes to
/// Claude's pick, Answer, Change or Session, or straight to a new session
/// beside the selection where there's no Answer or Change (ASK-069).
pub fn ask_outcome(text: &str, picked: &Picked) -> AskOutcome {
    let text = text.to_owned();
    match &picked.into {
        Some(id) => AskOutcome::Into {
            session_id: id.clone(),
            text,
        },
        None if picked.answers => AskOutcome::Pick {
            text,
            at: picked.beside,
        },
        None => AskOutcome::Session {
            text,
            at: picked.beside,
        },
    }
}

/// Where a session the bars start goes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Place {
    /// BAR-026: below the sessions picked, else in view.
    Default,
    /// ASK-031: beside what's picked. The selection stays when `keep`, so
    /// the chip stays live (ASK-044).
    Beside { at: Point, keep: bool },
    /// BUBBLE-030: on the bubble's spot, which goes as context too; the
    /// board stays where it is.
    Spot(Point),
}

fn message(err: &nodus_core::CommandError) -> String {
    err.ipc_message()
}

/// BAR-025, BAR-027, BAR-044, BAR-047: a new session's first prompt from
/// the bar, and its name: what's picked and the rails mentioned ahead of
/// the words, the pictures and files attached after them (16 CHAT-067). It's
/// named for the words' first line when there's context (else Claude names
/// it), for what it carries when there are no words.
fn first_prompt(
    context: &[ContextItem],
    mentioned: &[ContextItem],
    text: &str,
    attachments: &[CaptureAttachment],
) -> (String, Option<String>) {
    let prompt = attached_message(&with_context_and_mentions(context, mentioned, text), attachments);
    let name = (!context.is_empty()).then(|| {
        let first = text.split('\n').next().unwrap_or_default();
        if js::trim(first).is_empty() && !attachments.is_empty() {
            truncate(&carried_words(attachments), 64)
        } else {
            truncate(first, 64)
        }
    });
    (prompt, name)
}

/// ASK-020: a thing the selection bar is over when it's selected: a card
/// (archived ones in the open stack too), a note, view, shape or picture,
/// doc, rail or loose ticket; not a frame, button's pill, goal or
/// consultant.
fn pickable(n: &FlowNode) -> bool {
    n.selected
        && !n.hidden
        && matches!(
            n.kind,
            NodeKind::Card { .. }
                | NodeKind::Note { index: Some(_) }
                | NodeKind::View { .. }
                | NodeKind::Shape { .. }
                | NodeKind::Doc { .. }
                | NodeKind::Rail { .. }
                | NodeKind::Ticket { .. }
        )
}

/// ASK-021: the box round what's picked, the selected ink stroke's
/// (`stroke`) included; `None` when nothing is, and the bar doesn't show.
fn picked_box(nodes: &[FlowNode], stroke: Option<Rect>) -> Option<Rect> {
    let mut rects: Vec<Rect> = nodes.iter().filter(|n| pickable(n)).map(FlowNode::rect).collect();
    rects.extend(stroke);
    (!rects.is_empty()).then(|| super::layout::bounds_of(&rects))
}

impl BoardCanvas {
    /// BOARD-131: the session the bar sends into: the one selected card,
    /// when it's an active Claude session and no written note or view is
    /// selected with it.
    pub fn bar_into(&self) -> Option<String> {
        let board = self.board.as_ref()?;
        let cards = self.selected_cards();
        let [id] = cards.as_slice() else { return None };
        let written = self.selected_notes().iter().any(|n| {
            board
                .notes
                .iter()
                .any(|note| &note.id == n && !js::trim(&note.text).is_empty())
        });
        if written || !self.selected_views().is_empty() {
            return None;
        }
        let card = board.cards.iter().find(|c| &c.node.session_id == id)?;
        (!card.node.archived && !is_terminal(card)).then(|| id.clone())
    }

    /// BOARD-132, ASK-015: what a new session from the bar would read first,
    /// each shape, picture and ink stroke counted.
    pub fn bar_context_count(&self) -> usize {
        self.bar_context(None).1.iter().map(ContextItem::count).sum()
    }

    /// ASK-023: the count `bar_context_count` gives, and the kind of the
    /// thing counted when it's one, for the selection bar's placeholder.
    pub(crate) fn ask_context_count(&self) -> (usize, Option<Kind>) {
        let items = self.bar_context(None).1;
        let count = items.iter().map(ContextItem::count).sum();
        let one = items.iter().find(|i| i.count() > 0).and_then(|i| match i {
            ContextItem::Area { things, .. } => things.first().map(|t| t.kind),
            other => other.kind(),
        });
        (count, one.filter(|_| count == 1))
    }

    /// BAR-042, ASK-012: the shapes, pictures and ink stroke selected, as the
    /// area they take, for a session to look at (TOOL-111), each by id.
    fn selected_area(&self) -> Option<ContextItem> {
        let shapes: Vec<&nodus_domain::BoardShape> = {
            let ids = self.selected_shapes();
            self.shapes().iter().filter(|s| ids.contains(&s.id)).collect()
        };
        let stroke = self
            .overlays
            .ink
            .selected
            .as_ref()
            .and_then(|id| self.ink_strokes().into_iter().find(|s| &s.id == id));
        let mut rects: Vec<Rect> = shapes.iter().map(|s| s.rect()).collect();
        if let Some(stroke) = &stroke {
            let b = stroke_box(stroke, &fallback_width);
            rects.push(Rect {
                x: b.x,
                y: b.y,
                w: b.w,
                h: b.h,
            });
        }
        let first = *rects.first()?;
        let (x, y) = rects
            .iter()
            .fold((first.x, first.y), |(x, y), r| (x.min(r.x), y.min(r.y)));
        let right = rects.iter().map(|r| r.x + r.w).fold(f64::NEG_INFINITY, f64::max);
        let bottom = rects.iter().map(|r| r.y + r.h).fold(f64::NEG_INFINITY, f64::max);
        let pictures = shapes.iter().filter(|s| s.kind == ShapeKind::Image).count();
        let counts = [
            (pictures, "picture", "pictures"),
            (shapes.len() - pictures, "shape", "shapes"),
            (usize::from(stroke.is_some()), "ink mark", "ink marks"),
        ];
        let parts: Vec<String> = counts
            .iter()
            .filter(|(n, ..)| *n > 0)
            .map(|(n, one, many)| format!("{n} {}", if *n == 1 { one } else { many }))
            .collect();
        let what = match parts.as_slice() {
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
            [] => return None,
        };
        let mut things: Vec<Thing> = shapes
            .iter()
            .map(|s| Thing {
                kind: if s.kind.has_text() { Kind::Shape } else { Kind::Picture },
                id: s.id.clone(),
                words: if s.kind.has_text() {
                    s.text.clone()
                } else {
                    String::new()
                },
            })
            .collect();
        things.extend(stroke.map(|s| Thing {
            kind: Kind::Ink,
            id: s.id.clone(),
            words: s.text.clone().unwrap_or_default(),
        }));
        // A little room around them, so what they mark shows too.
        let pad = 40.0;
        Some(ContextItem::Area {
            what,
            things,
            x: x - pad,
            y: y - pad,
            w: right - x + pad * 2.0,
            h: bottom - y + pad * 2.0,
        })
    }

    /// BUBBLE-033: where a bubble asked, when something on the board is
    /// near enough that it may be what the user pointed at.
    fn bubble_spot(&self, at: Point) -> Option<ContextItem> {
        let area = Rect {
            x: at.x - SPOT_AREA.0 / 2.0,
            y: at.y - SPOT_AREA.1 / 2.0,
            w: SPOT_AREA.0,
            h: SPOT_AREA.1,
        };
        let meets =
            |r: Rect| r.x < area.x + area.w && area.x < r.x + r.w && r.y < area.y + area.h && area.y < r.y + r.h;
        let near = self.nodes.iter().any(|n| !n.hidden && meets(n.rect()))
            || self.ink_strokes().iter().any(|s| {
                let b = stroke_box(s, &fallback_width);
                meets(Rect {
                    x: b.x,
                    y: b.y,
                    w: b.w,
                    h: b.h,
                })
            });
        near.then_some(ContextItem::Spot {
            x: at.x,
            y: at.y,
            area: [area.x, area.y, area.w, area.h],
        })
    }

    /// The selection as context, each thing with its id, in board order
    /// (BOARD-133, BAR-025, ASK-002): the non-terminal cards (and those
    /// cards), written notes, views, docs, loose tickets, rails, the frames
    /// all of whose things are picked, the links between what's picked, and
    /// the area of the shapes, pictures and ink. `docs` are the docs' files
    /// as read, for their titles and first lines (ASK-007); none to count.
    pub(crate) fn bar_context(&self, docs: Option<&DocFiles>) -> (Vec<nodus_domain::SessionCard>, Vec<ContextItem>) {
        let Some(board) = &self.board else {
            return (Vec::new(), Vec::new());
        };
        let (card_ids, note_ids, view_ids) = (self.selected_cards(), self.selected_notes(), self.selected_views());
        let sources: Vec<nodus_domain::SessionCard> = board
            .cards
            .iter()
            .filter(|c| card_ids.contains(&c.node.session_id) && !is_terminal(c))
            .cloned()
            .collect();
        let mut items: Vec<ContextItem> = sources
            .iter()
            .map(|c| ContextItem::Session {
                id: c.node.session_id.clone(),
                title: card_title(c),
                branch: c.meta.as_ref().and_then(|m| m.git_branch.clone()),
                last_reply: c.meta.as_ref().and_then(|m| m.last_assistant_text.clone()),
                transcript: c.meta.as_ref().map(|m| m.transcript_path.clone()),
            })
            .collect();
        items.extend(
            board
                .notes
                .iter()
                .filter(|n| note_ids.contains(&n.id) && !js::trim(&n.text).is_empty())
                .map(|n| ContextItem::Note {
                    id: n.id.clone(),
                    text: n.text.clone(),
                }),
        );
        items.extend(
            board
                .views
                .iter()
                .filter(|v| view_ids.contains(&v.id))
                .map(|v| ContextItem::View {
                    id: v.id.clone(),
                    title: v.title.clone(),
                    description: v.description.clone(),
                }),
        );
        // ASK-007: a doc's title and first lines, as its card shows them.
        let doc_ids = self.selected_docs();
        items.extend(board.docs.iter().filter(|d| doc_ids.contains(&d.id)).map(|d| {
            let read = docs.and_then(|f| f.read.get(&d.id));
            ContextItem::Doc {
                id: d.id.clone(),
                title: read.map_or_else(|| file_stem(&d.path), |r| r.face.title.clone()),
                path: d.path.clone(),
                lines: read.filter(|r| r.face.readable).map(|r| opening(&r.file.text)),
            }
        }));
        // ASK-008.
        let ticket_ids = self.selected_tickets();
        items.extend(
            board
                .tickets
                .iter()
                .filter(|t| ticket_ids.contains(&t.id))
                .map(|t| ContextItem::Ticket {
                    id: t.id.clone(),
                    number: t.number,
                    title: t.title.clone(),
                    rail: board.rails.iter().find(|r| r.id == t.rail).map(|r| r.name.clone()),
                    status: status_word(t.status).to_owned(),
                }),
        );
        // ASK-009.
        let rail_ids = self.selected_ids(|k| matches!(k, NodeKind::Rail { .. }));
        items.extend(
            board
                .rails
                .iter()
                .filter(|r| rail_ids.contains(&r.id))
                .map(|r| ContextItem::Rail {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    tickets: board.tickets.iter().filter(|t| t.rail == r.id).count(),
                    job: None,
                    open: None,
                }),
        );
        // ASK-010.
        items.extend(self.picked_frames().into_iter().map(|(id, holds)| {
            ContextItem::Frame {
                name: board
                    .sections
                    .iter()
                    .find(|s| s.id == id)
                    .map(|s| s.name.clone())
                    .unwrap_or_default(),
                id,
                holds,
            }
        }));
        let area = self.selected_area();
        // ASK-011: the links both of whose ends are things picked.
        let mut picked: Vec<(Kind, &str)> = items.iter().filter_map(|i| Some((i.kind()?, i.id()?))).collect();
        if let Some(ContextItem::Area { things, .. }) = &area {
            picked.extend(things.iter().map(|t| (t.kind, t.id.as_str())));
        }
        let end = |node: Option<&str>| {
            let id = node?;
            let (kind, _) = picked.iter().find(|(_, p)| *p == id)?;
            Some(Thing {
                kind: *kind,
                id: id.to_owned(),
                words: String::new(),
            })
        };
        let links: Vec<ContextItem> = board
            .links
            .iter()
            .filter_map(|l| {
                Some(ContextItem::Link {
                    id: l.id.clone(),
                    from: end(l.from.node.as_deref())?,
                    to: end(l.to.node.as_deref())?,
                    label: l.labels().first().map(|first| first.text.clone()).unwrap_or_default(),
                })
            })
            .collect();
        items.extend(links);
        items.extend(area);
        (sources, unless_bare(items))
    }

    /// ASK-016: what goes ahead of the text sent into a session: what's
    /// picked besides it (BAR-042's area, docs, tickets, rails), with the
    /// frames and links that come with them; nothing when nothing else is
    /// picked, so a reply goes as typed.
    fn context_sent_into(&self, session_id: &str, docs: &DocFiles) -> Vec<ContextItem> {
        let mut items = self.bar_context(Some(docs)).1;
        items.retain(|i| !matches!(i, ContextItem::Session { id, .. } if id == session_id));
        unless_bare(items)
    }

    /// `submitFromBar`: true when the bar should clear (BOARD-133…BOARD-137).
    /// On a server's board what's attached goes up to the server first, and
    /// the words go with the paths there (18 SRV-253); when an upload
    /// fails nothing goes, and the toast says why.
    pub fn submit_from_bar(&mut self, submission: Submission, cx: &mut Context<'_, Self>) -> Task<bool> {
        let carried = submission.attachments().to_vec();
        if carried.is_empty() || self.bar_destination(cx) != crate::components::attach::Destination::Server {
            return self.submit_ready(submission, cx);
        }
        let nodus = self.state.read(cx).nodus.clone();
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let ready = crate::components::attach::ready_to_send(nodus, project_id, carried).await;
            let sent = this
                .update(cx, |c, cx| match ready {
                    Ok(ready) => Some(c.submit_ready(submission.carrying(ready), cx)),
                    Err(why) => {
                        c.show_toast(why, cx);
                        None
                    }
                })
                .ok()
                .flatten();
            match sent {
                Some(sent) => sent.await,
                None => false,
            }
        })
    }

    /// [`Self::submit_from_bar`] with what it carries ready to write in.
    fn submit_ready(&mut self, submission: Submission, cx: &mut Context<'_, Self>) -> Task<bool> {
        match submission {
            // MODEL-022: on the model and effort the bar's chip names.
            Submission::Session {
                text,
                mentions,
                attachments,
            } => {
                // 29 USAGE-060: the bar's new session.
                self.used(Feature::SessionNew, Via::Bar, Some(UsageKind::Claude), cx);
                let choice = self.bar_model_choice(cx);
                let mentioned = mention::context(self.board.as_ref(), &mentions);
                self.start_bar_session(
                    &text,
                    &mentioned,
                    &attachments,
                    Place::Default,
                    choice.model,
                    choice.effort,
                    cx,
                )
            }
            // BAR-042, ASK-016: what else is picked with it goes along;
            // BAR-044: and the rails mentioned; BAR-047: what's attached
            // after it, the pictures typed in as pictures (16 CHAT-068).
            Submission::Into {
                session_id,
                text,
                mentions,
                attachments,
            } => {
                let context = self.context_sent_into(&session_id, &self.state.read(cx).docs);
                let mentioned = mention::context(self.board.as_ref(), &mentions);
                let text = attached_message(&with_context_and_mentions(&context, &mentioned, &text), &attachments);
                self.send_to_session(session_id, text, cx)
            }
            // BOARD-136.
            Submission::View { text } => {
                let made = self.create_view(text, None, Via::Bar, cx);
                self.toast_view_error(made, cx)
            }
            Submission::Note { text, color } => {
                // BOARD-137.
                let spot = self.free_note_spot(self.viewport_centre(NOTE_SIZE));
                self.put_note(text, color, spot, true, Via::Bar, cx);
                Task::ready(true)
            }
        }
    }

    /// BUBBLE-030…BUBBLE-032: what the bubble made of its text, its top
    /// left on the spot it was asked at, the board left where it is: a
    /// session as the bar starts one, on the model Claude picked (Claude
    /// Code's own with none), a yellow note, or a view.
    pub fn submit_from_bubble(
        &mut self,
        text: String,
        route: Option<BubbleRoute>,
        at: Point,
        cx: &mut Context<'_, Self>,
    ) -> Task<bool> {
        // 29 USAGE-083.
        self.used(Feature::SpeakHere, Via::Ring, None, cx);
        match route {
            Some(BubbleRoute::Session(model)) => {
                self.start_bar_session(&text, &[], &[], Place::Spot(at), Some(model), None, cx)
            }
            None => self.start_bar_session(&text, &[], &[], Place::Spot(at), None, None, cx),
            Some(BubbleRoute::Note) => {
                self.put_note(text, FolderColor::Yellow, at, false, Via::Ring, cx);
                Task::ready(true)
            }
            Some(BubbleRoute::View) => {
                let made = self.create_view_at(text, at, Via::Ring, cx);
                self.toast_view_error(made, cx)
            }
        }
    }

    /// True once the view is made; a toast says why when it can't be.
    fn toast_view_error(
        &mut self,
        made: Task<Result<(), nodus_core::CommandError>>,
        cx: &mut Context<'_, Self>,
    ) -> Task<bool> {
        cx.spawn(async move |this, cx| match made.await {
            Ok(()) => true,
            Err(err) => {
                let _ = this.update(cx, |c, cx| {
                    c.show_toast(format!("Couldn't create the view: {}", message(&err)), cx);
                });
                false
            }
        })
    }

    /// A sticky note of the text at `spot`, brought into view when `follow`,
    /// counted `via` where it was asked (29 USAGE-091).
    fn put_note(
        &mut self,
        text: String,
        color: FolderColor,
        spot: Point,
        follow: bool,
        via: Via,
        cx: &mut Context<'_, Self>,
    ) {
        self.used(Feature::NoteNew, via, None, cx);
        let note = BoardNote {
            id: uuid::Uuid::new_v4().to_string(),
            text,
            color,
            x: js::round(spot.x),
            y: js::round(spot.y),
            w: None,
            h: None,
            session_id: None,
            from: None,
            from_project: None,
            from_title: None,
            created_at: crate::parity::now_ms(cx),
            extra: serde_json::Map::new(),
        };
        // BOARD-191: a note put up is a step ⌘Z takes back.
        self.recorded(cx, |c, cx| c.state.update(cx, |s, cx| s.save_note(note, cx)));
        if follow {
            self.ensure_visible(spot, NOTE_SIZE, cx);
        }
    }

    /// `startBarSession` (BOARD-133, BOARD-134): a Claude session on the
    /// prompt, expanded and in auto mode, below the selected sessions or in
    /// view; the prompt rides on it as a note, or stays as one if it can't
    /// start. Beside the selection (ASK-031), its top left is where it was
    /// told; on the bubble's spot too, and the board stays where it is.
    /// `model` and `effort` are those it runs on. `mentioned` is what the
    /// rails mentioned in the bar tell it (BAR-044), `attachments` the
    /// pictures and files dropped on it or pasted (BAR-047).
    #[allow(clippy::too_many_arguments)]
    fn start_bar_session(
        &mut self,
        text: &str,
        mentioned: &[ContextItem],
        attachments: &[CaptureAttachment],
        place: Place,
        model: Option<SessionModel>,
        effort: Option<SessionEffort>,
        cx: &mut Context<'_, Self>,
    ) -> Task<bool> {
        let started = self.start_bar_card(text, mentioned, attachments, place, model, effort, None, cx);
        cx.spawn(async move |_, _| {
            started.await;
            true
        })
    }

    /// [`Self::start_bar_session`], giving the new card's session id; none
    /// when it couldn't start (its prompt is a note then). `given` is the
    /// sessions picked and the context as an ask took them (ASK-046); with
    /// none, the selection's now.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_bar_card(
        &mut self,
        text: &str,
        mentioned: &[ContextItem],
        attachments: &[CaptureAttachment],
        place: Place,
        model: Option<SessionModel>,
        effort: Option<SessionEffort>,
        given: Option<(Vec<nodus_domain::SessionCard>, Vec<ContextItem>)>,
        cx: &mut Context<'_, Self>,
    ) -> Task<Option<String>> {
        let (sources, mut context) = given.unwrap_or_else(|| self.bar_context(Some(&self.state.read(cx).docs)));
        // ASK-031, ASK-044: the selection clears when there was context,
        // but for the selection bar's chip, which stays live with it.
        let clears = !context.is_empty() && !matches!(place, Place::Beside { keep: true, .. });
        let follow = !matches!(place, Place::Spot(_));
        let spot = match place {
            Place::Spot(at) => {
                context.extend(self.bubble_spot(at));
                at
            }
            Place::Beside { at, .. } => at,
            Place::Default => {
                let dock = self.dock();
                let preferred = if sources.is_empty() {
                    self.viewport_centre(NEW_CARD_SIZE)
                } else {
                    spot_below(&sources.iter().collect::<Vec<_>>(), dock, NEW_CARD_SIZE)
                };
                let mut obstacles = card_obstacles(self.cards(), &[]);
                obstacles.extend(self.notes_in_the_way());
                find_free_spot(preferred, &obstacles, Some(dock), NEW_CARD_SIZE)
            }
        };
        let pos = Point {
            x: js::round(spot.x),
            y: js::round(spot.y),
        };
        // BAR-047: the note keeps what's attached too, so nothing is lost
        // when the session can't start (BAR-028).
        let note = BoardNote {
            id: uuid::Uuid::new_v4().to_string(),
            text: attached_message(text, attachments),
            color: FolderColor::Yellow,
            x: pos.x,
            y: pos.y,
            w: None,
            h: None,
            session_id: None,
            from: None,
            from_project: None,
            from_title: None,
            created_at: crate::parity::now_ms(cx),
            extra: serde_json::Map::new(),
        };
        // Its prompt opens with the context, so it's named for what was asked.
        let (prompt, name) = first_prompt(&context, mentioned, text, attachments);
        let opts = CreateSessionOptions {
            x: pos.x,
            y: pos.y,
            initial_prompt: Some(prompt),
            parents: (!sources.is_empty()).then(|| sources.iter().map(|c| c.node.session_id.clone()).collect()),
            name,
            expanded: Some(true),
            auto_mode: Some(true),
            model: model.map(|m| m.as_str().to_owned()),
            effort: effort.map(|e| e.as_str().to_owned()),
            ..CreateSessionOptions::default()
        };
        let nodus = self.state.read(cx).nodus.clone();
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let created =
                crate::board::on_core(&rt, async move { nodus.sessions().create(&project_id, &opts).await }).await;
            this.update(cx, |c, cx| match created {
                Ok(card) => {
                    // 29 USAGE-032: a prompt the core didn't send itself.
                    c.nodus(cx).usage().prompted();
                    let id = card.node.session_id.clone();
                    c.state.update(cx, |s, cx| {
                        s.upsert_card(card, cx);
                        s.save_note(
                            BoardNote {
                                session_id: Some(id.clone()),
                                ..note
                            },
                            cx,
                        );
                    });
                    if clears {
                        c.clear_selection(cx);
                    }
                    if follow {
                        c.ensure_visible(pos, NEW_CARD_SIZE, cx);
                    }
                    Some(id)
                }
                Err(err) => {
                    c.state.update(cx, |s, cx| s.save_note(note, cx));
                    if follow {
                        c.ensure_visible(pos, NOTE_SIZE, cx);
                    }
                    c.show_toast(
                        format!(
                            "Couldn't start a session, so your prompt is on a note: {}",
                            message(&err)
                        ),
                        cx,
                    );
                    None
                }
            })
            .ok()
            .flatten()
        })
    }

    /// `sendToSession` (BOARD-135).
    fn send_to_session(&mut self, session_id: String, text: String, cx: &mut Context<'_, Self>) -> Task<bool> {
        let card = self.cards().iter().find(|c| c.node.session_id == session_id).cloned();
        let Some(card) = card.filter(|c| !c.node.archived) else {
            self.show_toast("That session is no longer on the board.".to_owned(), cx);
            return Task::ready(false);
        };
        // Return would answer its question, so it's shown for that instead.
        if card.status == SessionStatus::Waiting {
            self.show_toast(
                format!(
                    "“{}” is waiting for your answer. Answer it, then send this.",
                    card_title(&card)
                ),
                cx,
            );
            self.open_card(&session_id, cx);
            return Task::ready(false);
        }
        let nodus = self.state.read(cx).nodus.clone();
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let sent = crate::board::on_core(&rt, {
                let session_id = session_id.clone();
                async move { nodus.sessions().send(&project_id, &session_id, &text).await }
            })
            .await;
            this.update(cx, |c, cx| match sent {
                Ok(()) => {
                    let at = Point {
                        x: card.node.x,
                        y: card.node.y,
                    };
                    c.ensure_visible(at, card_size(&card), cx);
                    true
                }
                Err(err) => {
                    c.show_toast(format!("Couldn't send it: {}", message(&err)), cx);
                    false
                }
            })
            .unwrap_or(false)
        })
    }

    /// SEL-001, ASK-020: the selection bar shows over what's picked, one
    /// thing too: cards (archived ones in the open stack included), notes,
    /// views, shapes, pictures, docs, rails, loose tickets and an ink
    /// stroke. Not while something is dragged, a marquee or a pan is under
    /// way, a tool other than the Pointer is out, words are being written,
    /// the merge dialog is open, a link is selected (LINK-030's bar is up)
    /// or the board is read-only; nor over a lone shape with words, which
    /// has its own bar (SHAPE-070) until its ✦ asks (ASK-033). `None` then.
    /// Its buttons call [`Self::start_merge`] and `archive_cards` with
    /// [`Self::selected_cards`], `group_things` (or `ungroup_things`) and
    /// `frame_things` with `selected_things`.
    pub fn selection_bar(&self) -> Option<SelectionCounts> {
        let counts = self.selection_picked()?;
        // SHAPE-070: a lone shape with words keeps its style bar, until its
        // ✦ turns it into the field.
        (counts.shape.is_none() || counts.shape == self.overlays.ask.shape).then_some(counts)
    }

    /// What the selection bar would be over, while it can show, a lone
    /// shape with words included (`shape`).
    pub(crate) fn selection_picked(&self) -> Option<SelectionCounts> {
        let ink = &self.overlays.ink;
        // ASK-034: never with a rail's add bar (23 TICKET-010).
        if self.merge.is_some()
            || self.read_only()
            || self.renaming.is_some()
            || self.rails.add.is_some()
            || self.rails.pending_add.is_some()
            || ink.tool != crate::board::overlays::ink::InkTool::Select
            || ink.busy()
            || ink.menu.is_some()
            || ink.link.is_some()
            || self.gesture_under_way()
        {
            return None;
        }
        let picked: Vec<&FlowNode> = self.nodes.iter().filter(|n| pickable(n)).collect();
        let stroke = ink
            .selected
            .as_ref()
            .and_then(|id| self.ink_strokes().into_iter().find(|s| &s.id == id));
        let stroke_rect = stroke.as_ref().map(|s| {
            let b = stroke_box(s, &fallback_width);
            Rect {
                x: b.x,
                y: b.y,
                w: b.w,
                h: b.h,
            }
        });
        let bounds = picked_box(&self.nodes, stroke_rect)?;
        let lone_shape = match (picked.as_slice(), &stroke) {
            ([one], None) if matches!(one.kind, NodeKind::Shape { .. }) => {
                self.shape(&one.id).filter(|s| s.kind.has_text()).map(|s| s.id.clone())
            }
            _ => None,
        };
        let selected = self.selected_cards();
        let things = self.selected_things();
        let cards: Vec<&nodus_domain::SessionCard> = self
            .cards()
            .iter()
            .filter(|c| selected.contains(&c.node.session_id))
            .collect();
        Some(SelectionCounts {
            things: things.len(),
            sessions_only: stroke.is_none()
                && picked.iter().all(|n| matches!(n.kind, NodeKind::Card { .. }))
                && cards.iter().any(|c| !is_terminal(c)),
            active_count: cards.iter().filter(|c| !c.node.archived && !is_terminal(c)).count(),
            one_group: self.exactly_one_group(&things).is_some(),
            shape: lone_shape,
            bounds,
        })
    }

    /// ASK-030: what's picked, as an ask reads it: the session it would
    /// send into, and where a new session's card would go, beside `bounds`
    /// (what's picked) and clear of what's on the board.
    pub(crate) fn picked(&self, bounds: Rect, cx: &gpui::App) -> Picked {
        let obstacles: Vec<Rect> = self
            .nodes
            .iter()
            .filter(|n| {
                !n.hidden
                    && !matches!(
                        n.kind,
                        NodeKind::Section { .. } | NodeKind::Archive { .. } | NodeKind::Pad
                    )
            })
            .map(FlowNode::rect)
            .collect();
        let beside = nodus_board::geometry::find_spot_beside(
            bounds,
            NEW_CARD_SIZE,
            &obstacles,
            Some(self.dock()),
            nodus_board::geometry::GAP,
        );
        Picked {
            into: self.bar_into(),
            beside,
            // ASK-069: not on a server board yet.
            answers: !self.on_server(cx),
        }
    }

    /// ASK-043: what's picked, as a key that changes when the selection
    /// does: the ids of what the selection bar is over, and the ink stroke.
    pub(crate) fn selection_key(&self) -> Vec<String> {
        let mut key: Vec<String> = self
            .nodes
            .iter()
            .filter(|n| pickable(n))
            .map(|n| n.id.clone())
            .collect();
        key.extend(self.overlays.ink.selected.iter().map(|s| format!("ink:{s}")));
        key.sort();
        key
    }

    /// The model and effort Settings give new sessions (MODEL-022).
    pub(crate) fn settings_model(&self, cx: &gpui::App) -> (Option<SessionModel>, Option<SessionEffort>) {
        let settings = self.state.read(cx).settings.as_ref();
        (
            settings.and_then(nodus_domain::AppSettings::session_model),
            settings.and_then(nodus_domain::AppSettings::session_effort),
        )
    }

    /// ASK-030, ASK-031, ASK-040: Return in the selection bar's field. True
    /// when its text should clear. Counted as it's sent, or once Claude
    /// has picked (29 USAGE-101).
    pub fn submit_ask(&mut self, text: &str, bounds: Rect, cx: &mut Context<'_, Self>) -> Task<bool> {
        let outcome = ask_outcome(text, &self.picked(bounds, cx));
        if let Some(kind) = outcome.kind() {
            self.used(Feature::SelectionAsk, Via::Selection, Some(kind), cx);
        }
        match outcome {
            AskOutcome::Into { session_id, text } => self.submit_from_bar(
                Submission::Into {
                    session_id,
                    text,
                    mentions: Vec::new(),
                    attachments: Vec::new(),
                },
                cx,
            ),
            AskOutcome::Pick { text, at } => {
                self.pick_ask(text, bounds, at, cx);
                Task::ready(true)
            }
            AskOutcome::Session { text, at } => {
                let (model, effort) = self.settings_model(cx);
                self.start_bar_session(&text, &[], &[], Place::Beside { at, keep: false }, model, effort, cx)
            }
        }
    }

    // ---- the merge dialog ------------------------------------------------------------

    /// `startMerge` (BOARD-109): the non-terminal cards among `ids`, and the
    /// focus a search gave; none → nothing. The merge dialog (spec 11) opens
    /// on [`Self::merge`].
    pub fn start_merge(&mut self, ids: &[String], focus: Option<&str>, cx: &mut Context<'_, Self>) {
        let sources: Vec<MergeSource> = ids
            .iter()
            .filter_map(|id| self.cards().iter().find(|c| &c.node.session_id == id))
            .filter(|c| !is_terminal(c))
            .map(|c| MergeSource {
                session_id: c.node.session_id.clone(),
                title: card_title(c),
            })
            .collect();
        if sources.is_empty() {
            return;
        }
        // 29 USAGE-080.
        self.used(Feature::BarSend, Via::Bar, Some(UsageKind::Merge), cx);
        self.merge_focus = focus.map(js::trim).filter(|f| !f.is_empty()).map(str::to_owned);
        self.merge = Some(sources);
        cx.notify();
    }

    /// The merge dialog closed without starting anything.
    pub fn close_merge(&mut self, cx: &mut Context<'_, Self>) {
        self.merge = None;
        self.merge_focus = None;
        cx.notify();
    }

    /// `onMergeStart` (BOARD-108): the new session goes below its sources
    /// (or where a new session would), clear of everything; then the dialog
    /// closes, the selection clears and its window opens. Errors go back to
    /// the dialog.
    pub fn merge_start(
        &mut self,
        start: MergeStart,
        cx: &mut Context<'_, Self>,
    ) -> Task<Result<(), nodus_core::CommandError>> {
        let dock = self.dock();
        let all = self.cards().to_vec();
        let sources: Vec<&nodus_domain::SessionCard> = all
            .iter()
            .filter(|c| self.merge.iter().flatten().any(|s| s.session_id == c.node.session_id))
            .collect();
        let others = self.notes_in_the_way();
        let preferred = if sources.is_empty() {
            spot_for_new_session(dock, &all, NEW_CARD_SIZE, &others)
        } else {
            spot_below(&sources, dock, NEW_CARD_SIZE)
        };
        let mut obstacles = card_obstacles(&all, &[]);
        obstacles.extend(others);
        let spot = find_free_spot(preferred, &obstacles, Some(dock), NEW_CARD_SIZE);
        let pos = Point {
            x: js::round(spot.x),
            y: js::round(spot.y),
        };
        let opts = CreateSessionOptions {
            x: pos.x,
            y: pos.y,
            name: Some(start.name),
            initial_prompt: Some(start.initial_prompt),
            parents: Some(start.parents),
            ..CreateSessionOptions::default()
        };
        let nodus = self.state.read(cx).nodus.clone();
        let rt = crate::board::core_rt(cx);
        let project_id = self.project_id.clone();
        cx.spawn(async move |this, cx| {
            let card =
                crate::board::on_core(&rt, async move { nodus.sessions().create(&project_id, &opts).await }).await?;
            let _ = this.update(cx, |c, cx| {
                let id = card.node.session_id.clone();
                c.state.update(cx, |s, cx| s.upsert_card(card, cx));
                c.close_merge(cx);
                c.clear_selection(cx);
                c.ensure_visible(pos, NEW_CARD_SIZE, cx);
                c.state.update(cx, |s, cx| s.open_terminal(&id, cx));
            });
            Ok(())
        })
    }

    // ---- ⌘K search and the New view dialog ---------------------------------------------

    /// Opens ⌘K search (BOARD-157, BOARD-171; spec 11 draws it), counted
    /// `via` where it was asked (29 USAGE-069).
    pub fn open_search(&mut self, via: Via, cx: &mut Context<'_, Self>) {
        self.used(Feature::Search, via, None, cx);
        self.search_open = true;
        cx.notify();
    }

    pub fn close_search(&mut self, cx: &mut Context<'_, Self>) {
        self.search_open = false;
        cx.notify();
    }

    /// Search's query, kept between openings (BOARD-145).
    pub fn set_search_query(&mut self, query: String, cx: &mut Context<'_, Self>) {
        self.search_query = query;
        cx.notify();
    }

    /// Search's `onStart` (BOARD-145): a merge of those sessions, focused
    /// on the query.
    pub fn search_start(&mut self, ids: &[String], cx: &mut Context<'_, Self>) {
        self.search_open = false;
        let query = self.search_query.clone();
        self.start_merge(ids, Some(&query), cx);
    }

    /// The New view dialog (BOARD-144; spec 04 draws it): centred on a flow
    /// point (the pane menu) or in view (the New grid); the view it makes is
    /// counted `via` where it was opened (29 USAGE-110).
    pub fn open_view_dialog(&mut self, at: Option<Point>, via: Via, cx: &mut Context<'_, Self>) {
        self.view_dialog = Some((at, via));
        cx.notify();
    }

    pub fn close_view_dialog(&mut self, cx: &mut Context<'_, Self>) {
        self.view_dialog = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use nodus_board::geometry::Size;

    use super::*;

    fn node(id: &str, kind: NodeKind, (x, y, w, h): (f64, f64, f64, f64), selected: bool) -> FlowNode {
        FlowNode {
            id: id.into(),
            kind,
            position: Point { x, y },
            size: Size { w, h },
            hidden: false,
            z: 0,
            draggable: true,
            selectable: true,
            selected,
            dragging: false,
            clip: None,
        }
    }

    fn note(id: &str, x: f64, y: f64, selected: bool) -> FlowNode {
        node(id, NodeKind::Note { index: Some(0) }, (x, y, 216.0, 216.0), selected)
    }

    #[test]
    fn ask_020_the_bar_shows_for_one_thing_picked() {
        let nodes = vec![note("a", 100.0, 50.0, true), note("b", 900.0, 50.0, false)];
        assert_eq!(
            picked_box(&nodes, None),
            Some(Rect {
                x: 100.0,
                y: 50.0,
                w: 216.0,
                h: 216.0
            })
        );
        // A lone ink stroke too.
        let stroke = Rect {
            x: 10.0,
            y: 20.0,
            w: 30.0,
            h: 40.0,
        };
        assert_eq!(picked_box(&[note("b", 900.0, 50.0, false)], Some(stroke)), Some(stroke));
    }

    #[test]
    fn ask_020_nothing_picked_no_bar() {
        let pill = node("t", NodeKind::Tile { index: 0 }, (0.0, 0.0, 96.0, 32.0), true);
        let pad = node("p", NodeKind::Note { index: None }, (0.0, 0.0, 216.0, 216.0), true);
        let mut hidden = note("h", 0.0, 0.0, true);
        hidden.hidden = true;
        assert_eq!(picked_box(&[note("a", 0.0, 0.0, false)], None), None);
        assert_eq!(
            picked_box(&[pill, pad, hidden], None),
            None,
            "a button's pill, the pad, a hidden note"
        );
    }

    #[test]
    fn ask_021_the_box_is_round_all_that_is_picked() {
        let card = NodeKind::Card {
            index: 0,
            stack: None,
            matched: None,
        };
        let nodes = vec![
            note("a", 100.0, 50.0, true),
            node("c", card, (400.0, 300.0, 320.0, 200.0), true),
            node("r", NodeKind::Rail { index: 0 }, (-200.0, 0.0, 100.0, 100.0), false),
        ];
        assert_eq!(
            picked_box(&nodes, None),
            Some(Rect {
                x: 100.0,
                y: 50.0,
                w: 620.0,
                h: 450.0
            })
        );
    }

    #[test]
    fn ask_030_one_live_session_alone_gets_the_text() {
        let picked = Picked {
            into: Some("s1".into()),
            beside: Point { x: 10.0, y: 20.0 },
            answers: true,
        };
        assert_eq!(
            ask_outcome("why red?", &picked),
            AskOutcome::Into {
                session_id: "s1".into(),
                text: "why red?".into()
            }
        );
    }

    #[test]
    fn ask_040_else_claude_picks_what_it_becomes() {
        let mut picked = Picked {
            into: None,
            beside: Point { x: 10.0, y: 20.0 },
            answers: true,
        };
        assert_eq!(
            ask_outcome("tidy these", &picked),
            AskOutcome::Pick {
                text: "tidy these".into(),
                at: Point { x: 10.0, y: 20.0 }
            }
        );
        // ASK-069: on a server board, a new session beside what's picked.
        picked.answers = false;
        assert_eq!(
            ask_outcome("tidy these", &picked),
            AskOutcome::Session {
                text: "tidy these".into(),
                at: Point { x: 10.0, y: 20.0 }
            }
        );
    }

    /// BAR-047: a bar prompt's picture and file reach the new session's
    /// first prompt after its words, and after what's picked ahead of
    /// them; with no words the block is the prompt, named for what it
    /// carries. The block reads back as the composer's (16 CHAT-067), so
    /// the chat shows it as chips and a live session gets the picture
    /// pasted as one.
    #[test]
    fn bar_047_what_is_attached_reaches_the_first_prompt() {
        use nodus_domain::{FileAttachment, ImageAttachment};
        let image = CaptureAttachment::Image(ImageAttachment {
            path: "/data/captures/5f1c.png".into(),
            thumb: "data:image/png;base64,AA==".into(),
            copied: None,
        });
        let file = CaptureAttachment::File(FileAttachment {
            path: "/Users/me/Desktop/checkout-errors.log".into(),
            name: "checkout-errors.log".into(),
            size: 42,
        });
        let both = [image, file];
        let block =
            "Attached:\n- An image: `/data/captures/5f1c.png`\n- A file: `/Users/me/Desktop/checkout-errors.log`";

        let (prompt, name) = first_prompt(&[], &[], "What's wrong in these?", &both);
        assert_eq!(prompt, format!("What's wrong in these?\n\n{block}"));
        assert_eq!(name, None, "no context: Claude names it");
        assert_eq!(nodus_domain::attached_images(&prompt), ["/data/captures/5f1c.png"]);
        let shown = nodus_domain::shown_message(&prompt);
        assert_eq!(shown.words, "What's wrong in these?");
        assert_eq!(shown.attachments.len(), 2);

        // With a note picked: the context, the words, then the block.
        let picked = [ContextItem::Note {
            id: "n1".into(),
            text: "Checkout total is wrong".into(),
        }];
        let (prompt, name) = first_prompt(&picked, &[], "Fix it", &both);
        assert_eq!(
            prompt,
            format!("{}\n\n{block}", nodus_board::compose::with_context(&picked, "Fix it"))
        );
        assert_eq!(name.as_deref(), Some("Fix it"));

        // Nothing typed.
        let (prompt, name) = first_prompt(&picked, &[], "", &both);
        assert!(prompt.ends_with(&format!("---\n\n{block}")), "{prompt}");
        assert_eq!(name.as_deref(), Some("1 image, 1 file"));
        assert_eq!(first_prompt(&[], &[], "", &both).0, block);

        // Nothing attached: as before.
        assert_eq!(
            first_prompt(&picked, &[], "Fix it", &[]),
            (
                nodus_board::compose::with_context(&picked, "Fix it"),
                Some("Fix it".to_owned())
            )
        );
    }
}
