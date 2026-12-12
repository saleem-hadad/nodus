//! What's stacked above the bar's row (BAR-002, BOARD-138): the toast and
//! the voice notice, each rising in from 6px below over 220ms and sinking
//! back as it goes (MOTION-011). And the selection bar, over what's picked
//! on the canvas (spec 11 SEL, spec 26 ASK-020…ASK-046): ✦, a field to ask
//! Claude about it, the chip that shows Claude's pick for the last ask,
//! then the selection's actions.

use std::time::Duration;

use gpui::component::input::{Input, InputEvent, InputState, Redo, Undo};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, CursorStyle, Entity, EntityInputHandler as _, Focusable as _, FontWeight,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, TextRun, Window, div, px,
};
use nodus_board::compose::Kind;
use nodus_domain::AskKind;

use super::icons::{OvIcon, ov_icon};
use super::ink::edges::BAR_ROW;
use crate::board::answer::AskRun;
use crate::board::bar::SelectionCounts;
use crate::board::canvas::BoardCanvas;
use crate::board::hud::rgba_mix;
use crate::board::layout::card_title;
use crate::components::button::{Button, button};
use crate::components::frosted::frosted;
use crate::components::icon::Icon;
use crate::components::presence::inert;
use crate::components::tooltip::native_tooltip;
use crate::components::tween::enter;
use crate::platform::keys;
use crate::theme::tokens::{DUR_MED, RADIUS_MD, TEXT_MD, TEXT_SM};
use crate::theme::{self, ai, fonts, motion};
use crate::usage::Via;

/// The bar's height, its padding left and right, and the gap between its
/// parts, in px.
const HEIGHT: f32 = 40.0;
const PAD_LEFT: f32 = 12.0;
const PAD_RIGHT: f32 = 6.0;
const GAP: f32 = 4.0;
/// ✦, the field, the send button and a separator, in px.
const SPARK: f32 = 16.0;
const FIELD: f32 = 280.0;
const SEND: f32 = 28.0;
const SEP: f32 = 9.0;
/// How far the bar keeps from what's picked, and from the canvas's edges.
const CLEAR: f32 = 12.0;
const EDGE: f32 = 8.0;
/// The chip's words, and the room between and round its segments (ASK-043).
const CHIP_TEXT: f32 = 12.0;
const CHIP_PAD: f32 = 2.0;

/// The selection bar's field, per board mount (BAR-041).
#[derive(Default)]
pub(crate) struct Ask {
    pub field: Option<Entity<InputState>>,
    /// ASK-033: the lone shape whose style bar ✦ turned into the field.
    pub shape: Option<String>,
    /// `/` or ✦ asked for the keyboard; the field takes it once drawn.
    pub focus_request: bool,
    pub sending: bool,
    /// An ask went through: the field empties on the next frame.
    pub clear_pending: bool,
    placeholder: String,
    /// Where the bar was drawn this frame (canvas px: x, y, w, h), while
    /// it's up: a rail's pill keeps clear of it (23 TICKET-010).
    pub drawn: Option<(f32, f32, f32, f32)>,
    _subscriptions: Vec<Subscription>,
}

/// ASK-021: where the bar goes on the canvas, in px: centred over the box
/// round what's picked (`picked`: x, y, w, h in canvas px), 12px above it,
/// else 12px under it, else as near above it as fits; always 8px inside the
/// canvas (`canvas`: w, h) and clear of the prompt bar's row at its foot.
pub(crate) fn bar_origin(picked: (f32, f32, f32, f32), w: f32, h: f32, canvas: (f32, f32)) -> (f32, f32) {
    origin(picked, w, h, canvas, false)
}

/// 23's TICKET-010: ASK-021's rule with under tried first, for a rail's
/// pill and its add bar: centred 12px under the rail (`rail`: its box in
/// canvas px), else 12px above it, else as near under it as fits.
pub(crate) fn under_origin(rail: (f32, f32, f32, f32), w: f32, h: f32, canvas: (f32, f32)) -> (f32, f32) {
    origin(rail, w, h, canvas, true)
}

