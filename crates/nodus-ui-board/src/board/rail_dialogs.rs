//! Rails' dialogs (spec 23): `What it does…` (RAIL-031), the ticket card
//! for editing a ticket or adding a draft of Claude's that couldn't go on
//! its rail by itself (TICKET-012, TICKET-023, TICKET-024), `Retry with a
//! note…` (RAIL-084) and the popover a session card dropped on a rail asks
//! with (TICKET-015), each up while the canvas's `rails` says so.

use gpui::Focusable as _;
use gpui::component::Sizable as _;
use gpui::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    div, px,
};
use nodus_board::geometry::Point;
use nodus_board::rails::order::{self, Tickets};
use nodus_board::rails::{NewTicket, TicketPatch};
use nodus_domain::{BoardTicket, js, label};
use std::time::Duration;

use super::canvas::BoardCanvas;
use super::rails::{RailsUi, lines, links_of, step_placeholder};
use crate::components::button::button;
use crate::components::context_menu::MenuItem;
use crate::components::icon::{Icon, icon};
use crate::components::modal::Modal;
use crate::components::text_field::new_input;
use crate::theme::{self, fonts, motion, tokens::*};

const LINE: f32 = 13. * 1.45;
const WRAP_MARGIN: f32 = 10.;

/// The dialogs up now.
pub fn render(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    out.extend(job_dialog(canvas, window, cx));
    out.extend(ticket_card(canvas, window, cx));
    out.extend(retry_dialog(canvas, window, cx));
    out.extend(take_popover(canvas, window, cx));
    out
}

/// Closes whichever dialog `pick` names.
fn closer(me: &WeakEntity<BoardCanvas>, pick: fn(&mut RailsUi)) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
    let me = me.clone();
    move |window: &mut Window, cx: &mut App| {
        if let Some(c) = me.upgrade() {
            c.update(cx, |c, cx| {
                pick(&mut c.rails);
                window.focus(&c.focus, cx);
                cx.notify();
            });
        }
    }
}

/// A field's frame, as the goal dialog's: an accent edge and ring while it
/// has the keyboard.
fn frame(focused: bool, t: &Tokens) -> gpui::Div {
    div()
        .relative()
        .w_full()
        .border(px(0.5))
        .border_color(if focused { t.accent } else { t.border_strong })
        .rounded(px(8.))
        .bg(t.bg_window)
        .when(focused, |d| d.shadow(vec![shadow(0., 0., 0., 3., t.focus_ring)]))
        .font_family(fonts::UI)
        .text_size(TEXT_MD)
        .line_height(px(LINE))
        .text_color(t.text_primary)
}

/// A textarea `rows` lines tall in its frame, with its placeholder.
fn textarea(
    state: &Entity<TextareaState>,
    rows: usize,
    placeholder: &'static str,
    window: &Window,
    cx: &App,
) -> gpui::Div {
    let t = theme::tokens(cx);
    let empty = state.read(cx).value().is_empty();
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    frame(focused, &t)
        .when(empty, |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(10.))
                    .left(px(12.))
                    .right(px(12.))
                    .text_color(t.text_tertiary)
                    .child(placeholder),
            )
        })
        .child(
            Textarea::new(state)
                .appearance(false)
                .with_size(gpui::component::Size::Large)
                .text_size(TEXT_MD)
                .line_height(px(LINE))
                .fractional_line_height()
                .h(px(rows as f32 * LINE + 20.))
                .mr(px(-WRAP_MARGIN)),
        )
}

/// A one-line field in its frame.
fn one_line(state: &Entity<InputState>, window: &Window, cx: &App) -> gpui::Div {
    let t = theme::tokens(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    frame(focused, &t).h(px(34.)).px(px(12.)).flex().items_center().child(
        Input::new(state)
            .appearance(false)
            .px(px(0.))
            .py(px(0.))
            .text_size(TEXT_MD),
    )
}

fn new_textarea(value: &str, rows: usize, window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    let value = value.to_owned();
    cx.new(|cx| {
        let mut f = TextareaState::new(window, cx)
            .rows(rows)
            .soft_wrap(true)
            .context_menu(false);
        f.set_value(value, window, cx);
        f
    })
}

fn label_text(text: &'static str, t: &Tokens) -> gpui::Div {
    div()
        .text_size(TEXT_SM)
        .line_height(px(16.8))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.text_secondary)
        .child(text)
}

