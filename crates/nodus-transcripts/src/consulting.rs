//! The consultations a session has going on now (CONS-060), for the board's
//! consultant cards and the lines to them. Each session's transcript is read
//! as its chat reads it ([`ChatLog`], CONS-030…CONS-036), from where the last
//! read left off, so the board counts what the chat's blocks show.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use nodus_domain::{ChatEntry, ConsultState};

use crate::chat::ChatLog;

/// The sessions' chats as last read, by transcript.
#[derive(Default)]
pub struct Consulting {
    logs: Mutex<HashMap<PathBuf, ChatLog>>,
}

impl Consulting {
    /// The consultants the session with this transcript is consulting now:
    /// those its chat has a block for whose copy is at work on its last
    /// round (CONS-036), each once, in the order it first asked them. Only
    /// asked of a session whose process is running: a copy never works on
    /// without it.
    pub fn now(&self, transcript: &Path) -> Vec<String> {
        let mut logs = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        let log = logs
            .entry(transcript.to_owned())
            .or_insert_with(|| ChatLog::new(transcript.to_owned()));
        log.refresh();
        consulting(log.entries())
    }

    /// Lets go of a session's chat, once it stops.
    pub fn forget(&self, transcript: &Path) {
        self.logs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(transcript);
    }
}

/// The consultants a chat's blocks are consulting now, each once (CONS-060).
pub fn consulting(entries: &[ChatEntry]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in entries {
        if let ChatEntry::Consult { consult, .. } = entry
            && consult.state() == ConsultState::Working
            && !out.contains(&consult.consultant)
        {
            out.push(consult.consultant.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;

    fn line(value: &serde_json::Value) -> String {
        format!("{value}\n")
    }

    fn call(id: &str, agent: &str, prompt: &str) -> String {
        line(&serde_json::json!({
            "type": "assistant", "uuid": format!("u-{id}"), "timestamp": "2026-12-02T10:00:00Z",
            "message": { "id": format!("m-{id}"), "role": "assistant", "stop_reason": "tool_use", "content": [
                { "type": "tool_use", "id": id, "name": "Agent",
                  "input": { "subagent_type": agent, "description": "Ask", "prompt": prompt } }
            ] }
        }))
    }

    fn launched(id: &str, agent_id: &str) -> String {
        line(&serde_json::json!({
            "type": "user", "uuid": format!("r-{id}"), "timestamp": "2026-12-02T10:00:01Z",
            "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": id,
                  "content": [{ "type": "text", "text": format!("Async agent launched successfully.\nagentId: {agent_id}") }] }
            ] },
            "toolUseResult": { "isAsync": true, "status": "async_launched", "agentId": agent_id }
        }))
    }

    fn append(path: &Path, text: &str) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    #[test]
    fn cons_060_counts_a_consultation_while_its_copy_works() {
        let dir = tempfile::tempdir().unwrap();
        let transcript = dir.path().join("s1.jsonl");
        let copy = dir.path().join("s1/subagents/agent-a1.jsonl");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        let consulting = Consulting::default();
        assert!(consulting.now(&transcript).is_empty(), "no transcript yet");

        append(&transcript, &call("c1", "nodus:consult-ux", "Button or text?"));
        append(&transcript, &call("c2", "general-purpose", "Look around"));
        append(&transcript, &call("c3", "nodus:consult-api-design", "REST or RPC?"));
        assert_eq!(consulting.now(&transcript), ["ux", "api-design"]);

        append(&transcript, &launched("c1", "a1"));
        append(
            &copy,
            &line(&serde_json::json!({ "type": "user", "message": { "role": "user", "content": "Button or text?" } })),
        );
        assert_eq!(consulting.now(&transcript), ["ux", "api-design"], "the copy is at work");

        append(
            &copy,
            &line(&serde_json::json!({ "type": "assistant", "message": {
                "id": "x1", "role": "assistant", "stop_reason": "end_turn",
                "content": [{ "type": "text", "text": "A button (brain.md).\n\n<consultation>\nsettled: yes\n</consultation>" }]
            } })),
        );
        assert_eq!(consulting.now(&transcript), ["api-design"], "answered");

        // A failed call isn't consulting.
        append(
            &transcript,
            &line(&serde_json::json!({
                "type": "user", "uuid": "r-c3", "message": { "role": "user", "content": [
                    { "type": "tool_result", "tool_use_id": "c3", "is_error": true,
                      "content": "Agent type 'nodus:consult-api-design' not found." }
                ] }
            })),
        );
        assert!(consulting.now(&transcript).is_empty());

        consulting.forget(&transcript);
        assert!(consulting.logs.lock().unwrap().is_empty());
    }
}
