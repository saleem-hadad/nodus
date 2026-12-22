//! The board (`views/BoardView.tsx`, spec 09): one project's infinite,
//! pannable, zoomable canvas of session cards, sections, notes, views and the
//! archive, and everything the board does with them.
//!
//! - [`canvas`]: the canvas itself (`BoardCanvas`).
//! - [`nodes`]: the plug-in interface node contents are drawn through
//!   (cards, notes, the archive and the pad from `board/cards/`, views).
//! - [`units`]: flow units on screen ([`units::fu`], [`units::Zoomed`]).
//! - [`layout`]: where things go (ports of `layout.ts`, `sections.ts`,
//!   `notes.ts`).

mod answer;
mod ask_change;
pub mod bar;
mod button_field;
pub mod canvas;
pub mod cards;
mod clipboard;
mod commands;
pub mod consultant_dialog;
pub mod consultant_review;
mod consultants;
mod coordinator;
pub mod coordinator_dialog;
pub mod doc_dialog;
pub mod docs;
pub mod edges;
mod frames;
pub mod fuzzy;
pub mod goal_dialog;
mod goals;
mod history;
mod hud;
mod images;
mod input;
pub use crate::board_layout as layout;
mod menus;
pub mod moments;
mod naming;
pub mod node_view;
pub mod nodes;
pub mod overlays;
mod pen;
pub mod presence;
mod rail_checks;
pub mod rail_dialogs;
mod rail_grow;
mod rail_lane;
mod rail_links;
mod rail_sentence;
pub mod rails;
mod render;
pub mod scene;
mod section;
pub mod shapes;
pub mod ticket_drag;
pub mod tiles;
pub use crate::units;
pub mod viewport;

// The minimap's height, which the note about counting sits above (29 USAGE-190).
pub use hud::MINIMAP_H;

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Entity, IntoElement, ParentElement, Styled, Transformation, Window,
    div, percentage, px,
};
use nodus_domain::SessionKind;

use crate::components::context_menu::{MenuItem, MenuLayer, Tile};
use crate::components::icon::{Icon, icon};
use crate::components::split_button::SplitButton;
use crate::platform::keys;
use crate::theme;
use crate::usage::Via;

pub use crate::runtime::{CoreRuntime, core_rt, on_core};

/// Sets the board up once at start-up: installs the node renderers.
pub fn init(cx: &mut App) {
    // board/cards/ installs its renderers here: `cards::install(cx)`.
    cards::install(cx);
    // Views draw their own nodes, whichever renderers are installed (spec 04).
    crate::views::install(cx);
    if cx.try_global::<nodes::Renderers>().is_none() {
        nodes::install(nodes::Placeholders, cx);
    }
}

/// BOARD-001: the surface shown until the board is in, with a spinner while
/// it loads (`Loader2`, 20px, a turn every 0.9s).
pub fn loading(spinning: bool, cx: &App) -> AnyElement {
    let t = theme::tokens(cx);
    let frozen = crate::parity::frozen(cx);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(t.bg_canvas)
        .children(spinning.then(|| {
            let spinner = icon(Icon::Loader2, 20., 2., t.text_tertiary);
            if frozen {
                spinner.into_any_element()
            } else {
                spinner
                    .with_animation(
                        "board-spin",
                        Animation::new(Duration::from_millis(900)).repeat(),
                        |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                    )
                    .into_any_element()
            }
        }))
        .into_any_element()
}

