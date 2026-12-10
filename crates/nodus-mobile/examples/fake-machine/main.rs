//! A stand-in board machine for the iOS app and its tests (27 MOB-197): it
//! speaks the wire as a server or a Mac does (hello, proof, WebSocket) and
//! answers with canned answers, events and chat chunks from a fixtures
//! folder (`machine.rs` says how it's laid out).
//!
//! ```text
//! cargo run -p nodus-mobile --example fake-machine -- --fixtures apps/ios/Fixtures
//!     [--bind 127.0.0.1:7420] [--token dev] [--record calls.jsonl]
//! ```
//!
//! It says where it listens in its first line on stdout, and runs until it's
//! stopped. `--bind 127.0.0.1:0` picks a free port. It pairs phones too:
//! `GET /fake/pair-link` gives a pairing link with a fresh code
//! (`machine.rs` lists its routes for tests).

#![allow(clippy::print_stdout, reason = "the fake machine says where it listens on stdout")]

use std::path::PathBuf;

mod machine;

use machine::{FakeMachine, Fixtures, TOKEN};

const USAGE: &str =
    "usage: fake-machine --fixtures <dir> [--bind 127.0.0.1:7420] [--token dev] [--record <calls.jsonl>]";

#[tokio::main]
async fn main() -> Result<(), String> {
    let mut fixtures = None;
    let mut bind = format!("127.0.0.1:{}", nodus_wire::PORT);
    let mut token = TOKEN.to_owned();
    let mut record = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value\n{USAGE}"));
        match arg.as_str() {
            "--fixtures" => fixtures = Some(PathBuf::from(value()?)),
            "--bind" => bind = value()?,
            "--token" => token = value()?,
            "--record" => record = Some(PathBuf::from(value()?)),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let fixtures = fixtures.ok_or_else(|| USAGE.to_owned())?;
    let loaded = Fixtures::load(&fixtures, &token, record.as_deref())
        .map_err(|err| format!("Can't read the fixtures in {}: {err}", fixtures.display()))?;
    let machine = FakeMachine::start(&bind, loaded)
        .await
        .map_err(|err| format!("Can't listen on {bind}: {err}"))?;
    println!(
        "Fake machine listening on {} with token {token}, answering from {}",
        machine.url(),
        fixtures.display()
    );
    std::future::pending::<()>().await;
    Ok(())
}