/// A dialog's head: its title.
fn head(title: String, t: &Tokens) -> gpui::Div {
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
        .child(title)
}

/// A dialog's foot: the error, if any, then `Cancel` and its button.
fn foot(
    id: &'static str,
    error: Option<String>,
    action: &'static str,
    off: bool,
    cancel: impl Fn(&mut Window, &mut App) + 'static,
    go: impl Fn(&mut Window, &mut App) + 'static,
    t: &Tokens,
) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .flex_none()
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
                .py(px(12.))
                .px(px(22.))
                .border_t(px(0.5))
                .border_color(t.separator)
                .child(div().flex_1())
                .child(
                    button(ElementId::Name(format!("{id}-cancel").into()))
                        .ghost()
                        .label("Cancel")
                        .on_click(move |_, window, cx| cancel(window, cx)),
                )
                .child(
                    button(ElementId::Name(format!("{id}-go").into()))
                        .primary()
                        .child(action)
                        .disabled(off)
                        .on_click(move |_, window, cx| go(window, cx)),
                ),
        )
}

/// ⌘Return (Ctrl+Return elsewhere) does `go`; Esc does `close`.
fn keys(
    el: gpui::Div,
    go: impl Fn(&mut Window, &mut App) + 'static,
    close: impl Fn(&mut Window, &mut App) + 'static,
) -> gpui::Div {
    el.capture_key_down(move |e: &KeyDownEvent, window, cx| {
        let m = &e.keystroke.modifiers;
        let mod_key = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if e.keystroke.key == "enter" && mod_key {
            cx.stop_propagation();
            go(window, cx);
        }
    })
    .on_key_down(move |e: &KeyDownEvent, window, cx| {
        if e.keystroke.key == "escape" {
            cx.stop_propagation();
            close(window, cx);
        }
    })
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

// ---- What it does… (RAIL-031) ----------------------------------------------------------

#[derive(Default)]
struct JobUi {
    rail: Option<String>,
    field: Option<Entity<TextareaState>>,
    _sub: Option<Subscription>,
}

/// RAIL-031: `Save`: the rail's job is what the field says, a step for ⌘Z
/// (RAIL-186).
fn save_job(me: &WeakEntity<BoardCanvas>, field: &Entity<TextareaState>, id: &str, window: &mut Window, cx: &mut App) {
    let job = field.read(cx).value().to_string();
    if let Some(c) = me.upgrade() {
        c.update(cx, |c, cx| {
            let patch = nodus_board::rails::RailPatch {
                job: Some(js::trim(&job).to_owned()),
                ..Default::default()
            };
            c.rail_step(id, cx, |c, cx| c.change_rail(id, patch, cx));
        });
    }
    closer(me, |r| r.job = None)(window, cx);
}

fn job_dialog(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("rail-job".into()), cx, |_, _| JobUi::default());
    let Some(rail) = canvas.rails.job.as_deref().and_then(|id| canvas.rail(id)).cloned() else {
        if state.read(cx).rail.is_some() {
            state.update(cx, |s, _| *s = JobUi::default());
        }
        return None;
    };
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let field = match state
        .read(cx)
        .field
        .clone()
        .filter(|_| state.read(cx).rail.as_deref() == Some(&rail.id))
    {
        Some(field) => field,
        None => {
            let field = new_textarea(rail.job.as_deref().unwrap_or(""), 5, window, cx);
            // ⌘Return is the field's own key: it says so with its event.
            let (me, id) = (me.clone(), rail.id.clone());
            let sub = window.subscribe(&field, cx, move |field, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { secondary: true, .. }) {
                    save_job(&me, &field, &id, window, cx);
                }
            });
            state.update(cx, |s, _| {
                s.rail = Some(rail.id.clone());
                s.field = Some(field.clone());
                s._sub = Some(sub);
            });
            field
        }
    };
    let handle = field.read(cx).focus_handle(cx);
    crate::views::inputs::focus_once(
        ElementId::Name(format!("rail-job-focus-{}", rail.id).into()),
        &handle,
        window,
        cx,
    );
    let close = closer(&me, |r| r.job = None);
    let save = {
        let (me, field, id) = (me.clone(), field.clone(), rail.id.clone());
        move |window: &mut Window, cx: &mut App| save_job(&me, &field, &id, window, cx)
    };
    let content = keys(div().flex().flex_col(), save.clone(), close.clone())
        .child(head(format!("What “{}” does", rail.name), &t))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .py(px(16.))
                .px(px(22.))
                .child(textarea(
                    &field,
                    5,
                    "For example: review the pull request, fix what you find, and approve it.",
                    window,
                    cx,
                ))
                .child(
                    div()
                        .text_size(TEXT_SM)
                        .line_height(px(16.8))
                        .text_color(t.text_secondary)
                        .child("Each ticket’s session reads this first. Leave it empty and they just do the ticket."),
                ),
        )
        .child(foot("rail-job", None, "Save", false, close.clone(), save, &t));
    let width = px(520.0_f32.min(f32::from(window.viewport_size().width) - 48.));
    Some(Modal::new(ElementId::Name("rail-job-modal".into()), width, close).render(content, window, cx))
}

