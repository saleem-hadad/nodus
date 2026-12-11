//! Settings › Updates' `Edge builds` (spec 30, EDGE-001, EDGE-009…EDGE-012):
//! main, built on this Mac after each change lands, offered as an update.
//! The section shows only when the core offers it (EDGE-001): the switch,
//! the checkout when there are several, the state line with `Build now`,
//! and the edge folder's size with `Remove build files` while it's off.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Corners, CursorStyle, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use nodus_domain::{
    AppSettings, EdgeBuild, EdgeBuilds, EdgeState, EdgeStatus, SettingsPatch, UpdateState, UpdateStatus,
};

use super::{Ctx, Section, SettingsDialog, group, plain_row, row_text, switch_row};
use crate::components::button::button;
use crate::components::focus_ring::focus_ring;
use crate::components::folder_icon::folder_icon;
use crate::theme::fonts;
use crate::theme::tokens::*;

/// A commit as git shortens it.
pub fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// `3 changes`, `1 change`.
pub fn changes(count: u32) -> String {
    if count == 1 {
        "1 change".into()
    } else {
        format!("{count} changes")
    }
}

/// EDGE-009: the title bar's (and Settings') restart button: `Restart · 3
/// changes` for an edge build, `Restart to Update` for a release, or for a
/// build whose changes couldn't be counted.
pub fn restart_label(edge: Option<&EdgeBuild>) -> String {
    match edge {
        Some(edge) if edge.count > 0 => format!("Restart · {}", changes(edge.count)),
        _ => "Restart to Update".into(),
    }
}

/// EDGE-012: the version line, `Nodus 1.0.60 · edge a1b2c3d` on a copy
/// built from main.
pub fn version_line(current: &str, edge_commit: Option<&str>) -> String {
    match edge_commit {
        Some(commit) => format!("Nodus {current} · edge {}", short(commit)),
        None => format!("Nodus {current}"),
    }
}

/// How long a build has run: `2:31`, or `1:02:31` past an hour.
pub fn elapsed(ms: f64) -> String {
    let secs = (ms.max(0.0) / 1000.0) as u64;
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// EDGE-010, EDGE-011: the state line while edge builds are on. Off, while
/// on, is the moment before the first look at main.
pub fn state_line(state: &EdgeState, now_ms: f64) -> String {
    match state {
        EdgeState::Off | EdgeState::Checking => "Looking at main…".into(),
        EdgeState::ChooseProject => "Choose the checkout to build".into(),
        EdgeState::UpToDate { commit } => format!("Up to date with main ({})", short(commit)),
        EdgeState::Building { commit, since } => {
            format!("Building {}… {}", short(commit), elapsed(now_ms - since))
        }
        EdgeState::Ready { .. } => "Ready to restart".into(),
        EdgeState::Failed { commit, .. } => format!("The build of {} failed", short(commit)),
    }
}

/// EDGE-009: `Main at a1b2c3d is ready: 3 changes since this copy.`
pub fn ready_text(commit: &str, count: u32) -> String {
    if count == 0 {
        format!("Main at {} is ready.", short(commit))
    } else {
        format!(
            "Main at {} is ready: {} since this copy.",
            short(commit),
            changes(count)
        )
    }
}

/// EDGE-009: `and 4 more`, after the subjects shown of `count` changes.
pub fn more(count: u32, shown: usize) -> Option<String> {
    let rest = (count as usize).saturating_sub(shown);
    (rest > 0).then(|| format!("and {rest} more"))
}

/// EDGE-011: the edge folder's size, as Finder words it (`12.4 GB`).
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 999.5 && unit + 1 < UNITS.len() {
        size /= 1000.0;
        unit += 1;
    }
    let number = if size >= 100.0 {
        format!("{size:.0}")
    } else {
        format!("{size:.1}").trim_end_matches(".0").to_owned()
    };
    format!("{number} {}", UNITS[unit])
}

