//! The iOS app's Rust core (27 MOB-190): the Mac app's own client crates,
//! behind UniFFI for the app's Swift. `apps/ios/scripts/build-rust.sh`
//! builds it as a static library into `NodusCore.xcframework`, with the
//! Swift bindings beside it, and `apps/ios/NodusKit` wraps those.
//!
//! What crosses to Swift is small: a [`Machine`] per board machine the
//! phone has paired with, a Nodus server or a Mac, and the JSON of the calls
//! it makes and the events it hands back, in the wire's own forms, which
//! NodusKit's Codable models read. Its connection, proof, calls, timeouts and
//! reconnecting are `nodus-remote`'s and `nodus-wire`'s, as on the Mac.
//!
//! Everything runs on one tokio runtime of its own, made on first use, so
//! Swift never needs one: async calls are awaited from Swift's side, and the
//! listener is called from the runtime's threads.
//!
//! Pairing (MOB-010…) reads the Mac's link and redeems its codes:
//! [`read_pair_link`] and [`redeem`]. A session's chat (MOB-120) is read
//! from its machine by a [`ChatReader`], and a queued prompt shows on one
//! line by [`queued_line`].
//!
//! `examples/fake-machine` is a stand-in machine for the app's tests (MOB-197).

use std::sync::OnceLock;

use tokio::runtime::Runtime;

mod chat;
mod machine;
mod pairing;

pub use chat::{ChatReader, queued_line};
pub use machine::{ConnectionState, Machine, MachineError, MachineListener, MachineStatus};
pub use pairing::{ANOTHER_VERSION, DevicePlatform, PairError, PairTarget, Redeemed, read_pair_link, redeem};

uniffi::setup_scaffolding!();

/// The runtime every [`Machine`] runs on: two threads, enough for a phone's
/// few connections.
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("nodus-mobile")
            .enable_all()
            .build()
            .expect("the phone can start a tokio runtime")
    })
}
