//! A button on the board (spec 31, BTN-010…BTN-014): a pill with its icon
//! and its name, or a scheduled button's clock ring and when it next runs;
//! the board's dot while its run is out, and under the pill what its last
//! run said, with a dot until the user has looked.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, CursorStyle, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, div,
};
use nodus_actions::schedule;
use nodus_domain::{PILL_H, PILL_LAST_MAX_W, PILL_MAX_W};

use super::BoardEnv;
use super::status_dot::status_dot;
use crate::actions::icons::{Glyph, glyph};
use crate::board::nodes::TileNode;
use crate::board::units::fu;
use crate::components::clock_ring::clock_ring;
use crate::theme::{self, fonts, tokens::shadow};

/// BTN-010: the pill's paddings, its icon and the gap before its name, in
/// board units: the name starts `NAME_X` in, as BTN-006 reckons it.
const PAD_LEFT: f32 = 10.0;
const PAD_RIGHT: f32 = 12.0;
const ICON: f32 = 16.0;
const ICON_GAP: f32 = 6.0;
const NAME_X: f32 = PAD_LEFT + ICON + ICON_GAP;
/// BTN-013: the last-run line's gap under the pill, and its height.
const LINE_GAP: f32 = 4.0;
const LINE_H: f32 = 16.0;

/// BTN-011: when a scheduled button next runs, short: `in 2h 14m` within
/// six hours, `17:00` later today, `tomorrow 9:00`, `Tue 9:00`, or `Paused`.
/// Nothing for a plain button.
pub fn state_line(node: &TileNode<'_>, now: f64) -> String {
    let Some(s) = node.action.and_then(|a| a.schedule.as_ref()) else {
        return String::new();
    };
    if s.paused == Some(true) {
        return "Paused".to_owned();
    }
    schedule::next_label_ms(s, now).map_or_else(String::new, |next| short_next(&next))
}

/// `at 17:00` → `17:00`, `tomorrow at 9:00` → `tomorrow 9:00`.
fn short_next(label: &str) -> String {
    label
        .strip_prefix("at ")
        .map_or_else(|| label.replacen(" at ", " ", 1), str::to_owned)
}

/// BTN-013: the last run's line: Claude's last words, `Finished` with none,
/// or `Couldn’t start: <why>` (`failed`, SCHED-022); and when it ran, `9:02`,
/// `yesterday 9:02` or `Tue 9:02`, with ` · ran late` for a late scheduled
/// run (SCHED-021).
#[derive(Debug, Clone, PartialEq)]
pub struct LastLine {
    pub words: String,
    pub when: String,
    pub failed: bool,
}

/// BTN-013: the line under the pill, once a run has ended; none before the
/// first, or while a run of it is on the board.
pub fn last_line(node: &TileNode<'_>, now: f64) -> Option<LastLine> {
    let last = node.tile.last.as_ref().filter(|l| l.done_at.is_some())?;
    if node.running.is_some() {
        return None;
    }
    let words = last
        .message
        .clone()
        .filter(|m| !m.trim().is_empty())
        .unwrap_or_else(|| "Finished".to_owned());
    let mut when = schedule::when_label_ms(last.due.unwrap_or(last.at), now);
    if last.late == Some(true) {
        when.push_str(" · ran late");
    }
    Some(LastLine {
        words,
        when,
        failed: last.session_id.is_empty(),
    })
}

