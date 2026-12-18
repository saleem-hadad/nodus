//! The core, as the UI reaches it: `Core` holds the app's `Nodus` for
//! whoever opens a window, and `CoreRuntime` the tokio runtime core commands
//! must run on.

use gpui::{App, Global};

use nodus_core::Nodus;

/// The core, for whoever opens a window.
#[derive(Clone)]
pub struct Core(pub Nodus);

impl Global for Core {}

/// The tokio runtime the core runs on: core commands that spawn processes
/// or talk to the session host must run there, not on GPUI's executor.
#[derive(Clone)]
pub struct CoreRuntime(pub tokio::runtime::Handle);

impl Global for CoreRuntime {}

/// The core's runtime, once the app has set it.
pub fn core_rt(cx: &App) -> Option<tokio::runtime::Handle> {
    cx.try_global::<CoreRuntime>().map(|r| r.0.clone())
}

/// Runs a core command on the core's runtime and waits for it from the UI.
/// Never finishes when the runtime has gone (the app is quitting).
pub async fn on_core<T: Send + 'static>(
    rt: &Option<tokio::runtime::Handle>,
    fut: impl Future<Output = T> + Send + 'static,
) -> T {
    match rt {
        Some(handle) => match handle.spawn(fut).await {
            Ok(value) => value,
            Err(_) => std::future::pending().await,
        },
        None => fut.await,
    }
}
