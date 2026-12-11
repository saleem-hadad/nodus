//! Claude drafting a ticket for a rail from the user's sentence (spec 23,
//! TICKET-011): the same quick headless `claude -p` on Sonnet as an
//! action's draft (ACT-019…ACT-024: its arguments, environment and
//! 2-minute timeout), with a ticket's schema and prompts, its answer
//! clipped to what a ticket keeps (TICKET-001).

use std::path::Path;

use nodus_domain::BoardTicket;
use nodus_domain::js::{slice_utf16, trim};
use nodus_platform::env::EnvMap;
use nodus_platform::process::{Signal, SpawnError};
use nodus_platform::runner::{Program, RunRequest, Runner};
use nodus_platform::{ClaudeNotFound, Env};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::draft::{DRAFT_TIMEOUT, failure_reason, headless_args, read_output};

/// TICKET-011: the shape of the answer, as `--json-schema` takes it.
pub const TICKET_SCHEMA: &str = r#"{"type":"object","properties":{"title":{"type":"string"},"brief":{"type":"string"},"doneWhen":{"type":"array","items":{"type":"string"}},"links":{"type":"array","items":{"type":"string"}}},"required":["title","brief","doneWhen","links"],"additionalProperties":false}"#;

/// TICKET-011: what the drafting session is told (`--append-system-prompt`,
/// verbatim).
pub const TICKET_SYSTEM_PROMPT: &str = "You write tickets for a rail on Nodus, a board of Claude Code sessions for one project. A fresh Claude Code session does each ticket in its own worktree and opens a pull request, or lands on main when its rail does. Nobody watches it while it works, so the ticket has to stand on its own.

From the user's sentence, write:
- title: 3 to 8 words that say what gets done.
- brief: what to do and why, the files or areas involved, and what not to touch, in a few short paragraphs. Don't add requirements the user didn't ask for.
- doneWhen: 1 to 5 checks the session can run or see for itself, such as a test that passes or a command's output.
- links: the spec IDs and file paths the brief names, if any.

You can read the repository to find the real files and test commands, but be quick about it.";

/// TICKET-011: what Claude drafted from the user's sentence, for the ticket
/// card to check (TICKET-012).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TicketDraft {
    pub title: String,
    pub brief: String,
    pub done_when: Vec<String>,
    pub links: Vec<String>,
}

