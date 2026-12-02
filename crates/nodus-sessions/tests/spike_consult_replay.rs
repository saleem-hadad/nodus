//! T-82 spike, thrown away with it: replays a hook log the spike's hooklog.sh
//! wrote (`<ms> <event> <payload>` a line) through the real StatusMachine, with
//! the real `has_pending_work` against the user's own transcripts, and prints
//! each status the card would have taken. A rail judges its ticket when that
//! status turns `done` (core `rail_status` → RAIL-064).
//!
//!     SPIKE_HOOKS=<log> cargo test -p nodus-sessions --test spike_consult_replay -- --nocapture

// Printing what the card did is all it's for.
#![allow(clippy::print_stdout)]

mod common;

use std::sync::Arc;

use nodus_domain::SessionStatus;
use nodus_sessions::agents::Agents;
use nodus_sessions::hooks::{StatusMachine, TokioClock};
use serde_json::Value;

#[tokio::test(start_paused = true)]
async fn replay_a_spike_hook_log() {
    let Ok(path) = std::env::var("SPIKE_HOOKS") else {
        return;
    };
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines = text.lines().filter_map(|line| {
        let mut parts = line.splitn(3, ' ');
        let ms: f64 = parts.next()?.parse().ok()?;
        let event = parts.next()?.to_owned();
        let payload: Value = serde_json::from_str(parts.next()?).ok()?;
        Some((ms, event, payload))
    });
    let first = lines.next().unwrap();
    let session = first.2["session_id"].as_str().unwrap().to_owned();
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let clock = Arc::new(TokioClock::starting_at(first.0));
    let agents = Agents::new(&home, clock.clone());
    let log = Arc::new(common::Log::default());
    let machine = StatusMachine::new(log.clone(), clock, {
        let agents = agents.clone();
        move |file: &str| {
            let pending = agents.has_pending_work(file);
            println!(
                "    has_pending_work({}) = {pending}",
                file.rsplit('/').next().unwrap_or(file)
            );
            pending
        }
    });
    machine.process_started(&session, SessionStatus::Done);
    let start = first.0;
    for (ms, event, payload) in std::iter::once(first).chain(lines) {
        machine.receive_hook(&event, &session, &payload, Some(ms));
        let tool = payload["tool_name"].as_str().unwrap_or("");
        let agent = payload["agent_id"]
            .as_str()
            .map(|a| format!(" agent {}", &a[..8.min(a.len())]))
            .unwrap_or_default();
        let emitted = log.take();
        let statuses: Vec<String> = emitted
            .iter()
            .map(|e| match e[0].as_str().unwrap() {
                "status" => format!("CARD → {}", e[2].as_str().unwrap()),
                "agent" => format!("agent {} → {}", &e[2].as_str().unwrap()[..8], e[3].as_str().unwrap()),
                _ => String::new(),
            })
            .filter(|s| !s.is_empty())
            .collect();
        println!(
            "{:>8.1}s {event} {tool}{agent}{}",
            (ms - start) / 1000.0,
            if statuses.is_empty() {
                String::new()
            } else {
                format!("   [{}]", statuses.join(", "))
            }
        );
    }
    println!("final: {:?}", machine.status(&session));
}
