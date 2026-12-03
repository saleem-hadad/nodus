//! The New consultant dialog (spec 25, CONS-051), opened from the title
//! bar's New grid: its name, its owner and what to ask it about. `Create`
//! makes it in Nodus's data folder, puts its card on the board and opens its
//! brain to write in.

use gpui::Focusable as _;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement, KeyDownEvent, MouseButton,
    ParentElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use nodus_board::consultants::consultant_name;
use nodus_domain::js;

use super::canvas::BoardCanvas;
use crate::components::button::button;
use crate::components::icon::{Icon, icon};
use crate::components::modal::Modal;
use crate::components::text_field::new_input;
use crate::theme::{self, fonts, tokens::*};

/// CONS-051: the dialog's width.
const WIDTH: f32 = 380.0;
/// CONS-051: the fields' placeholders.
pub const NAME_PLACEHOLDER: &str = "For example: UX";
pub const OWNER_PLACEHOLDER: &str = "Who writes its brain";
pub const TOPICS_PLACEHOLDER: &str = "For example: UI, layout, copy, empty states";
/// CONS-051: the line under the fields.
pub const NOTE: &str = "Kept in Nodus’s data folder, never in this repository. Every session on this board can consult it, and you can ask it yourself from its card.";

/// The dialog's state while it's up.
#[derive(Default)]
pub struct DialogUi {
    fields: Option<[Entity<InputState>; 3]>,
    creating: bool,
    error: Option<String>,
    _subs: Vec<Subscription>,
}

/// CONS-051: what the dialog says under its name: the agent sessions will
/// consult, or why the name won't do.
pub fn name_line(name: &str) -> Option<(String, bool)> {
    if js::trim(name).is_empty() {
        return None;
    }
    Some(match consultant_name(name) {
        Ok(name) => (format!("Sessions consult it as nodus:consult-{name}"), false),
        Err(err) => (err.to_string(), true),
    })
}