/// A button's node: its pill, and its last run under it.
pub fn render(env: &Rc<BoardEnv>, node: &TileNode<'_>, window: &mut Window, cx: &mut App) -> AnyElement {
    let t = theme::tokens(cx);
    let z = node.node.zoom;
    let tile = node.tile;
    let now = env.now_ms;
    let name = node.action.map_or("Button", |a| a.name.as_str()).to_owned();
    let schedule = node.action.and_then(|a| a.schedule.as_ref());
    let paused = schedule.is_some_and(|s| s.paused == Some(true));
    let next = state_line(node, now);
    let last = last_line(node, now);
    let unread = tile.last.as_ref().is_some_and(|l| l.seen.is_none());

    // BTN-011: a scheduled button's clock ring, full while it runs and
    // without its ring while paused (SCHED-032); BTN-010: else its icon.
    let mark = match schedule {
        Some(_) if paused => clock_ring(fu(ICON), 0.0).without_ring().into_any_element(),
        Some(s) => {
            let progress = if node.running.is_some() {
                1.0
            } else {
                schedule::progress(s, now) as f32
            };
            clock_ring(fu(ICON), progress).into_any_element()
        }
        None => {
            let icon = node.action.map_or("zap", |a| a.icon.as_str());
            glyph(Glyph::action(icon), ICON, 2.0, t.accent)
                .size(fu(ICON))
                .into_any_element()
        }
    };
    // BTN-012: the board's own dot, whose ring stays round (CARD-012).
    let dot = node.running.map(|status| {
        div().flex_none().ml(fu(ICON_GAP)).child(status_dot(
            ElementId::Name(format!("tile-dot-{}", tile.id).into()),
            status,
            true,
            env.z(),
            window,
            cx,
        ))
    });
    // BTN-014: the accent ring outside its edge while selected or dragged.
    let shadows = {
        let layers = if node.node.dragging { &t.shadow_lg } else { &t.shadow_sm };
        let mut s = crate::views::card::shadows(layers, z);
        if node.node.selected || node.node.dragging {
            s.push(shadow(0.0, 0.0, 0.0, 2.0 * z, t.accent));
        }
        s
    };
    let pill = div()
        .flex()
        .flex_none()
        .items_center()
        .h(fu(PILL_H as f32))
        .max_w(fu(PILL_MAX_W as f32))
        .pl(fu(PAD_LEFT))
        .pr(fu(PAD_RIGHT))
        .rounded(fu(PILL_H as f32 / 2.0))
        .bg(t.bg_elevated)
        .border(env.z().px(1.0))
        .border_color(t.border_strong)
        .shadow(shadows)
        .child(mark)
        .child(
            div()
                .ml(fu(ICON_GAP))
                .min_w_0()
                .flex_shrink(1.)
                .text_size(fu(13.))
                .line_height(fu(16.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_primary)
                .truncate()
                .child(name),
        )
        .children(dot)
        .when(!next.is_empty(), |d| {
            d.child(
                div()
                    .flex_none()
                    .ml(fu(8.))
                    .text_size(fu(11.))
                    .line_height(fu(16.))
                    .font_features(fonts::tabular())
                    .text_color(t.text_tertiary)
                    .child(next),
            )
        });
    // BTN-013, BTN-023: the last run, which opens it.
    let line = last.map(|line| {
        let actions = env.actions.clone();
        let id = tile.id.clone();
        let words = if line.failed {
            t.status_waiting
        } else if unread {
            t.text_primary
        } else {
            t.text_secondary
        };
        div()
            .id(ElementId::Name(format!("tile-last-{}", tile.id).into()))
            .flex()
            .items_center()
            .mt(fu(LINE_GAP))
            .ml(fu(NAME_X - 4.0))
            .px(fu(4.0))
            .h(fu(LINE_H))
            .max_w(fu(PILL_LAST_MAX_W as f32 - NAME_X + 8.0))
            .rounded(fu(4.))
            .text_size(fu(11.))
            .line_height(fu(LINE_H))
            .cursor(CursorStyle::PointingHand)
            .hover(|d| d.bg(t.bg_hover))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                actions.open_tile(&id, cx);
            })
            .when(unread, |d| {
                d.child(div().flex_none().mr(fu(4.)).size(fu(6.)).rounded_full().bg(t.accent))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_shrink(1.)
                    .truncate()
                    .text_color(words)
                    .child(line.words),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(t.text_tertiary)
                    .child(format!(" · {}", line.when)),
            )
    });
    // The pill is as wide as its words (BTN-006), so it may draw past the
    // box the core reckoned, which the board hit-tests.
    div()
        .id(ElementId::Name(format!("tile-{}", tile.id).into()))
        .w(fu(PILL_LAST_MAX_W as f32))
        .flex()
        .flex_col()
        .items_start()
        .child(pill)
        .children(line)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::{BoardTile, ProjectAction, SessionStatus, TileRun};
    use serde_json::json;

    fn action(schedule: Option<serde_json::Value>) -> ProjectAction {
        let mut a = json!({
            "id": "a", "name": "PR sweep", "icon": "zap", "description": "", "prompt": "p", "createdAt": 0,
        });
        if let Some(s) = schedule {
            a["schedule"] = s;
        }
        serde_json::from_value(a).unwrap()
    }

    fn tile(last: Option<TileRun>) -> BoardTile {
        BoardTile {
            id: "a".into(),
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            handled: Some(0.0),
            last,
            created_at: 0.0,
            extra: serde_json::Map::new(),
        }
    }

    fn node<'a>(tile: &'a BoardTile, action: &'a ProjectAction, running: Option<SessionStatus>) -> TileNode<'a> {
        TileNode {
            node: crate::board::nodes::NodeState {
                id: "a".into(),
                size: gpui::size(96.0, 32.0),
                selected: false,
                dragging: false,
                zoom: 1.0,
            },
            tile,
            action: Some(action),
            running,
        }
    }

    fn ran(message: Option<&str>, late: bool, session_id: &str) -> TileRun {
        TileRun {
            session_id: session_id.into(),
            at: 5.0,
            due: Some(0.0),
            late: late.then_some(true),
            done_at: Some(9.0),
            message: message.map(str::to_owned),
            seen: None,
        }
    }

    #[test]
    fn says_what_the_tile_is_doing() {
        // BTN-011: a scheduled button says when it next runs, short; a
        // paused one says so, and a plain one says nothing.
        let every = action(Some(json!({ "every": 120 })));
        let empty = tile(None);
        assert!(state_line(&node(&empty, &every, None), 0.0).starts_with("in "));
        assert!(state_line(&node(&empty, &every, Some(SessionStatus::Working)), 0.0).starts_with("in "));
        let paused = action(Some(json!({ "every": 120, "paused": true })));
        assert_eq!(state_line(&node(&empty, &paused, None), 0.0), "Paused");
        let plain = action(None);
        assert_eq!(state_line(&node(&empty, &plain, None), 0.0), "");
        assert_eq!(short_next("at 17:00"), "17:00");
        assert_eq!(short_next("tomorrow at 9:00"), "tomorrow 9:00");
        assert_eq!(short_next("Tue at 9:00"), "Tue 9:00");
        assert_eq!(short_next("in 2h 14m"), "in 2h 14m");

        // BTN-013: no line before the first run has ended, or while one is
        // on the board.
        assert_eq!(last_line(&node(&empty, &plain, None), 0.0), None);
        let going = tile(Some(TileRun {
            done_at: None,
            ..ran(None, false, "s")
        }));
        assert_eq!(last_line(&node(&going, &plain, None), 0.0), None);
        let done = tile(Some(ran(Some("3 PRs wait for review"), true, "s")));
        assert_eq!(last_line(&node(&done, &every, Some(SessionStatus::Working)), 0.0), None);
        let line = last_line(&node(&done, &every, None), 0.0).unwrap();
        assert_eq!(line.words, "3 PRs wait for review");
        assert!(line.when.ends_with(" · ran late"), "{}", line.when);
        assert!(!line.failed);
        // No words: Finished. One that couldn't start says why, failed.
        let quiet = tile(Some(ran(Some("  "), false, "s")));
        let line = last_line(&node(&quiet, &plain, None), 0.0).unwrap();
        assert_eq!(line.words, "Finished");
        assert!(!line.when.contains('·'), "{}", line.when);
        let failed = tile(Some(ran(Some("Couldn’t start: no claude"), false, "")));
        let line = last_line(&node(&failed, &every, None), 0.0).unwrap();
        assert_eq!((line.words.as_str(), line.failed), ("Couldn’t start: no claude", true));
    }

    #[test]
    fn btn_006_the_pill_draws_where_the_core_reckons_it() {
        // The fixed parts are the 44 BTN-006 adds to 7.5 a character, and
        // the line under the pill fits the 52 it reckons.
        let (w, _) = nodus_domain::pill_size(&"x".repeat(20), None);
        assert_eq!(f64::from(NAME_X + PAD_RIGHT), w - 20.0 * 7.5);
        assert_eq!(PILL_H as f32 + LINE_GAP + LINE_H, nodus_domain::PILL_LAST_H as f32);
    }
}
