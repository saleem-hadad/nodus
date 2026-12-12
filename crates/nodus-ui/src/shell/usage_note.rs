//! The note about counting (29 USAGE-190…USAGE-192): a small card in the
//! window's bottom-right corner, above the board's minimap and so clear of
//! the bar, that says what Nodus counts, with What's counted, Turn off and OK. It waits for What's new to
//! go, and sending starts once it has been drawn in a visible window.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, InteractiveElement, IntoElement, ParentElement, Pixels,
    StatefulInteractiveElement, Styled, Window, canvas, div, px,
};
use nodus_core::Nodus;
use nodus_domain::SettingsPatch;
use serde_json::{Value, json};

use crate::components::button::button;
use crate::components::presence::{Presence, inert};
use crate::components::tween::enter;
use crate::shell::root::Shell;
use crate::state::Route;
use crate::theme::{self, motion, tokens::*};

/// `docs/usage.md`, which every What's counted opens (USAGE-192, USAGE-200).
pub const USAGE_URL: &str = "https://github.com/saleem-hadad/nodus/blob/main/docs/usage.md";

/// What the note says (USAGE-190).
pub const WORDS: &str = "Nodus counts which features get used, never what you type, your code or your files.";

/// The card's width, and how far it sits from the window's edges.
const WIDTH: f32 = 300.;
const INSET: f32 = 16.;
/// The room left between the card and the minimap under it.
const GAP: f32 = 12.;

/// Boxes by name, as last laid out.
type Boxes = Rc<RefCell<Vec<(&'static str, Bounds<Pixels>)>>>;

/// The note's answers (USAGE-192).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Ok,
    TurnOff,
}

/// The note: whether the core says it's due, and whether it has been on
/// screen.
#[derive(Default)]
pub struct UsageNoteSlot {
    /// USAGE-190, as the core last answered.
    due: bool,
    /// The switch the core was last asked under (`None` inside while the
    /// settings aren't loaded); `None` before the first ask.
    asked: Option<Option<bool>>,
    /// The latest ask, so an older answer can't land over a newer one.
    serial: usize,
    /// `notice_seen()` has been called (USAGE-191).
    told: Rc<Cell<bool>>,
    /// The card's and its buttons' boxes as last drawn, for the driver.
    boxes: Boxes,
    presence: Presence<()>,
}

impl UsageNoteSlot {
    /// Whether it's up: due, counting not switched off here meanwhile, and
    /// What's new gone, its exit too (USAGE-190).
    pub fn open(&self, counting: Option<bool>, whats_new: bool) -> bool {
        self.due && counting != Some(false) && !whats_new
    }

    /// The core's answer to the ask numbered `serial`; false for one an
    /// answer or a newer ask has overtaken.
    fn answered(&mut self, serial: usize, due: bool) -> bool {
        if serial != self.serial {
            return false;
        }
        self.due = due;
        true
    }

    /// USAGE-192: OK or Turn off. The note goes and doesn't come back; Turn
    /// off gives the settings change that turns counting off (USAGE-009),
    /// which the app saves as any switch's.
    pub fn answer(&mut self, answer: Answer, nodus: &Nodus) -> Option<SettingsPatch> {
        self.due = false;
        self.serial += 1;
        nodus.usage().note_closed();
        (answer == Answer::TurnOff).then(|| SettingsPatch {
            count_usage: Some(false),
            ..SettingsPatch::default()
        })
    }

    /// The note as the driver sees it: whether it's due and up, whether the
    /// core was told it was seen, and the boxes last drawn (points).
    pub fn report(&self, counting: Option<bool>, window: &Window) -> Value {
        let open = self.open(counting, false);
        let boxes: serde_json::Map<String, Value> = if open {
            self.boxes
                .borrow()
                .iter()
                .map(|(name, b)| {
                    let rect = json!({
                        "x": f32::from(b.origin.x), "y": f32::from(b.origin.y),
                        "w": f32::from(b.size.width), "h": f32::from(b.size.height),
                    });
                    ((*name).to_owned(), rect)
                })
                .collect()
        } else {
            serde_json::Map::new()
        };
        json!({
            "due": self.due,
            "open": open,
            "told": self.told.get(),
            "visible": window.is_visible(),
            "boxes": boxes,
        })
    }
}

