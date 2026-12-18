//! The native UI's board, drawn with GPUI: the canvas with its cards, notes,
//! shapes, frames, rails and overlays, and the views on it. It builds on
//! `nodus-ui-base`, whose modules it re-exports so paths like
//! `crate::theme` read the same in every UI crate; the window shell
//! (`nodus-ui`) builds on it.

extern crate gpui_kit as gpui;

#[cfg(target_os = "macos")]
pub use nodus_ui_base::mac;
pub use nodus_ui_base::{
    actions, board_layout, card_present, chat, components, doc_editor, format, git, model_menu, overlay_icons, parity,
    platform, runtime, state, terminal, theme, units, usage, voice, window,
};

pub mod board;
pub mod views;