fn origin(picked: (f32, f32, f32, f32), w: f32, h: f32, canvas: (f32, f32), under_first: bool) -> (f32, f32) {
    let (px_, py, pw, ph) = picked;
    let (cw, ch) = canvas;
    let lowest = (ch - BAR_ROW - h).max(EDGE);
    let fits = |y: f32| (EDGE..=lowest).contains(&y);
    let x = (px_ + pw / 2.0 - w / 2.0).clamp(EDGE, (cw - w - EDGE).max(EDGE));
    let above = py - CLEAR - h;
    let below = py + ph + CLEAR;
    let (first, then) = if under_first { (below, above) } else { (above, below) };
    let y = if fits(first) {
        first
    } else if fits(then) {
        then
    } else {
        first.clamp(EDGE, lowest)
    };
    (x, y)
}

/// ASK-023: the field's placeholder: what Return does with what's picked.
/// `count` is what goes to Claude (ASK-015), `one` its kind when it's one.
pub(crate) fn placeholder(into: bool, count: usize, one: Option<Kind>) -> String {
    if into {
        return "Reply to this session…".into();
    }
    match (count, one) {
        (0, _) => "Ask Claude to build, fix or explain…".into(),
        (1, Some(kind)) => format!("Ask Claude about this {}…", kind.word()),
        (1, None) => "Ask Claude about this…".into(),
        (n, _) => format!("Ask Claude about these {n}…"),
    }
}

/// `label`'s width in the UI font's medium weight at `size`, in px.
pub(crate) fn label_width(window: &Window, label: &str, size: gpui::Pixels) -> f32 {
    let font = gpui::Font {
        weight: FontWeight::MEDIUM,
        ..gpui::font(fonts::UI)
    };
    let run = TextRun {
        len: label.len(),
        font,
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let text = window
        .text_system()
        .shape_line(SharedString::from(label.to_owned()), size, &[run], None);
    f32::from(text.width)
}

/// A `.btn`'s width for its label: a 14px icon, 6px gap, 12px each side
/// and its half-pixel border.
fn button_width(window: &Window, label: &str) -> f32 {
    (label_width(window, label, TEXT_MD) + 14.0 + 6.0 + 24.0 + 1.0).ceil()
}

/// ASK-043: the chip's segments' widths, 12px words with 8px each side.
fn chip_widths(window: &Window) -> Vec<f32> {
    AskKind::ALL
        .iter()
        .map(|k| (label_width(window, k.label(), px(CHIP_TEXT)) + 16.0).ceil())
        .collect()
}

/// ASK-043: the whole chip's width: its segments, the 2px between them
/// and round them.
fn chip_width(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + CHIP_PAD * (widths.len() as f32 + 1.0)
}

/// ASK-043…ASK-045, ASK-081: the chip, `Answer · Change · Session`: unlit
/// while Claude picks, then lit on what the ask ran as. Clicking another
/// runs it again that way; the field keeps the keyboard.
fn ask_chip(
    run: &AskRun,
    widths: &[f32],
    me: &gpui::WeakEntity<BoardCanvas>,
    window: &mut Window,
    cx: &mut Context<'_, BoardCanvas>,
) -> AnyElement {
    let t = theme::tokens(cx);
    let segments: Vec<AnyElement> = AskKind::ALL
        .iter()
        .zip(widths)
        .enumerate()
        .map(|(i, (&kind, &w))| {
            let lit = run.kind == Some(kind);
            // ASK-043: it lights over 250ms.
            let key = ("ask-chip-lit", (run.id as usize) * 8 + i * 2 + usize::from(lit));
            let e = if lit {
                enter(window, cx, key, Duration::from_millis(250), motion::ease_out)
            } else {
                0.0
            };
            let rest = if run.picking { t.text_tertiary } else { t.text_secondary };
            let tip = match (lit, run.picking) {
                (true, _) if !run.reason.is_empty() => run.reason.clone(),
                (true, _) => format!("Asked as {}", article(kind)),
                (false, true) => format!("Claude is picking. Ask it as {} now", article(kind)),
                (false, false) => format!("Ask it again as {}", article(kind)),
            };
            let me = me.clone();
            div()
                .id(("ask-chip", i))
                .flex_none()
                .w(px(w))
                .h(px(22.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(CHIP_TEXT))
                .font_weight(FontWeight::MEDIUM)
                .bg(gpui::Rgba {
                    a: t.accent.a * e,
                    ..t.accent
                })
                .text_color(ai::lerp(rest, t.text_on_accent, e))
                .cursor(CursorStyle::Arrow)
                .tooltip(native_tooltip(tip.into()))
                .when(!lit, |d| d.hover(|s| s.bg(t.bg_hover)))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
                .when(!lit, |d| {
                    d.on_click(move |_, _, cx| {
                        if let Some(c) = me.upgrade() {
                            c.update(cx, |c, cx| c.ask_switch(kind, cx));
                        }
                    })
                })
                .child(kind.label())
                .into_any_element()
        })
        .collect();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(CHIP_PAD))
        .p(px(CHIP_PAD))
        .rounded(px(8.))
        .bg(t.bg_pressed)
        .children(segments)
        .into_any_element()
}

/// `an answer`, `a change`, `a session`.
fn article(kind: AskKind) -> &'static str {
    match kind {
        AskKind::Answer => "an answer",
        AskKind::Change => "a change",
        AskKind::Session => "a session",
    }
}