/// USAGE-191: the note was drawn in a window that's `visible`: the first
/// time, the core hears it was seen, and sending can start.
fn painted(nodus: &Nodus, told: &Cell<bool>, visible: bool) {
    if visible && !told.replace(true) {
        nodus.usage().notice_seen();
    }
}

/// How far the note sits off the window's bottom: in the corner, or on a
/// board above the minimap, which keeps it clear of the bar's row (BAR-001,
/// 20 px up and 48 px tall) at any width.
fn bottom(board: bool) -> f32 {
    if board {
        INSET + crate::board::MINIMAP_H + GAP
    } else {
        INSET
    }
}

impl Shell {
    /// USAGE-190: asks the core whether the note is due: at launch, and
    /// again once the switch has changed and the core has it.
    pub(crate) fn ask_usage_note(&mut self, cx: &mut Context<'_, Self>) {
        let counting = self.state.read(cx).settings.as_ref().map(|s| s.count_usage);
        if self.usage_note.asked == Some(counting) {
            return;
        }
        self.usage_note.asked = Some(counting);
        self.usage_note.serial += 1;
        let serial = self.usage_note.serial;
        let nodus = self.state.read(cx).nodus.clone();
        cx.spawn(async move |this, cx| {
            let state = nodus.usage().state().await;
            let _ = this.update(cx, |shell, cx| {
                if shell.usage_note.answered(serial, state.note_due) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// USAGE-192: What's counted leaves the note up; OK and Turn off close
    /// it for good.
    fn answer_usage_note(&mut self, answer: Answer, cx: &mut Context<'_, Self>) {
        let nodus = self.state.read(cx).nodus.clone();
        if let Some(patch) = self.usage_note.answer(answer, &nodus) {
            self.state.update(cx, |s, cx| s.update_settings(patch, cx));
        }
        cx.notify();
    }

    /// Whether a board is drawn, with its minimap and bar.
    fn board_drawn(&self, cx: &gpui::App) -> bool {
        matches!(self.state.read(cx).route, Route::Board(_))
            && self.board().is_some_and(|b| b.read(cx).board().is_some())
    }

    /// USAGE-190: the note, once What's new has gone (`whats_new` is whether
    /// it's still drawn), rising into the corner as What's new does and
    /// sinking back once answered.
    pub(crate) fn render_usage_note(
        &mut self,
        whats_new: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let counting = self.state.read(cx).settings.as_ref().map(|s| s.count_usage);
        let open = self.usage_note.open(counting, whats_new).then_some(());
        if open.is_none() {
            self.usage_note.boxes.borrow_mut().clear();
        }
        let ((), leaving) = self.usage_note.presence.frame("usage-note-drawn", open, window, cx)?;
        let t = theme::tokens(cx);
        let rise = leaving.unwrap_or_else(|| enter(window, cx, "usage-note-rise", DUR_MED, motion::ease_out));
        let width = WIDTH.min(f32::from(window.viewport_size().width) - 2. * INSET);
        let bottom = bottom(self.board_drawn(cx));
        let boxes = self.usage_note.boxes.clone();
        // A box as it's laid out, for the driver.
        let record = move |name: &'static str| {
            let boxes = boxes.clone();
            canvas(
                move |bounds, _, _| {
                    let mut boxes = boxes.borrow_mut();
                    boxes.retain(|(n, _)| *n != name);
                    boxes.push((name, bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        };
        let boxed = |name: &'static str, child: AnyElement| div().relative().child(child).child(record(name));

        let counted = div()
            .id("usage-note-counted")
            .text_size(TEXT_SM)
            .line_height(px(16.8))
            .text_color(t.accent)
            .cursor(CursorStyle::Arrow)
            .hover(Styled::underline)
            .on_click(|_, _, cx| crate::servers::open_url(USAGE_URL, cx))
            .child("What’s counted");
        let buttons = div()
            .flex()
            .gap(px(6.))
            .child(boxed(
                "turnOff",
                button("usage-note-off")
                    .label("Turn off")
                    .on_click(cx.listener(|shell, _, _, cx| shell.answer_usage_note(Answer::TurnOff, cx)))
                    .into_any_element(),
            ))
            .child(boxed(
                "ok",
                button("usage-note-ok")
                    .label("OK")
                    .on_click(cx.listener(|shell, _, _, cx| shell.answer_usage_note(Answer::Ok, cx)))
                    .into_any_element(),
            ));
        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(boxed("counted", counted.into_any_element()))
            .child(buttons);
        let words = div()
            .text_size(TEXT_MD)
            .line_height(px(18.5))
            .text_color(t.text_primary)
            .child(WORDS);
        // USAGE-191: seen once it's painted in a visible window, never
        // while it leaves.
        let seen = leaving.is_none().then(|| {
            let (nodus, told) = (self.state.read(cx).nodus.clone(), self.usage_note.told.clone());
            canvas(
                |_, _, _| {},
                move |_, _, window, _| painted(&nodus, &told, window.is_visible()),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
        });
        let card = div()
            .id("usage-note")
            .occlude()
            .absolute()
            .right(px(INSET))
            .bottom(px(bottom))
            .w(px(width))
            .translate(px(0.), px(8. * (1. - rise)))
            .opacity(rise)
            .flex()
            .flex_col()
            .gap(px(12.))
            .pt(px(13.))
            .pb(px(10.))
            .pl(px(14.))
            .pr(px(10.))
            .rounded(RADIUS_LG)
            .border_1()
            .border_color(t.border)
            .bg(t.bg_elevated)
            .shadow(t.lg())
            .child(div().pr(px(4.)).child(words))
            .child(footer)
            .child(record("card"))
            .children(seen);
        Some(match leaving {
            None => card.into_any_element(),
            Some(_) => inert(card).into_any_element(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_core::usage::{Board, By, Feature, Kind, Setup, Via};
    use nodus_core::{EnvSource, NodusConfig};

    /// A headless core counting to a stub that never answers, as the app's
    /// own does with `NODUS_USAGE_URL` set.
    fn counting(dir: &std::path::Path) -> Nodus {
        Nodus::start(NodusConfig {
            env: EnvSource::Given(nodus_platform::Env::given(Default::default(), None)),
            home: dir.join("home"),
            usage: Some(Setup::read(|name| match name {
                "NODUS_USAGE_URL" => Some("http://127.0.0.1:9".into()),
                "NODUS_USAGE_KEY" => Some("phc_test".into()),
                _ => None,
            })),
            ..NodusConfig::new(dir.join("userData"), tokio::runtime::Handle::current())
        })
        .unwrap()
    }

    /// The slot as the shell's ask leaves it: what the core says now.
    async fn asked(nodus: &Nodus) -> UsageNoteSlot {
        let mut slot = UsageNoteSlot {
            serial: 1,
            ..UsageNoteSlot::default()
        };
        assert!(slot.answered(1, nodus.usage().state().await.note_due));
        slot
    }

    fn queue(dir: &std::path::Path) -> std::path::PathBuf {
        dir.join("userData/usage/queue.jsonl")
    }

    fn use_a_feature(nodus: &Nodus) {
        nodus
            .usage()
            .record(Feature::NoteNew, Via::Menu, None, By::You, Board::Laptop);
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_192_turn_off_sets_count_usage_false_and_empties_the_queue() {
        let dir = tempfile::tempdir().unwrap();
        let nodus = counting(dir.path());
        let mut slot = asked(&nodus).await;
        assert!(slot.open(Some(true), false));
        use_a_feature(&nodus);
        assert!(queue(dir.path()).exists(), "an event waits for the note");
        painted(&nodus, &slot.told, true);

        let patch = slot
            .answer(Answer::TurnOff, &nodus)
            .expect("Turn off changes the switch");
        // As AppState::update_settings shows it before the core answers.
        let mut settings = nodus.settings().get().await;
        crate::state::merge_settings(&mut settings, &patch);
        assert!(!settings.count_usage, "the switch shows off at once");
        assert!(!slot.open(Some(false), false));
        let settings = nodus.settings().update(patch).await;
        assert!(!settings.count_usage);
        assert!(!queue(dir.path()).exists(), "the queue is deleted");
        let state = nodus.usage().state().await;
        assert!(!state.on && !state.note_due);

        // USAGE-154: changing the switch records nothing about itself while
        // it's off.
        let privacy = Some(Kind::Privacy);
        nodus
            .usage()
            .record(Feature::SettingsChange, Via::Panel, privacy, By::You, Board::Laptop);
        use_a_feature(&nodus);
        assert!(!queue(dir.path()).exists(), "nothing is recorded while it's off");
        // Turned back on in Settings, the note doesn't come back.
        nodus
            .settings()
            .update(SettingsPatch {
                count_usage: Some(true),
                ..SettingsPatch::default()
            })
            .await;
        assert!(!asked(&nodus).await.open(Some(true), false));
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_192_ok_hides_the_note_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let nodus = counting(dir.path());
        let mut slot = asked(&nodus).await;
        assert!(slot.open(Some(true), false));
        painted(&nodus, &slot.told, true);
        // Seen but not answered, it's due at the next launch too.
        assert!(asked(&nodus).await.open(Some(true), false));

        assert_eq!(slot.answer(Answer::Ok, &nodus), None, "OK leaves the switch on");
        assert!(!slot.open(Some(true), false));
        // An ask sent before OK can't bring it back.
        assert!(!slot.answered(1, true));
        assert!(!slot.open(Some(true), false));
        // Nor the next launch, nor turning counting off and on.
        assert!(!asked(&nodus).await.open(Some(true), false));
        for on in [false, true] {
            nodus
                .settings()
                .update(SettingsPatch {
                    count_usage: Some(on),
                    ..SettingsPatch::default()
                })
                .await;
        }
        let state = nodus.usage().state().await;
        assert!(state.on && !state.note_due);
        assert!(nodus.settings().get().await.count_usage);
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_190_the_note_waits_for_whats_new_and_a_visible_window() {
        let dir = tempfile::tempdir().unwrap();
        let nodus = counting(dir.path());
        let slot = asked(&nodus).await;
        assert!(!slot.open(Some(true), true), "What's new is up");
        assert!(slot.open(Some(true), false), "What's new has gone");
        // Settings loading, or the switch turned off there meanwhile.
        assert!(slot.open(None, false));
        assert!(!slot.open(Some(false), false));

        // USAGE-191: drawn in a hidden window, the core isn't told; in a
        // visible one, it is, once.
        let seen_at = |nodus: &Nodus, dir: &std::path::Path| {
            nodus.shutdown();
            let state = std::fs::read_to_string(dir.join("userData/state.json")).unwrap();
            serde_json::from_str::<Value>(&state).unwrap()["usage"]["noticeSeenAt"].as_f64()
        };
        painted(&nodus, &slot.told, false);
        assert!(!slot.told.get());
        assert_eq!(seen_at(&nodus, dir.path()), None);

        let dir = tempfile::tempdir().unwrap();
        let nodus = counting(dir.path());
        let slot = asked(&nodus).await;
        painted(&nodus, &slot.told, true);
        assert!(slot.told.get());
        painted(&nodus, &slot.told, true);
        assert!(seen_at(&nodus, dir.path()).is_some());
    }

    #[test]
    fn usage_190_sits_in_the_corner_or_above_the_minimap_clear_of_the_bar() {
        assert_eq!(bottom(false), INSET);
        assert_eq!(bottom(true), 146.);
        // The bar's row: 20 px off the bottom, a 48 px pill.
        assert!(bottom(true) > 20. + 48. + GAP);
    }
}
