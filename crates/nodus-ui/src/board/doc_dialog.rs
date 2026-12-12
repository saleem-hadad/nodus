//! The New doc dialog (spec 24, DOC-062…DOC-064), opened from the board's
//! `New doc here…` (the canvas's `doc_dialog`): an intent or a blank page,
//! and its name, with the file it will be as it's typed. `Create` writes
//! the file and opens its card.

use std::path::Path;

use gpui::Focusable as _;
use gpui::component::input::{Input, InputEvent, InputState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, ElementId, Entity, FontWeight, InteractiveElement, KeyDownEvent, MouseButton,
    ParentElement, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use nodus_board::docs::{NewDocKind, new_doc_path};
use nodus_domain::js;

use super::canvas::BoardCanvas;
use super::docs::NewDocAsk;
use crate::components::button::button;
use crate::components::modal::Modal;
use crate::components::text_field::new_input;
use crate::theme::{self, fonts, tokens::*};

/// DOC-062: the dialog's width.
const WIDTH: f32 = 340.0;
/// DOC-062: the name field's placeholder.
pub const PLACEHOLDER: &str = "For example: Saved searches";
/// DOC-062: the line under the file.
pub const NOTE: &str = "Specs and plans aren’t started by hand: Claude writes them from an intent.";

/// The dialog's state while it's up.
#[derive(Default)]
pub struct DialogUi {
    field: Option<Entity<InputState>>,
    kind: NewDocKind,
    creating: bool,
    error: Option<String>,
    _sub: Option<Subscription>,
}

/// DOC-062, DOC-063: the file the doc will be, in the project's `folder`:
/// its slug stepping past files there and paths the board's docs hold.
pub fn file_line(folder: &Path, held: &[&str], kind: NewDocKind, name: &str) -> String {
    new_doc_path(kind, name, |p| {
        held.contains(&p) || folder.join(p).symlink_metadata().is_ok()
    })
}

/// The dialog, while the canvas has it up.
pub fn render(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("doc-dialog".into()), cx, |_, _| DialogUi::default());
    let Some(ask) = canvas.doc_dialog else {
        if state.read(cx).field.is_some() {
            state.update(cx, |s, _| *s = DialogUi::default());
        }
        return None;
    };
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let field = match state.read(cx).field.clone() {
        Some(field) => field,
        None => {
            let field = new_input("", PLACEHOLDER, false, window, cx);
            let watch = state.clone();
            let me = me.clone();
            let sub = window.subscribe(&field, cx, move |field, e: &InputEvent, window, cx| match e {
                InputEvent::Change => watch.update(cx, |_, cx| cx.notify()),
                // DOC-062: Return creates it.
                InputEvent::PressEnter { .. } => create(&me, &watch, &field, ask, window, cx),
                _ => {}
            });
            state.update(cx, |s, _| {
                s.field = Some(field.clone());
                s._sub = Some(sub);
            });
            field
        }
    };
    let (kind, creating, error) = {
        let s = state.read(cx);
        (s.kind, s.creating, s.error.clone())
    };
    let name = field.read(cx).value().to_string();
    let blank = js::trim(&name).is_empty();
    let handle = field.read(cx).focus_handle(cx);
    crate::views::inputs::focus_once("doc-dialog-focus", &handle, window, cx);
    let focused = handle.is_focused(window);
    let path = canvas.board.as_ref().map(|b| {
        let held: Vec<&str> = b.docs.iter().map(|d| d.path.as_str()).collect();
        file_line(Path::new(&b.project.repo_path), &held, kind, &name)
    });

    let close = {
        let me = me.clone();
        move |window: &mut Window, cx: &mut App| close_dialog(&me, window, cx)
    };
    let go = {
        let (me, state, field) = (me.clone(), state.clone(), field.clone());
        move |window: &mut Window, cx: &mut App| create(&me, &state, &field, ask, window, cx)
    };

    // DOC-062: the two-way switch, Intent or Blank.
    let segment = |value: NewDocKind, label: &'static str| {
        let on = kind == value;
        let s = state.clone();
        div()
            .id(ElementId::Name(format!("doc-dialog-{label}").into()))
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .h(px(24.))
            .rounded(px(6.))
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .map(|d| {
                if on {
                    d.bg(t.bg_elevated)
                        .shadow(t.sm())
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_primary)
                } else {
                    d.text_color(t.text_secondary).hover(|d| d.text_color(t.text_primary))
                }
            })
            .when(!creating && !on, |d| {
                d.on_click(move |_, _, cx| {
                    s.update(cx, |s, cx| {
                        s.kind = value;
                        cx.notify();
                    });
                })
            })
            .child(label)
    };
    let switch = div()
        .flex()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(8.))
        .bg(t.bg_sunken)
        .shadow(vec![inset_shadow(0., 0., 0., 0.5, t.border)])
        .child(segment(NewDocKind::Intent, "Intent"))
        .child(segment(NewDocKind::Blank, "Blank"));

    let label = |text: &'static str| {
        div()
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.text_secondary)
            .child(text)
    };
    let name_field = div()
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
            Input::new(&field)
                .appearance(false)
                .disabled(creating)
                .px(px(0.))
                .py(px(0.))
                .text_size(TEXT_MD),
        );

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
                .flex_none()
                .pt(px(20.))
                .px(px(22.))
                .pb(px(14.))
                .border_b(px(0.5))
                .border_color(t.separator)
                .text_size(TEXT_LG)
                .line_height(px(21.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .child("New doc"),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.))
                .py(px(16.))
                .px(px(22.))
                .child(switch)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label("Name"))
                        .child(name_field),
                )
                .child(
                    div().flex().flex_col().gap(px(4.)).child(label("File")).child(
                        div()
                            .id("doc-dialog-file")
                            .font_family(fonts::mono())
                            .text_size(px(11.5))
                            .line_height(px(16.))
                            .text_color(t.text_tertiary)
                            .children(path),
                    ),
                )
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
                    button("doc-dialog-cancel")
                        .ghost()
                        .label("Cancel")
                        .disabled(creating)
                        .on_click({
                            let close = close.clone();
                            move |_, window, cx| close(window, cx)
                        }),
                )
                .child(
                    button("doc-dialog-create")
                        .primary()
                        .child(if creating { "Creating…" } else { "Create" })
                        .disabled(blank || creating)
                        .on_click(move |_, window, cx| go(window, cx)),
                ),
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

    let width = px(WIDTH.min(f32::from(window.viewport_size().width) - 48.));
    Some(Modal::new(ElementId::Name("doc-dialog-modal".into()), width, close).render(content, window, cx))
}