/// ASK-087: an ask's pill in the toast's place: ✦ in Claude's colour, the
/// line (cut with … when it's too long) and its shortcut hint (never cut),
/// on one line; it pops in from 8px below over 300ms, and sinks away as the
/// toast does.
fn ask_pill(
    message: String,
    hint: &str,
    seq: u64,
    leaving: Option<f32>,
    col_w: f32,
    window: &mut Window,
    cx: &mut Context<'_, BoardCanvas>,
) -> AnyElement {
    let t = theme::tokens(cx);
    let rise = leaving.unwrap_or_else(|| {
        enter(
            window,
            cx,
            ("ask-pill", seq as usize),
            Duration::from_millis(300),
            motion::ease_out,
        )
    });
    let pill = div()
        .id(("ask-pill", seq as usize))
        .occlude()
        .max_w(px(560f32.min(col_w - 48.)))
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(6.))
        .px(px(12.))
        .rounded_full()
        .bg(t.bg_elevated)
        .border_1()
        .border_color(t.border_strong)
        .shadow(t.lg())
        .text_size(TEXT_SM)
        .line_height(px(16.8))
        .text_color(t.text_secondary)
        .whitespace_nowrap()
        .group_opacity(rise)
        .translate(px(0.), px(8. * (1. - rise)))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ai::SPARKLE)
                .child("✦"),
        )
        .child(div().min_w_0().overflow_hidden().text_ellipsis().child(message))
        .child(div().flex_none().child(format!("· {hint}")));
    if leaving.is_some() {
        inert(pill).into_any_element()
    } else {
        pill.into_any_element()
    }
}

/// One of the selection's actions on the bar.
struct Action {
    id: &'static str,
    icon: Icon,
    label: &'static str,
    tooltip: Option<String>,
    enabled: bool,
    run: fn(&mut BoardCanvas, &mut Context<'_, BoardCanvas>),
}

/// SEL-003…SEL-005, GROUP-021: the selection's actions, none for a lone
/// shape's field (ASK-033).
fn actions(counts: &SelectionCounts) -> Vec<Action> {
    if counts.shape.is_some() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if counts.sessions_only {
        out.push(Action {
            id: "selection-merge",
            icon: Icon::Sparkles,
            label: "New session from context",
            tooltip: None,
            enabled: true,
            run: |c, cx| {
                let ids = c.selected_cards();
                c.start_merge(&ids, None, cx);
            },
        });
    }
    out.push(if counts.one_group {
        Action {
            id: "selection-group",
            icon: Icon::Ungroup,
            label: "Ungroup",
            tooltip: Some(format!("Ungroup ({})", keys("⇧⌘G"))),
            enabled: true,
            run: |c, cx| {
                let ids = c.selected_things();
                c.ungroup_things(&ids, Via::Selection, cx);
            },
        }
    } else {
        Action {
            id: "selection-group",
            icon: Icon::Group,
            label: "Group",
            tooltip: Some(format!("Group, to move them together ({})", keys("⌘G"))),
            enabled: counts.things >= 2,
            run: |c, cx| {
                let ids = c.selected_things();
                c.group_things(&ids, Via::Selection, cx);
            },
        }
    });
    out.push(Action {
        id: "selection-frame",
        icon: Icon::Frame,
        label: "Frame",
        tooltip: Some(format!("Put in a frame Claude names ({})", keys("⌥⌘G"))),
        enabled: counts.things > 0,
        run: |c, cx| {
            let ids = c.selected_things();
            c.frame_things(&ids, Via::Selection, cx);
        },
    });
    out.push(Action {
        id: "selection-archive",
        icon: Icon::Archive,
        label: "Archive",
        tooltip: Some(format!("Archive selected ({})", keys("⌫"))),
        enabled: counts.active_count > 0,
        run: |c, cx| {
            let ids = c.selected_cards();
            c.archive_cards(&ids, Via::Selection, cx);
        },
    });
    out
}

impl BoardCanvas {
    /// The toast and the voice notice, top to bottom.
    pub(crate) fn render_above(
        &mut self,
        col_w: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(toast) = self.render_bar_toast(col_w, window, cx) {
            out.push(toast);
        }
        if let Some(notice) = self.render_bar_notice(window, cx) {
            out.push(notice);
        }
        out
    }

