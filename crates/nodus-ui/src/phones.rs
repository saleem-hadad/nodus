//! The Mac answers its paired phones (spec 27 MOB-030…MOB-048): started
//! with the app, on macOS only, around the app's own core. It listens only
//! while a phone is paired or the pairing QR is up (MOB-032), so most Macs
//! never listen at all.
//!
//! A debug build listens on `NODUS_PHONES_BIND` instead of Tailscale when
//! it's given one, a loopback address, for tests and the driver (MOB-048).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use gpui::{AsyncApp, Global};
use nodus_core::Nodus;
use nodus_server::phones::Phones;
use serde_json::{Value, json};

/// How long the driver waits for the listener once the QR is up.
const LISTEN_WAIT: Duration = Duration::from_secs(10);

/// The app's phones, for Settings → Phones (MOB-050) and the driver.
pub struct AppPhones(pub Arc<Phones>);

impl Global for AppPhones {}

/// Starts answering phones for `nodus`, in its runtime; none when it
/// can't (logged).
pub fn start(nodus: &Nodus, user_data: &Path) -> Option<Arc<Phones>> {
    match Phones::start(nodus.clone(), user_data, debug_bind()) {
        Ok(phones) => Some(Arc::new(phones)),
        Err(err) => {
            tracing::warn!("[phones] {err}");
            None
        }
    }
}

/// `NODUS_PHONES_BIND`, in a debug build only.
fn debug_bind() -> Option<SocketAddr> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let bind = std::env::var("NODUS_PHONES_BIND")
        .ok()
        .filter(|bind| !bind.is_empty())?;
    match bind.parse() {
        Ok(address) => Some(address),
        Err(_) => {
            tracing::warn!("[phones] NODUS_PHONES_BIND={bind}: not an address");
            None
        }
    }
}

/// The driver's `{"cmd":"phones"}`: where the Mac listens and its paired
/// phones; with `"action"`:
///
/// - `"code"`: a fresh pairing code, the QR up as Settings → Phones will
///   put it, once the Mac listens: `{code, expiresAt, url}`;
/// - `"hide"`: the QR down;
/// - `"remove"` with `"id"`: forgets a phone: `{removed}`.
pub async fn drive(command: &Value, cx: &mut AsyncApp) -> Result<Value, String> {
    let phones = cx
        .update(|cx| cx.try_global::<AppPhones>().map(|phones| Arc::clone(&phones.0)))
        .ok_or("The Mac isn't answering phones")?;
    match command.get("action").and_then(Value::as_str).unwrap_or("") {
        "" => {}
        "code" => {
            let code = phones.show_code();
            // Its clock is tokio's: waited for on the core's runtime.
            let runtime = cx.update(|cx| cx.global::<crate::board::CoreRuntime>().0.clone());
            let listening = runtime.spawn(async move { phones.listening(LISTEN_WAIT).await });
            let address = listening
                .await
                .ok()
                .flatten()
                .ok_or("The Mac didn't start listening for phones")?;
            return Ok(json!({ "code": code.code, "expiresAt": code.expires_at, "url": format!("http://{address}") }));
        }
        "hide" => phones.hide_code(),
        "remove" => {
            let id = command.get("id").and_then(Value::as_str).unwrap_or_default();
            return Ok(json!({ "removed": phones.remove(id) }));
        }
        other => return Err(format!("phones: no action {other}")),
    }
    let listening = phones.address().map(|address| format!("http://{address}"));
    Ok(json!({ "url": listening, "phones": phones.phones() }))
}