/// The section shows: the core offers it (EDGE-001).
pub fn offered(edge: Option<&EdgeStatus>) -> bool {
    edge.is_some_and(|e| e.offered)
}

/// EDGE-003: releases aren't looked for while edge builds are on.
pub fn holds_releases(settings: &AppSettings, edge: Option<&EdgeStatus>) -> bool {
    settings.edge_builds.on && offered(edge)
}

/// `Build now` does something: edge builds are on, a checkout is chosen,
/// and no look or build is under way.
pub fn can_build(on: bool, state: &EdgeState) -> bool {
    on && !matches!(
        state,
        EdgeState::Off | EdgeState::ChooseProject | EdgeState::Checking | EdgeState::Building { .. }
    )
}

/// The checkout builds come from: the one picked, while it's still a
/// checkout (the core looks again only while edge builds are on), else the
/// core's.
fn chosen<'a>(settings: &'a EdgeBuilds, edge: &'a EdgeStatus) -> Option<&'a str> {
    settings
        .project
        .as_deref()
        .filter(|id| edge.projects.iter().any(|p| p == id))
        .or(edge.project.as_deref())
}

/// A patch that keeps `edgeBuilds` as it is but for `change`.
fn patch(settings: &EdgeBuilds, change: impl FnOnce(&mut EdgeBuilds)) -> SettingsPatch {
    let mut edge = settings.clone();
    change(&mut edge);
    SettingsPatch {
        edge_builds: Some(edge),
        ..SettingsPatch::default()
    }
}

impl SettingsDialog {
    /// The focus stops the section adds, in order (UI-123).
    pub(super) fn edge_stops(&self, cx: &App) -> Vec<gpui::FocusHandle> {
        let s = self.state.read(cx);
        let Some(edge) = s.edge_status.as_ref().filter(|e| e.offered) else {
            return Vec::new();
        };
        let Some(settings) = s.settings.as_ref() else {
            return Vec::new();
        };
        let on = settings.edge_builds.on;
        let mut stops = vec![self.stops.edge_on.clone()];
        if edge.projects.len() > 1 {
            stops.push(self.stops.edge_project.clone());
        }
        if on && can_build(on, &edge.state) {
            stops.push(self.stops.edge_build.clone());
        }
        if !on && self.edge_size.is_some_and(|size| size > 0) && !self.edge_removing {
            stops.push(self.stops.edge_remove.clone());
        }
        stops
    }

    /// EDGE-011: the edge folder's size, read again.
    pub(super) fn read_edge_size(&mut self, cx: &mut Context<'_, Self>) {
        let nodus = self.state.read(cx).nodus.clone();
        cx.spawn(async move |this, cx| {
            let size = nodus.edge().size().await;
            let _ = this.update(cx, |this, cx| {
                this.edge_size = Some(size);
                cx.notify();
            });
        })
        .detach();
    }

    /// Remove build files (EDGE-011), then the size again.
    fn remove_build_files(&mut self, cx: &mut Context<'_, Self>) {
        self.edge_removing = true;
        self.edge_error = None;
        cx.notify();
        let nodus = self.state.read(cx).nodus.clone();
        cx.spawn(async move |this, cx| {
            let removed = nodus.edge().remove_build_files().await;
            let size = nodus.edge().size().await;
            let _ = this.update(cx, |this, cx| {
                this.edge_removing = false;
                this.edge_error = removed.err();
                this.edge_size = Some(size);
                cx.notify();
            });
        })
        .detach();
    }

