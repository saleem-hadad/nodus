//! A doc card on the board (spec 24): its face (DOC-020…DOC-022), the
//! short path and the role chip, the title, a line of preview, what's in
//! it, and a status line saying when the file was edited or who just
//! changed it; and the doc open in place (DOC-030…DOC-034), its title bar
//! (with the save state, DOC-052) over its editor and its message line.

use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, DispatchPhase, ElementId, FontWeight, HitboxBehavior, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, ScrollEvent, SharedString, StatefulInteractiveElement, Styled,
    StyledText, TouchPhase, Window, canvas, div,
};
use nodus_domain::{
    BoardDoc, DOC_BY_CLAUDE, DOC_BY_EDITOR, DOC_BY_NODUS, DocFace, DocFile, SessionStatus, claude_title,
};

use super::expanded_card::Wheel;
use super::present::{WheelPhase, time_ago};
use super::resize::{resize_zones, resizing};
use super::{BoardEnv, Resized, anim};
use crate::board::docs::{CHANGED_FOR_MS, DocChange, ReadDoc, take_doc_focus};
use crate::board::nodes::{BoardActions, DocNode};
use crate::board::units::fu;
use crate::components::icon::{Icon, icon};
use crate::components::tooltip::native_tooltip;
use crate::doc_editor;
use crate::theme::tokens::Tokens;
use crate::theme::{self, fonts, tokens::shadow};

/// DOC-020: a page's corners, not a session card's.
const RADIUS: f32 = 6.0;
/// DOC-056: a card whose file is gone, faded.
const GONE_OPACITY: f32 = 0.55;
/// DOC-032: the open doc's title bar.
pub const TITLE_BAR_H: f32 = 40.0;
/// DOC-032: its buttons.
const BUTTON: f32 = 26.0;
/// DOC-032: the buttons' tooltips.
pub const SHOW_MARKDOWN: &str = "Show the markdown";
pub const ITS_CLAUDE: &str = "Its Claude";
pub const OPEN_IN_WINDOW: &str = "Open in the session window";
pub const COLLAPSE: &str = "Collapse (Esc)";
/// DOC-084: its Claude's column's header.
const CLAUDE_HEAD: f32 = 38.0;

/// DOC-022: what its Claude is doing that the status line says first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaudeNow {
    /// `Claude is writing…`, the sparkle twinkling.
    Writing,
    /// `Claude needs you`, in `status_waiting`.
    NeedsYou,
}

impl ClaudeNow {
    pub const WRITING: &str = "Claude is writing…";
    pub const NEEDS_YOU: &str = "Claude needs you";

    /// DOC-022: from its Claude's status, while it runs.
    pub fn of(status: SessionStatus, live: bool) -> Option<Self> {
        match status {
            SessionStatus::Working if live => Some(Self::Writing),
            SessionStatus::Waiting if live => Some(Self::NeedsYou),
            _ => None,
        }
    }

    /// DOC-022, MOTION-034: the words, at `size`; writing, the sparkle
    /// twinkles beside them and the light passes through them.
    pub fn render(self, key: &str, size: f32, scale: f32, t: &Tokens, window: &mut Window, cx: &mut App) -> AnyElement {
        let row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(fu(4.))
            .min_w_0()
            .text_size(fu(size))
            .line_height(fu(size + 3.));
        match self {
            Self::NeedsYou => row
                .text_color(t.status_waiting)
                .child(div().truncate().child(Self::NEEDS_YOU))
                .into_any_element(),
            Self::Writing => {
                let moving = !crate::parity::frozen(cx) && !cx.reduce_motion();
                let (sweep, tw) = if moving {
                    let key = |part: &str| ElementId::Name(format!("doc-writing-{part}-{key}").into());
                    let ms = |ms: f64| std::time::Duration::from_millis(ms as u64);
                    let sweep = crate::components::ambient::cycle(window, cx, key("sweep"), ms(theme::ai::SWEEP_MS));
                    let twinkle =
                        crate::components::ambient::cycle(window, cx, key("twinkle"), ms(theme::ai::TWINKLE_MS));
                    (Some(f64::from(sweep)), theme::ai::twinkle(f64::from(twinkle)))
                } else {
                    (None, 0.0)
                };
                let words = match sweep {
                    Some(phase) => StyledText::new(Self::WRITING)
                        .with_highlights(theme::ai::sweep_highlights(Self::WRITING, phase, t.text_secondary))
                        .into_any_element(),
                    None => Self::WRITING.into_any_element(),
                };
                row.text_color(t.text_secondary)
                    .child(theme::ai::sparkle(size * scale, 2.0, theme::ai::SPARKLE, tw))
                    .child(div().truncate().child(words))
                    .into_any_element()
            }
        }
    }
}