// ---- the ticket card (TICKET-023, TICKET-024) -------------------------------------------

/// TICKET-023: `Save`: the card's fields on the ticket; TICKET-012: `Add
/// ticket`: a ticket of them on the draft's rail, or loose on the board
/// (TICKET-035). It closes once the core has them, and says why not when
/// it refuses them.
fn save_card(me: &WeakEntity<BoardCanvas>, state: &Entity<Option<CardUi>>, window: &mut Window, cx: &mut App) {
    let Some((of, (rail, at, chip), title, brief, checks, links, needs)) =
        state.read(cx).as_ref().filter(|c| !c.saving).map(|c| {
            (
                c.of.clone(),
                (c.rail.clone(), c.at, c.chip),
                c.title.clone(),
                c.brief.clone(),
                c.checks.clone(),
                c.links.clone(),
                c.needs.clone(),
            )
        })
    else {
        return;
    };
    let title = js::trim(&title.read(cx).value()).to_owned();
    let brief = js::trim(&brief.read(cx).value()).to_owned();
    if title.is_empty() || brief.is_empty() {
        state.update(cx, |s, cx| {
            if let Some(s) = s {
                s.error = Some(nodus_board::rails::NEEDS_TITLE_AND_BRIEF.to_owned());
            }
            cx.notify();
        });
        return;
    }
    let done_when = lines(&checks.read(cx).value());
    let links = links_of(&links.read(cx).value());
    let Some(canvas) = me.upgrade() else { return };
    state.update(cx, |s, cx| {
        if let Some(s) = s {
            s.saving = true;
            s.error = None;
        }
        cx.notify();
    });
    let task = match &of {
        CardFor::Edit(id) => {
            let patch = TicketPatch {
                title: Some(title),
                brief: Some(brief),
                done_when: Some(done_when),
                needs: Some(needs),
                links: Some(links),
            };
            canvas.update(cx, |c, cx| c.save_ticket(id, patch, cx))
        }
        CardFor::Draft(_) => {
            let new = NewTicket {
                title: Some(title),
                done_when,
                needs,
                links,
                ..NewTicket::from_you(&brief)
            };
            canvas.update(cx, |c, cx| c.add_drafted_ticket(&rail, at, chip, new, cx))
        }
    };
    let (state, close) = (state.clone(), card_closer(me, &of));
    let window_handle = window.window_handle();
    cx.spawn(async move |cx| {
        let result = task.await;
        let _ = cx.update_window(window_handle, |_, window, cx| match result {
            Ok(()) => close(window, cx),
            Err(err) => state.update(cx, |s, cx| {
                if let Some(s) = s {
                    s.saving = false;
                    s.error = Some(err);
                }
                cx.notify();
            }),
        });
    })
    .detach();
}