    /// BAR-032: the board's toast, at the top of the column. ASK-087: an
    /// ask's pill goes once anything else goes into the board's history.
    fn render_bar_toast(&mut self, col_w: f32, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<AnyElement> {
        let version = self.history.version();
        if self
            .toast
            .as_ref()
            .and_then(|t| t.pill.as_ref())
            .is_some_and(|(_, at)| *at != version)
        {
            self.toast = None;
        }
        let open = self.toast.clone();
        let (toast, leaving) = self.overlays.toast.frame("bar-toast-drawn", open, window, cx)?;
        let (message, seq) = (toast.message, toast.seq);
        if let Some((hint, _)) = toast.pill {
            return Some(ask_pill(message, &hint, seq, leaving, col_w, window, cx));
        }
        let t = theme::tokens(cx);
        let rise = leaving.unwrap_or_else(|| enter(window, cx, ("bar-toast", seq as usize), DUR_MED, motion::ease_out));
        let toast = div()
            .id(("bar-toast", seq as usize))
            .occlude()
            .max_w(px(560f32.min(col_w - 48.)))
            .py(px(9.))
            .px(px(14.))
            .rounded(RADIUS_MD)
            .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.92), 20., 1.0))
            .shadow(t.lg())
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .text_color(t.text_primary)
            .group_opacity(rise)
            .translate(px(0.), px(6. * (1. - rise)))
            .child(message);
        Some(if leaving.is_some() {
            inert(toast).into_any_element()
        } else {
            toast.into_any_element()
        })
    }

    /// The field, made the first time the bar is drawn.
    fn ask_field(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        if let Some(field) = &self.overlays.ask.field {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx).context_menu(false));
        // The send button follows what's typed.
        let sub = cx.subscribe_in(&field, window, |_, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        self.overlays.ask.field = Some(field.clone());
        self.overlays.ask._subscriptions.push(sub);
        field
    }

    /// ASK-024: `/` on the board with something picked: the bar's field
    /// takes the keyboard, a lone shape's style bar turning into it. False
    /// with nothing picked (the prompt bar takes it, BAR-033).
    pub(crate) fn ask_focus_from_board(&mut self, cx: &mut Context<'_, Self>) -> bool {
        let Some(counts) = self.selection_picked() else {
            return false;
        };
        self.overlays.ask.shape = counts.shape;
        self.overlays.ink.bar_pop = None;
        self.overlays.ask.focus_request = true;
        cx.notify();
        true
    }

    /// ASK-033: the style bar's ✦: the bar over the lone shape becomes the
    /// field, with the keyboard.
    pub(crate) fn ask_about_shape(&mut self, id: &str, cx: &mut Context<'_, Self>) {
        self.overlays.ask.shape = Some(id.to_owned());
        self.overlays.ink.bar_pop = None;
        self.overlays.ask.focus_request = true;
        cx.notify();
    }

    /// The field's keys, before its own editing (ASK-025, ASK-026); nothing
    /// while an input method composes. True when the key was the bar's.
    fn ask_key_down(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) -> bool {
        let Some(field) = self.overlays.ask.field.clone() else {
            return false;
        };
        if field.update(cx, |s, cx| s.marked_text_range(window, cx)).is_some() {
            return false;
        }
        let k = &e.keystroke;
        let m = k.modifiers;
        match k.key.as_str() {
            // SRCH-001: ⌘K opens search from a text field too.
            "k" if m.platform || m.control => self.on_key_down(e, false, cx),
            "enter" if !m.shift && !m.platform && !m.control && !m.alt => {
                self.ask_submit(cx);
                true
            }
            // ASK-026: Esc lets go of the keyboard, a lone shape's field
            // turning back into its style bar; the next Esc, on the board,
            // clears the selection.
            "escape" => {
                self.overlays.ask.shape = None;
                window.focus(&self.focus, cx);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    /// ASK-087: the field keeps the keyboard after an ask, so ⌘Z and ⇧⌘Z
    /// in it while it's empty are the board's: they take back a change and
    /// make it again. True when the board took it.
    fn ask_history_key(&mut self, redo: bool, cx: &mut Context<'_, Self>) -> bool {
        let empty = self
            .overlays
            .ask
            .field
            .as_ref()
            .is_none_or(|f| super::trimmed_empty(&f.read(cx).value()));
        empty
            && if redo {
                self.redo(Via::Selection, cx)
            } else {
                self.undo(Via::Selection, cx)
            }
    }

    /// ASK-030: Return in the field: what's typed, asked about what's
    /// picked (`submit_ask`); the field empties once it went.
    pub(crate) fn ask_submit(&mut self, cx: &mut Context<'_, Self>) {
        let Some(field) = self.overlays.ask.field.clone() else {
            return;
        };
        let text = nodus_domain::js::trim(&field.read(cx).value()).to_owned();
        if text.is_empty() || self.overlays.ask.sending {
            return;
        }
        let Some(counts) = self.selection_bar() else {
            return;
        };
        self.overlays.ask.sending = true;
        cx.notify();
        let done = self.submit_ask(&text, counts.bounds, cx);
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |c, cx| {
                c.overlays.ask.sending = false;
                c.overlays.ask.clear_pending |= done;
                cx.notify();
            });
        })
        .detach();
    }

    /// SEL-001…SEL-006, ASK-020…ASK-034: the bar over what's picked, on the
    /// canvas, following pan and zoom.
    pub(crate) fn render_selection_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        self.overlays.ask.drawn = None;
        let field = self.ask_field(window, cx);
        let focused = field.read(cx).focus_handle(cx).is_focused(window);
        // ASK-043: the chip of the last ask, while what's picked is as it was.
        let run = self.live_ask().cloned();
        let picked = self.selection_picked();
        // ASK-034: a lone shape's field goes back to its style bar once
        // something else is picked.
        let ask = &mut self.overlays.ask;
        if ask.shape.is_some() && picked.as_ref().and_then(|c| c.shape.as_ref()) != ask.shape.as_ref() {
            ask.shape = None;
        }
        // As `selection_bar` has it.
        let open = picked.filter(|c| c.shape.is_none() || c.shape == ask.shape);
        if std::mem::take(&mut self.overlays.ask.clear_pending) {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
        if open.is_some() {
            if std::mem::take(&mut self.overlays.ask.focus_request) {
                field.update(cx, |s, cx| s.focus(window, cx));
            }
        } else {
            self.overlays.ask.focus_request = false;
            // The keyboard doesn't stay with a field that's gone.
            if focused {
                window.focus(&self.focus, cx);
            }
        }
        let (counts, leaving) = self
            .overlays
            .selection_bar
            .frame("selection-bar-drawn", open, window, cx)?;
        let t = theme::tokens(cx);
        let rise = leaving.unwrap_or_else(|| enter(window, cx, "selection-bar-rise", DUR_MED, motion::ease_out));

        // ASK-023: the placeholder says what Return does.
        let into = self.bar_into();
        let (count, one) = self.ask_context_count();
        let placeholder = placeholder(into.is_some(), count, one);
        if self.overlays.ask.placeholder != placeholder {
            self.overlays.ask.placeholder = placeholder.clone();
            field.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        let send_label = match into
            .as_ref()
            .and_then(|id| self.cards().iter().find(|c| &c.node.session_id == id))
        {
            Some(card) => format!("Send to “{}”", card_title(card)),
            None => "Start session".to_owned(),
        };
        let can_send =
            !super::trimmed_empty(&field.read(cx).value()) && !self.overlays.ask.sending && leaving.is_none();

        let actions = actions(&counts);
        let widths: Vec<f32> = actions.iter().map(|a| button_width(window, a.label)).collect();
        let chip = run.as_ref().map(|_| chip_widths(window));
        let mut w = PAD_LEFT + SPARK + GAP + FIELD + GAP + SEND + PAD_RIGHT;
        if let Some(chip) = &chip {
            w += chip_width(chip) + GAP;
        }
        if !actions.is_empty() {
            w += GAP + SEP + widths.iter().sum::<f32>() + GAP * actions.len() as f32;
        }
        // ASK-041: ✦ twinkles while Claude picks, ASK-084 and while its
        // change is at work.
        let picking = run.as_ref().is_some_and(|r| r.picking || self.changing(r.id));
        let tw = if picking && !crate::parity::frozen(cx) && !cx.reduce_motion() {
            let phase = crate::components::ambient::cycle(
                window,
                cx,
                "selection-ask-twinkle",
                Duration::from_millis(ai::TWINKLE_MS as u64),
            );
            ai::twinkle(f64::from(phase))
        } else {
            0.0
        };
        let vp = self.viewport;
        let b = counts.bounds;
        let picked = (
            (vp.x + b.x * vp.zoom) as f32,
            (vp.y + b.y * vp.zoom) as f32,
            (b.w * vp.zoom) as f32,
            (b.h * vp.zoom) as f32,
        );
        let (cw, ch) = self.canvas_size();
        let (x, y) = bar_origin(picked, w, HEIGHT, (cw as f32, ch as f32));
        if leaving.is_none() {
            self.overlays.ask.drawn = Some((x, y, w, HEIGHT));
        }

        let me = cx.entity().downgrade();
        let send = {
            let me = me.clone();
            div()
                .id("selection-send")
                .flex_none()
                .size(px(SEND))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(if can_send { t.accent } else { t.bg_pressed })
                .cursor(CursorStyle::Arrow)
                .tooltip(native_tooltip(format!("{send_label} (Return)").into()))
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                })
                .when(can_send, |d| {
                    d.on_click(move |_, _, cx| {
                        if let Some(c) = me.upgrade() {
                            c.update(cx, BoardCanvas::ask_submit);
                        }
                    })
                })
                .child(ov_icon(
                    OvIcon::ArrowUp,
                    14.,
                    2.4,
                    if can_send { t.text_on_accent } else { t.text_tertiary },
                ))
        };
        let buttons: Vec<AnyElement> = actions
            .into_iter()
            .zip(widths)
            .map(|(a, width)| {
                let me = me.clone();
                let run = a.run;
                button(a.id)
                    .ghost()
                    .width(px(width))
                    .icon(a.icon, 14., 2.)
                    .label(a.label)
                    .when_some(a.tooltip, Button::tooltip)
                    .disabled(!a.enabled)
                    .on_click(move |_, _, cx| {
                        if let Some(c) = me.upgrade() {
                            c.update(cx, run);
                        }
                    })
                    .into_any_element()
            })
            .collect();
        let has_buttons = !buttons.is_empty();
        let chip = run
            .as_ref()
            .zip(chip.as_ref())
            .map(|(run, widths)| ask_chip(run, widths, &me, window, cx));
        let bar = div()
            .id(if leaving.is_none() {
                "selection-bar"
            } else {
                "selection-bar-leaving"
            })
            .occlude()
            .w(px(w))
            .h(px(HEIGHT))
            .flex()
            .items_center()
            .gap(px(GAP))
            .pl(px(PAD_LEFT))
            .pr(px(PAD_RIGHT))
            .rounded(px(14.))
            .map(|d| frosted(d, rgba_mix(t.bg_elevated, 0.86), 24., 1.8))
            .shadow(t.lg())
            .group_opacity(rise)
            .translate(px(0.), px(6. * (1. - rise)))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.ask_key_down(e, window, cx) {
                    cx.stop_propagation();
                }
            }))
            // The field's own ⌘Z and ⇧⌘Z run before any key handler.
            .capture_action(cx.listener(|this, _: &Undo, _, cx| {
                if this.ask_history_key(false, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Redo, _, cx| {
                if this.ask_history_key(true, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(SPARK))
                    .flex()
                    .justify_center()
                    .child(ai::sparkle(15., 2., ai::SPARKLE, tw)),
            )
            .child(
                div().flex_none().w(px(FIELD)).h(px(28.)).flex().items_center().child(
                    Input::new(&field)
                        .appearance(false)
                        .px(px(0.))
                        .py(px(0.))
                        .text_size(px(14.)),
                ),
            )
            .children(chip)
            .child(send)
            .when(has_buttons, |d| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(SEP))
                        .h(px(18.))
                        .flex()
                        .justify_center()
                        .child(div().w(px(1.)).h_full().bg(t.separator)),
                )
                .children(buttons)
            });
        let bar = div().absolute().left(px(x)).top(px(y)).child(bar);
        Some(if leaving.is_some() {
            inert(bar).into_any_element()
        } else {
            bar.into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f32, f32) = (1200.0, 800.0);

    #[test]
    fn ask_021_the_bar_sits_12px_above_what_is_picked_centred_on_it() {
        let (x, y) = bar_origin((400.0, 300.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!((x, y), (350.0, 248.0));
    }

    #[test]
    fn ask_021_under_it_when_there_is_no_room_above() {
        // 20 − 12 − 40 is off the top.
        let (_, y) = bar_origin((400.0, 20.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, 132.0);
        // Above, it would sit in the prompt bar's row; under, off the canvas.
        let (_, y) = bar_origin((400.0, 30.0, 200.0, 700.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, EDGE, "neither fits: as near above it as fits");
    }

    #[test]
    fn ask_021_kept_inside_the_canvas() {
        let (x, _) = bar_origin((-500.0, 300.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(x, EDGE);
        let (x, _) = bar_origin((1150.0, 300.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(x, 1200.0 - 300.0 - EDGE);
        let (_, y) = bar_origin((400.0, -900.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, EDGE, "picked above the canvas: at its top");
        // Wider than the canvas: from its left edge.
        let (x, _) = bar_origin((400.0, 300.0, 200.0, 100.0), 1300.0, 40.0, CANVAS);
        assert_eq!(x, EDGE);
    }

    #[test]
    fn ask_021_clear_of_the_prompt_bars_row() {
        let lowest = 800.0 - BAR_ROW - 40.0;
        // Picked low down: above it would reach into the row, so it stops short.
        let (_, y) = bar_origin((400.0, 760.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, lowest);
        // Picked under the canvas.
        let (_, y) = bar_origin((400.0, 1400.0, 200.0, 100.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, lowest);
        // Just above the row, it still sits above what's picked.
        let (_, y) = bar_origin((400.0, lowest + 52.0, 200.0, 50.0), 300.0, 40.0, CANVAS);
        assert_eq!(y, lowest);
    }

    #[test]
    fn ask_023_the_placeholder_says_what_return_does() {
        assert_eq!(placeholder(true, 1, Some(Kind::Session)), "Reply to this session…");
        assert_eq!(placeholder(false, 4, None), "Ask Claude about these 4…");
        assert_eq!(placeholder(false, 1, Some(Kind::Note)), "Ask Claude about this note…");
        assert_eq!(placeholder(false, 1, Some(Kind::Shape)), "Ask Claude about this shape…");
        assert_eq!(
            placeholder(false, 1, Some(Kind::Ink)),
            "Ask Claude about this ink mark…"
        );
        assert_eq!(placeholder(false, 1, None), "Ask Claude about this…");
        // A lone terminal, or an empty note: nothing goes to Claude.
        assert_eq!(placeholder(false, 0, None), "Ask Claude to build, fix or explain…");
    }
}
