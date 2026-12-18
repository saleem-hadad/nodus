//! A doc's comments (spec 24, DOC-110…DOC-116): the margin at the open
//! doc's right, 250 wide, with its threads in the order of their words;
//! a new thread from the selection bar's `Comment`; replies and `Resolve`;
//! and a comment or a reply that mentions `@Claude` asking the doc's
//! Claude, whose reply comes into the thread. Comments are kept with the
//! board, never in the file. One margin per doc while the app runs, as its
//! editor is ([`margin`]): the open doc on the board and its pane draw it.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::component::Sizable as _;
use gpui::component::input::{Enter, InputEvent, Textarea, TextareaState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, ElementId, Entity, FontWeight, Global, HighlightStyle,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render, Rgba, ScrollEvent,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription, Window, div, px,
};
use nodus_core::Nodus;
use nodus_domain::{
    CLAUDE_READING, COMMENT_PLACEHOLDER, DocAnchor, DocAsk, DocBy, DocComment, FolderColor, MARGIN_TITLE,
    REPLY_PLACEHOLDER, RESOLVE_TOOLTIP, WORDS_GONE, claude_mentions, find_anchor, js, mentions_claude,
};

use super::editor::DocEditor;
use crate::components::folder_icon::folder_hues;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::state::AppState;
use crate::theme::tokens::{Tokens, shadow};
use crate::theme::{self, ai};
use crate::units::fu;
use crate::usage::{Feature, Via};

/// DOC-111: the yellow notes tone, the bar beside a thread's words and,
/// at 28%, their background in the text.
pub const NOTE_TONE: Rgba = folder_hues(FolderColor::Yellow).back_top;
/// DOC-111: a thread's words in the text.
pub const WORDS_TINT: f32 = 0.28;
/// DOC-111: how long a thread stays ringed after a click on its words.
const RING_FOR: Duration = Duration::from_millis(1600);
/// DOC-111: a thread's card.
const CARD_RADIUS: f32 = 8.0;
/// DOC-111: `Resolve`.
const RESOLVE_BUTTON: f32 = 24.0;

/// A thread being written (DOC-112): the words it's on, and its field.
struct Draft {
    anchor: DocAnchor,
    field: Entity<TextareaState>,
    _subscription: Subscription,
}

/// A thread's `Reply…` field.
struct ReplyField {
    field: Entity<TextareaState>,
    _subscription: Subscription,
}

/// What the margin holds in the order it shows them.
enum Item {
    Thread(DocComment, Option<Range<usize>>),
    Draft,
}

/// A doc's comment margin.
pub struct CommentMargin {
    pub doc_id: String,
    project_id: String,
    state: Entity<AppState>,
    editor: Entity<DocEditor>,
    nodus: Nodus,
    draft: Option<Draft>,
    replies: HashMap<String, ReplyField>,
    /// DOC-111: the thread a click on its words rang, and when.
    ring: Option<(String, Instant)>,
    /// The thread (or `None`, the draft) to scroll into view next.
    reveal: Option<Option<String>>,
    /// DOC-113: threads sent to its Claude whose ask hasn't been answered
    /// yet; the core says which wait for its reply after that.
    asking: HashSet<String>,
    /// A post on its way.
    posting: bool,
    scroll: ScrollHandle,
    /// Each card's thread's id as last drawn (`draft` for the one being
    /// written), in order (for the test driver).
    drawn: Rc<RefCell<Vec<String>>>,
    _subscriptions: Vec<Subscription>,
}

/// Each doc's margin, by doc id, while the app runs.
#[derive(Default)]
struct DocMargins(HashMap<String, Entity<CommentMargin>>);

impl Global for DocMargins {}

/// The doc's comment margin, made the first time it's asked for.
pub fn margin(
    doc_id: &str,
    project_id: &str,
    editor: &Entity<DocEditor>,
    state: &Entity<AppState>,
    cx: &mut App,
) -> Entity<CommentMargin> {
    if let Some(margin) = find(doc_id, cx) {
        return margin;
    }
    let margin = cx.new(|cx| CommentMargin::new(doc_id, project_id, editor.clone(), state.clone(), cx));
    cx.default_global::<DocMargins>()
        .0
        .insert(doc_id.to_owned(), margin.clone());
    margin
}