/// What the ticket card is up for: a ticket to edit (TICKET-023), or a
/// draft of Claude's that couldn't go on its rail, to fix and add
/// (TICKET-012).
#[derive(Debug, Clone, PartialEq)]
enum CardFor {
    Edit(String),
    Draft(u64),
}

/// Closes the ticket card, whichever it's up for: Esc, a click away, or
/// once it's saved. TICKET-067: a chip it came from stays.
fn card_closer(me: &WeakEntity<BoardCanvas>, of: &CardFor) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
    closer(
        me,
        match of {
            CardFor::Edit(_) => |r: &mut RailsUi| r.edit = None,
            CardFor::Draft(_) => RailsUi::close_draft,
        },
    )
}

/// The ticket card's `Cancel`: it closes, and TICKET-067, the chip of a
/// ticket Claude couldn't prepare goes with it.
fn card_canceller(
    me: &WeakEntity<BoardCanvas>,
    of: &CardFor,
    chip: Option<u64>,
) -> impl Fn(&mut Window, &mut App) + Clone + 'static {
    let close = card_closer(me, of);
    let me = me.clone();
    move |window: &mut Window, cx: &mut App| match (chip, me.upgrade()) {
        (Some(key), Some(c)) => c.update(cx, |c, cx| {
            c.drop_chip(Some(key), cx);
            window.focus(&c.focus, cx);
        }),
        _ => close(window, cx),
    }
}

/// What the ticket card starts with.
struct CardSeed {
    of: CardFor,
    /// The ticket's rail, or the draft's.
    rail: String,
    /// TICKET-035: where a draft made on the board goes.
    at: Option<Point>,
    /// TICKET-067: the chip a draft came from.
    chip: Option<u64>,
    /// The ticket's id, so it isn't among its own needs.
    own: Option<String>,
    heading: String,
    action: &'static str,
    title: String,
    brief: String,
    done_when: Vec<String>,
    links: Vec<String>,
    needs: Vec<String>,
    error: Option<String>,
}

impl CardSeed {
    fn of(canvas: &BoardCanvas) -> Option<Self> {
        if let Some(tk) = canvas.rails.edit.as_deref().and_then(|id| canvas.ticket(id)) {
            return Some(Self {
                of: CardFor::Edit(tk.id.clone()),
                rail: tk.rail.clone(),
                at: None,
                chip: None,
                own: Some(tk.id.clone()),
                heading: format!("Edit {}", tk.label()),
                action: "Save",
                title: tk.title.clone(),
                brief: tk.brief.clone(),
                done_when: tk.done_when.clone(),
                links: tk.links.clone(),
                needs: tk.needs.clone(),
                error: None,
            });
        }
        let d = canvas.rails.draft.as_ref()?;
        Some(Self {
            of: CardFor::Draft(d.key),
            rail: d.rail.clone(),
            at: d.at,
            chip: d.chip,
            own: None,
            heading: d.heading(),
            action: "Add ticket",
            title: d.title.clone(),
            brief: d.brief.clone(),
            done_when: d.done_when.clone(),
            links: d.links.clone(),
            needs: Vec::new(),
            error: d.error.clone(),
        })
    }
}

struct CardUi {
    of: CardFor,
    rail: String,
    at: Option<Point>,
    chip: Option<u64>,
    title: Entity<InputState>,
    brief: Entity<TextareaState>,
    checks: Entity<TextareaState>,
    links: Entity<InputState>,
    needs: Vec<String>,
    error: Option<String>,
    saving: bool,
    _subs: Vec<Subscription>,
}

