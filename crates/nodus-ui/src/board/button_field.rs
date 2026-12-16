//! Making a button on the spot (spec 31 BTN-030…BTN-034). The board menu's
//! `New button here…`, the ring's Button wedge and the New grid's `Button…`
//! open a one-line field shaped like a pill at a spot on the board, which
//! follows pan and zoom. Enter hands its line to Claude (`actions:draft`)
//! and the field turns into Claude's look while it drafts; the button is
//! then saved there (`actions:save` with `tileAt`), its pill arrives in the
//! field's place and is selected, and making it is a step ⌘Z takes back. A
//! draft goes on in the background, so another field can be opened while
//! it does; a failure brings the field back with why.

use std::time::{Duration, Instant};

use gpui::component::input::{InputEvent, InputState, Redo, Undo};
use gpui::{
    AnyElement, App, AppContext as _, Context, CursorStyle, Entity, Focusable as _, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Point as GPoint, Styled, StyledText, Subscription,
    Window, div, px,
};
use nodus_board::drawing::{Button, Change};
use nodus_board::geometry::Point;
use nodus_domain::{ActionLists, Rect, js};
use serde_json::{Value, json};

use super::canvas::BoardCanvas;
use super::cards::ticket;
use super::overlays::add_bar::CanvasBox;
use super::units::{fu, zoomed};
use crate::components::icon::{Icon, icon};
use crate::components::tween::enter;
use crate::theme::{self, ai, motion};
use crate::usage::{Feature, Via};

/// BTN-031: the field's placeholder.
pub const PLACEHOLDER: &str = "What should it do?";
/// BTN-032: what Claude's look says in the field's place while it drafts.
pub const WRITING: &str = "Writing the button…";

/// BTN-031: the field's height, and its width, growing with what's typed
/// up to the most, in board units.
pub const FIELD_H: f64 = 32.0;
pub const FIELD_W: f64 = 240.0;
pub const FIELD_MAX_W: f64 = 420.0;
/// Its padding, icon and the gap before the words, as a pill's (BTN-010).
const PAD_LEFT: f64 = 10.0;
const PAD_RIGHT: f64 = 12.0;
const ICON: f64 = 16.0;
const ICON_GAP: f64 = 6.0;
/// The accent outline (BTN-031) and the error line's gap under the field.
const OUTLINE: f32 = 1.5;
const ERROR_GAP: f32 = 6.0;
/// What may be typed, in UTF-16 units, as a rail's field takes.
const LINE_MAX: usize = super::rail_lane::FIELD_MAX;
/// A saved button whose pill hasn't come onto the board by now stops
/// waiting for it (as BOARD's `show_when_there` does).
const ARRIVES_WITHIN: Duration = Duration::from_secs(10);

/// BTN-032: what the field says under it when the draft failed.
pub fn draft_failed(message: &str) -> String {
    format!("Claude couldn’t draft it: {message}")
}

/// BTN-031: the field's width for words `typed` units wide: 240, growing
/// with them up to 420.
pub fn field_width(typed: f64) -> f64 {
    (PAD_LEFT + ICON + ICON_GAP + typed + PAD_RIGHT).clamp(FIELD_W, FIELD_MAX_W)
}

/// BTN-030: the field opened at `p` has its left edge there and its middle
/// level with it, as words put there do (SHAPE-004), rounded.
pub fn field_spot(p: Point) -> Point {
    Point {
        x: js::round(p.x),
        y: js::round(p.y - FIELD_H / 2.0),
    }
}

/// BTN-030: the New grid's field, in the middle of the view.
pub fn middle_spot(view: Rect) -> Point {
    field_spot(Point {
        x: view.x + view.w / 2.0 - FIELD_W / 2.0,
        y: view.y + view.h / 2.0,
    })
}

/// BTN-031: a press elsewhere closes the field while nothing is typed in
/// it, and leaves it open once something is.
pub fn press_away_closes(text: &str) -> bool {
    js::trim(text).is_empty()
}