/// The doc's comment margin, if it has been made.
pub fn find(doc_id: &str, cx: &App) -> Option<Entity<CommentMargin>> {
    cx.try_global::<DocMargins>()?.0.get(doc_id).cloned()
}

/// DOC-027: the doc left the board: its margin is let go.
pub fn forget(doc_id: &str, cx: &mut App) {
    if cx.try_global::<DocMargins>().is_some_and(|m| m.0.contains_key(doc_id)) {
        cx.default_global::<DocMargins>().0.remove(doc_id);
    }
}

/// DOC-111: a click on a thread's words in the text: the margin scrolls to
/// it and rings it.
pub fn show_thread(doc_id: &str, comment_id: &str, cx: &mut App) {
    if let Some(margin) = find(doc_id, cx) {
        let id = comment_id.to_owned();
        margin.update(cx, |m, cx| m.ring(id, cx));
    }
}

impl CommentMargin {
    fn new(
        doc_id: &str,
        project_id: &str,
        editor: Entity<DocEditor>,
        state: Entity<AppState>,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let nodus = state.read(cx).nodus.clone();
        let subscriptions = vec![
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.observe(&editor, |_, _, cx| cx.notify()),
        ];
        Self {
            doc_id: doc_id.to_owned(),
            project_id: project_id.to_owned(),
            state,
            editor,
            nodus,
            draft: None,
            replies: HashMap::new(),
            ring: None,
            reveal: None,
            asking: HashSet::new(),
            posting: false,
            scroll: ScrollHandle::new(),
            drawn: Rc::default(),
            _subscriptions: subscriptions,
        }
    }

    /// Each card as last drawn, in order: its thread's id (`draft` for the
    /// one being written) and its box in the window.
    pub fn drawn(&self) -> Vec<(String, Bounds<Pixels>)> {
        let offset = self.scroll.offset();
        self.drawn
            .borrow()
            .iter()
            .enumerate()
            .filter_map(|(i, id)| {
                let b = self.scroll.bounds_for_item(i)?;
                Some((id.clone(), Bounds::new(b.origin + offset, b.size)))
            })
            .collect()
    }

    /// The doc's threads, as the board has them now.
    fn comments(&self, cx: &App) -> Vec<DocComment> {
        self.state
            .read(cx)
            .board
            .as_ref()
            .and_then(|b| b.docs.iter().find(|d| d.id == self.doc_id))
            .map(|d| d.comments.clone())
            .unwrap_or_default()
    }

    /// Whether a thread is being written (for the test driver).
    pub fn drafting(&self) -> bool {
        self.draft.is_some()
    }

    /// The thread that's ringed now, if one is (for the test driver).
    pub fn ringed(&self) -> Option<&str> {
        self.ring
            .as_ref()
            .filter(|(_, at)| at.elapsed() < RING_FOR)
            .map(|(id, _)| id.as_str())
    }

    /// DOC-113: the threads waiting for its Claude's reply.
    pub fn awaiting(&self) -> HashSet<String> {
        let mut waiting: HashSet<String> = self
            .nodus
            .docs()
            .awaiting(&self.project_id, &self.doc_id)
            .into_iter()
            .collect();
        waiting.extend(self.asking.iter().cloned());
        waiting
    }