/// DOC-021: the role chip, on the card and in the open doc's title bar.
pub fn role_chip(role: &str, t: &Tokens) -> gpui::Div {
    div()
        .flex_none()
        .px(fu(6.))
        .py(fu(1.))
        .rounded(fu(8.))
        .bg(t.bg_hover)
        .text_size(fu(10.))
        .line_height(fu(13.))
        .text_color(t.text_secondary)
        .child(SharedString::from(role.to_owned()))
}

/// A 26-unit title-bar button (DOC-032): `text_secondary`; hovered,
/// `bg_hover` and `text_primary`; on, `bg_selected`. A press on it never
/// drags the doc or reaches the board.
pub fn bar_button(
    id: ElementId,
    tooltip: &'static str,
    on: bool,
    t: &Tokens,
    content: impl Fn(gpui::Rgba) -> AnyElement,
    press: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(fu(BUTTON))
        .rounded(fu(6.))
        .text_color(t.text_secondary)
        .when(on, |d| d.bg(t.bg_selected).text_color(t.text_primary))
        .hover(|d| d.bg(t.bg_hover).text_color(t.text_primary))
        .tooltip(native_tooltip(tooltip.into()))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            press(window, cx);
        })
        .child(content(if on { t.text_primary } else { t.text_secondary }))
}

