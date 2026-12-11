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
//! line by [`queued_line`]. Its visuals and forms come read for Swift to
//! draw (MOB-140, MOB-141), and a form's answers go back as
//! [`form_message`] makes them. A page comes from its machine through
//! [`Machine::download`] (MOB-142, MOB-194). A session's [`Screen`] reads
//! the dialog Claude shows in its terminal, with the keys that answer it
//! (MOB-144…MOB-149). A project's rails are read from its board by
//! [`rails_at_a_glance`] (MOB-180), and its board drawn by [`board_scene`]
//! (MOB-200) and changed on an iPad by [`change_board`] (MOB-220). A
//! server board's call is joined by a [`CallLink`] (MOB-240), with the
//! Mac's call audio and the app's audio engine as its device.
//!
//! `examples/fake-machine` is a stand-in machine for the app's tests (MOB-197).

use std::sync::OnceLock;

use tokio::runtime::Runtime;

mod board;
mod call;
mod chat;
mod edits;
mod machine;
mod pairing;
mod rails;
mod screen;
mod shows;
mod start;

pub use board::{BoardError, BoardViewport, board_scene, fit_board};
pub use call::{
    CALL_RATE, CallLevel, CallLink, CallListener, CallPhase, CallState, OTHER_DEVICE, SERVER_GONE, login_color,
};
pub use chat::{ChatReader, queued_line};
pub use edits::{BoardCall, BoardChange, change_board, make_board_calls};
pub use machine::{ConnectionState, Machine, MachineError, MachineListener, MachineStatus, PageFile};
pub use pairing::{ANOTHER_VERSION, DevicePlatform, PairError, PairTarget, Redeemed, read_pair_link, redeem};
pub use rails::{RailsError, rails_at_a_glance};
pub use screen::{Screen, ScreenDialog, ScreenLines, ScreenListener, ScreenOption};
pub use shows::{ShowError, form_message};
pub use start::NO_TEXT;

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
