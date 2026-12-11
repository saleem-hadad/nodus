//! Landing on main on the board (spec 30 part D), the canvas's side of it:
//! the rail menu's `Ends with ›` and the two endings it opens, which the
//! sentence's ending part opens too (LAND-050, LAND-051), the default
//! branch and the repository's web page as the board names and links them
//! (`rails:origin`), and the driver's report of what landing shows. The
//! ticket card's steps, commit chip and CI on main, and the rail's footer,
//! are drawn in `cards/rail.rs`; the state lines come from `nodus-board`
//! `rails/landing.rs`.

use std::rc::Rc;

use gpui::{Context, IntoElement, ParentElement, Pixels, Point as GPoint, Styled, WeakEntity, div, px};
use nodus_board::rails::RailPatch;
use nodus_board::rails::landing::{self, ENDS_WITH, ENDS_WITH_PR};
use nodus_board::rails::order::Tickets;
use nodus_core::RepoOrigin;
use nodus_domain::{BoardRail, CiState, Lands};

use super::canvas::BoardCanvas;
use crate::components::context_menu::MenuItem;
use crate::components::icon::Icon;
use crate::theme;

/// What the canvas keeps for landing: the project's repository as
/// `rails:origin` last said, for the project it said it of, and the
/// project it's being asked of.
#[derive(Default)]
pub(crate) struct LandingUi {
    origin: Option<(String, RepoOrigin)>,
    asking: Option<String>,
}