/// DOC-032: `M↓`, 12 and medium.
pub fn markdown_mark(color: gpui::Rgba) -> AnyElement {
    div()
        .text_size(fu(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child("M↓")
        .into_any_element()
}

/// A doc card on the board: open in place (DOC-030) or closed, flashing
/// from `flash` when the board just moved to it (DOC-071).
pub fn render(
    env: &Rc<BoardEnv>,
    node: &DocNode<'_>,
    actions: &BoardActions,
    flash: Option<Instant>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if node.open {
        render_open(env, node, actions, window, cx)
    } else {
        render_card(node, flash, window, cx)
    }
}

/// DOC-030…DOC-034: the doc open in place. It fills its node, which grows
/// from the card's box as it opens; what's in it is laid out at the open
/// doc's size meanwhile, so the text doesn't reflow as it grows.
fn render_open(
    env: &Rc<BoardEnv>,
    node: &DocNode<'_>,
    actions: &BoardActions,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let t = theme::tokens(cx);
    let doc = node.doc;
    let id = doc.id.clone();
    let face = node
        .read
        .as_ref()
        .map_or_else(|| unread_face(&doc.path), |r| r.face.clone());
    // DOC-031, DOC-084: its Claude's column at the text's right, after its
    // comment margin (DOC-111).
    let column = if node.shows_claude {
        BoardDoc::CLAUDE_W as f32
    } else {
        0.0
    };
    let beside = column
        + if node.margin.is_some() {
            nodus_domain::MARGIN_W as f32
        } else {
            0.0
        };
    let (w, h) = if resizing(&id, window, cx) {
        (node.node.size.width, node.node.size.height)
    } else {
        let (w, h) = doc.open_size();
        (w as f32 + beside, h as f32)
    };
    let claude_now = node
        .claude
        .as_ref()
        .and_then(|(_, status, live)| ClaudeNow::of(*status, *live));

    // DOC-040: its editor, which draws the text; a press elsewhere on the
    // board takes the keyboard from it (DOC-034).
    let editor = node.editor.clone();
    let remove: doc_editor::OnRemove = {
        let (actions, id) = (actions.clone(), id.clone());
        Rc::new(move |_, cx| actions.remove_doc(&id, cx))
    };
    if let Some(editor) = &editor {
        let editable = !node.read_only;
        editor.update(cx, |e, _| {
            e.on_remove = Some(remove);
            e.editable = editable;
        });
    }
    // DOC-030: it takes the keyboard when it's opened or clicked, with the
    // caret at the end when it's just opened; not when it comes back open
    // at launch (XCARD-026).
    if let Some(at_end) = take_doc_focus(&id, cx) {
        doc_editor::focus(&id, at_end, window, cx);
    }
    let hover = window.use_keyed_state(anim::key(&id, "doc-hover"), cx, |_, _| false);
    let hovered = *hover.read(cx);

    let raw = doc_editor::shows_raw(&id, cx);
    let buttons = {
        let (md, win, close, claude) = (id.clone(), id.clone(), id.clone(), id.clone());
        let (a_win, a_close, a_claude) = (actions.clone(), actions.clone(), actions.clone());
        let env_close = env.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(fu(2.))
            .child(bar_button(
                anim::key(&id, "doc-md"),
                SHOW_MARKDOWN,
                raw,
                &t,
                markdown_mark,
                move |_, cx| doc_editor::toggle_raw(&md, cx),
            ))
            // DOC-032, DOC-084: on while its Claude shows.
            .child(bar_button(
                anim::key(&id, "doc-claude"),
                ITS_CLAUDE,
                node.shows_claude,
                &t,
                |c| icon(Icon::Sparkles, 14., 2., c).size(fu(14.)).into_any_element(),
                move |_, cx| a_claude.toggle_doc_claude(&claude, cx),
            ))
            .child(bar_button(
                anim::key(&id, "doc-window"),
                OPEN_IN_WINDOW,
                false,
                &t,
                |c| icon(Icon::Maximize2, 14., 2., c).size(fu(14.)).into_any_element(),
                move |_, cx| a_win.doc_to_window(&win, cx),
            ))
            .child(bar_button(
                anim::key(&id, "doc-close"),
                COLLAPSE,
                false,
                &t,
                |c| icon(Icon::X, 15., 2., c).size(fu(15.)).into_any_element(),
                move |window, cx| {
                    env_close.actions.focus_board(window, cx);
                    a_close.collapse_doc(&close, cx);
                },
            ))
    };
    // DOC-032: the path and the role chip, the save state pushed right
    // (with the editor), then the buttons. The bar is the drag handle.
    let title_bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(fu(8.))
        .h(fu(TITLE_BAR_H))
        .pl(fu(14.))
        .pr(fu(7.))
        .border_b(fu(1.))
        .border_color(t.separator)
        .child(
            div()
                .min_w_0()
                .font_family(fonts::mono())
                .text_size(fu(12.))
                .line_height(fu(16.))
                .text_color(t.text_secondary)
                .truncate()
                .child(SharedString::from(nodus_domain::shown_path(&doc.path))),
        )
        .child(role_chip(face.role.as_str(), &t))
        .child(div().flex_1())
        // DOC-032: while its Claude works or waits, DOC-022's first lines.
        .children(match claude_now {
            Some(now) => Some(now.render(&id, 11.5, node.node.zoom, &t, window, cx)),
            None => doc_editor::save_state(editor.as_ref(), &t, cx),
        })
        .child(buttons);

    // DOC-033: the text scrolls in its own column; a press in it never
    // drags the doc, and gives the editor the keyboard.
    let pressed = editor.as_ref().map(|e| e.read(cx).focus.clone());
    let body = div()
        .id(anim::key(&id, "doc-body"))
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            if let Some(focus) = &pressed {
                window.focus(focus, cx);
            }
        })
        .on_click(|_, _, cx| cx.stop_propagation())
        // XCARD-027: a gesture that began over the text scrolls it, not the
        // board.
        .on_scroll(|e: &ScrollEvent, _, cx| {
            if cx
                .default_global::<Wheel>()
                .0
                .claims(Instant::now(), e.modifiers.control)
            {
                cx.stop_propagation();
            }
        })
        .children(editor.clone())
        .child(wheel_gate(env));

    // DOC-033, DOC-054: the editor's own news first, then who changed it.
    let message = editor
        .as_ref()
        .and_then(|e| e.read(cx).message())
        .or_else(|| node.message.clone().map(doc_editor::Message::plain));
    // DOC-102: `Its Claude` on the message line shows it.
    let show_claude: doc_editor::OnItsClaude = {
        let (actions, id, shown) = (actions.clone(), id.clone(), node.shows_claude);
        Rc::new(move |_, cx| {
            if !shown {
                actions.toggle_doc_claude(&id, cx);
            }
        })
    };
    let column = (column > 0.0).then(|| claude_column(env, node, h, window, cx));

    let layers = if node.node.dragging { &t.shadow_lg } else { &t.shadow_md };
    let mut shadows = crate::views::card::shadows(layers, node.node.zoom);
    if node.node.selected || node.node.dragging {
        shadows.push(shadow(0.0, 0.0, 0.0, 2.0 * node.node.zoom, t.accent));
    }
    let edge = if hovered { t.border_strong } else { t.border };
    let hs = hover.clone();
    let (esc_env, esc_actions, esc_id) = (env.clone(), actions.clone(), id.clone());
    let surface = div()
        .id(ElementId::Name(format!("doc-{id}").into()))
        // DOC-034: Esc in the editor folds it back, the keyboard going back
        // to the board.
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                cx.stop_propagation();
                esc_env.actions.focus_board(window, cx);
                esc_actions.collapse_doc(&esc_id, cx);
            }
        })
        .size_full()
        .rounded(fu(RADIUS))
        .bg(t.bg_elevated)
        .border(fu(1.))
        .border_color(edge)
        .shadow(shadows)
        .on_hover(move |h, window, cx| {
            hs.update(cx, |s, _| *s = *h);
            window.refresh();
        })
        // What's in it is clipped inside its edge, under which the shadow
        // and the ring stay whole.
        .child(
            div()
                .relative()
                .size_full()
                .rounded(fu(RADIUS - 1.))
                .overflow_hidden()
                .clip_rounded()
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(fu(w - 2.))
                        .h(fu(h - 2.))
                        .flex()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .flex()
                                .flex_col()
                                .child(title_bar)
                                // DOC-111: the comment margin beside the text.
                                .child(
                                    div()
                                        .flex_1()
                                        .min_h_0()
                                        .flex()
                                        .child(body)
                                        .children(node.margin.clone()),
                                )
                                .child(doc_editor::message_line(
                                    message.as_ref(),
                                    Some(show_claude),
                                    node.node.zoom,
                                    &t,
                                )),
                        )
                        .children(column),
                ),
        );
    // DOC-031: resized from its edges and corners, down to 420×320.
    let zones = resize_zones(
        env,
        &id,
        Resized::Doc(id.clone()),
        (doc.x as f32, doc.y as f32, node.node.size.width, node.node.size.height),
        (BoardDoc::OPEN_MIN_W as f32 + beside, BoardDoc::OPEN_MIN_H as f32),
        18.0,
        None,
        window,
        cx,
    );
    div()
        .size_full()
        .relative()
        .child(surface)
        .children(zones)
        .into_any_element()
}

