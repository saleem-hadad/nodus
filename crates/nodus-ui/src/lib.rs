//! The native UI's top, drawn with GPUI: the window shell and title bar, the
//! projects grid and rail, settings, servers, the floating capture panel,
//! feedback and the test driver. It builds on `nodus-ui-board` and
//! `nodus-ui-base`, whose modules it re-exports, so `nodus_ui::board` and
//! `crate::theme` read as they did when the UI was one crate. It reaches the
//! rest of the app only through `nodus-core`.
//!
//! Ports `src/renderer/`.

extern crate gpui_kit as gpui;

#[cfg(target_os = "macos")]
pub use nodus_ui_base::mac;
pub use nodus_ui_base::{
    actions, board_layout, card_present, chat, components, doc_editor, format, git, model_menu, overlay_icons, parity,
    platform, runtime, state, terminal, theme, units, usage, voice, window,
};
pub use nodus_ui_board::{board, views};

pub mod app;
pub mod automation;
pub mod capture;
pub mod feedback;
#[cfg(target_os = "macos")]
pub mod phones;
pub mod projects;
pub mod servers;
pub mod settings;
pub mod shell;
pub mod terminal_driver;
#[cfg(test)]
mod usage_tests;

pub use app::run;