/// Esc, `Cancel` or the backdrop: the dialog goes, and the board has the
/// keyboard again.
fn close_dialog(me: &WeakEntity<BoardCanvas>, window: &mut Window, cx: &mut App) {
    if let Some(c) = me.upgrade() {
        c.update(cx, |c, cx| {
            c.close_doc_dialog(cx);
            window.focus(&c.focus, cx);
        });
    }
}

/// DOC-064: `Create` (or Return with a name): the dialog closes once the
/// doc is made, and says why not when it can't be.
fn create(
    me: &WeakEntity<BoardCanvas>,
    state: &Entity<DialogUi>,
    field: &Entity<InputState>,
    ask: NewDocAsk,
    window: &mut Window,
    cx: &mut App,
) {
    let name = field.read(cx).value().to_string();
    if js::trim(&name).is_empty() || state.read(cx).creating {
        return;
    }
    let Some(canvas) = me.upgrade() else { return };
    let kind = state.read(cx).kind;
    state.update(cx, |s, cx| {
        s.creating = true;
        s.error = None;
        cx.notify();
    });
    let task = canvas.update(cx, |c, cx| c.create_doc(kind, name, ask.at, ask.via, cx));
    let (me, state) = (me.clone(), state.clone());
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        let result = task.await;
        let _ = window.update(cx, |_, window, cx| match result {
            Ok(()) => {
                state.update(cx, |s, _| s.creating = false);
                close_dialog(&me, window, cx);
            }
            Err(err) => state.update(cx, |s, cx| {
                s.creating = false;
                s.error = Some(format!("Couldn’t create it: {}", err.message()));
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
    fn doc_062_063_the_file_line_follows_the_name_and_the_switch() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        std::fs::create_dir_all(folder.join("docs/work/saved-searches")).unwrap();
        std::fs::write(folder.join("docs/work/saved-searches/intent.md"), "# Saved searches\n").unwrap();
        let line = |held: &[&str], kind, name| file_line(folder, held, kind, name);
        assert_eq!(line(&[], NewDocKind::Intent, ""), "docs/work/untitled/intent.md");
        assert_eq!(
            line(&[], NewDocKind::Intent, "Saved searches"),
            "docs/work/saved-searches-2/intent.md",
            "the file is already there"
        );
        assert_eq!(
            line(&[], NewDocKind::Blank, "Saved searches"),
            "docs/work/saved-searches/notes.md"
        );
        assert_eq!(
            line(
                &["docs/work/team-billing/intent.md"],
                NewDocKind::Intent,
                "Team billing"
            ),
            "docs/work/team-billing-2/intent.md",
            "a card holds that path"
        );
    }
}
