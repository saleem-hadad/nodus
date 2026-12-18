//! The native UI's lower layer, drawn with GPUI: theme tokens in light and
//! dark, the shared components, the app state, the terminal element and the
//! session window, chat, the doc editor, git's views and voice. The board
//! (`nodus-ui-board`) and the window shell (`nodus-ui`) build on it, and it
//! reaches them only through `window`'s parts and hooks. It reaches the rest
//! of the app only through `nodus-core`.
//!
//! Ports `src/renderer/`.

extern crate gpui_kit as gpui;

pub mod actions;
pub mod board_layout;
pub mod card_present;
pub mod chat;
pub mod components;
pub mod doc_editor;
pub mod format;
pub mod git;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod model_menu;
pub mod overlay_icons;
pub mod parity;
pub mod platform;
pub mod runtime;
pub mod state;
pub mod terminal;
pub mod theme;
pub mod units;
pub mod usage;
pub mod voice;
pub mod window;