fn ticket_card(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("rail-ticket-card".into()), cx, |_, _| None::<CardUi>);
    let Some(seed) = CardSeed::of(canvas) else {
        if state.read(cx).is_some() {
            state.update(cx, |s, _| *s = None);
        }
        return None;
    };
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    if state.read(cx).as_ref().is_none_or(|c| c.of != seed.of) {
        let title = new_input(&seed.title, "", false, window, cx);
        let brief = new_textarea(&seed.brief, 6, window, cx);
        let checks = new_textarea(&seed.done_when.join("\n"), 3, window, cx);
        let links = new_input(
            &seed.links.join(", "),
            "Spec IDs or files, like RAIL-061, src/export.rs",
            false,
            window,
            cx,
        );
        // Each field redraws the card as it changes, and its ⌘Return saves.
        let on = |watch: Entity<Option<CardUi>>, me: WeakEntity<BoardCanvas>| {
            move |e: &InputEvent, window: &mut Window, cx: &mut App| match e {
                InputEvent::Change => watch.update(cx, |_, cx| cx.notify()),
                InputEvent::PressEnter { secondary: true, .. } => save_card(&me, &watch, window, cx),
                _ => {}
            }
        };
        let subs = vec![
            window.subscribe(&title, cx, {
                let f = on(state.clone(), me.clone());
                move |_, e: &InputEvent, window, cx| f(e, window, cx)
            }),
            window.subscribe(&brief, cx, {
                let f = on(state.clone(), me.clone());
                move |_, e: &InputEvent, window, cx| f(e, window, cx)
            }),
            window.subscribe(&checks, cx, {
                let f = on(state.clone(), me.clone());
                move |_, e: &InputEvent, window, cx| f(e, window, cx)
            }),
            window.subscribe(&links, cx, {
                let f = on(state.clone(), me.clone());
                move |_, e: &InputEvent, window, cx| f(e, window, cx)
            }),
        ];
        state.update(cx, |s, _| {
            *s = Some(CardUi {
                of: seed.of.clone(),
                rail: seed.rail.clone(),
                at: seed.at,
                chip: seed.chip,
                title,
                brief,
                checks,
                links,
                needs: seed.needs.clone(),
                error: seed.error.clone(),
                saving: false,
                _subs: subs,
            });
        });
    }
    let (title, brief, checks, links, needs, error, saving) = {
        let c = state.read(cx).as_ref()?;
        (
            c.title.clone(),
            c.brief.clone(),
            c.checks.clone(),
            c.links.clone(),
            c.needs.clone(),
            c.error.clone(),
            c.saving,
        )
    };
    let handle = title.read(cx).focus_handle(cx);
    let focus_key = match &seed.of {
        CardFor::Edit(id) => format!("rail-card-focus-{id}"),
        CardFor::Draft(key) => format!("rail-card-focus-draft-{key}"),
    };
    crate::views::inputs::focus_once(ElementId::Name(focus_key.into()), &handle, window, cx);
    let board = canvas.board()?;
    let tickets = Tickets::new(&board.tickets);
    let close = card_closer(&me, &seed.of);
    let save = {
        let (me, state) = (me.clone(), state.clone());
        move |window: &mut Window, cx: &mut App| save_card(&me, &state, window, cx)
    };

    // TICKET-024: a chip a need, with its ×, and `Add…`.
    let need_chips: Vec<AnyElement> = needs
        .iter()
        .enumerate()
        .map(|(i, need)| {
            let text = tickets
                .get(need)
                .map_or_else(|| need.clone(), |n| format!("{} · {}", n.label(), n.title));
            let (state, need) = (state.clone(), need.clone());
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(24.))
                .pl(px(9.))
                .pr(px(4.))
                .max_w(px(260.))
                .rounded(px(7.))
                .bg(t.bg_sunken)
                .border(px(0.5))
                .border_color(t.border_strong)
                .text_size(TEXT_SM)
                .text_color(t.text_primary)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(text),
                )
                .child(
                    div()
                        .id(ElementId::Name(format!("rail-card-need-x-{i}").into()))
                        .flex_none()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(4.))
                        .hover(|d| d.bg(t.bg_hover))
                        .child(icon(Icon::X, 11., 2.2, t.text_secondary))
                        .on_click(move |_, _, cx| {
                            state.update(cx, |s, cx| {
                                if let Some(s) = s {
                                    s.needs.retain(|n| n != &need);
                                }
                                cx.notify();
                            });
                        }),
                )
                .into_any_element()
        })
        .collect();
    let add_need = {
        let (state, me, own, rail) = (state.clone(), me.clone(), seed.own.clone(), seed.rail.clone());
        div()
            .id("rail-card-need-add")
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .px(px(9.))
            .rounded(px(7.))
            .border(px(0.5))
            .border_color(t.border_strong)
            .text_size(TEXT_SM)
            .text_color(t.text_secondary)
            .hover(|d| d.bg(t.bg_hover))
            .child(icon(Icon::Plus, 11., 2.2, t.text_secondary))
            .child("Add…")
            .on_click(move |e, _, cx| {
                let at = e.position();
                let items = need_menu(own.as_deref(), &rail, &state, cx, &me);
                if let Some(c) = me.upgrade() {
                    c.update(cx, |c, cx| c.open_menu(at, items, cx));
                }
            })
    };

    let content = keys(div().flex().flex_col().min_h_0(), save.clone(), close.clone())
        .max_h(px((f32::from(window.viewport_size().height) * 0.86).min(760.)))
        .child(head(seed.heading.clone(), &t))
        .child(
            div()
                .id("rail-card-body")
                .flex()
                .flex_col()
                .gap(px(12.))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .py(px(16.))
                .px(px(22.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label_text("Title", &t))
                        .child(one_line(&title, window, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label_text("Brief", &t))
                        .child(textarea(&brief, 6, "", window, cx)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label_text("Done when", &t))
                        .child(textarea(
                            &checks,
                            3,
                            "One check a line, like: the export test passes",
                            window,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label_text("Needs", &t))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(6.))
                                .children(need_chips)
                                .child(add_need),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(label_text("Links", &t))
                        .child(one_line(&links, window, cx)),
                ),
        )
        .child(foot(
            "rail-card",
            error,
            seed.action,
            saving,
            card_canceller(&me, &seed.of, seed.chip),
            save,
            &t,
        ));
    let width = px(560.0_f32.min(f32::from(window.viewport_size().width) - 48.));
    Some(Modal::new(ElementId::Name("rail-card-modal".into()), width, close).render(content, window, cx))
}

