//! What a Nodus server and the apps connected to it say to each other
//! (SRV-022…027): the routes, the frames on the WebSocket, the calls a server
//! answers and their arguments, and the server's hello. Events are
//! `nodus_domain::Event`, whose serde form is the wire's.
//!
//! Plain data with no I/O, so the server and the app's client share it. The
//! `client` feature adds a client over the frames, on tokio ([`client`]).
//!
//! # The WebSocket
//!
//! JSON text frames, written as JavaScript writes them
//! (`nodus_domain::json`), none over [`MAX_FRAME`] bytes:
//!
//! ```text
//! client → server   { "id": 7, "call": "board:load", "args": { "projectId": "…" } }
//! server → client   { "id": 7, "ok": … }
//!                   { "id": 7, "err": { "channel": "board:load", "message": "Unknown project …" } }
//! server → client   { "ev": "pty-data", "p": { "sessionId": "…", "data": "…" } }
//! server → client   { "ev": "server-notice", "p": { "kind": "…", "message": "…" } }
//! client → server   { "presence": { "project": "…", "cursor": { "x", "y" } | null, "viewport": … | null } }
//! server → client   { "ev": "presence", "p": { "project": "…", "peers": [ … ] } }   (SRV-180)
//! server → client   { "ev": "call", "p": { "project": "…", "people": [ … ] } }      (SRV-192)
//! ```
//!
//! A board's call has a socket of its own ([`CALL_PATH`], [`call_socket`]).

mod auth;
mod call;
pub mod call_socket;
#[cfg(feature = "client")]
pub mod client;
pub mod files;
mod frame;
mod pool;
mod presence;
mod proof;

use serde::{Deserialize, Serialize};

pub use auth::*;
pub use call::{CALLS, NOT_AVAILABLE, NOT_ON_A_MAC, Request, SETUP_CALLS, Spot, VOICE_TRANSCRIBE, VoiceTranscribe};
pub use call_socket::{CALL_LIMIT, CALL_PATH, CallControl, CallReply};
pub use files::{ATTACHMENTS_PATH, FILES_PATH, MAX_UPLOAD, TOO_BIG, UPLOADS_PATH, Upload};
pub use frame::{Answer, CallError, CallFrame, Frame, FrameError};
pub use pool::{ACCOUNT_FAILED, AccountState, ClaudeAccount, UsageWindow};
pub use presence::{PRESENCE_EVERY, PRESENCE_TIMEOUT, PresenceFrame};
pub use proof::{PROVE_PATH, Proof, hint, is_hex, proof, proves, secret_hash};

/// What the wire speaks. A client and a server with different protocols
/// don't talk (SRV-027). 2: presence, `pty-size`, and ink by the stroke
/// (slice 6).
pub const PROTOCOL: u32 = 2;

/// The port a server listens on (SRV-020).
pub const PORT: u16 = 7420;

/// The largest frame, in bytes: a bigger one closes the connection (SRV-023).
pub const MAX_FRAME: usize = 4 * 1024 * 1024;

/// `GET`: the server's [`Hello`], with no token.
pub const HELLO_PATH: &str = "/api/hello";

/// `GET`, upgraded: the WebSocket, with a device token as `Authorization:
/// Bearer` (SRV-042), or a setup token for the wizard's first steps
/// ([`SETUP_CALLS`]).
pub const SOCKET_PATH: &str = "/api/ws";

/// What `GET /api/hello` answers (SRV-022).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    /// The server's name, shown in the app; a Mac's computer name.
    pub name: String,
    /// What kind of machine answers (27 MOB-041). A server leaves it out,
    /// which reads as a server.
    #[serde(default, skip_serializing_if = "MachineKind::is_server")]
    pub kind: MachineKind,
    /// The Nodus version it runs.
    pub version: String,
    /// Its [`PROTOCOL`].
    pub protocol: u32,
    /// Whether it waits to be set up: until the wizard's step 2 has made
    /// the first member (SRV-060).
    pub needs_setup: bool,
    /// What its core does on its boards beyond what [`PROTOCOL`] says
    /// (SRV-222), from [`FEATURES`]. A server from before leaves it out,
    /// which reads as none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// Whether its boards have calls (SRV-187): [`CALL_PATH`] and `ev:call`.
    /// A server from before leaves it out, which reads as false, so an app
    /// offers Join only where it's true.
    #[serde(default)]
    pub calls: bool,
}

/// What kind of board machine a [`Hello`] comes from (27 MOB-041).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MachineKind {
    /// A Nodus server (SRV-001).
    #[default]
    Server,
    /// The Mac app, answering its paired phones (MOB-030).
    Mac,
}

impl MachineKind {
    pub fn is_server(&self) -> bool {
        *self == Self::Server
    }
}

/// The port a Mac listens for its paired phones on, so a server on the
/// same Mac keeps [`PORT`] (27 MOB-031).
pub const MAC_PORT: u16 = 7421;

/// SRV-222: a server's boards have rails, which its core steps.
pub const RAILS: &str = nodus_domain::FEATURE_RAILS;

/// SRV-241: a server's boards have coordinators, whose loop its core runs.
pub const COORDINATORS: &str = nodus_domain::FEATURE_COORDINATORS;

/// 23 RAIL-193: a server sets rails up from one line (`rails:suggest`,
/// `rails:draft-rail`, `rails:restore`).
pub const RAIL_SETUP: &str = nodus_domain::FEATURE_RAIL_SETUP;

/// SRV-252: a server takes a message's pictures and files, uploaded to
/// [`ATTACHMENTS_PATH`] for its sessions to read.
pub const ATTACHMENTS: &str = nodus_domain::FEATURE_ATTACHMENTS;

/// 27 MOB-026: a phone can pair with a server, with a code a member's
/// device made ([`PAIR_CODE_PATH`], [`PAIR_REDEEM_PATH`]).
pub const PAIRING: &str = nodus_domain::FEATURE_PAIRING;

/// 28 CHECK-130, CHECK-134: a server runs its boards' rail checks, and
/// Claude drafts and changes them there (`rails:draft-checks`,
/// `rails:change-checks`). Not in [`FEATURES`] yet: a server doesn't run
/// checks through its host and its GitHub App (CHECK-130…CHECK-132), so
/// until it does its own drafts leave checks out and apps refuse these.
pub const CHECKS: &str = nodus_domain::FEATURE_CHECKS;

/// What this version's server says it does, in its hello (SRV-222).
pub const FEATURES: &[&str] = &[RAILS, COORDINATORS, RAIL_SETUP, ATTACHMENTS, PAIRING];