/// Why a ticket's draft failed. The text is what follows `Claude couldn’t
/// draft it: ` (TICKET-011).
#[derive(Debug, thiserror::Error)]
pub enum TicketDraftError {
    /// An empty sentence, which the add field never sends (TICKET-010).
    #[error("Say what needs doing")]
    NoSentence,
    /// ACT-020.
    #[error(transparent)]
    NoClaude(#[from] ClaudeNotFound),
    /// ACT-024.
    #[error("Drafting the ticket took too long")]
    TookTooLong,
    /// ACT-025: `spawn <path> ENOENT` and the like.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// ACT-027: Claude's own reason, its last words on stderr, or its exit code.
    #[error("{0}")]
    Failed(String),
}

/// TICKET-011: the drafter's prompt: the rail, the user's sentence, and the
/// rail's job when it has one.
pub fn ticket_prompt(rail: &str, sentence: &str, job: Option<&str>) -> String {
    let mut prompt = format!("Draft a ticket for the rail “{rail}”. The user wrote:\n\n{sentence}");
    if let Some(job) = job.map(trim).filter(|j| !j.is_empty()) {
        prompt.push_str(&format!("\n\nOn this rail, each ticket gets this done: {job}"));
    }
    prompt
}

/// TICKET-011: `claude`'s arguments, each its own argv element: an action
/// draft's (ACT-021), with a ticket's schema and prompts.
pub fn ticket_draft_args(rail: &str, sentence: &str, job: Option<&str>) -> Vec<String> {
    headless_args(TICKET_SCHEMA, TICKET_SYSTEM_PROMPT, &ticket_prompt(rail, sentence, job))
}

/// A text of the answer, trimmed and cut to `max` units.
fn text(draft: &Map<String, Value>, key: &str, max: usize) -> String {
    match draft.get(key) {
        Some(Value::String(s)) => slice_utf16(trim(s), 0, max),
        _ => String::new(),
    }
}

/// A list of the answer: its strings trimmed and cut to `each`, the empty
/// ones and repeats left out, at most `count` (TICKET-001).
fn list(draft: &Map<String, Value>, key: &str, each: usize, count: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in draft.get(key).and_then(Value::as_array).into_iter().flatten() {
        let Some(item) = item.as_str().map(|s| slice_utf16(trim(s), 0, each)) else {
            continue;
        };
        if !item.is_empty() && !out.contains(&item) && out.len() < count {
            out.push(item);
        }
    }
    out
}

/// TICKET-001, TICKET-013: a title: the first line with words, cut to 80.
fn title_of(text: &str) -> String {
    let line = text.lines().map(trim).find(|l| !l.is_empty()).unwrap_or_default();
    slice_utf16(line, 0, BoardTicket::TITLE_MAX)
}

/// TICKET-011: what `claude -p --output-format json` printed, and how it
/// ended, as a draft clipped to TICKET-001's limits. A draft with no brief
/// is none; one with no title takes the brief's first line.
pub fn read_ticket_draft(stdout: &str, stderr: &str, code: Option<i32>) -> Result<TicketDraft, TicketDraftError> {
    let (object, draft) = read_output(stdout);
    if let Some(draft) = draft {
        let brief = text(&draft, "brief", BoardTicket::BRIEF_MAX);
        if !brief.is_empty() {
            let title = match title_of(&text(&draft, "title", BoardTicket::BRIEF_MAX)) {
                title if title.is_empty() => title_of(&brief),
                title => title,
            };
            return Ok(TicketDraft {
                title,
                brief,
                done_when: list(&draft, "doneWhen", BoardTicket::CHECK_MAX, BoardTicket::CHECKS_MAX),
                links: list(&draft, "links", BoardTicket::LINK_MAX, BoardTicket::LINKS_MAX),
            });
        }
    }
    Err(TicketDraftError::Failed(failure_reason(object.as_ref(), stderr, code)))
}

/// `rails:draft-ticket` once the login-shell env is ready (TICKET-011):
/// drafts in the project's folder with the user's `claude`, run through
/// `runner` (SRV-005).
pub async fn draft_ticket(
    runner: &dyn Runner,
    env: &Env,
    repo_path: &Path,
    rail: &str,
    job: Option<&str>,
    sentence: &str,
) -> Result<TicketDraft, TicketDraftError> {
    draft_ticket_with(
        runner,
        runner.claude(env).ok(),
        env.spawn_env(),
        repo_path,
        rail,
        job,
        sentence,
    )
    .await
}

/// [`draft_ticket`] with the `claude` program and `spawnEnv()` given, for
/// tests and other wiring.
pub async fn draft_ticket_with(
    runner: &dyn Runner,
    claude: Option<Program>,
    spawn_env: EnvMap,
    repo_path: &Path,
    rail: &str,
    job: Option<&str>,
    sentence: &str,
) -> Result<TicketDraft, TicketDraftError> {
    // Before looking for Claude, as ACT-019.
    let sentence = slice_utf16(trim(sentence), 0, BoardTicket::BRIEF_MAX);
    if sentence.is_empty() {
        return Err(TicketDraftError::NoSentence);
    }
    let claude = claude.ok_or(ClaudeNotFound)?;
    // ACT-023, ACT-024: stdin closed, SIGKILL at the timeout.
    let request = RunRequest::new(claude)
        .args(ticket_draft_args(rail, &sentence, job))
        .cwd(repo_path)
        .env(spawn_env)
        .timeout(DRAFT_TIMEOUT)
        .kill_signal(Signal::KILL);
    let output = runner.run(request).await?;
    if output.timed_out {
        return Err(TicketDraftError::TookTooLong);
    }
    read_ticket_draft(&output.stdout_text(), &output.stderr_text(), output.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ticket_011_asks_for_the_answer_in_the_exact_shape() {
        let reparsed: Value = serde_json::from_str(TICKET_SCHEMA).unwrap();
        assert_eq!(nodus_domain::json::to_string(&reparsed).unwrap(), TICKET_SCHEMA);
        assert_eq!(reparsed["required"], json!(["title", "brief", "doneWhen", "links"]));
    }

    #[test]
    fn ticket_011_tells_claude_what_a_ticket_is() {
        assert!(TICKET_SYSTEM_PROMPT.starts_with(
            "You write tickets for a rail on Nodus, a board of Claude Code sessions for one project. A fresh Claude Code session does each ticket in its own worktree and opens a pull request, or lands on main when its rail does. Nobody watches it while it works, so the ticket has to stand on its own.\n\nFrom the user's sentence, write:\n- title: 3 to 8 words that say what gets done.\n"
        ));
        assert!(TICKET_SYSTEM_PROMPT.contains(
            "\n- links: the spec IDs and file paths the brief names, if any.\n\nYou can read the repository to find the real files and test commands, but be quick about it."
        ));
        assert_eq!(TICKET_SYSTEM_PROMPT.matches("\n\n").count(), 2);
        assert_eq!(TICKET_SYSTEM_PROMPT.matches("\n- ").count(), 4);
        assert_eq!(
            ticket_prompt("Code", "Add a CSV export to orders", None),
            "Draft a ticket for the rail “Code”. The user wrote:\n\nAdd a CSV export to orders"
        );
        assert_eq!(
            ticket_prompt("Code", "x", Some(" Write it with tests. ")),
            "Draft a ticket for the rail “Code”. The user wrote:\n\nx\n\nOn this rail, each ticket gets this done: Write it with tests."
        );
        assert_eq!(ticket_prompt("Code", "x", Some("  ")), ticket_prompt("Code", "x", None));
    }

    #[test]
    fn ticket_011_runs_as_an_actions_draft_does() {
        // ACT-021: the same arguments, with the ticket's schema and prompts.
        let args = ticket_draft_args("Code", "Add an export", Some("Ship it"));
        let action = crate::draft_args("x", false);
        assert_eq!(args[..14], action[..14]);
        assert_eq!(args[14], TICKET_SCHEMA);
        assert_eq!(&args[15..18], ["--output-format", "json", "--append-system-prompt"]);
        assert_eq!(args[18], TICKET_SYSTEM_PROMPT);
        assert_eq!(args[19], ticket_prompt("Code", "Add an export", Some("Ship it")));
        assert_eq!(args.len(), 20);
    }

    #[test]
    fn ticket_011_reads_claudes_draft_clipped_to_a_tickets_limits() {
        let ok = json!({
            "is_error": false,
            "structured_output": {
                "title": "  Add a CSV export \n to orders ",
                "brief": " Add it to the orders page. ",
                "doneWhen": [" the export test passes ", "", "the export test passes", 5, "cargo clippy is clean"],
                "links": ["RAIL-061", " src/export.rs "]
            }
        });
        assert_eq!(
            read_ticket_draft(&format!("\n{ok}\n"), "", Some(0)).unwrap(),
            TicketDraft {
                title: "Add a CSV export".into(),
                brief: "Add it to the orders page.".into(),
                done_when: vec!["the export test passes".into(), "cargo clippy is clean".into()],
                links: vec!["RAIL-061".into(), "src/export.rs".into()],
            }
        );
        // TICKET-001: titles to 80, briefs to 8000, at most 20 checks and
        // links of up to 300.
        let checks: Vec<String> = (0..30).map(|i| format!("check {i} {}", "c".repeat(400))).collect();
        let long = json!({ "structured_output": {
            "title": "t".repeat(100), "brief": "b".repeat(9000), "doneWhen": checks, "links": checks
        } });
        let draft = read_ticket_draft(&long.to_string(), "", Some(0)).unwrap();
        assert_eq!((draft.title.len(), draft.brief.len()), (80, 8000));
        assert_eq!(draft.done_when.len(), 20);
        assert!(draft.done_when.iter().all(|c| c.len() == 300));
        assert_eq!(draft.links.len(), 20);
        // No title: the brief's first line. No lists: none.
        let bare = json!({ "structured_output": { "title": " ", "brief": "\n Export orders.\nAll of them." } });
        let draft = read_ticket_draft(&bare.to_string(), "", Some(0)).unwrap();
        assert_eq!(
            (draft.title.as_str(), draft.done_when.len(), draft.links.len()),
            ("Export orders.", 0, 0)
        );
    }

    #[test]
    fn ticket_011_says_why_a_draft_failed() {
        let reason =
            |stdout: &str, stderr: &str, code| read_ticket_draft(stdout, stderr, code).unwrap_err().to_string();
        let error =
            json!({ "is_error": true, "result": "Credit balance is too low", "structured_output": { "brief": "b" } });
        assert_eq!(reason(&error.to_string(), "", Some(1)), "Credit balance is too low");
        // A draft with no brief is none.
        let empty = json!({ "structured_output": { "title": "t", "brief": " " } });
        assert_eq!(reason(&empty.to_string(), "", Some(0)), "claude exited with code 0");
        assert_eq!(reason("not json", "one\ntwo\nthree\nfour\n", Some(1)), "two three four");
        assert_eq!(
            TicketDraftError::TookTooLong.to_string(),
            "Drafting the ticket took too long"
        );
    }
}