/// BOARD-147: the title bar's `New session` (spec 09 § Title-bar actions),
/// a split button whose chevron drops the rest as a palette of tiles (08
/// UI-341): first what starts work, a terminal, the coordinator (COORD-010),
/// a consultant (CONS-051) and a goal (GOAL-014); then what goes on the
/// board, a doc (DOC-060), a rail (RAIL-146), a view and a button
/// (BTN-030). Under them, Add from GitHub on a server's board (SRV-120),
/// then the foot line.
pub fn new_button(
    board: &Entity<canvas::BoardCanvas>,
    menus: &Entity<MenuLayer>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let session = board.downgrade();
    let canvas = board.read(cx);
    let on_server = canvas.read_only() || canvas.on_server(cx);
    let rails = !canvas.rails_locked();
    // COORD-010: one coordinator a board; once it has one, this opens it.
    let coordinator = coordinator_tile(
        canvas.coordinator_id().is_some(),
        !canvas.coordinators_off,
        canvas.read_only(),
    );
    let tiles = new_grid(on_server, rails, coordinator)
        .into_iter()
        .map(|make| make.tile(board))
        .collect();
    let mut items = vec![MenuItem::Tiles(tiles)];
    items.extend(add_from_github(board, cx).into_iter().flatten());
    items.push(MenuItem::Foot("Add to the board".into()));
    SplitButton {
        id: "new-session".into(),
        label: "New session".into(),
        icon: Some((Icon::Plus, 15., 2.2)),
        title: Some(format!("New session ({})", keys("⌘N")).into()),
        on_click: Rc::new(move |_, cx| {
            if let Some(b) = session.upgrade() {
                b.update(cx, |b, cx| b.create_session(None, SessionKind::Claude, Via::Button, cx));
            }
        }),
        items,
        menu_label: "More to add".into(),
        // UI-176: wider than New Project's, so it's harder to miss.
        chevron_width: Some(px(28.)),
    }
    .render(menus, window, cx)
}

/// What a tile of the New grid makes (BOARD-147).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Make {
    Terminal,
    /// The New coordinator dialog (COORD-010).
    Coordinator,
    /// The board's coordinator, once it has one (COORD-010).
    OpenCoordinator,
    /// The New consultant dialog (CONS-051).
    Consultant,
    /// The New doc dialog (DOC-060).
    Doc,
    Rail,
    Goal,
    View,
    /// BTN-030: the field that makes a button, in the middle of the view.
    Button,
}

/// COORD-010, COORD-061, SRV-241: the coordinator's tile, while the board
/// `offers` coordinators (a local board, or a server's that says it has
/// them): the one that opens it once it has one, else the one that makes
/// one, which a read-only board has none of.
fn coordinator_tile(has_coordinator: bool, offers: bool, read_only: bool) -> Option<Make> {
    match (offers, has_coordinator) {
        (false, _) => None,
        (true, true) => Some(Make::OpenCoordinator),
        (true, false) => (!read_only).then_some(Make::Coordinator),
    }
}

/// BOARD-147: the New grid's tiles in order, with the `coordinator`'s:
/// what starts work, then what goes on the board. A server's or read-only
/// board has no consultant (CONS-017) or doc (DOC-006). A rail (RAIL-010)
/// is there while `rails`: on a board that can change, a local one or a
/// server's that says it has rails (RAIL-161).
fn new_grid(on_server: bool, rails: bool, coordinator: Option<Make>) -> Vec<Make> {
    [
        Some(Make::Terminal),
        coordinator,
        (!on_server).then_some(Make::Consultant),
        Some(Make::Goal),
        (!on_server).then_some(Make::Doc),
        rails.then_some(Make::Rail),
        Some(Make::View),
        Some(Make::Button),
    ]
    .into_iter()
    .flatten()
    .collect()
}

impl Make {
    fn tile(self, board: &Entity<canvas::BoardCanvas>) -> Tile {
        // UI-341: no `…` on a tile, though some open a dialog.
        let (label, icon, line) = match self {
            Make::Terminal => ("Terminal", Icon::SquareTerminal, "A shell in the project folder"),
            Make::Coordinator => ("Coordinator", Icon::Network, "Runs other sessions for you"),
            Make::OpenCoordinator => ("Coordinator", Icon::Network, "Opens the board’s coordinator"),
            Make::Consultant => ("Consultant", Icon::GraduationCap, "An expert sessions consult"),
            Make::Doc => ("Doc", Icon::FileText, "An intent or a blank page"),
            Make::Rail => ("Rail", Icon::TrainTrack, "A work queue that runs tickets"),
            Make::Goal => ("Goal", Icon::Target, "Works until a number is met"),
            Make::View => ("View", Icon::LayoutDashboard, "A live dashboard Claude builds"),
            Make::Button => ("Button", Icon::Zap, "Runs a prompt when you press it"),
        };
        let board = board.downgrade();
        let tile = Tile::new(label, icon, line, move |_, cx| {
            if let Some(b) = board.upgrade() {
                b.update(cx, |b, cx| self.make(b, cx));
            }
        });
        match self {
            Make::Terminal => tile.hint(keys("⌘T")),
            _ => tile,
        }
    }