/// LAND-050: a detail under a choice that can't be picked, in
/// `text_tertiary`, lined up with the rows' labels and wrapping.
fn detail(words: &'static str) -> MenuItem {
    MenuItem::Custom(Rc::new(move |_, cx| {
        let t = theme::tokens(cx);
        div()
            .pl(px(30.))
            .pr(px(10.))
            .pb(px(4.))
            .max_w(px(240.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(t.text_tertiary)
            .child(words)
            .into_any_element()
    }))
}

impl BoardCanvas {
    /// The default branch's real name: as the project's `origin` says,
    /// else as the board's landings had it, else `main`.
    pub(crate) fn default_branch(&self) -> String {
        self.rails
            .landing
            .origin
            .as_ref()
            .filter(|(p, _)| *p == self.project_id)
            .and_then(|(_, o)| o.branch.clone())
            .or_else(|| self.board.as_ref().and_then(|b| landing::board_branch(&b.tickets)))
            .unwrap_or_else(|| "main".to_owned())
    }

    /// LAND-052: the repository's web page, while `origin` is on GitHub.
    pub(crate) fn repo_web(&self) -> Option<String> {
        self.rails
            .landing
            .origin
            .as_ref()
            .filter(|(p, _)| *p == self.project_id)
            .and_then(|(_, o)| o.web.clone())
    }

    /// Asks the core what the project's repository is, once a board with
    /// rails shows (`again` asks anew, as the rail's menu opens); a server's
    /// board has nothing to ask.
    pub(crate) fn ask_origin(&mut self, again: bool, cx: &mut Context<'_, Self>) {
        let has_rails = self.board.as_ref().is_some_and(|b| !b.rails.is_empty());
        let known = self
            .rails
            .landing
            .origin
            .as_ref()
            .is_some_and(|(p, _)| *p == self.project_id);
        let asking = self.rails.landing.asking.as_deref() == Some(self.project_id.as_str());
        if !has_rails || asking || (known && !again) || self.on_server(cx) {
            return;
        }
        self.rails.landing.asking = Some(self.project_id.clone());
        let project = self.project_id.clone();
        let (nodus, rt) = (self.nodus(cx), super::core_rt(cx));
        // Quietly: a board that can't say keeps the name its landings had.
        cx.spawn(async move |this, cx| {
            let asked = project.clone();
            let origin = super::on_core(&rt, async move { nodus.rails().origin(&asked).await }).await;
            let _ = this.update(cx, |c, cx| {
                if c.rails.landing.asking.as_deref() == Some(project.as_str()) {
                    c.rails.landing.asking = None;
                }
                if let Ok(origin) = origin
                    && c.rails.landing.origin.as_ref() != Some(&(project.clone(), origin.clone()))
                {
                    c.rails.landing.origin = Some((project, origin));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// LAND-050: the rail menu's `Ends with ›`, which opens the two endings
    /// where the rail's menu was, at `at`.
    pub(crate) fn ends_row(&self, rail: &BoardRail, at: GPoint<Pixels>, me: &WeakEntity<BoardCanvas>) -> MenuItem {
        let (me, id) = (me.clone(), rail.id.clone());
        MenuItem::Item {
            label: ENDS_WITH.into(),
            icon: Some(Icon::GitMerge),
            hint: Some("›".into()),
            danger: false,
            disabled: false,
            on_select: Rc::new(move |_, cx| {
                if let Some(canvas) = me.upgrade() {
                    canvas.update(cx, |c, cx| {
                        let me = cx.entity().downgrade();
                        let items = c.ends_items(&id, &me, cx);
                        if !items.is_empty() {
                            c.open_menu(at, items, cx);
                        }
                    });
                }
            }),
        }
    }

    /// LAND-050, LAND-051: `A pull request` and `Landing on main`, the
    /// current one ticked. `Landing on main` is greyed where the rail can't
    /// land, with why under it. A pick is a step for ⌘Z (RAIL-186).
    pub(crate) fn ends_items(&self, id: &str, me: &WeakEntity<BoardCanvas>, cx: &gpui::App) -> Vec<MenuItem> {
        let Some(rail) = self.rail(id) else {
            return Vec::new();
        };
        let lands = rail.lands_on_main();
        let cant = landing::cant_land(rail, self.on_server(cx)).filter(|_| !lands);
        let choice = |label: String, current: bool, off: bool, to: Option<Lands>| {
            let (me, id) = (me.clone(), id.to_owned());
            MenuItem::Item {
                label: label.into(),
                icon: None,
                hint: current.then(|| "✓".into()),
                danger: false,
                disabled: off,
                on_select: Rc::new(move |_, cx| {
                    if let Some(canvas) = me.upgrade() {
                        canvas.update(cx, |c, cx| c.set_lands(&id, to, cx));
                    }
                }),
            }
        };
        let mut items = vec![
            choice(ENDS_WITH_PR.to_owned(), !lands, false, None),
            choice(
                landing::landing_on(&self.default_branch()),
                lands,
                cant.is_some(),
                Some(Lands::Main),
            ),
        ];
        items.extend(cant.map(detail));
        items
    }

    /// LAND-050: a rail set to land its tickets or to end each with a pull
    /// request, one step for ⌘Z; nothing when it already does.
    pub(crate) fn set_lands(&mut self, id: &str, to: Option<Lands>, cx: &mut Context<'_, Self>) {
        let Some(rail) = self.rail(id) else { return };
        if rail.lands_on_main() == to.is_some() && rail.lands == to {
            return;
        }
        let patch = RailPatch {
            lands: Some(to),
            ..RailPatch::default()
        };
        self.rail_step(id, cx, |c, cx| c.change_rail(id, patch, cx));
    }

    /// The driver's `rails-ui` landing (automation.rs): the default branch,
    /// the repository's web page, and for each rail its footer's landing
    /// words, and for each ticket on a landing rail, or landed, what its
    /// card says of landing.
    pub(crate) fn landing_report(&self) -> serde_json::Value {
        use serde_json::json;
        let Some(board) = self.board.as_ref() else {
            return json!(null);
        };
        let tickets = Tickets::new(&board.tickets);
        let branch = self.default_branch();
        let rails: Vec<serde_json::Value> = board
            .rails
            .iter()
            .map(|r| {
                json!({
                    "rail": r.id,
                    "lands": r.lands_on_main(),
                    "footer": landing_footer(r, &tickets, &branch).map(|(words, _)| words),
                })
            })
            .collect();
        let shown: Vec<serde_json::Value> = board
            .tickets
            .iter()
            .filter(|t| {
                t.results.landed.is_some()
                    || t.check_run.as_ref().is_some_and(nodus_domain::CheckRun::lands)
                    || t.main_ci.is_some()
            })
            .map(|t| {
                let line = landing::state_line(t, tickets.all().iter().copied());
                // Its chip in window points, for the driver's pointer.
                let (vp, ox, oy) = (
                    self.viewport,
                    f64::from(self.bounds.origin.x),
                    f64::from(self.bounds.origin.y),
                );
                let chip = self.ticket_box(&t.id).map(|r| {
                    json!({ "x": ox + vp.x + r.x * vp.zoom, "y": oy + vp.y + r.y * vp.zoom,
                            "w": r.w * vp.zoom, "h": r.h * vp.zoom })
                });
                json!({
                    "chip": chip,
                    "ticket": t.id,
                    "label": t.label(),
                    "line": line.map(|(words, _)| words),
                    "commit": t.results.landed.as_ref().map(|l| short(&l.commit)),
                    "commitUrl": t.results.landed.as_ref().and_then(|l| Some(landing::commit_url(&self.repo_web()?, &l.commit))),
                    "mainCi": t.main_ci.as_ref().map(|c| c.state.as_str()),
                })
            })
            .collect();
        json!({ "branch": branch, "web": self.repo_web(), "rails": rails, "tickets": shown })
    }
}

/// A commit's first 7 characters, as its chip shows it.
pub(crate) fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// What a rail's footer says of landing, and whether it's a warning:
/// LAND-053's `Landing T-41…` while a push is under way, then `CI on main
/// is failing` (a warning), then LAND-014's `Couldn’t land T-41` (a
/// warning) on a landing rail whose ticket git refused. None otherwise.
pub(crate) fn landing_footer(rail: &BoardRail, tickets: &Tickets<'_>, branch: &str) -> Option<(String, bool)> {
    let all = || tickets.all().iter().copied();
    if let Some(t) = landing::landing_now(rail, all()) {
        return Some((landing::landing_footer(t), false));
    }
    if rail.main_ci_failing.is_some() {
        return Some((landing::main_ci_failing(branch), true));
    }
    landing::couldnt_land_on(rail, all()).map(|t| (format!("Couldn’t land {}", t.label()), true))
}

/// LAND-052: CI on main's words beside a landed ticket's commit: running,
/// passed, failed, skipped, too long or couldn't be read.
pub(crate) fn main_ci_words(state: CiState, branch: &str) -> String {
    let what = match state {
        CiState::Pending => "running",
        CiState::Passed => "passed",
        CiState::Failed => "failed",
        CiState::Skipped => "skipped",
        CiState::TooLong => "took too long",
        CiState::CouldntRun => "couldn’t be read",
    };
    format!("CI on {branch} {what}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn land_052_says_how_ci_on_main_stands() {
        assert_eq!(main_ci_words(CiState::Pending, "main"), "CI on main running");
        assert_eq!(main_ci_words(CiState::Failed, "trunk"), "CI on trunk failed");
        assert_eq!(short("a1b2c3d4e5f6"), "a1b2c3d");
        assert_eq!(short("a1b"), "a1b");
    }
}
