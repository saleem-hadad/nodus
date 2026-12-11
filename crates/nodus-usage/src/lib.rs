//! Counting which features get used (docs/specs/29-usage.md), with no UI.
//!
//! Only two events are ever sent: `feature_used`, when someone uses a
//! feature, and `app_daily`, once a day. Every property's value comes from
//! an enum or a fixed range here, written from its own name, never from a
//! string anyone typed (USAGE-014). What this crate holds:
//!
//! - the values: [`Feature`], [`Via`], [`Kind`], [`By`], [`Board`] and the
//!   `app_daily` ranges ([`Daily`]);
//! - an [`Event`] as PostHog takes it, with the [`Machine`] it ran on
//!   (USAGE-013);
//! - the once-a-minute rule ([`OnceAMinute`], USAGE-012);
//! - the queue on disk ([`Queue`], USAGE-010) and the sender that takes it
//!   to PostHog in batches ([`Outbox`], USAGE-011);
//! - where it goes and whether this process may count at all ([`Setup`],
//!   USAGE-003…USAGE-005).
//!
//! What's counted, the switch, the install id and `app_daily`'s counts are
//! the core's (`nodus-core`'s `UsageApi`).

#[macro_use]
mod macros;
mod daily;
mod event;
mod minute;
mod queue;
mod send;
mod setup;
mod values;

pub use daily::{Cards, Daily, Few, HoursOpen, Projects, Prompts, ServerProjects};
pub use event::{Arch, Event, Machine, Os, Use, timestamp};
pub use minute::{ONCE_EVERY, OnceAMinute};
pub use queue::{MAX_QUEUED, Queue};
pub use send::{BATCH, Backoff, Go, Outbox, Posted, QUIT_WAIT, SEND_EVERY, TIMEOUT, post};
pub use setup::{HOST, Setup, do_not_track};
pub use values::{Board, By, Feature, Kind, Via};
