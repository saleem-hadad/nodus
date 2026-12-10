//! The Mac answers its paired phones (spec 27 MOB-030…MOB-048): started
//! with the app, on macOS only, around the app's own core. It listens only
//! while a phone is paired or the pairing QR is up (MOB-032), so most Macs
//! never listen at all.
//!
//! A debug build listens on `NODUS_PHONES_BIND` instead of Tailscale when
//! it's given one, a loopback address, for tests and the driver (MOB-048).
//!
//! Until the iPhone app ships, a release build has no phones at all, no
//! Settings → Phones and nothing answering, unless it's launched with
//! `NODUS_PHONES=1` (MOB-050).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, LazyLock};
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

/// What the driver says of Tailscale, standing in for it
/// (`{"cmd":"phones","action":"tailscale","up":false}`), so Settings →
/// Phones can be seen without it (MOB-057).
pub struct TailscaleStandIn(pub bool);

impl Global for TailscaleStandIn {}

/// What Settings → Phones shows of the pairing QR, as it last drew it, for
/// the driver: `{state, link, caption, leftOut, tailscale}`.
#[derive(Default)]
pub struct PairingShown(pub Value);

impl Global for PairingShown {}

/// Whether the Mac can listen for phones now (MOB-057): Tailscale's
/// answer, asked on the core's runtime, or the driver's stand-in.
pub async fn tailscale_up(phones: &Arc<Phones>, cx: &mut AsyncApp) -> bool {
    let (stand_in, runtime) = cx.update(|cx| {
        (
            cx.try_global::<TailscaleStandIn>().map(|up| up.0),
            cx.global::<crate::board::CoreRuntime>().0.clone(),
        )
    });
    if let Some(up) = stand_in {
        return up;
    }
    let phones = Arc::clone(phones);
    runtime
        .spawn(async move { phones.tailscale_up().await })
        .await
        .unwrap_or(false)
}

/// Whether this app has phones (MOB-050): always in a debug build, and in a
/// release one only when launched with `NODUS_PHONES=1`, until the iPhone
/// app ships.
pub fn offered() -> bool {
    static OFFERED: LazyLock<bool> =
        LazyLock::new(|| offered_in(cfg!(debug_assertions), std::env::var("NODUS_PHONES").ok().as_deref()));
    *OFFERED
}

/// `offered` for a build with or without debug assertions and the
/// `NODUS_PHONES` it was launched with.
pub fn offered_in(debug: bool, flag: Option<&str>) -> bool {
    debug || flag == Some("1")
}

/// Starts answering phones for `nodus`, in its runtime; none when it
/// can't (logged), or when this app has no phones (`offered`).
pub fn start(nodus: &Nodus, user_data: &Path) -> Option<Arc<Phones>> {
    if !offered() {
        return None;
    }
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
/// - `"remove"` with `"id"`: forgets a phone: `{removed}`;
/// - `"tailscale"` with `"up"`: stands in for Tailscale (MOB-057), or
///   leaves it to Tailscale again without `"up"`.
///
/// Without one, it also gives what Settings → Phones last showed of the
/// pairing QR: `{url, phones, pairing}`.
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
        "tailscale" => {
            let up = command.get("up").and_then(Value::as_bool);
            cx.update(|cx| match up {
                Some(up) => cx.set_global(TailscaleStandIn(up)),
                None if cx.has_global::<TailscaleStandIn>() => drop(cx.remove_global::<TailscaleStandIn>()),
                None => {}
            });
        }
        "remove" => {
            let id = command.get("id").and_then(Value::as_str).unwrap_or_default();
            return Ok(json!({ "removed": phones.remove(id) }));
        }
        other => return Err(format!("phones: no action {other}")),
    }
    let listening = phones.address().map(|address| format!("http://{address}"));
    let pairing = cx.update(|cx| cx.try_global::<PairingShown>().map(|shown| shown.0.clone()));
    Ok(json!({ "url": listening, "phones": phones.phones(), "pairing": pairing }))
}