/// DOC-084: its Claude beside the open doc: a column 300 wide on
/// `bg_sunken` with a hairline at its left, the sparkle and its name at its
/// top, then its chat, whose composer reads `Message it…`.
fn claude_column(env: &Rc<BoardEnv>, node: &DocNode<'_>, h: f32, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = theme::tokens(cx);
    let chat = node
        .claude
        .as_ref()
        .and_then(|(id, _, _)| env.terminals.as_ref()?.element(id, window, cx));
    let empty = || {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(fu(24.))
            .text_center()
            .text_size(fu(11.5))
            .line_height(fu(16.))
            .text_color(t.text_tertiary)
            .child(nodus_domain::CHAT_EMPTY)
            .into_any_element()
    };
    div()
        .id(anim::key(&node.doc.id, "doc-claude-column"))
        .flex_none()
        .w(fu(BoardDoc::CLAUDE_W as f32))
        .h(fu(h - 2.))
        .flex()
        .flex_col()
        .bg(t.bg_sunken)
        .border_l(fu(1.))
        .border_color(t.separator)
        // Its chat takes presses and the wheel; the doc doesn't move.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_scroll(|e: &ScrollEvent, _, cx| {
            if cx
                .default_global::<Wheel>()
                .0
                .claims(Instant::now(), e.modifiers.control)
            {
                cx.stop_propagation();
            }
        })
        .child(
            div()
                .flex_none()
                .h(fu(CLAUDE_HEAD))
                .px(fu(12.))
                .flex()
                .items_center()
                .gap(fu(6.))
                .border_b(fu(1.))
                .border_color(t.separator)
                .child(theme::ai::sparkle(13.0 * node.node.zoom, 2.0, theme::ai::SPARKLE, 0.0))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(fu(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child(SharedString::from(claude_title(&node.doc.path))),
                ),
        )
        .child(div().flex_1().min_h_0().child(chat.unwrap_or_else(empty)))
        .into_any_element()
}