/// BTN-004, BTN-032: what's saved for a button drafted from `line`, where
/// its field's top-left `at` was: [`nodus_actions::dialog::spot_button`],
/// with its place asked for (`tileAt`).
pub fn spot_raw(id: &str, line: &str, draft: nodus_domain::ActionDraft, at: Point, now: f64) -> Option<Value> {
    let mut raw = nodus_actions::dialog::spot_button(id, line, draft, now)?;
    raw.as_object_mut()?
        .insert("tileAt".into(), json!({ "x": at.x, "y": at.y }));
    Some(raw)
}

/// BTN-031: the open field.
pub(crate) struct Field {
    /// Its top-left on the board.
    pub at: Point,
    /// Where it was opened from, which the button counts as (BTN-070).
    pub via: Via,
    /// Made the first time it's drawn, as it needs the window.
    input: Option<Entity<InputState>>,
    /// The words it opens with: a failed draft's (BTN-032).
    words: String,
    /// BTN-032: why the last draft of these words failed.
    pub error: Option<String>,
    /// Tells one field's entrance from the last one's.
    serial: u64,
    _sub: Option<Subscription>,
}

impl Field {
    /// What's typed in it.
    fn text(&self, cx: &App) -> String {
        self.input
            .as_ref()
            .map_or_else(|| self.words.clone(), |i| i.read(cx).value().to_string())
    }
}

/// BTN-032, BTN-034: a button being drafted and saved, shown as Claude's
/// look where its field was until its pill is on the board.
pub(crate) struct Drafting {
    /// The new button's id.
    pub id: String,
    pub at: Point,
    /// Its field's width when Enter was pressed.
    pub w: f64,
    pub line: String,
    pub via: Via,
    /// When it was saved, its pill on its way.
    pub saved: Option<Instant>,
}

/// What the canvas keeps for making buttons on the spot.
#[derive(Default)]
pub(crate) struct ButtonFields {
    /// BTN-034: one field open at a time.
    pub field: Option<Field>,
    pub drafting: Vec<Drafting>,
    serial: u64,
    /// The field as last drawn, in canvas px, for presses and the driver.
    drawn: Option<CanvasBox>,
}

impl BoardCanvas {
    /// BTN-030: the board menu's `New button here…` or the ring's Button
    /// wedge: the field opens at `p`, taking the place of one that was
    /// open. Not over the dock, nor on a board that can't change.
    pub(crate) fn open_button_field(&mut self, p: Point, via: Via, cx: &mut Context<'_, Self>) {
        if self.read_only() || self.in_dock(p) {
            return;
        }
        self.put_button_field(field_spot(p), via, String::new(), None, cx);
    }

    /// BTN-030: the New grid's `Button…`: the field in the middle of the view.
    pub(crate) fn open_button_field_in_view(&mut self, cx: &mut Context<'_, Self>) {
        if self.read_only() {
            return;
        }
        self.put_button_field(middle_spot(self.visible_rect()), Via::Grid, String::new(), None, cx);
    }

    fn put_button_field(
        &mut self,
        at: Point,
        via: Via,
        words: String,
        error: Option<String>,
        cx: &mut Context<'_, Self>,
    ) {
        self.buttons.serial += 1;
        self.buttons.field = Some(Field {
            at,
            via,
            input: None,
            words,
            error,
            serial: self.buttons.serial,
            _sub: None,
        });
        cx.notify();
    }

