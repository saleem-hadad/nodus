//! The main window as the lower UI crates see it: its handle, and the parts
//! of its shell they reach (spec 01 PLAT-022). The window shell (`nodus-ui`'s
//! `shell::window`) sets them when it opens the window or starts it over.

use gpui::{AnyEntity, App, Entity, Global, WindowHandle};
use nodus_domain::SessionKind;

use crate::components::context_menu::MenuLayer;
use crate::state::AppState;
use crate::terminal::layers::TerminalLayers;

/// The main window, while it's open (there's at most one, PLAT-022).
#[derive(Default)]
pub struct MainWindow {
    pub handle: Option<WindowHandle<gpui::base::Root>>,
    pub parts: Option<ShellParts>,
}

impl Global for MainWindow {}

/// What the lower crates reach of the main window's shell: its app state,
/// menu layer and terminal layers, and the shell itself, which the window
/// shell's `main_shell` hands back as its own type.
#[derive(Clone)]
pub struct ShellParts {
    pub state: Entity<AppState>,
    pub menus: Entity<MenuLayer>,
    pub terminal_layers: Entity<TerminalLayers>,
    pub shell: AnyEntity,
}

/// What only the window shell can do for the lower crates, which can't
/// name its board: `nodus-ui` sets it as the app starts
/// (`shell::window::install_hooks`).
#[derive(Clone, Copy)]
pub struct ShellHooks {
    /// Whether the main window shows a board.
    pub shows_board: fn(&App) -> bool,
    /// The board on show starts a session of `kind` beside the pane
    /// `beside` (SPLIT-003), from the Split menu.
    pub session_beside: fn(&str, SessionKind, &mut App),
}

impl Global for ShellHooks {}

/// The main window, if it's open.
pub fn main_window(cx: &App) -> Option<WindowHandle<gpui::base::Root>> {
    let handle = cx.try_global::<MainWindow>()?.handle?;
    cx.windows()
        .iter()
        .any(|w| w.window_id() == handle.window_id())
        .then_some(handle)
}

/// The main window's shell parts, if it's open.
pub fn main_parts(cx: &App) -> Option<ShellParts> {
    main_window(cx)?;
    cx.try_global::<MainWindow>()?.parts.clone()
}

/// Whether windows open without taking focus (the automation driver).
pub fn quiet() -> bool {
    std::env::var_os("NODUS_AUTOMATION").is_some_and(|v| !v.is_empty())
}