/// XCARD-027 over the open doc's text: the window sees every wheel event
/// first (and marks where gestures begin); one of a gesture that began on
/// the board goes on panning it, and the text under it never scrolls.
fn wheel_gate(env: &Rc<BoardEnv>) -> AnyElement {
    let env = env.clone();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            let env = env.clone();
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                let now = Instant::now();
                if phase == DispatchPhase::Capture {
                    let phase = match e.touch_phase {
                        TouchPhase::Started => WheelPhase::Began,
                        TouchPhase::Ended => WheelPhase::Ended,
                        _ => WheelPhase::Moved,
                    };
                    cx.default_global::<Wheel>().0.saw(now, phase);
                    return;
                }
                if !hitbox.should_handle_scroll(window) {
                    return;
                }
                if !cx.default_global::<Wheel>().0.claims(now, e.modifiers.control) {
                    cx.stop_propagation();
                    env.actions.wheel(e, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
    .into_any_element()
}

/// What the status line says, and whether the file is gone (DOC-022,
/// DOC-056). `title` names a session by its id. Its Claude's lines come
/// first, from [`ClaudeNow`].
pub fn status_line(
    read: Option<&ReadDoc>,
    change: Option<&DocChange>,
    now: f64,
    title: impl Fn(&str) -> Option<String>,
) -> (String, bool) {
    let Some(read) = read else {
        return (String::new(), false);
    };
    if !read.file.exists {
        return ("File not found".into(), true);
    }
    if let Some(change) = change.filter(|c| now - c.at < CHANGED_FOR_MS && c.by != DOC_BY_NODUS) {
        let said = match change.by.as_str() {
            DOC_BY_EDITOR => "Changed in your editor · up to date".to_owned(),
            DOC_BY_CLAUDE => "Changed by its Claude · up to date".to_owned(),
            session => match title(session) {
                Some(title) => format!("Changed by “{title}” · up to date"),
                None => "Changed in your editor · up to date".to_owned(),
            },
        };
        return (said, false);
    }
    let ago = time_ago(read.file.mtime, now);
    (
        if ago.is_empty() {
            String::new()
        } else {
            format!("edited {ago}")
        },
        false,
    )
}

/// The face before its file has been read: its name and role only.
pub fn unread_face(path: &str) -> DocFace {
    DocFace::read(path, &DocFile::missing())
}

/// A doc card, closed, flashing from `flash` when the board just moved to
/// it (DOC-071, DOC-130, DOC-132).
fn render_card(node: &DocNode<'_>, flash: Option<Instant>, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = theme::tokens(cx);
    let z = node.node.zoom;
    let doc = node.doc;
    let face = node
        .read
        .as_ref()
        .map_or_else(|| unread_face(&doc.path), |r| r.face.clone());
    let (status, gone) = node.status.clone();
    let hover = window.use_keyed_state(anim::key(&doc.id, "doc-hover"), cx, |_, _| false);
    let hovered = *hover.read(cx);

    // DOC-020: hovered, a stronger edge and shadow; selected, the accent ring.
    let layers = if node.node.dragging {
        &t.shadow_lg
    } else if hovered {
        &t.shadow_md
    } else {
        &t.shadow_sm
    };
    let mut shadows = crate::views::card::shadows(layers, z);
    if node.node.selected || node.node.dragging {
        shadows.push(shadow(0.0, 0.0, 0.0, 2.0 * z, t.accent));
    }
    if let Some(flash) = super::session_card::flash_shadow(&t, flash, window) {
        shadows = flash.gpui(super::Z(z));
    }
    let edge = if hovered { t.border_strong } else { t.border };

    let chip = role_chip(face.role.as_str(), &t);
    let top = div()
        .flex()
        .items_center()
        .gap(fu(8.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(fonts::mono())
                .text_size(fu(11.))
                .line_height(fu(14.))
                .text_color(t.text_secondary)
                .truncate()
                .child(face.short_path.clone()),
        )
        .child(chip);
    let title = div()
        .text_size(fu(14.))
        .line_height(fu(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_primary)
        .truncate()
        .child(face.title.clone());
    let preview = face.readable.then(|| {
        let (text, color) = match &face.preview {
            Some(p) => (p.clone(), t.text_secondary),
            None => ("No text yet".to_owned(), t.text_tertiary),
        };
        div()
            .text_size(fu(11.5))
            .line_height(fu(11.5 * 1.4))
            .text_color(color)
            .line_clamp(2)
            .text_ellipsis()
            .child(text)
    });
    let summary = face.summary.clone().filter(|_| face.readable).map(|s| {
        div()
            .text_size(fu(11.))
            .line_height(fu(14.))
            .text_color(t.text_secondary)
            .truncate()
            .child(s)
    });
    // DOC-021, DOC-022: its Claude's doing first, then the file's news.
    let claude_now = node
        .claude
        .as_ref()
        .and_then(|(_, status, live)| ClaudeNow::of(*status, *live));
    let status = match claude_now {
        Some(now) => now.render(&doc.id, 11., z, &t, window, cx),
        None => div()
            .min_w_0()
            .text_size(fu(11.))
            .line_height(fu(14.))
            .text_color(t.text_tertiary)
            .truncate()
            .child(status)
            .into_any_element(),
    };
    // DOC-021, DOC-116: then, with comments, ` · `, the bubble and how many
    // threads it has.
    let threads = doc.comment_count();
    let status = div()
        .flex()
        .items_center()
        .min_w_0()
        .child(status)
        .when(threads > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(fu(3.))
                    .text_size(fu(11.))
                    .line_height(fu(14.))
                    .text_color(t.text_tertiary)
                    .child(" · ")
                    .child(
                        icon(Icon::MessageSquare, 11., 2., t.text_tertiary)
                            .size(fu(11.))
                            .flex_none(),
                    )
                    .child(SharedString::from(threads.to_string())),
            )
        });

    let hs = hover.clone();
    // DOC-056: the face fades, not the page under it, or the ring's fill
    // would show through.
    let face = div()
        .size_full()
        .flex()
        .flex_col()
        .gap(fu(5.))
        .when(gone, |d| d.opacity(GONE_OPACITY))
        .child(top)
        .child(title)
        .children(preview)
        .children(summary)
        .child(div().flex_1())
        .child(status);
    div()
        .id(ElementId::Name(format!("doc-{}", doc.id).into()))
        .size_full()
        .px(fu(12.))
        .py(fu(11.))
        .rounded(fu(RADIUS))
        .bg(t.bg_elevated)
        .border(fu(1.))
        .border_color(edge)
        .shadow(shadows)
        .overflow_hidden()
        .on_hover(move |h, window, cx| {
            hs.update(cx, |s, _| *s = *h);
            window.refresh();
        })
        .child(face)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str, mtime: f64, exists: bool) -> ReadDoc {
        let file = DocFile {
            text: text.into(),
            mtime,
            exists,
            ..DocFile::default()
        };
        ReadDoc {
            face: DocFace::read("docs/plan.md", &file),
            file,
        }
    }

    const DAY: f64 = 86_400_000.0;

    fn line(read: Option<&ReadDoc>, change: Option<&DocChange>, now: f64) -> (String, bool) {
        status_line(read, change, now, |id| (id == "s1").then(|| "Billing spec".to_owned()))
    }

    #[test]
    fn doc_022_says_when_it_was_edited() {
        let now = 100.0 * DAY;
        let r = read("# P", now - 2.0 * DAY - 5.0, true);
        assert_eq!(line(Some(&r), None, now), ("edited 2d ago".into(), false));
        let r = read("# P", now - 10_000.0, true);
        assert_eq!(line(Some(&r), None, now).0, "edited just now");
        assert_eq!(line(None, None, now), (String::new(), false), "nothing until it's read");
    }

    #[test]
    fn doc_022_says_who_changed_it_for_4_seconds() {
        let now = 100.0 * DAY;
        let r = read("# P", now - 3.0 * DAY, true);
        let by = |by: &str, ago: f64| DocChange {
            at: now - ago,
            by: by.into(),
        };
        assert_eq!(
            line(Some(&r), Some(&by("editor", 1000.0)), now).0,
            "Changed in your editor · up to date"
        );
        assert_eq!(
            line(Some(&r), Some(&by("s1", 3999.0)), now).0,
            "Changed by “Billing spec” · up to date"
        );
        assert_eq!(
            line(Some(&r), Some(&by("claude", 0.0)), now).0,
            "Changed by its Claude · up to date"
        );
        assert_eq!(line(Some(&r), Some(&by("editor", 4000.0)), now).0, "edited 3d ago");
        assert_eq!(
            line(Some(&r), Some(&by("nodus", 0.0)), now).0,
            "edited 3d ago",
            "its own save isn't news"
        );
        assert_eq!(
            line(Some(&r), Some(&by("gone-session", 0.0)), now).0,
            "Changed in your editor · up to date"
        );
    }

    #[test]
    fn doc_022_its_claude_working_or_waiting_comes_first() {
        assert_eq!(ClaudeNow::of(SessionStatus::Working, true), Some(ClaudeNow::Writing));
        assert_eq!(ClaudeNow::of(SessionStatus::Waiting, true), Some(ClaudeNow::NeedsYou));
        assert_eq!(ClaudeNow::of(SessionStatus::Done, true), None);
        assert_eq!(ClaudeNow::of(SessionStatus::Working, false), None, "not running");
        assert_eq!(ClaudeNow::WRITING, "Claude is writing…");
        assert_eq!(ClaudeNow::NEEDS_YOU, "Claude needs you");
    }

    #[test]
    fn doc_056_a_file_thats_gone_says_so() {
        let r = read("", 0.0, false);
        assert_eq!(line(Some(&r), None, 5.0), ("File not found".into(), true));
        let change = DocChange {
            at: 5.0,
            by: "editor".into(),
        };
        assert_eq!(line(Some(&r), Some(&change), 5.0), ("File not found".into(), true));
    }
}
