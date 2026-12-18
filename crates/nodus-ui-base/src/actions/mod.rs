//! A project's buttons (spec 05's actions, spec 31): the button dialog
//! ([`dialog`]), which the board canvas opens for a pill's `Edit…` and a
//! new one, and [`icons`], spec 05's lucide icons, which the pills, the git
//! controls and the mics draw. The buttons themselves are pills on the
//! board (`board/tiles.rs`, `board/cards/tile.rs`).

pub mod dialog;
mod dialog_view;
pub mod icons;
