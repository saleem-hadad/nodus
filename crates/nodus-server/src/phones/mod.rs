//! The Mac answers its paired phones (27 MOB-030…MOB-048): the listener
//! every board machine runs ([`crate::listener`]), around the Mac app's own
//! core, behind the Mac's gate (`gate.rs`).
//!
//! It listens on the Mac's Tailscale address, port 7421 (MOB-031), and
//! only while a phone is paired or the pairing QR is up (MOB-032). It
//! starts within 5 s of Tailscale coming up. A debug build may be given a
//! loopback address instead, for tests and the driver (MOB-048).
//!
//! The Mac makes its own pairing codes ([`Phones::show_code`]), as a server
//! makes its (MOB-028), and keeps the paired phones in `phones.json`.

mod book;
mod gate;
mod tailnet;

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use nodus_core::Nodus;
use nodus_wire::{MAC_PORT, PairCode};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use book::Book;
pub use book::Phone;
use gate::{MacGate, MacMachine};
use tailnet::{Peers, Tailnet};

use crate::files::uploads_dir;
use crate::listener::{self, BoardMachine, Listening};
use crate::net::Tailscale;

/// How often it looks for Tailscale while it should listen and can't.
const TAILSCALE_EVERY: Duration = Duration::from_secs(5);

/// The Mac's listener for its phones, until it's dropped.
pub struct Phones {
    machine: Arc<MacMachine>,
    /// Where a debug build listens instead of Tailscale (MOB-048).
    bind: Option<SocketAddr>,
    address: watch::Receiver<Option<SocketAddr>>,
    following: JoinHandle<()>,
}

impl Phones {
    /// Answers phones for `core`, whose data folder is `user_data`, in a
    /// Tokio runtime. `bind` is where a debug build listens instead of
    /// Tailscale: loopback only, and never in a release build (MOB-048).
    pub fn start(core: Nodus, user_data: &Path, bind: Option<SocketAddr>) -> Result<Self, String> {
        if let Some(bind) = bind
            && !(cfg!(debug_assertions) && bind.ip().is_loopback())
        {
            return Err(format!(
                "Phones listen on {bind} only in a debug build, and only on loopback"
            ));
        }
        Ok(Self::start_with(core, user_data, bind, Box::new(Tailnet::default())))
    }

    fn start_with(core: Nodus, user_data: &Path, bind: Option<SocketAddr>, peers: Box<dyn Peers>) -> Self {
        let (changed, changes) = watch::channel(0);
        let gate = MacGate::new(core.clone(), Book::open(user_data), peers, changed);
        let machine = BoardMachine::new(core, gate, user_data, uploads_dir(user_data));
        let (address_tx, address) = watch::channel(None);
        let following = tokio::spawn(follow(Arc::clone(&machine), bind, changes, address_tx));
        Self {
            machine,
            bind,
            address,
            following,
        }
    }

    /// A fresh code for the pairing QR, which is up from now until
    /// [`Phones::hide_code`]: the Mac listens meanwhile, so the first phone
    /// can redeem it (MOB-032). Single-use, for 10 minutes (MOB-012).
    pub fn show_code(&self) -> PairCode {
        let code = self.machine.gate.make_code();
        self.machine.gate.show(true);
        code
    }

    /// The QR is down: the Mac stops listening, unless a phone is paired.
    pub fn hide_code(&self) {
        self.machine.gate.show(false);
    }

    /// The paired phones, oldest first (MOB-055).
    pub fn phones(&self) -> Vec<Phone> {
        self.machine.gate.phones()
    }

    /// Forgets a phone and closes its sockets (MOB-046). False for one
    /// that isn't paired.
    pub fn remove(&self, id: &str) -> bool {
        self.machine.gate.remove(id)
    }

    /// Whether it can listen: Tailscale is up on this Mac, or a debug build
    /// was given a loopback address (MOB-048). While it can't, Settings →
    /// Phones says so, and the QR carries the servers only (MOB-057).
    pub async fn tailscale_up(&self) -> bool {
        self.bind.is_some() || Tailscale::detect().await.ip.is_some()
    }

    /// Where it listens now: none while it doesn't.
    pub fn address(&self) -> Option<SocketAddr> {
        *self.address.borrow()
    }

    /// Where it listens, once it does, waiting up to `wait`.
    pub async fn listening(&self, wait: Duration) -> Option<SocketAddr> {
        let mut address = self.address.clone();
        let started = tokio::time::timeout(wait, address.wait_for(Option::is_some)).await;
        started.ok()?.ok().and_then(|address| *address)
    }

    /// Changes each time a phone pairs, goes, connects or disconnects, or
    /// the QR comes or goes.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.machine.gate.changes()
    }
}

impl Drop for Phones {
    fn drop(&mut self) {
        self.following.abort();
    }
}

/// Listens while it's wanted, and stops when it isn't (MOB-032).
async fn follow(
    machine: Arc<MacMachine>,
    bind: Option<SocketAddr>,
    mut changes: watch::Receiver<u64>,
    address: watch::Sender<Option<SocketAddr>>,
) {
    machine.gate.set_name(machine.core().servers().device_name().await);
    let mut listening: Option<Listening> = None;
    let mut failed = None;
    loop {
        let wanted = machine.gate.wanted();
        if wanted && listening.is_none() {
            if let Some(at) = where_to_listen(&machine, bind).await {
                match listener::listen(&machine, at).await {
                    Ok(started) => {
                        tracing::info!("[phones] listening on {}", started.address());
                        address.send_replace(Some(started.address()));
                        listening = Some(started);
                        failed = None;
                    }
                    Err(err) => {
                        let err = err.to_string();
                        if failed.as_ref() != Some(&err) {
                            tracing::warn!("[phones] can't listen on {at}: {err}");
                        }
                        failed = Some(err);
                    }
                }
            }
        } else if !wanted && listening.take().is_some() {
            address.send_replace(None);
            tracing::info!("[phones] stopped listening");
        }
        let retry = wanted && listening.is_none();
        tokio::select! {
            changed = changes.changed() => if changed.is_err() {
                return;
            },
            () = tokio::time::sleep(TAILSCALE_EVERY), if retry => {}
        }
    }
}

/// The Mac's Tailscale address, port 7421, which it then answers to with
/// its MagicDNS names too (MOB-036); `bind` in a debug build. None while
/// Tailscale isn't up.
async fn where_to_listen(machine: &MacMachine, bind: Option<SocketAddr>) -> Option<SocketAddr> {
    if bind.is_some() {
        return bind;
    }
    let tailscale = Tailscale::detect().await;
    let ip = IpAddr::V4(tailscale.ip?);
    machine.hosts.add(&tailscale, ip);
    Some(SocketAddr::new(ip, MAC_PORT))
}

#[cfg(test)]
mod tests;