    /// DOC-111: rings a thread for a moment and scrolls it into view.
    fn ring(&mut self, id: String, cx: &mut Context<'_, Self>) {
        self.reveal = Some(Some(id.clone()));
        self.ring = Some((id, Instant::now()));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RING_FOR).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// DOC-112: a new thread on `anchor`'s words, its field taking the
    /// keyboard. One being written already gives way to it.
    pub fn start_draft(&mut self, anchor: DocAnchor, window: &mut Window, cx: &mut Context<'_, Self>) {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 8)
                .placeholder(COMMENT_PLACEHOLDER)
                .context_menu(false)
        });
        let subscription = cx.subscribe_in(&field, window, |_, _, e: &InputEvent, _, cx| {
            if let InputEvent::Change = e {
                cx.notify();
            }
        });
        field.update(cx, |f, cx| f.focus(window, cx));
        self.draft = Some(Draft {
            anchor,
            field,
            _subscription: subscription,
        });
        self.reveal = Some(None);
        let doc_id = self.doc_id.clone();
        self.state.update(cx, |s, cx| s.set_drafting(&doc_id, true, cx));
        cx.notify();
    }

    /// DOC-112: Esc or `Cancel`: the thread being written goes, and the
    /// keyboard goes back to the text.
    fn drop_draft(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.draft.take().is_some() {
            let doc_id = self.doc_id.clone();
            self.state.update(cx, |s, cx| s.set_drafting(&doc_id, false, cx));
            self.give_back_keyboard(window, cx);
            cx.notify();
        }
    }

    fn give_back_keyboard(&self, window: &mut Window, cx: &mut App) {
        let focus = self.editor.read(cx).focus.clone();
        window.focus(&focus, cx);
    }

    /// DOC-112: ⌘Return or `Comment`: the thread is posted (`docs:comment`),
    /// nothing when it's empty, and sent to its Claude when it mentions
    /// `@Claude` (DOC-113). Counted once posted (29 USAGE-115).
    fn post_draft(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(draft) = &self.draft else { return };
        let text = js::trim(&draft.field.read(cx).value()).to_owned();
        if text.is_empty() || self.posting {
            return;
        }
        self.posting = true;
        let anchor = draft.anchor.clone();
        let (nodus, project_id, doc_id) = (self.nodus.clone(), self.project_id.clone(), self.doc_id.clone());
        let rt = crate::runtime::core_rt(cx);
        cx.spawn_in(window, async move |this, cx| {
            let said = text.clone();
            let posted = crate::runtime::on_core(&rt, async move {
                nodus.docs().comment(&project_id, &doc_id, &anchor, &said).await
            })
            .await;
            let _ = this.update_in(cx, |m, window, cx| {
                m.posting = false;
                match posted {
                    Ok(comment) => {
                        crate::usage::used(&m.nodus, Some(&m.project_id), Feature::DocComment, Via::Doc, None);
                        m.draft = None;
                        let (doc_id, id) = (m.doc_id.clone(), comment.id.clone());
                        let thread = comment.clone();
                        m.state.update(cx, |s, cx| {
                            s.set_drafting(&doc_id, false, cx);
                            s.put_comment(&doc_id, &id, Some(thread), cx);
                        });
                        m.reveal = Some(Some(id));
                        if mentions_claude(&text) {
                            m.ask_claude(&comment, cx);
                        }
                        m.give_back_keyboard(window, cx);
                    }
                    Err(err) => m.tell(err.message, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// DOC-112: Return in a `Reply…` field: the reply is posted
    /// (`docs:reply`), and sent to its Claude when it mentions `@Claude`.
    /// Counted once posted (29 USAGE-115).
    fn post_reply(&mut self, comment_id: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(reply) = self.replies.get(comment_id) else {
            return;
        };
        let field = reply.field.clone();
        let text = js::trim(&field.read(cx).value()).to_owned();
        if text.is_empty() {
            return;
        }
        let (nodus, project_id, doc_id, id) = (
            self.nodus.clone(),
            self.project_id.clone(),
            self.doc_id.clone(),
            comment_id.to_owned(),
        );
        let rt = crate::runtime::core_rt(cx);
        cx.spawn_in(window, async move |this, cx| {
            let said = text.clone();
            let posted = crate::runtime::on_core(&rt, async move {
                nodus.docs().reply(&project_id, &doc_id, &id, &said).await
            })
            .await;
            let _ = this.update_in(cx, |m, window, cx| {
                match posted {
                    Ok(thread) => {
                        crate::usage::used(&m.nodus, Some(&m.project_id), Feature::DocComment, Via::Doc, None);
                        field.update(cx, |f, cx| f.set_value("", window, cx));
                        let (doc_id, id) = (m.doc_id.clone(), thread.id.clone());
                        let put = thread.clone();
                        m.state.update(cx, |s, cx| s.put_comment(&doc_id, &id, Some(put), cx));
                        if mentions_claude(&text) {
                            m.ask_claude(&thread, cx);
                        }
                    }
                    Err(err) => m.tell(err.message, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// DOC-116: `Resolve`: the thread goes (`docs:resolve`).
    fn resolve(&mut self, comment_id: &str, cx: &mut Context<'_, Self>) {
        let (nodus, project_id, doc_id, id) = (
            self.nodus.clone(),
            self.project_id.clone(),
            self.doc_id.clone(),
            comment_id.to_owned(),
        );
        let rt = crate::runtime::core_rt(cx);
        cx.spawn(async move |this, cx| {
            let asked = id.clone();
            let resolved =
                crate::runtime::on_core(
                    &rt,
                    async move { nodus.docs().resolve(&project_id, &doc_id, &asked).await },
                )
                .await;
            let _ = this.update(cx, |m, cx| {
                match resolved {
                    Ok(()) => {
                        m.replies.remove(&id);
                        let doc_id = m.doc_id.clone();
                        m.state.update(cx, |s, cx| s.put_comment(&doc_id, &id, None, cx));
                    }
                    Err(err) => m.tell(err.message, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// DOC-113: the thread goes to the doc's Claude (`docs:ask`), as an ask
    /// from the text does: its changes are one step, with the flag on its
    /// words' line while it works.
    fn ask_claude(&mut self, comment: &DocComment, cx: &mut Context<'_, Self>) {
        let line = {
            let editor = self.editor.read(cx);
            find_anchor(editor.text(), &comment.anchor).map(|r| editor.text()[..r.start].matches('\n').count())
        };
        let id = comment.id.clone();
        self.asking.insert(id.clone());
        let (n, text) = self.editor.update(cx, |e, cx| e.begin_ask(line, false, cx));
        let (nodus, project_id, doc_id) = (self.nodus.clone(), self.project_id.clone(), self.doc_id.clone());
        let ask = DocAsk::Comment { comment_id: id.clone() };
        let rt = crate::runtime::core_rt(cx);
        cx.spawn(async move |this, cx| {
            let asked =
                crate::runtime::on_core(
                    &rt,
                    async move { nodus.docs().ask(&project_id, &doc_id, &ask, &text).await },
                )
                .await;
            let _ = this.update(cx, |m, cx| {
                m.asking.remove(&id);
                m.editor.update(cx, |e, cx| e.asked(n, asked, cx));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Says something on the doc's message line (DOC-033).
    fn tell(&self, text: String, cx: &mut App) {
        self.editor.update(cx, |e, cx| e.tell(text, cx));
    }

    /// A thread's `Reply…` field, made the first time it's drawn.
    fn reply_field(
        &mut self,
        comment_id: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Entity<TextareaState> {
        if let Some(reply) = self.replies.get(comment_id) {
            return reply.field.clone();
        }
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .submit_on_enter(true)
                .placeholder(REPLY_PLACEHOLDER)
                .context_menu(false)
        });
        let id = comment_id.to_owned();
        let subscription = cx.subscribe_in(&field, window, move |m, _, e: &InputEvent, window, cx| match e {
            // DOC-112: Return posts it; ⇧Return starts a new line.
            InputEvent::PressEnter { shift: false, .. } => m.post_reply(&id, window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self.replies.insert(
            comment_id.to_owned(),
            ReplyField {
                field: field.clone(),
                _subscription: subscription,
            },
        );
        field
    }

    /// What the margin shows, in order: the threads by their words, gone
    /// ones last, and the thread being written at its place among them.
    fn items(&self, cx: &App) -> Vec<Item> {
        let comments = self.comments(cx);
        let editor = self.editor.read(cx);
        let mut items: Vec<Item> = editor
            .comment_spots(cx)
            .iter()
            .filter_map(|(id, at)| {
                let c = comments.iter().find(|c| &c.id == id)?;
                Some(Item::Thread(c.clone(), at.clone()))
            })
            .collect();
        if let Some(draft) = &self.draft {
            let start = find_anchor(editor.text(), &draft.anchor).map_or(usize::MAX, |r| r.start);
            let at = items
                .iter()
                .position(|i| match i {
                    Item::Thread(_, words) => words.as_ref().map_or(usize::MAX, |r| r.start) > start,
                    Item::Draft => false,
                })
                .unwrap_or(items.len());
            items.insert(at, Item::Draft);
        }
        items
    }
}

/// DOC-111: who wrote a message: `You`, or the sparkle and `Claude`.
fn who(by: DocBy, scale: f32, t: &Tokens) -> AnyElement {
    let name = |s: &'static str| {
        div()
            .text_size(fu(11.))
            .line_height(fu(14.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .child(s)
    };
    match by {
        DocBy::You => name("You").into_any_element(),
        DocBy::Claude => div()
            .flex()
            .items_center()
            .gap(fu(4.))
            .child(ai::sparkle(11.0 * scale, 2.0, ai::SPARKLE, 0.0))
            .child(name("Claude"))
            .into_any_element(),
    }
}

/// DOC-111: a message's words, 12/1.45, `@Claude` in the accent, medium.
fn words(text: &str, t: &Tokens) -> AnyElement {
    let highlights: Vec<(Range<usize>, HighlightStyle)> = claude_mentions(text)
        .into_iter()
        .map(|r| {
            let style = HighlightStyle {
                color: Some(t.accent.into()),
                font_weight: Some(FontWeight::MEDIUM),
                ..HighlightStyle::default()
            };
            (r, style)
        })
        .collect();
    div()
        .text_size(fu(12.))
        .line_height(fu(12. * 1.45))
        .text_color(t.text_primary)
        .child(StyledText::new(SharedString::from(text.to_owned())).with_highlights(highlights))
        .into_any_element()
}

/// DOC-111: a message: who wrote it, then its words.
fn message(by: DocBy, text: &str, scale: f32, t: &Tokens) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(fu(2.))
        .child(who(by, scale, t))
        .child(words(text, t))
}

/// A hairline above a reply.
fn under_hairline(content: impl IntoElement, t: &Tokens) -> gpui::Div {
    div()
        .pt(fu(6.))
        .border_t(fu(1.))
        .border_color(t.separator)
        .child(content)
}

/// DOC-113: Claude's reply while it reads, `Reading the doc and the code…`
/// with the light passing through it (MOTION-034).
fn reading(key: &str, scale: f32, t: &Tokens, window: &mut Window, cx: &mut App) -> AnyElement {
    let moving = !crate::parity::frozen(cx) && !cx.reduce_motion();
    let text = if moving {
        let id = ElementId::Name(format!("doc-reading-{key}").into());
        let phase = crate::components::ambient::cycle(window, cx, id, Duration::from_millis(ai::SWEEP_MS as u64));
        StyledText::new(CLAUDE_READING)
            .with_highlights(ai::sweep_highlights(CLAUDE_READING, f64::from(phase), t.text_secondary))
            .into_any_element()
    } else {
        CLAUDE_READING.into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(fu(2.))
        .child(who(DocBy::Claude, scale, t))
        .child(
            div()
                .text_size(fu(12.))
                .line_height(fu(12. * 1.45))
                .text_color(t.text_secondary)
                .child(text),
        )
        .into_any_element()
}

/// DOC-111: the words a thread is on, one line cut with `…`, 11 in
/// `text_tertiary` with a 2-unit bar in the notes' yellow at its left;
/// struck through when they're gone (DOC-114).
fn anchor_row(text: &str, gone: bool, t: &Tokens) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(fu(6.))
        .child(div().flex_none().w(fu(2.)).h(fu(14.)).rounded(fu(1.)).bg(NOTE_TONE))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(fu(11.))
                .line_height(fu(14.))
                .text_color(t.text_tertiary)
                .when(gone, Styled::line_through)
                .child(SharedString::from(js::collapse_spaces(text))),
        )
}

/// A field in a thread: a 1-unit edge, radius 6.
fn field_box(field: &Entity<TextareaState>, t: &Tokens) -> gpui::Div {
    div()
        .w_full()
        .px(fu(8.))
        .py(fu(3.))
        .rounded(fu(6.))
        .border(fu(1.))
        .border_color(t.border)
        .bg(t.bg_elevated)
        .child(
            Textarea::new(field)
                .appearance(false)
                .xsmall()
                .px(px(0.))
                .py(px(0.))
                .text_size(fu(12.))
                .line_height(fu(17.)),
        )
}

impl CommentMargin {
    /// DOC-111: a thread's card.
    fn thread(
        &mut self,
        c: &DocComment,
        at: Option<Range<usize>>,
        waiting: bool,
        editable: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> AnyElement {
        let t = theme::tokens(cx);
        let scale = crate::units::scale(window);
        let gone = at.is_none();
        let ringed = self.ringed() == Some(c.id.as_str());
        let mut body = div()
            .id(SharedString::from(format!("doc-thread-body-{}", c.id)))
            .flex()
            .flex_col()
            .gap(fu(6.))
            .cursor_pointer()
            .child(anchor_row(&c.anchor.text, gone, &t))
            .when(gone, |d| {
                d.child(
                    div()
                        .text_size(fu(11.))
                        .line_height(fu(14.))
                        .text_color(t.text_tertiary)
                        .child(WORDS_GONE),
                )
            })
            .child(message(DocBy::You, &c.text, scale, &t));
        for r in &c.replies {
            body = body.child(under_hairline(message(r.by, &r.text, scale, &t), &t));
        }
        if waiting {
            body = body.child(under_hairline(reading(&c.id, scale, &t, window, cx), &t));
        }
        // DOC-111: a click on a thread selects its words.
        let editor = self.editor.clone();
        let body = body.on_click(move |_, window, cx| {
            if let Some(words) = at.clone() {
                editor.update(cx, |e, cx| e.select_words(words, window, cx));
            }
        });
        let actions = editable.then(|| {
            let field = self.reply_field(&c.id, window, cx);
            let id = c.id.clone();
            div()
                .flex()
                .items_start()
                .gap(fu(6.))
                .pt(fu(2.))
                // DOC-112: Return posts (the field does), Esc gives the keyboard
                // back to the text; neither reaches the doc or the board.
                .on_key_down(cx.listener(|m, e: &KeyDownEvent, window, cx| {
                    let k = &e.keystroke;
                    match k.key.as_str() {
                        "enter" if !k.modifiers.shift && !k.modifiers.alt => cx.stop_propagation(),
                        "escape" if !k.modifiers.modified() => {
                            cx.stop_propagation();
                            m.give_back_keyboard(window, cx);
                        }
                        _ => {}
                    }
                }))
                .child(div().flex_1().min_w_0().child(field_box(&field, &t)))
                .child(
                    div()
                        .id(SharedString::from(format!("doc-resolve-{id}")))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(fu(RESOLVE_BUTTON))
                        .rounded(fu(6.))
                        .text_color(t.text_secondary)
                        .hover(|d| d.bg(t.bg_hover))
                        .tooltip(native_tooltip(RESOLVE_TOOLTIP.into()))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |m, _, _, cx| {
                            cx.stop_propagation();
                            m.resolve(&id, cx);
                        }))
                        .child(icon(Icon::Check, 14., 2., t.text_secondary).size(fu(14.))),
                )
        });
        let mut ring = Vec::new();
        if ringed {
            ring.push(shadow(0.0, 0.0, 0.0, 2.0 * scale, t.accent));
        }
        div()
            .id(SharedString::from(format!("doc-thread-{}", c.id)))
            .flex_none()
            .flex()
            .flex_col()
            .gap(fu(8.))
            .p(fu(10.))
            .rounded(fu(CARD_RADIUS))
            .border(fu(1.))
            .border_color(if ringed { t.accent } else { t.border })
            .bg(t.bg_elevated)
            .shadow(ring)
            .child(body)
            .children(actions)
            .into_any_element()
    }

    /// DOC-112: the thread being written: its words, the field, `Cancel`
    /// and `Comment`.
    fn draft_card(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        let t = theme::tokens(cx);
        let Some(draft) = &self.draft else {
            return div().into_any_element();
        };
        let empty = js::trim(&draft.field.read(cx).value()).is_empty();
        let field = draft.field.clone();
        let cancel = div()
            .id("doc-comment-cancel")
            .h(fu(24.))
            .px(fu(10.))
            .flex()
            .items_center()
            .rounded(fu(6.))
            .text_size(fu(12.))
            .text_color(t.text_secondary)
            .hover(|d| d.bg(t.bg_hover).text_color(t.text_primary))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|m, _, window, cx| {
                cx.stop_propagation();
                m.drop_draft(window, cx);
            }))
            .child("Cancel");
        let post = div()
            .id("doc-comment-post")
            .h(fu(24.))
            .px(fu(10.))
            .flex()
            .items_center()
            .rounded(fu(6.))
            .bg(t.accent)
            .when(empty || self.posting, |d| d.opacity(0.5))
            .text_size(fu(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui::white())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|m, _, window, cx| {
                cx.stop_propagation();
                m.post_draft(window, cx);
            }))
            .child("Comment");
        let _ = window;
        div()
            .id("doc-comment-draft")
            .flex_none()
            .flex()
            .flex_col()
            .gap(fu(8.))
            .p(fu(10.))
            .rounded(fu(CARD_RADIUS))
            .border(fu(1.))
            .border_color(t.accent)
            .bg(t.bg_elevated)
            // DOC-112: ⌘Return (Ctrl+Return) posts it; Return is a new line.
            .capture_action(cx.listener(|m, e: &Enter, window, cx| {
                if e.secondary {
                    cx.stop_propagation();
                    m.post_draft(window, cx);
                }
            }))
            // Esc drops it, and never folds the doc (DOC-034).
            .on_key_down(cx.listener(|m, e: &KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                match k.key.as_str() {
                    "escape" if !k.modifiers.modified() => {
                        cx.stop_propagation();
                        m.drop_draft(window, cx);
                    }
                    "enter" => cx.stop_propagation(),
                    _ => {}
                }
            }))
            .child(anchor_row(&draft.anchor.text, false, &t))
            .child(field_box(&field, &t))
            .child(div().flex().justify_end().gap(fu(6.)).child(cancel).child(post))
            .into_any_element()
    }
}

impl Render for CommentMargin {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let t = theme::tokens(cx);
        let editable = self.editor.read(cx).editable;
        let waiting = self.awaiting();
        let items = self.items(cx);
        // Scrolled to what was just put or pointed at.
        if let Some(target) = self.reveal.take() {
            let at = items.iter().position(|i| match (i, &target) {
                (Item::Thread(c, _), Some(id)) => &c.id == id,
                (Item::Draft, None) => true,
                _ => false,
            });
            if let Some(at) = at {
                self.scroll.scroll_to_item(at);
            }
        }
        let ids: Vec<String> = items
            .iter()
            .map(|i| match i {
                Item::Thread(c, _) => c.id.clone(),
                Item::Draft => "draft".to_owned(),
            })
            .collect();
        *self.drawn.borrow_mut() = ids;
        let cards: Vec<AnyElement> = items
            .into_iter()
            .map(|item| match item {
                Item::Thread(c, at) => {
                    let waits = waiting.contains(&c.id);
                    self.thread(&c, at, waits, editable, window, cx)
                }
                Item::Draft => self.draft_card(window, cx),
            })
            .collect();
        if self.ringed().is_some() {
            window.request_animation_frame();
        }
        div()
            .id(SharedString::from(format!("doc-margin-{}", self.doc_id)))
            .flex_none()
            .w(fu(nodus_domain::MARGIN_W as f32))
            .h_full()
            .flex()
            .flex_col()
            .bg(t.bg_elevated)
            .border_l(fu(1.))
            .border_color(t.separator)
            .cursor_default()
            // A press in it never drags the doc or reaches the board.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            // XCARD-027: a gesture that began over it scrolls it.
            .on_scroll(|e: &ScrollEvent, _, cx| {
                if cx
                    .default_global::<crate::card_present::Wheel>()
                    .0
                    .claims(Instant::now(), e.modifiers.control)
                {
                    cx.stop_propagation();
                }
            })
            .child(
                div()
                    .flex_none()
                    .px(fu(14.))
                    .pt(fu(12.))
                    .pb(fu(8.))
                    .text_size(fu(11.))
                    .line_height(fu(14.))
                    .text_color(t.text_tertiary)
                    .truncate()
                    .child(MARGIN_TITLE),
            )
            .child(
                div()
                    .id(SharedString::from(format!("doc-margin-list-{}", self.doc_id)))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(fu(10.))
                    .pb(fu(12.))
                    .flex()
                    .flex_col()
                    .gap(fu(8.))
                    .children(cards),
            )
    }
}