    /// BTN-031: Esc closes the field, and the keyboard goes back to the board.
    fn close_button_field(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.buttons.field.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// BTN-031: a press at `at` (window px) away from the field closes it
    /// while it's empty; with words in it, it stays. The press goes on to
    /// what's there either way.
    pub(crate) fn button_field_pressed_away(&mut self, at: GPoint<Pixels>, cx: &mut Context<'_, Self>) {
        let Some(field) = self.buttons.field.as_ref() else {
            return;
        };
        let (x, y) = self.local(at);
        let (x, y) = (x as f32, y as f32);
        let inside = self
            .buttons
            .drawn
            .is_some_and(|(bx, by, bw, bh)| x >= bx && x <= bx + bw && y >= by && y <= by + bh);
        if !inside && press_away_closes(&field.text(cx)) {
            self.buttons.field = None;
            cx.notify();
        }
    }

    /// BTN-032, BTN-034: Enter with words in the field: Claude drafts the
    /// button (`actions:draft`) while its look takes the field's place, and
    /// it's saved where the field was (`actions:save` with `tileAt`). The
    /// keyboard goes back to the board, so another can be started meanwhile.
    fn button_field_enter(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(field) = self.buttons.field.as_ref() else {
            return;
        };
        let line = js::trim(&field.text(cx)).to_owned();
        if line.is_empty() {
            return;
        }
        let Some(field) = self.buttons.field.take() else {
            return;
        };
        let measure = ticket::measurer(window, 13.0, FontWeight::NORMAL, false);
        let drafting = Drafting {
            id: uuid::Uuid::new_v4().to_string(),
            at: field.at,
            w: field_width(measure(&line)),
            line: line.clone(),
            via: field.via,
            saved: None,
        };
        let (id, at) = (drafting.id.clone(), drafting.at);
        self.buttons.drafting.push(drafting);
        window.focus(&self.focus, cx);
        let (nodus, rt) = (self.nodus(cx), crate::board::core_rt(cx));
        let project_id = self.project_id.clone();
        let now = crate::parity::now_ms(cx);
        let made_id = id.clone();
        cx.spawn(async move |this, cx| {
            let made = crate::board::on_core(&rt, async move {
                let draft = nodus
                    .actions()
                    .draft(&project_id, &line)
                    .await
                    .map_err(|e| draft_failed(e.message()))?;
                let raw = spot_raw(&id, &line, draft, at, now).ok_or_else(|| draft_failed("it has no prompt"))?;
                nodus
                    .actions()
                    .save(&project_id, &raw)
                    .await
                    .map_err(|e| e.message().to_owned())
            })
            .await;
            let _ = this.update(cx, |c, cx| c.button_saved(&made_id, made, cx));
        })
        .detach();
        cx.notify();
    }

    /// BTN-032, BTN-070: the button `id` is saved: the board takes its
    /// project's buttons, it's counted where its field was opened from, and
    /// its pill comes with the board's next snapshot ([`Self::buttons_arrived`]).
    /// A failure brings the field back where it was, with the words and why;
    /// while another field has words in it, the toast says why instead.
    fn button_saved(&mut self, id: &str, made: Result<ActionLists, String>, cx: &mut Context<'_, Self>) {
        let Some(i) = self.buttons.drafting.iter().position(|d| d.id == id) else {
            return;
        };
        match made {
            Ok(lists) => {
                let via = self.buttons.drafting[i].via;
                self.buttons.drafting[i].saved = Some(Instant::now());
                self.used(Feature::ButtonNew, via, None, cx);
                self.state.update(cx, |s, cx| s.set_actions(lists, cx));
                self.buttons_arrived(cx);
            }
            Err(why) => {
                let gone = self.buttons.drafting.remove(i);
                let busy = self
                    .buttons
                    .field
                    .as_ref()
                    .is_some_and(|f| !press_away_closes(&f.text(cx)));
                if busy {
                    self.show_toast(why, cx);
                } else {
                    self.put_button_field(gone.at, gone.via, gone.line, Some(why), cx);
                }
            }
        }
        cx.notify();
    }

    /// BTN-032, BTN-033: saved buttons whose pills are on the board now:
    /// Claude's look where each field was goes as the pill arrives there
    /// (MOTION-010), the pill is selected, and making it is one step ⌘Z
    /// takes back (BTN-026's `Change::button`). Run as each snapshot comes.
    pub(crate) fn buttons_arrived(&mut self, cx: &mut Context<'_, Self>) {
        let Some(board) = self.board.as_ref() else {
            return;
        };
        let mut came = Vec::new();
        self.buttons.drafting.retain(
            |d| match d.saved.is_some().then(|| Button::of(board, &d.id)).flatten() {
                Some(button) => {
                    came.push(button);
                    false
                }
                None => true,
            },
        );
        for button in came {
            let id = button.action.id.clone();
            let mut change = Change::default();
            change.button(None, Some(button));
            self.history.commit(None, change);
            self.show_node(&id, cx);
        }
    }

    /// The field's text field, made the first time it's drawn, with the
    /// keyboard.
    fn button_field_input(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Option<Entity<InputState>> {
        let field = self.buttons.field.as_ref()?;
        if let Some(input) = &field.input {
            return Some(input.clone());
        }
        let words = field.words.clone();
        let input = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .placeholder(PLACEHOLDER)
                .context_menu(false)
                .validate(|text, _| js::utf16_len(text) <= LINE_MAX);
            s.set_value(words, window, cx);
            s
        });
        let sub = cx.subscribe_in(&input, window, |c, _, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => c.button_field_enter(window, cx),
            // It grows with what's typed.
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        take_keyboard(&input, window, cx);
        let field = self.buttons.field.as_mut()?;
        field.input = Some(input.clone());
        field._sub = Some(sub);
        Some(input)
    }

    /// BTN-031, BTN-032: the open field and Claude's look where each draft's
    /// field was, at their spots on the board, following pan and zoom.
    pub(crate) fn render_button_fields(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> Vec<AnyElement> {
        self.buttons.drawn = None;
        self.buttons
            .drafting
            .retain(|d| d.saved.is_none_or(|at| at.elapsed() < ARRIVES_WITHIN));
        let t = theme::tokens(cx);
        let vp = self.viewport;
        let zoom = vp.zoom as f32;
        let on_canvas = |p: Point| ((vp.x + p.x * vp.zoom) as f32, (vp.y + p.y * vp.zoom) as f32);
        let moving = !crate::parity::frozen(cx) && !cx.reduce_motion();
        let mut out = Vec::new();

        // BTN-032: Claude's look in each drafting field's place (spec 15).
        let looks: Vec<(String, Point, f64)> = self
            .buttons
            .drafting
            .iter()
            .map(|d| (d.id.clone(), d.at, d.w))
            .collect();
        if !looks.is_empty() {
            let ms = |ms: f64| Duration::from_millis(ms as u64);
            let (sweep, tw) = if moving {
                let sweep = crate::components::ambient::cycle(window, cx, "button-field-sweep", ms(ai::SWEEP_MS));
                let twinkle = crate::components::ambient::cycle(window, cx, "button-field-twinkle", ms(ai::TWINKLE_MS));
                (Some(f64::from(sweep)), ai::twinkle(f64::from(twinkle)))
            } else {
                (None, 0.0)
            };
            for (id, at, w) in looks {
                let words = match sweep {
                    Some(phase) => StyledText::new(WRITING)
                        .with_highlights(ai::sweep_highlights(WRITING, phase, t.text_primary))
                        .into_any_element(),
                    None => WRITING.into_any_element(),
                };
                let look = pill(&t, w, zoom)
                    .id(gpui::ElementId::Name(format!("button-writing-{id}").into()))
                    .border_color(t.border_strong)
                    .text_color(t.text_secondary)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(fu(ICON as f32))
                            .child(ai::sparkle(12.0 * zoom, 2.0 * zoom, ai::SPARKLE, tw)),
                    )
                    .child(div().ml(fu(ICON_GAP as f32)).whitespace_nowrap().child(words));
                let (x, y) = on_canvas(at);
                out.push(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .child(zoomed(zoom, look))
                        .into_any_element(),
                );
            }
        }

        // BTN-031: the field, with the keyboard.
        let Some(input) = self.button_field_input(window, cx) else {
            return out;
        };
        let Some(field) = self.buttons.field.as_ref() else {
            return out;
        };
        let (at, serial, error) = (field.at, field.serial, field.error.clone());
        let measure = ticket::measurer(window, 13.0, FontWeight::NORMAL, false);
        let w = field_width(measure(&input.read(cx).value()));
        let (x, y) = on_canvas(at);
        self.buttons.drawn = Some((x, y, (w * vp.zoom) as f32, (FIELD_H * vp.zoom) as f32));
        let (undo, redo) = (input.clone(), input.clone());
        let press = input.clone();
        let body = pill(&t, w, zoom)
            .id("button-field")
            .border_color(t.accent)
            .text_color(t.text_primary)
            .cursor(CursorStyle::IBeam)
            // A press in it gives it the keyboard, and is its own.
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if !press.read(cx).focus_handle(cx).is_focused(window) {
                    press.update(cx, |s, cx| s.focus(window, cx));
                }
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.close_button_field(window, cx);
                }
            }))
            // The field's own ⌘Z and ⇧⌘Z run first: empty, they're the board's.
            .capture_action(cx.listener(move |this, _: &Undo, _, cx| {
                if js::trim(&undo.read(cx).value()).is_empty() && this.undo(Via::Shortcut, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(move |this, _: &Redo, _, cx| {
                if js::trim(&redo.read(cx).value()).is_empty() && this.redo(Via::Shortcut, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(crate::components::text_field::paste_within(&input, LINE_MAX))
            .child(icon(Icon::Zap, ICON as f32 * zoom, 2.0, t.accent).flex_none())
            .child(
                div()
                    .ml(fu(ICON_GAP as f32))
                    .flex_1()
                    .min_w_0()
                    .child(crate::components::text_field::input(&input, px(18. * zoom), false)),
            );
        // BTN-032: why the last draft of these words failed, under it.
        let why = error.map(|why| {
            div()
                .mt(fu(ERROR_GAP))
                .w(fu(w as f32))
                .px(fu(PAD_LEFT as f32))
                .text_size(fu(11.))
                .line_height(fu(14.))
                .text_color(t.status_waiting)
                .child(why)
        });
        // It fades in as the board's menus do (UI-167).
        let shown = enter(
            window,
            cx,
            ("button-field-in", serial as usize),
            Duration::from_millis(90),
            motion::ease_out,
        );
        out.push(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .opacity(shown)
                .occlude()
                .child(zoomed(zoom, div().flex().flex_col().child(body).children(why)))
                .into_any_element(),
        );
        out
    }

    /// The driver's `buttons-ui` (automation.rs), in window points: the open
    /// field (its words, whether it has the keyboard, why its last draft
    /// failed, where it was opened from, and its box as last drawn) and the
    /// drafts under way, each with where Claude's look is.
    pub(crate) fn buttons_report(&self, window: &Window, cx: &App) -> Value {
        let (ox, oy) = (f32::from(self.bounds.origin.x), f32::from(self.bounds.origin.y));
        let vp = self.viewport;
        let field = self.buttons.field.as_ref().map(|f| {
            let focused = f
                .input
                .as_ref()
                .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
            let drawn = self
                .buttons
                .drawn
                .map(|(x, y, w, h)| json!({ "x": ox + x, "y": oy + y, "w": w, "h": h }));
            json!({
                "text": f.text(cx),
                "focused": focused,
                "error": f.error,
                "via": f.via.as_str(),
                "at": { "x": f.at.x, "y": f.at.y },
                "box": drawn,
            })
        });
        let drafting: Vec<Value> = self
            .buttons
            .drafting
            .iter()
            .map(|d| {
                json!({
                    "id": d.id,
                    "line": d.line,
                    "saved": d.saved.is_some(),
                    "x": ox + (vp.x + d.at.x * vp.zoom) as f32,
                    "y": oy + (vp.y + d.at.y * vp.zoom) as f32,
                    "w": (d.w * vp.zoom) as f32,
                    "h": (FIELD_H * vp.zoom) as f32,
                })
            })
            .collect();
        json!({ "field": field, "drafting": drafting })
    }
}

/// BTN-031: the field takes the keyboard in the frame that draws it, so
/// letters typed straight after opening it go in it, not to the board's
/// keys; and again once it's drawn, asking for the frames that takes, in
/// case what opened it (a menu closing) handed the keyboard back meanwhile.
fn take_keyboard(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    input.update(cx, |s, cx| s.focus(window, cx));
    let input = input.clone();
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            input.update(cx, |s, cx| s.focus(window, cx));
        });
        window.refresh();
    });
    window.refresh();
}

/// BTN-031: the field's pill, `w` units wide: 32 tall, round, on the
/// raised surface with the small card shadow, as a button's pill is.
fn pill(t: &theme::tokens::Tokens, w: f64, zoom: f32) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .w(fu(w as f32))
        .h(fu(FIELD_H as f32))
        .pl(fu(PAD_LEFT as f32))
        .pr(fu(PAD_RIGHT as f32))
        .rounded(fu(FIELD_H as f32 / 2.0))
        .bg(t.bg_elevated)
        .border(fu(OUTLINE))
        .shadow(crate::views::card::shadows(&t.shadow_sm, zoom))
        .text_size(fu(13.))
        .line_height(fu(18.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::ActionDraft;

    #[test]
    fn btn_031_the_field_grows_with_what_is_typed() {
        assert_eq!(field_width(0.0), FIELD_W);
        assert_eq!(field_width(100.0), FIELD_W, "short words fit in 240");
        // Its padding, icon and gap: 44 units besides the words.
        assert_eq!(field_width(250.0), 294.0);
        assert_eq!(field_width(1000.0), FIELD_MAX_W);
        // A press elsewhere closes it only while it's empty.
        assert!(press_away_closes(""));
        assert!(press_away_closes("   "));
        assert!(!press_away_closes("sum up the PRs"));
        assert_eq!(PLACEHOLDER, "What should it do?");
    }

    #[test]
    fn btn_030_the_field_opens_on_the_spot_or_mid_view() {
        // The menu's or the ring's spot: its left edge there, its middle level.
        let at = field_spot(Point { x: 300.4, y: 200.0 });
        assert_eq!((at.x, at.y), (300.0, 184.0));
        // The New grid's: the middle of the view.
        let view = Rect {
            x: -100.0,
            y: 50.0,
            w: 1000.0,
            h: 600.0,
        };
        let at = middle_spot(view);
        assert_eq!((at.x, at.y), (280.0, 334.0));
        assert_eq!(at.x + FIELD_W / 2.0, view.x + view.w / 2.0);
        assert_eq!(at.y + FIELD_H / 2.0, view.y + view.h / 2.0);
    }

    #[test]
    fn btn_032_a_drafted_button_is_saved_where_its_field_was() {
        let draft = ActionDraft {
            name: "PR Sweep".into(),
            icon: "git-pull-request".into(),
            prompt: "Sum up the open PRs.".into(),
            when: "every weekday at 9".into(),
        };
        let line = "every weekday at 9, sum up the open PRs";
        let raw = spot_raw("b", line, draft, Point { x: 300.0, y: 184.0 }, 5.0).unwrap();
        assert_eq!(raw["tileAt"], json!({ "x": 300.0, "y": 184.0 }));
        assert_eq!(raw["description"], line);
        assert_eq!(
            (raw["id"].as_str(), raw["name"].as_str()),
            (Some("b"), Some("PR Sweep"))
        );
        // SCHED-008: it's a scheduled button.
        assert_eq!(raw["schedule"]["days"], json!([1, 2, 3, 4, 5]));
        assert_eq!(
            draft_failed("claude exited with code 1"),
            "Claude couldn’t draft it: claude exited with code 1"
        );
    }
}