    /// While Updates shows the section: the edge folder's size, read when
    /// it's shown anew and whenever edge builds turn on or off or move to
    /// another state; and a build's clock.
    pub(super) fn sync_edge(&mut self, section: Section, cx: &mut Context<'_, Self>) {
        let (on, state) = {
            let s = self.state.read(cx);
            let on = s.settings.as_ref().is_some_and(|s| s.edge_builds.on);
            (
                on,
                s.edge_status.as_ref().filter(|e| e.offered).map(|e| e.state.clone()),
            )
        };
        let Some(state) = state.filter(|_| section == Section::Updates) else {
            self.edge_size_for = None;
            self.tick_while_building(false, cx);
            return;
        };
        let read_for = (on, std::mem::discriminant(&state));
        if self.edge_size_for != Some(read_for) {
            self.edge_size_for = Some(read_for);
            self.read_edge_size(cx);
        }
        self.tick_while_building(on && matches!(state, EdgeState::Building { .. }), cx);
    }

    /// While a build runs and Updates is on show, its clock ticks each
    /// second; it's still in parity mode, whose "now" is frozen.
    fn tick_while_building(&mut self, building: bool, cx: &mut Context<'_, Self>) {
        let ticking = building && !crate::parity::frozen(cx);
        if !ticking {
            self.edge_tick = None;
        } else if self.edge_tick.is_none() {
            self.edge_tick = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_secs(1)).await;
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                }
            }));
        }
    }

    /// The `Edge builds` group (EDGE-011), when it's offered (EDGE-001).
    pub(super) fn edge_builds(
        &self,
        s: &AppSettings,
        ctx: &Ctx,
        update: Option<&UpdateStatus>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Option<AnyElement> {
        let t = ctx.t;
        let edge = self.state.read(cx).edge_status.clone().filter(|e| e.offered)?;
        let projects = self.state.read(cx).projects.clone();
        let nodus = self.state.read(cx).nodus.clone();
        let settings = s.edge_builds.clone();
        let on = settings.on && ctx.loaded;
        let mut rows = Vec::new();

        let switch_patch = {
            let settings = settings.clone();
            move |on: bool| patch(&settings, |e| e.on = on)
        };
        rows.push(
            switch_row(
                "edge-builds",
                "Build main after each change",
                Some("Builds main on this Mac a few minutes after a change lands. Releases wait while it’s on.".into()),
                settings.on,
                &self.stops.edge_on,
                switch_patch,
                ctx,
            )
            .into_any_element(),
        );

        // EDGE-002: the checkout, when there are several.
        if edge.projects.len() > 1 {
            let picked = chosen(&settings, &edge).map(str::to_owned);
            let keyboard = window.last_input_was_keyboard();
            // The stop sits on the one picked, or on the first.
            let stop_at = picked
                .clone()
                .filter(|id| edge.projects.contains(id))
                .or_else(|| edge.projects.first().cloned());
            let choices = edge.projects.iter().map(|id| {
                let project = projects.iter().find(|p| &p.id == id);
                let name = project.map_or_else(|| id.clone(), |p| p.name.clone());
                let path = project.map(|p| crate::format::tilde_path(&p.repo_path));
                let selected = picked.as_deref() == Some(id.as_str());
                let has_stop = stop_at.as_deref() == Some(id.as_str());
                let focused = has_stop && keyboard && self.stops.edge_project.is_focused(window);
                let (update, settings, id) = (ctx.update.clone(), settings.clone(), id.clone());
                div()
                    .id(SharedString::from(format!("edge-project-{id}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .mx(px(-6.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(RADIUS_SM)
                    .cursor(CursorStyle::Arrow)
                    .when(has_stop, |d| d.track_focus(&self.stops.edge_project))
                    .when(ctx.loaded, |d| {
                        d.hover(|d| d.bg(t.bg_hover)).on_click(move |_, _, cx| {
                            let id = id.clone();
                            update(patch(&settings, |e| e.project = Some(id)), cx);
                        })
                    })
                    .child(radio(selected, t))
                    .child(folder_icon(16., project.map(|p| p.color)))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .min_w_0()
                            .child(div().flex_none().child(name))
                            .when_some(path, |d, path| {
                                d.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(TEXT_SM)
                                        .text_color(t.text_secondary)
                                        .child(path),
                                )
                            }),
                    )
                    .when(focused, |d| {
                        d.child(focus_ring(Corners::all(RADIUS_SM), px(0.), t.focus_ring))
                    })
            });
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .px(px(14.))
                    .pt(px(11.))
                    .pb(px(8.))
                    .child(row_text(
                        "Build from".into(),
                        Some("Main is built from this checkout.".into()),
                        t,
                    ))
                    .child(div().flex().flex_col().gap(px(2.)).children(choices))
                    .into_any_element(),
            );
        }

        // EDGE-010, EDGE-011: the state line and Build now, while it's on.
        if on {
            let now = crate::parity::now_ms(cx);
            let line = state_line(&edge.state, now);
            let failed = matches!(edge.state, EdgeState::Failed { .. });
            let dot = match edge.state {
                EdgeState::Building { .. } => Some(t.status_working),
                EdgeState::Ready { .. } => Some(t.accent),
                EdgeState::Failed { .. } => Some(t.status_waiting),
                _ => None,
            };
            let mut text = div().flex().flex_col().gap(px(3.)).min_w_0().child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .font_weight(FontWeight::MEDIUM)
                    .when_some(dot, |d, color| {
                        d.child(div().flex_none().size(px(7.)).rounded_full().bg(color))
                    })
                    .child(line),
            );
            // Under the line, the row's whole width: a ready build's changes
            // (EDGE-009), or a failed one's log (EDGE-010).
            let mut below = None;
            if let EdgeState::Ready { commit, count } = &edge.state {
                // The changes, newest first, as the staged build has them.
                let subjects = match update.map(|u| &u.state) {
                    Some(UpdateState::Ready { edge: Some(build), .. }) if build.commit == *commit => {
                        build.subjects.clone()
                    }
                    _ => Vec::new(),
                };
                text = text.child(
                    div()
                        .text_size(TEXT_SM)
                        .line_height(px(16.8))
                        .text_color(t.text_secondary)
                        .child(ready_text(commit, *count)),
                );
                if !subjects.is_empty() {
                    below = Some(changes_list(&subjects, more(*count, subjects.len()), t).into_any_element());
                }
            }
            if let EdgeState::Failed { log, .. } = &edge.state {
                below = Some(log_box(log, t).into_any_element());
            }
            let control = button("edge-build-now")
                .label(if failed { "Build again" } else { "Build now" })
                .disabled(!can_build(on, &edge.state))
                .focus(&self.stops.edge_build)
                .on_click({
                    let nodus = nodus.clone();
                    move |_, _, _| nodus.edge().build_now()
                })
                .into_any_element();
            rows.push(
                div()
                    .flex()
                    .flex_col()
                    .child(plain_row(text, Some(control)))
                    .when_some(below, |d, below| {
                        d.child(div().px(px(14.)).mt(px(-3.)).pb(px(12.)).child(below))
                    })
                    .into_any_element(),
            );
        }

        // EDGE-011: what the edge folder holds, removable while it's off.
        if let Some(size) = self.edge_size.filter(|size| *size > 0) {
            let hint = match (&self.edge_error, settings.on) {
                (Some(error), _) => error.clone(),
                (None, true) => format!("{}. Turn edge builds off to remove them.", size_text(size)),
                (None, false) => format!("{}, kept so the next build is quick.", size_text(size)),
            };
            let control = (!settings.on).then(|| {
                let this = cx.entity();
                button("edge-remove")
                    .label(if self.edge_removing {
                        "Removing…"
                    } else {
                        "Remove build files"
                    })
                    .disabled(self.edge_removing)
                    .focus(&self.stops.edge_remove)
                    .on_click(move |_, _, cx| this.update(cx, SettingsDialog::remove_build_files))
                    .into_any_element()
            });
            rows.push(plain_row(row_text("Build files".into(), Some(hint), t), control).into_any_element());
        }

        Some(group(Some("Edge builds"), rows, false, t).into_any_element())
    }
}