/// TICKET-024: `Add…`: the board's other tickets, this rail's first, as
/// `T-40 · <title>`; one that would make a loop is refused in the card. A
/// draft (`own` none) can't make one: nothing needs it yet.
fn need_menu(
    own: Option<&str>,
    rail: &str,
    state: &Entity<Option<CardUi>>,
    cx: &App,
    me: &WeakEntity<BoardCanvas>,
) -> Vec<MenuItem> {
    let Some(board) = me.upgrade().and_then(|c| c.read(cx).board().cloned()) else {
        return Vec::new();
    };
    let have: Vec<String> = state.read(cx).as_ref().map(|c| c.needs.clone()).unwrap_or_default();
    let mut others: Vec<&BoardTicket> = board
        .tickets
        .iter()
        // TICKET-052: one with no number yet can't be needed.
        .filter(|o| Some(o.id.as_str()) != own && !have.contains(&o.id) && o.number > 0)
        .collect();
    others.sort_by_key(|o| (o.rail != rail, o.number));
    others
        .into_iter()
        .map(|o| {
            let (state, need, me, own) = (state.clone(), o.id.clone(), me.clone(), own.map(str::to_owned));
            MenuItem::Item {
                label: format!("{} · {}", label(o.number), o.title).into(),
                icon: None,
                hint: None,
                danger: false,
                disabled: false,
                on_select: std::rc::Rc::new(move |_, cx| {
                    let refused = me.upgrade().and_then(|c| {
                        let id = own.as_deref()?;
                        let board = c.read(cx).board()?.clone();
                        let tickets = Tickets::new(&board.tickets);
                        let mut needs = state.read(cx).as_ref()?.needs.clone();
                        needs.push(need.clone());
                        order::check_loops(&tickets, id, &needs).err()
                    });
                    state.update(cx, |s, cx| {
                        if let Some(s) = s {
                            match refused {
                                Some(err) => s.error = Some(err),
                                None => {
                                    s.error = None;
                                    s.needs.push(need.clone());
                                }
                            }
                        }
                        cx.notify();
                    });
                }),
            }
        })
        .collect()
}

