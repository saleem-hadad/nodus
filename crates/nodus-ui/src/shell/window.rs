//! The main window (`createWindow`, `showWindow`; spec 01 PLAT-014…PLAT-023).

use gpui::{
    App, AppContext as _, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowOptions, point, px, size,
};
use std::sync::Arc;

use crate::shell::core_shell::Flags;
use crate::shell::root::Shell;

pub use crate::runtime::Core;
pub use crate::window::{MainWindow, ShellParts, main_window, quiet};

/// The main window's shell view, if it's open.
pub fn main_shell(cx: &App) -> Option<gpui::Entity<Shell>> {
    crate::window::main_parts(cx)?.shell.downcast::<Shell>().ok()
}

/// Answers what the lower crates ask of the window shell
/// (`crate::window::ShellHooks`).
pub fn install_hooks(cx: &mut App) {
    cx.set_global(crate::window::ShellHooks {
        shows_board: |cx| main_shell(cx).is_some_and(|shell| shell.read(cx).board().is_some()),
        session_beside: |beside, kind, cx| {
            if let Some(board) = main_shell(cx).and_then(|shell| shell.read(cx).board().cloned()) {
                board.update(cx, |b, cx| {
                    b.create_session_beside(beside, kind, crate::usage::Via::Menu, cx);
                });
            }
        },
    });
}

/// The parts of `shell` the lower crates reach (`crate::window`).
fn parts(shell: &gpui::Entity<Shell>, cx: &App) -> ShellParts {
    let s = shell.read(cx);
    ShellParts {
        state: s.state.clone(),
        menus: s.menus.clone(),
        terminal_layers: s.terminal_layers.clone(),
        shell: shell.clone().into_any(),
    }
}

/// `createWindow`: 1440×920 centred, at least 960×620, titled Nodus, with
/// its own title bar under the traffic lights at (18, 18) (PLAT-014…PLAT-017).
pub fn open_main_window(cx: &mut App) -> Option<WindowHandle<gpui::base::Root>> {
    let nodus = cx.global::<Core>().0.clone();
    let quiet = quiet();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1440.), px(920.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Nodus".into()),
            appears_transparent: true,
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(18.), px(18.))),
        }),
        app_owns_titlebar_drag: true,
        window_min_size: Some(size(px(960.), px(620.))),
        focus: !quiet,
        show: true,
        window_background: WindowBackgroundAppearance::Opaque,
        // Inactive windows keep drawing at the display's rate, as Chromium does.
        inactive_frame_interval: None,
        app_id: Some("dev.saleem.nodus".into()),
        ..WindowOptions::default()
    };
    let flags = cx.try_global::<Flags>().map(|f| Arc::clone(&f.0));
    let mut shell = None;
    let handle = cx
        .open_window(options, |window, cx| {
            let view = cx.new(|cx| Shell::new(nodus.clone(), window, cx));
            shell = Some(view.clone());
            cx.new(|cx| {
                // Notifications only show while the app is in the background (HOST-205).
                if let Some(flags) = flags.clone() {
                    flags.set_focused(window.is_window_active());
                    cx.observe_window_activation(window, move |_, window, _| {
                        flags.set_focused(window.is_window_active());
                    })
                    .detach();
                }
                // DOC-050: docs' files are read again as the window gains focus.
                let state = view.read(cx).state.clone();
                cx.observe_window_activation(window, move |_, window, cx| {
                    if window.is_window_active() {
                        state.update(cx, crate::state::AppState::refresh_docs);
                    }
                })
                .detach();
                gpui::base::Root::new(view, window, cx)
            })
        })
        .ok()?;
    if let Some(flags) = cx.try_global::<Flags>() {
        flags.0.set_open(true);
    }
    // UPD-080: the update status as it is now; changes arrive as events.
    if let Some(view) = &shell {
        let state = view.read(cx).state.clone();
        cx.spawn(async move |cx| {
            let status = nodus.updates().status().await;
            state.update(cx, |s, cx| {
                s.update_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }
    // PLAT-139: the page zoom the user left it at, here or in 0.9.4.
    let zoom = nodus_core::zoom::factor(cx.global::<Core>().0.zoom().level()) as f32;
    let _ = handle.update(cx, |_, window, cx| {
        window.set_ui_zoom(zoom, cx);
        crate::theme::sync_window(window, cx);
        #[cfg(target_os = "macos")]
        if quiet {
            crate::mac::order_front_without_focus(window);
            crate::mac::ignore_real_mouse(window);
        }
    });
    let parts = shell.map(|shell| parts(&shell, cx));
    cx.set_global(MainWindow {
        handle: Some(handle),
        parts,
    });
    Some(handle)
}

/// View › Actual Size, Zoom In and Zoom Out (PLAT-057): the level goes to
/// 0, or half a step up or down, is kept, and the whole main window is
/// drawn at 1.2^level. Nothing without a main window. While the capture
/// panel has the keyboard, it's the panel that zooms, by a level of its own
/// (Electron's roles zoom the focused page; `nodus_core::zoom`).
pub fn zoom(step: Option<f64>, cx: &mut App) {
    if crate::capture::PanelSlot::is_focused(cx) {
        crate::capture::zoom(step, cx);
        return;
    }
    let Some(handle) = main_window(cx) else { return };
    let zoom = cx.global::<Core>().0.zoom();
    let level = zoom.set_level(step.map_or(0.0, |step| zoom.level() + step));
    let factor = nodus_core::zoom::factor(level) as f32;
    // A shortcut runs this while its window is being updated: after that.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| window.set_ui_zoom(factor, cx));
    });
}

/// `showWindow` (PLAT-023): opens the main window when there's none, else
/// restores and shows it.
pub fn show_window(cx: &mut App) {
    match main_window(cx) {
        Some(handle) => {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
        }
        None => {
            open_main_window(cx);
        }
    }
}

/// View › Reload (debug builds only): the window starts over, as a fresh
/// renderer would: on the grid, nothing open.
pub fn reload(cx: &mut App) {
    let Some(handle) = main_window(cx) else { return };
    let nodus = cx.global::<Core>().0.clone();
    let mut shell = None;
    let _ = handle.update(cx, |root, window, cx| {
        let view = cx.new(|cx| Shell::new(nodus, window, cx));
        shell = Some(view.clone());
        *root = gpui::base::Root::new(view, window, cx);
        cx.notify();
    });
    if let Some(shell) = shell {
        let parts = parts(&shell, cx);
        cx.global_mut::<MainWindow>().parts = Some(parts);
    }
}
