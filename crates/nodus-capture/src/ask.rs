//! What an ask from the board's selection bar becomes (spec 26 ASK-040…
//! ASK-042, ASK-080): an answer in a bubble beside what's picked, a change
//! to the board, or a session card, and the model the ask needs. The same
//! quick headless call as the board bubble's route (`crate::bubble`: Haiku,
//! no thinking, tools or MCP servers, outside any repository), asked once
//! the ask is sent; with no answer, the board makes it a session, as the
//! bubble's is.

use std::time::Duration;

use nodus_domain::js;
use nodus_domain::{AskKind, AskPick, SessionModel};
use nodus_platform::ClaudeNotFound;
use serde_json::Value;

use crate::bubble::quick_claude;
use crate::guess::{ClaudeEnv, MAX_REASON_CHARS, MAX_TEXT_CHARS, SETTINGS, TIMEOUT, flat};

/// The system prompt, verbatim.
pub const SYSTEM_PROMPT: &str = "You route what the user asked about things they picked on their Nodus board, a canvas of Claude Code sessions for one project, with sticky notes, views, docs, tickets, shapes and pictures. They picked some things and typed an ask in a bar over them. Decide what the ask becomes:
- answer: a short answer in a bubble beside what they picked, from Claude, who reads what was picked and can look round the board and the repository but changes nothing. For questions about what's picked: what it says or means, what the things have in common, a summary or a comparison, which to do first, how far along something is, an explanation.
- change: Claude changes the board itself, at once, with its board tools: moves things, lines them up, resizes, recolours, restyles, links, groups or frames them, rewrites notes, adds notes, or takes things off the board. For asks to rearrange, sort, tidy, recolour, label, link, group, frame or clear what's on the board (\"put these in a row\", \"make the done ones green\", \"link each note to its card\"), not for work in the code.
- session: a new Claude Code session in the project's repository that does the work. For anything to build, fix, change in the code, write, review or look into in depth, and for asks to act on what's picked in the code (\"fix the first one\", \"do these\").
When torn between answer and the others, take the other; between change and session, take session.

Pick the model the ask needs:
- haiku: a quick answer from what's picked, one simple change to the board (a colour, a move), or small, clear work: a typo, a rename, a one-line change.
- sonnet: an answer that needs reading code or looking round the board, a change to the board that needs reading what's picked first or takes several steps, or everyday coding work: a bug fix, a small feature, tests, a change across a few files, a review.
- opus: hard or open-ended questions and work: designing or planning something, a change across much of the codebase, a subtle bug, performance or security work, anything that needs careful reasoning.
When torn between two, take the larger.

Answer with kind, model and reason: one short sentence for the user, under 80 characters, saying why. For example: \"A question about the notes, a quick answer.\", \"It rearranges the notes, so it's a change.\" or \"It asks for a fix, so it's a session.\"";

/// `JSON.stringify(SCHEMA)`: what Claude answers in.
pub const SCHEMA: &str = r#"{"type":"object","properties":{"kind":{"type":"string","enum":["answer","change","session"]},"model":{"type":"string","enum":["haiku","sonnet","opus"]},"reason":{"type":"string"}},"required":["kind","model","reason"],"additionalProperties":false}"#;

/// The question (ASK-041): the project, what's picked in a few words (`3
/// notes, 1 session`), and what was typed.
pub fn build_prompt(text: &str, project: &str, picked: &str) -> String {
    let text = js::slice_utf16(js::trim(text), 0, MAX_TEXT_CHARS);
    let picked = match flat(picked, 200) {
        p if p.is_empty() => "nothing that goes to Claude".to_owned(),
        p => p,
    };
    format!(
        "Project: {}\nPicked: {picked}\n\nThe ask:\n\"\"\"\n{text}\n\"\"\"",
        flat(project, 120)
    )
}

/// The arguments after `claude` (ASK-041).
pub fn ask_args(text: &str, project: &str, picked: &str) -> Vec<String> {
    [
        "-p",
        "--model",
        "haiku",
        "--settings",
        SETTINGS,
        "--tools",
        "",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--json-schema",
        SCHEMA,
        "--output-format",
        "json",
        "--system-prompt",
        SYSTEM_PROMPT,
    ]
    .into_iter()
    .map(str::to_owned)
    .chain([build_prompt(text, project, picked)])
    .collect()
}

/// Claude's answer (ASK-042, ASK-080): a kind it didn't name is a session,
/// and a model it didn't name is Sonnet, as the bubble reads its own
/// (BUBBLE-022).
pub fn read_answer(raw: &Value) -> Option<AskPick> {
    let fields = raw.as_object()?;
    let field = |name: &str| fields.get(name).and_then(Value::as_str);
    let model = field("model")
        .and_then(SessionModel::parse)
        .unwrap_or(SessionModel::Sonnet);
    let kind = match field("kind") {
        Some("answer") => AskKind::Answer,
        Some("change") => AskKind::Change,
        _ => AskKind::Session,
    };
    let reason = field("reason").map(|r| flat(r, MAX_REASON_CHARS)).unwrap_or_default();
    Some(AskPick { kind, model, reason })
}

/// What `claude -p` printed, read as the pick: JSON, not an error, with the
/// schema's answer in `structured_output`.
pub fn read_reply(stdout: &str) -> Option<AskPick> {
    let parsed: Value = nodus_domain::json::from_str(js::trim(stdout)).ok()?;
    if parsed.get("is_error").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    read_answer(parsed.get("structured_output")?)
}

/// Asks Claude what the ask becomes (ASK-041): `None` when it can't say, or
/// hasn't by [`TIMEOUT`] (it's stopped then). Fails only when Claude Code
/// isn't installed.
pub async fn pick(
    env: &dyn ClaudeEnv,
    text: &str,
    project: &str,
    picked: &str,
) -> Result<Option<AskPick>, ClaudeNotFound> {
    pick_within(env, text, project, picked, TIMEOUT).await
}

/// [`pick`], giving up after `timeout` (tests).
pub async fn pick_within(
    env: &dyn ClaudeEnv,
    text: &str,
    project: &str,
    picked: &str,
    timeout: Duration,
) -> Result<Option<AskPick>, ClaudeNotFound> {
    if js::trim(text).is_empty() {
        return Ok(None);
    }
    let printed = quick_claude(env, ask_args(text, project, picked), timeout, "ask").await?;
    Ok(printed.as_deref().and_then(read_reply))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn reply(answer: &Value) -> String {
        json!({ "type": "result", "is_error": false, "structured_output": answer }).to_string()
    }

    #[test]
    fn ask_042_reads_an_answer_on_its_model() {
        let pick = read_reply(&reply(
            &json!({ "kind": "answer", "model": "haiku", "reason": "A question about the notes." }),
        ));
        assert_eq!(
            pick,
            Some(AskPick {
                kind: AskKind::Answer,
                model: SessionModel::Haiku,
                reason: "A question about the notes.".into(),
            })
        );
    }

    #[test]
    fn ask_042_reads_a_session() {
        let pick = read_reply(&reply(
            &json!({ "kind": "session", "model": "opus", "reason": "A fix." }),
        ));
        assert_eq!(
            pick.map(|p| (p.kind, p.model)),
            Some((AskKind::Session, SessionModel::Opus))
        );
    }

    #[test]
    fn ask_080_reads_a_change() {
        let pick = read_reply(&reply(
            &json!({ "kind": "change", "model": "sonnet", "reason": "It rearranges the notes, so it's a change." }),
        ));
        assert_eq!(
            pick,
            Some(AskPick {
                kind: AskKind::Change,
                model: SessionModel::Sonnet,
                reason: "It rearranges the notes, so it's a change.".into(),
            })
        );
    }

    #[test]
    fn ask_042_a_kind_or_model_it_did_not_name_is_a_session_on_sonnet() {
        let pick = read_reply(&reply(&json!({ "kind": "rewrite", "model": "mythos" })));
        assert_eq!(
            pick,
            Some(AskPick {
                kind: AskKind::Session,
                model: SessionModel::Sonnet,
                reason: String::new(),
            })
        );
    }

    #[test]
    fn ask_042_no_pick_from_an_error_or_garbage() {
        let error = json!({ "is_error": true, "structured_output": { "kind": "answer" } }).to_string();
        assert_eq!(read_reply(&error), None);
        assert_eq!(read_reply("not json"), None);
        assert_eq!(read_reply(""), None);
        assert_eq!(read_reply(&json!({ "result": "hi" }).to_string()), None);
    }

    #[test]
    fn ask_041_asks_haiku_with_the_project_what_is_picked_and_the_text_last() {
        let args = ask_args("  what do these have in common? ", "storefront", "3 notes");
        let at = args.iter().position(|a| a == "--model").unwrap();
        assert_eq!(args[at + 1], "haiku");
        let at = args.iter().position(|a| a == "--json-schema").unwrap();
        assert!(args[at + 1].contains(r#""enum":["answer","change","session"]"#));
        let at = args.iter().position(|a| a == "--system-prompt").unwrap();
        assert!(args[at + 1].contains("- change: Claude changes the board itself"));
        let prompt = args.last().unwrap();
        assert!(prompt.starts_with("Project: storefront\nPicked: 3 notes\n"), "{prompt}");
        assert!(prompt.ends_with("\"\"\"\nwhat do these have in common?\n\"\"\""));
        let bare = build_prompt("hi", "p", "  ");
        assert!(bare.contains("Picked: nothing that goes to Claude\n"), "{bare}");
    }

    /// A stand-in `claude`: a shell script.
    #[cfg(unix)]
    struct StandIn(std::path::PathBuf);

    #[cfg(unix)]
    impl ClaudeEnv for StandIn {
        fn claude(&self) -> Result<nodus_platform::runner::Program, ClaudeNotFound> {
            Ok(self.0.clone().into())
        }

        fn runner(&self) -> std::sync::Arc<dyn nodus_platform::runner::Runner> {
            std::sync::Arc::new(nodus_platform::runner::LocalRunner)
        }

        fn spawn_env(&self) -> nodus_platform::env::EnvMap {
            nodus_platform::env::EnvMap::from([("PATH".into(), "/usr/bin:/bin".into())])
        }
    }

    #[cfg(unix)]
    fn stand_in(dir: &std::path::Path, body: &str) -> StandIn {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("claude");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        StandIn(script)
    }

    /// ASK-041: Claude's pick, as `claude -p` prints it.
    #[cfg(unix)]
    #[tokio::test]
    async fn ask_041_picks_from_what_claude_printed() {
        let dir = tempfile::tempdir().unwrap();
        let env = stand_in(
            dir.path(),
            r#"echo '{"is_error":false,"structured_output":{"kind":"answer","model":"haiku","reason":"A question."}}'"#,
        );
        let pick = pick_within(
            &env,
            "what do these have in common?",
            "p",
            "3 notes",
            Duration::from_secs(10),
        )
        .await;
        assert_eq!(pick.ok().flatten().map(|p| p.kind), Some(AskKind::Answer));
        // Nothing typed: nothing asked.
        assert_eq!(
            pick_within(&env, "  ", "p", "", Duration::from_secs(10)).await,
            Ok(None)
        );
    }

    /// ASK-042: a Claude Code that fails, or never answers, gives no pick,
    /// and the ask falls back.
    #[cfg(unix)]
    #[tokio::test]
    async fn ask_042_no_pick_when_claude_fails_or_is_too_slow() {
        let dir = tempfile::tempdir().unwrap();
        let env = stand_in(dir.path(), "echo 'Not logged in' >&2; exit 1");
        assert_eq!(
            pick_within(&env, "why?", "p", "1 note", Duration::from_secs(10)).await,
            Ok(None)
        );
        let slow = tempfile::tempdir().unwrap();
        let env = stand_in(slow.path(), "sleep 5");
        let pick = pick_within(&env, "why?", "p", "1 note", Duration::from_millis(50)).await;
        assert_eq!(pick, Ok(None));
    }
}