// ---- Retry with a note… (RAIL-084) ------------------------------------------------------

#[derive(Default)]
struct RetryUi {
    ticket: Option<String>,
    field: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
}

fn retry_dialog(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("rail-retry".into()), cx, |_, _| RetryUi::default());
    let Some(tk) = canvas
        .rails
        .retry_note
        .as_deref()
        .and_then(|id| canvas.ticket(id))
        .cloned()
    else {
        if state.read(cx).ticket.is_some() {
            state.update(cx, |s, _| *s = RetryUi::default());
        }
        return None;
    };
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let close = closer(&me, |r| r.retry_note = None);
    let go = {
        let (me, state, id, close) = (me.clone(), state.clone(), tk.id.clone(), close.clone());
        move |window: &mut Window, cx: &mut App| {
            let note = state
                .read(cx)
                .field
                .as_ref()
                .map(|f| js::trim(&f.read(cx).value()).to_owned())
                .unwrap_or_default();
            if let Some(c) = me.upgrade() {
                c.update(cx, |c, cx| {
                    c.retry_ticket(&id, Some(note).filter(|n| !n.is_empty()), cx);
                });
            }
            close(window, cx);
        }
    };
    let field = match state
        .read(cx)
        .field
        .clone()
        .filter(|_| state.read(cx).ticket.as_deref() == Some(&tk.id))
    {
        Some(field) => field,
        None => {
            let field = new_input("", "What should it do differently?", false, window, cx);
            let go = go.clone();
            let sub = window.subscribe(&field, cx, move |_, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    go(window, cx);
                }
            });
            state.update(cx, |s, _| {
                s.ticket = Some(tk.id.clone());
                s.field = Some(field.clone());
                s._sub = Some(sub);
            });
            field
        }
    };
    let handle = field.read(cx).focus_handle(cx);
    crate::views::inputs::focus_once(
        ElementId::Name(format!("rail-retry-focus-{}", tk.id).into()),
        &handle,
        window,
        cx,
    );
    let content = keys(div().flex().flex_col(), go.clone(), close.clone())
        .child(head(format!("Retry {}", tk.label()), &t))
        .child(div().py(px(16.)).px(px(22.)).child(one_line(&field, window, cx)))
        .child(foot("rail-retry", None, "Retry", false, close.clone(), go, &t));
    let width = px(460.0_f32.min(f32::from(window.viewport_size().width) - 48.));
    Some(Modal::new(ElementId::Name("rail-retry-modal".into()), width, close).render(content, window, cx))
}

// ---- Put on rail (TICKET-015) -------------------------------------------------------------

/// The popover's width.
const TAKE_W: f32 = 320.;
/// About how tall it is with an error, to keep it on the board.
const TAKE_H: f32 = 190.;

#[derive(Default)]
struct TakeUi {
    session: Option<String>,
    field: Option<Entity<InputState>>,
    _sub: Option<Subscription>,
}