/// The dialog, while the canvas has it up.
pub fn render(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("consultant-dialog".into()), cx, |_, _| {
        DialogUi::default()
    });
    if !canvas.consultant_dialog {
        if state.read(cx).fields.is_some() || state.read(cx).error.is_some() {
            state.update(cx, |s, _| *s = DialogUi::default());
        }
        return None;
    }
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let fields = match state.read(cx).fields.clone() {
        Some(fields) => fields,
        None => {
            let fields = [
                new_input("", NAME_PLACEHOLDER, false, window, cx),
                new_input("", OWNER_PLACEHOLDER, false, window, cx),
                new_input("", TOPICS_PLACEHOLDER, false, window, cx),
            ];
            let mut subs = Vec::new();
            for field in &fields {
                let watch = state.clone();
                let me = me.clone();
                let all = fields.clone();
                subs.push(window.subscribe(field, cx, move |_, e: &InputEvent, _, cx| match e {
                    InputEvent::Change => watch.update(cx, |_, cx| cx.notify()),
                    // CONS-051: Return in any field creates it.
                    InputEvent::PressEnter { .. } => create(&me, &watch, &all, cx),
                    _ => {}
                }));
            }
            state.update(cx, |s, _| {
                s.fields = Some(fields.clone());
                s._subs = subs;
            });
            fields
        }
    };
    let (creating, error) = {
        let s = state.read(cx);
        (s.creating, s.error.clone())
    };
    let name = fields[0].read(cx).value().to_string();
    let named = name_line(&name);
    let can_create = named.as_ref().is_some_and(|(_, bad)| !bad);
    let handle = fields[0].read(cx).focus_handle(cx);
    crate::views::inputs::focus_once("consultant-dialog-focus", &handle, window, cx);

    let close = {
        let me = me.clone();
        move |window: &mut Window, cx: &mut App| close_dialog(&me, window, cx)
    };
    let go = {
        let (me, state, fields) = (me.clone(), state.clone(), fields.clone());
        move |_: &mut Window, cx: &mut App| create(&me, &state, &fields, cx)
    };

    let label = |text: &'static str| {
        div()
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .child(text)
    };
    let field = |input: &Entity<InputState>, window: &Window, cx: &App| {
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(34.))
            .px(px(12.))
            .border(px(0.5))
            .border_color(if focused { t.accent } else { t.border_strong })
            .rounded(px(8.))
            .bg(t.bg_window)
            .when(focused, |d| d.shadow(vec![shadow(0., 0., 0., 3., t.focus_ring)]))
            .when(creating, |d| d.opacity(0.6))
            .font_family(fonts::UI)
            .text_size(TEXT_MD)
            .text_color(t.text_primary)
            .child(
                Input::new(input)
                    .appearance(false)
                    .disabled(creating)
                    .px(px(0.))
                    .py(px(0.))
                    .text_size(TEXT_MD),
            )
    };
    let group = |title: &'static str, el: gpui::Div| div().flex().flex_col().gap(px(6.)).child(label(title)).child(el);
    let name_note = named.map(|(text, bad)| {
        div()
            .id("consultant-dialog-agent")
            .text_size(px(11.5))
            .line_height(px(16.))
            .when(!bad, |d| d.font_family(fonts::mono()))
            .text_color(if bad { t.status_waiting } else { t.text_tertiary })
            .child(text)
    });

    let content = div()
        .flex()
        .flex_col()
        .min_h_0()
        .on_key_down({
            let close = close.clone();
            move |e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    close(window, cx);
                }
            }
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .flex_none()
                .pt(px(20.))
                .px(px(22.))
                .pb(px(14.))
                .border_b(px(0.5))
                .border_color(t.separator)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_none()
                        .size(px(32.))
                        .rounded(px(9.))
                        .bg(t.bg_hover)
                        .child(icon(Icon::GraduationCap, 16., 2.0, t.text_primary)),
                )
                .child(
                    div()
                        .text_size(TEXT_LG)
                        .line_height(px(21.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(t.text_primary)
                        .child("New consultant"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .py(px(16.))
                .px(px(22.))
                .child(group("Name", field(&fields[0], window, cx)).children(name_note))
                .child(group("Owner", field(&fields[1], window, cx)))
                .child(group("Ask it about", field(&fields[2], window, cx)))
                .child(
                    div()
                        .text_size(TEXT_SM)
                        .line_height(px(16.8))
                        .text_color(t.text_tertiary)
                        .child(NOTE),
                ),
        )
        .when_some(error, |d, error| {
            d.child(
                div()
                    .mx(px(22.))
                    .mb(px(12.))
                    .py(px(8.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .bg(alpha(t.status_waiting, 0.10))
                    .text_size(TEXT_SM)
                    .line_height(px(16.8))
                    .text_color(t.text_primary)
                    .child(error),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .flex_none()
                .py(px(12.))
                .px(px(22.))
                .border_t(px(0.5))
                .border_color(t.separator)
                .child(div().flex_1())
                .child(
                    button("consultant-dialog-cancel")
                        .ghost()
                        .label("Cancel")
                        .disabled(creating)
                        .on_click({
                            let close = close.clone();
                            move |_, window, cx| close(window, cx)
                        }),
                )
                .child(
                    button("consultant-dialog-create")
                        .primary()
                        .child(if creating { "Creating…" } else { "Create" })
                        .disabled(!can_create || creating)
                        .on_click(move |_, window, cx| go(window, cx)),
                ),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    let width = px(WIDTH.min(f32::from(window.viewport_size().width) - 48.));
    Some(Modal::new(ElementId::Name("consultant-dialog-modal".into()), width, close).render(content, window, cx))
}

/// Esc, `Cancel` or the backdrop: the dialog goes, and the board has the
/// keyboard again.
fn close_dialog(me: &WeakEntity<BoardCanvas>, window: &mut Window, cx: &mut App) {
    if let Some(c) = me.upgrade() {
        c.update(cx, |c, cx| {
            c.close_consultant_dialog(cx);
            window.focus(&c.focus, cx);
        });
    }
}

/// CONS-051: `Create` (or Return with a name that will do): the dialog
/// closes once the consultant is made, and says why not when it can't be.
fn create(me: &WeakEntity<BoardCanvas>, state: &Entity<DialogUi>, fields: &[Entity<InputState>; 3], cx: &mut App) {
    let [name, owner, topics] = fields.clone().map(|f| f.read(cx).value().to_string());
    if consultant_name(&name).is_err() || state.read(cx).creating {
        return;
    }
    let Some(canvas) = me.upgrade() else { return };
    state.update(cx, |s, cx| {
        s.creating = true;
        s.error = None;
        cx.notify();
    });
    let task = canvas.update(cx, |c, cx| c.create_consultant(name, owner, topics, cx));
    let (me, state) = (me.clone(), state.clone());
    // The brain it opens takes the keyboard, so the board doesn't get it back.
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| match result {
            Ok(()) => {
                state.update(cx, |s, _| s.creating = false);
                if let Some(c) = me.upgrade() {
                    c.update(cx, BoardCanvas::close_consultant_dialog);
                }
            }
            Err(err) => state.update(cx, |s, cx| {
                s.creating = false;
                s.error = Some(format!("Couldn’t create it: {err}"));
                cx.notify();
            }),
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cons_051_the_name_line_says_what_sessions_consult() {
        assert_eq!(name_line("  "), None);
        assert_eq!(
            name_line("API design"),
            Some(("Sessions consult it as nodus:consult-api-design".to_owned(), false))
        );
        assert_eq!(
            name_line("UX!"),
            Some((
                "A consultant’s name is letters, digits, spaces and hyphens, up to 50".to_owned(),
                true
            ))
        );
    }
}