/// A radio button's circle, filled when it's the one picked.
fn radio(selected: bool, t: Tokens) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(16.))
        .rounded_full()
        .map(|d| {
            if selected {
                d.bg(t.accent)
                    .child(div().size(px(6.)).rounded_full().bg(t.text_on_accent))
            } else {
                d.border(px(1.)).border_color(t.border_strong).bg(t.bg_elevated)
            }
        })
}

/// EDGE-009: an edge build's changes, then `and N more`.
fn changes_list(subjects: &[String], more: Option<String>, t: Tokens) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .text_size(TEXT_SM)
        .line_height(px(16.8))
        .text_color(t.text_secondary)
        .children(subjects.iter().map(|subject| {
            div()
                .flex()
                .gap(px(7.))
                .min_w_0()
                .child(div().flex_none().text_color(t.text_tertiary).child("•"))
                .child(div().min_w_0().truncate().child(subject.clone()))
        }))
        .when_some(more, |d, more| {
            d.child(div().pl(px(13.)).text_color(t.text_tertiary).child(more))
        })
}

/// EDGE-010: the failed build's log, its last lines, unwrapped as a
/// terminal shows them; a long one scrolls sideways.
fn log_box(log: &[String], t: Tokens) -> gpui::Stateful<gpui::Div> {
    div()
        .id("edge-log")
        .overflow_x_scroll()
        .flex()
        .flex_col()
        .mt(px(3.))
        .px(px(10.))
        .py(px(8.))
        .rounded(RADIUS_SM)
        .border(px(0.5))
        .border_color(t.border)
        .bg(t.bg_elevated)
        .font_family(fonts::mono())
        .text_size(TEXT_XS)
        .line_height(px(15.))
        .text_color(t.text_secondary)
        .children(
            log.iter()
                .map(|line| div().flex_none().h(px(15.)).whitespace_nowrap().child(line.clone())),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f9012345678";

    #[test]
    fn words_the_state_line() {
        assert_eq!(
            state_line(&EdgeState::UpToDate { commit: SHA.into() }, 0.0),
            "Up to date with main (a1b2c3d)"
        );
        let since = 1_000_000.0;
        assert_eq!(
            state_line(
                &EdgeState::Building {
                    commit: SHA.into(),
                    since
                },
                since + 151_400.0
            ),
            "Building a1b2c3d… 2:31"
        );
        assert_eq!(
            state_line(
                &EdgeState::Ready {
                    commit: SHA.into(),
                    count: 3
                },
                0.0
            ),
            "Ready to restart"
        );
        assert_eq!(
            state_line(
                &EdgeState::Failed {
                    commit: SHA.into(),
                    log: vec![]
                },
                0.0
            ),
            "The build of a1b2c3d failed"
        );
        assert_eq!(state_line(&EdgeState::Checking, 0.0), "Looking at main…");
        assert_eq!(state_line(&EdgeState::Off, 0.0), "Looking at main…");
    }

    #[test]
    fn times_a_build() {
        assert_eq!(elapsed(0.0), "0:00");
        assert_eq!(elapsed(-5.0), "0:00");
        assert_eq!(elapsed(59_999.0), "0:59");
        assert_eq!(elapsed(151_000.0), "2:31");
        assert_eq!(elapsed(3_751_000.0), "1:02:31");
    }

    #[test]
    fn words_a_ready_build_and_its_restart() {
        assert_eq!(
            ready_text(SHA, 3),
            "Main at a1b2c3d is ready: 3 changes since this copy."
        );
        assert_eq!(
            ready_text(SHA, 1),
            "Main at a1b2c3d is ready: 1 change since this copy."
        );
        assert_eq!(ready_text(SHA, 0), "Main at a1b2c3d is ready.");
        let build = |count| EdgeBuild {
            commit: SHA.into(),
            count,
            subjects: vec![],
        };
        assert_eq!(restart_label(Some(&build(3))), "Restart · 3 changes");
        assert_eq!(restart_label(Some(&build(1))), "Restart · 1 change");
        assert_eq!(restart_label(Some(&build(0))), "Restart to Update");
        assert_eq!(restart_label(None), "Restart to Update");
    }

    #[test]
    fn lists_ten_changes_then_how_many_more() {
        assert_eq!(more(14, 10).as_deref(), Some("and 4 more"));
        assert_eq!(more(10, 10), None);
        assert_eq!(more(3, 3), None);
        // A count that couldn't be made leaves nothing more to say.
        assert_eq!(more(0, 2), None);
    }

    #[test]
    fn words_the_version_line() {
        assert_eq!(version_line("1.0.60", Some(SHA)), "Nodus 1.0.60 · edge a1b2c3d");
        assert_eq!(version_line("1.0.60", None), "Nodus 1.0.60");
        assert_eq!(short("abc"), "abc");
    }

    #[test]
    fn words_the_folders_size() {
        assert_eq!(size_text(0), "0 bytes");
        assert_eq!(size_text(999), "999 bytes");
        assert_eq!(size_text(1_000), "1 KB");
        assert_eq!(size_text(4_096), "4.1 KB");
        assert_eq!(size_text(12_400_000_000), "12.4 GB");
        assert_eq!(size_text(250_000_000), "250 MB");
        assert_eq!(size_text(999_990_000), "1 GB");
    }

    #[test]
    fn builds_now_only_while_on_and_idle() {
        let up = EdgeState::UpToDate { commit: SHA.into() };
        assert!(can_build(true, &up));
        assert!(!can_build(false, &up));
        assert!(can_build(
            true,
            &EdgeState::Failed {
                commit: SHA.into(),
                log: vec![]
            }
        ));
        assert!(can_build(
            true,
            &EdgeState::Ready {
                commit: SHA.into(),
                count: 2
            }
        ));
        for busy in [
            EdgeState::Checking,
            EdgeState::ChooseProject,
            EdgeState::Building {
                commit: SHA.into(),
                since: 0.0,
            },
        ] {
            assert!(!can_build(true, &busy), "{busy:?}");
        }
    }

    #[test]
    fn shows_only_what_the_core_offers() {
        let mut settings = AppSettings::default();
        let offered_status = EdgeStatus {
            offered: true,
            ..EdgeStatus::default()
        };
        assert!(!offered(None));
        assert!(!offered(Some(&EdgeStatus::default())));
        assert!(offered(Some(&offered_status)));
        assert!(!holds_releases(&settings, Some(&offered_status)));
        settings.edge_builds.on = true;
        assert!(holds_releases(&settings, Some(&offered_status)));
        assert!(!holds_releases(&settings, Some(&EdgeStatus::default())));
    }

    #[test]
    fn the_pick_shows_at_once_while_its_still_a_checkout() {
        let edge = EdgeStatus {
            offered: true,
            projects: vec!["p1".into(), "p2".into()],
            project: Some("p1".into()),
            ..EdgeStatus::default()
        };
        let picked = |project: Option<&str>| EdgeBuilds {
            on: false,
            project: project.map(str::to_owned),
        };
        assert_eq!(chosen(&picked(Some("p2")), &edge), Some("p2"));
        assert_eq!(chosen(&picked(None), &edge), Some("p1"));
        // A project that's gone, or no longer a checkout.
        assert_eq!(chosen(&picked(Some("p9")), &edge), Some("p1"));
    }

    #[test]
    fn a_pick_keeps_the_switch_and_the_switch_keeps_the_pick() {
        let settings = EdgeBuilds {
            on: true,
            project: Some("p1".into()),
        };
        let off = patch(&settings, |e| e.on = false);
        assert_eq!(
            off.edge_builds,
            Some(EdgeBuilds {
                on: false,
                project: Some("p1".into())
            })
        );
        let picked = patch(&settings, |e| e.project = Some("p2".into()));
        assert_eq!(
            picked.edge_builds,
            Some(EdgeBuilds {
                on: true,
                project: Some("p2".into())
            })
        );
    }
}