    fn make(self, b: &mut canvas::BoardCanvas, cx: &mut gpui::Context<'_, canvas::BoardCanvas>) {
        match self {
            Make::Terminal => b.create_session(None, SessionKind::Terminal, Via::Grid, cx),
            Make::Coordinator => b.open_coordinator_dialog(cx),
            Make::OpenCoordinator => b.show_coordinator(cx),
            Make::Consultant => b.open_consultant_dialog(cx),
            // DOC-062: the New doc dialog, its card to go mid-view.
            Make::Doc => b.open_doc_dialog(None, Via::Grid, cx),
            Make::Rail => b.new_rail(None, Via::Grid, cx),
            Make::Goal => b.open_goal_dialog(None, None, Via::Grid, cx),
            // BOARD-144: the New view dialog (spec 04), centred in view.
            Make::View => b.open_view_dialog(None, Via::Grid, cx),
            Make::Button => b.open_button_field_in_view(cx),
        }
    }
}

/// SRV-120: `Add from GitHub on <server>…` on a server's board, for more
/// projects from its server, while that's connected (UI-329).
fn add_from_github(board: &Entity<canvas::BoardCanvas>, cx: &App) -> Option<[MenuItem; 2]> {
    let canvas = board.read(cx);
    let state = canvas.state.clone();
    let s = state.read(cx);
    let project = s.projects.iter().find(|p| p.id == canvas.project_id)?;
    let item = crate::state::add_from_github(&state, s.server_of(project)?)?;
    Some([MenuItem::Separator, item])
}

#[cfg(test)]
mod tests {
    use super::Make::*;
    use super::*;

    // BOARD-147, DOC-060, RAIL-010, RAIL-161, COORD-010, CONS-051, GOAL-014
    #[test]
    fn the_new_grid_hides_what_a_server_board_cannot_make() {
        assert_eq!(
            new_grid(false, true, Some(Coordinator)),
            [Terminal, Coordinator, Consultant, Goal, Doc, Rail, View, Button]
        );
        assert_eq!(
            new_grid(false, true, Some(OpenCoordinator)),
            [Terminal, OpenCoordinator, Consultant, Goal, Doc, Rail, View, Button]
        );
        // A server that says it has rails and coordinators.
        assert_eq!(
            new_grid(true, true, Some(Coordinator)),
            [Terminal, Coordinator, Goal, Rail, View, Button]
        );
        // One from before, or a read-only board.
        assert_eq!(new_grid(true, false, None), [Terminal, Goal, View, Button]);
    }

    // BOARD-147, 08 UI-341: rows that stay full. This Mac's board starts
    // work in a row of four and puts things on the board in a second; a
    // server's is 3 × 2; an older server's is one row of four.
    #[test]
    fn the_new_grid_takes_as_many_columns_as_keep_its_rows_full() {
        use crate::components::context_menu::columns;
        let cols = |grid: Vec<Make>| (grid.len(), columns(grid.len()));
        assert_eq!(cols(new_grid(false, true, Some(Coordinator))), (8, 4));
        assert_eq!(cols(new_grid(true, true, Some(Coordinator))), (6, 3));
        assert_eq!(cols(new_grid(true, false, None)), (4, 4));
        // A server with rails but no coordinators: 3 + 2.
        assert_eq!(cols(new_grid(true, true, None)), (5, 3));
        // A local board with coordinators off: 4 + 3.
        assert_eq!(cols(new_grid(false, true, None)), (7, 4));
    }

    // COORD-010, COORD-061, SRV-241, SRV-245
    #[test]
    fn the_coordinators_tile_needs_a_board_that_offers_one() {
        // A local board, or a server's that says `coordinators`.
        assert_eq!(coordinator_tile(false, true, false), Some(Coordinator));
        assert_eq!(coordinator_tile(true, true, false), Some(OpenCoordinator));
        // Read-only: no dialog, but the board still moves to its card.
        assert_eq!(coordinator_tile(false, true, true), None);
        assert_eq!(coordinator_tile(true, true, true), Some(OpenCoordinator));
        // A server from before (b).
        assert_eq!(coordinator_tile(false, false, false), None);
        assert_eq!(coordinator_tile(true, false, false), None);
    }
}