/// TICKET-015: at the drop, `Put “<card>” on “<rail>”` with the step's
/// field, `Cancel` and `Put on rail` (Return); a refusal under the field.
/// Esc, `Cancel` or a press elsewhere sends the card back.
fn take_popover(canvas: &BoardCanvas, window: &mut Window, cx: &mut Context<'_, BoardCanvas>) -> Option<AnyElement> {
    let state = window.use_keyed_state(ElementId::Name("rail-take".into()), cx, |_, _| TakeUi::default());
    let Some(take) = canvas.rails.take.clone() else {
        if state.read(cx).session.is_some() {
            state.update(cx, |s, _| *s = TakeUi::default());
        }
        return None;
    };
    let t = theme::tokens(cx);
    let me = cx.entity().downgrade();
    let go = {
        let (me, state) = (me.clone(), state.clone());
        move |window: &mut Window, cx: &mut App| {
            let step = state
                .read(cx)
                .field
                .as_ref()
                .map(|f| f.read(cx).value().to_string())
                .unwrap_or_default();
            if let Some(c) = me.upgrade() {
                c.update(cx, |c, cx| c.put_on_rail(step, window, cx));
            }
        }
    };
    let cancel = {
        let me = me.clone();
        move |window: &mut Window, cx: &mut App| {
            if let Some(c) = me.upgrade() {
                c.update(cx, |c, cx| c.cancel_take(window, cx));
            }
        }
    };
    let field = match state
        .read(cx)
        .field
        .clone()
        .filter(|_| state.read(cx).session.as_deref() == Some(&take.session))
    {
        Some(field) => field,
        None => {
            let field = new_input("", step_placeholder(take.queued), false, window, cx);
            let go = go.clone();
            let sub = window.subscribe(&field, cx, move |_, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    go(window, cx);
                }
            });
            state.update(cx, |s, _| {
                s.session = Some(take.session.clone());
                s.field = Some(field.clone());
                s._sub = Some(sub);
            });
            field
        }
    };
    let handle = field.read(cx).focus_handle(cx);
    crate::views::inputs::focus_once(
        ElementId::Name(format!("rail-take-focus-{}", take.session).into()),
        &handle,
        window,
        cx,
    );

    // At the drop, under the card's middle, kept on the board.
    let vp = canvas.viewport;
    let (cw, ch) = (
        f32::from(canvas.bounds.size.width),
        f32::from(canvas.bounds.size.height),
    );
    let x = ((vp.x + take.at.x * vp.zoom) as f32 - TAKE_W / 2.).clamp(12., (cw - TAKE_W - 12.).max(12.));
    let y = ((vp.y + take.at.y * vp.zoom) as f32 + 12.).clamp(12., (ch - TAKE_H).max(12.));
    let rise = crate::components::tween::enter(
        window,
        cx,
        ElementId::Name(format!("rail-take-in-{}", take.session).into()),
        Duration::from_millis(120),
        motion::ease_out,
    );

    let esc = cancel.clone();
    let popover = div()
        .id("rail-take")
        .absolute()
        .left(px(x))
        .top(px(y + 6. * (1. - rise)))
        .w(px(TAKE_W))
        .occlude()
        .opacity(rise)
        .flex()
        .flex_col()
        .gap(px(10.))
        .pt(px(14.))
        .px(px(14.))
        .pb(px(12.))
        .rounded(px(12.))
        .bg(t.bg_elevated)
        .border(px(0.5))
        .border_color(t.border_strong)
        .shadow(t.lg())
        .font_family(fonts::UI)
        .cursor(gpui::CursorStyle::Arrow)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_key_down(move |e: &KeyDownEvent, window, cx| {
            if e.keystroke.key == "escape" {
                cx.stop_propagation();
                esc(window, cx);
            }
        })
        .child(
            div()
                .text_size(TEXT_MD)
                .line_height(px(18.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text_primary)
                .line_clamp(2)
                .text_ellipsis()
                .child(take.heading.clone()),
        )
        .child(one_line(&field, window, cx))
        .when_some(take.error.clone(), |d, error| {
            d.child(
                div()
                    .py(px(6.))
                    .px(px(10.))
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
                .child(div().flex_1())
                .child({
                    let cancel = cancel.clone();
                    button("rail-take-cancel")
                        .ghost()
                        .label("Cancel")
                        .on_click(move |_, window, cx| cancel(window, cx))
                })
                .child(
                    button("rail-take-go")
                        .primary()
                        .child("Put on rail")
                        .disabled(take.busy)
                        .on_click(move |_, window, cx| go(window, cx)),
                ),
        );
    // A press anywhere else on the board sends the card back.
    let backdrop = {
        let (left, right) = (cancel.clone(), cancel);
        div()
            .id("rail-take-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                left(window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                right(window, cx);
            })
    };
    Some(
        div()
            .absolute()
            .inset_0()
            .child(backdrop)
            .child(popover)
            .into_any_element(),
    )
}
