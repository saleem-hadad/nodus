//! Claude setting a rail up from one line (spec 23, RAIL-182, RAIL-183):
//! the same quick headless `claude -p` on Sonnet as ticket drafting
//! (TICKET-011: ACT-021…ACT-024's arguments, environment and 2-minute
//! timeout), with a rail's schema and prompts. Its answer is read leniently
//! and clipped to what a rail keeps (RAIL-001, RAIL-172); the arrows stay
//! by name, for the board to find (RAIL-183, RAIL-184).

use std::path::Path;

use nodus_domain::js::{slice_utf16, trim};
use nodus_domain::{BoardRail, DraftedArrow, DraftedRail, RailDraft, RailProcessor, Transfer};
use nodus_platform::env::EnvMap;
use nodus_platform::process::{Signal, SpawnError};
use nodus_platform::runner::{Program, RunRequest, Runner};
use nodus_platform::{ClaudeNotFound, Env};
use serde_json::{Map, Value};

use crate::draft::{DRAFT_TIMEOUT, failure_reason, headless_args, read_output};

/// RAIL-183: the shape of the answer, as `--json-schema` takes it, one
/// rail's written out in both places, each with its checks (28 CHECK-083,
/// `C` of CHECK-080).
pub const RAIL_SCHEMA: &str = r#"{"type":"object","properties":{"rail":{"type":"object","properties":{"name":{"type":"string"},"job":{"type":"string"},"does":{"type":"string"},"processor":{"type":"string","enum":["fresh","session","none"]},"pace":{"type":"integer"},"brain":{"type":"boolean"},"checks":{"type":"object","properties":{"before":{"type":"string"},"checks":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string","enum":["command","agent"]},"name":{"type":"string"},"text":{"type":"string"},"ciOnly":{"type":"boolean"},"careful":{"type":"boolean"}},"required":["kind","name","text","ciOnly","careful"],"additionalProperties":false}},"ci":{"type":"boolean"},"from":{"type":"string"}},"required":["before","checks","ci","from"],"additionalProperties":false}},"required":["name","job","does","processor","pace","brain","checks"],"additionalProperties":false},"more":{"type":"array","items":{"type":"object","properties":{"name":{"type":"string"},"job":{"type":"string"},"does":{"type":"string"},"processor":{"type":"string","enum":["fresh","session","none"]},"pace":{"type":"integer"},"brain":{"type":"boolean"},"checks":{"type":"object","properties":{"before":{"type":"string"},"checks":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string","enum":["command","agent"]},"name":{"type":"string"},"text":{"type":"string"},"ciOnly":{"type":"boolean"},"careful":{"type":"boolean"}},"required":["kind","name","text","ciOnly","careful"],"additionalProperties":false}},"ci":{"type":"boolean"},"from":{"type":"string"}},"required":["before","checks","ci","from"],"additionalProperties":false}},"required":["name","job","does","processor","pace","brain","checks"],"additionalProperties":false}},"arrows":{"type":"array","items":{"type":"object","properties":{"from":{"type":"string"},"to":{"type":"string"},"transfer":{"type":"string","enum":["move","copy"]}},"required":["from","to","transfer"],"additionalProperties":false}}},"required":["rail","more","arrows"],"additionalProperties":false}"#;

/// RAIL-182: what the drafting session is told (`--append-system-prompt`,
/// verbatim).
pub const RAIL_SYSTEM_PROMPT: &str = "You set up rails on Nodus, a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it, and its arrows send finished tickets on to the next rails, so rails make a line such as Build → Review → Release. The user wrote one line about what a rail should do. Set that rail up, and any other rails the line asks for.

For each rail, write:
- name: one or two words, such as Review or Release.
- job: what its session does with each ticket, as instructions to that session, in one to three sentences. Empty when no session works its tickets.
- does: the job in a few words that read after \"A fresh session\", such as \"reviews each PR and approves it\". Empty when the job is.
- processor: fresh (a fresh session for each ticket, in its own worktree, opening a pull request, or landing on main when its rail does; the usual), session (one session takes the tickets in turn, for work that needs to remember the last one) or none (no session: tickets pass straight on, such as a rail where shipped work rests).
- pace: how many tickets run at once, 1 to 8: 1 when they must go one by one, such as merging; 2 or 3 otherwise.
- brain: true when the line asks for planning, or its tickets are big and could change the same code; otherwise false.
- checks: what Nodus runs before a ticket on this rail counts as done. For a rail whose tickets change code (building, fixing): before, one shell line that sets a fresh worktree up on this machine, such as installing packages or starting a database, empty when nothing's needed and never what only CI's machines need, such as installing a toolchain; checks, each a command (a shell line run in the ticket's worktree, such as the project's format, lint, build and test commands as it really runs them, never a watch mode or anything that waits for input) or an agent (a sentence a fresh Claude judges by reading the changes and the pull request, for what no command can check; never whether the work does what the ticket asked, which its session reports itself), with name a short name for a command, such as cargo clippy, ciOnly for a command that only runs in CI, and careful for an agent check that needs a closer look; ci, true when the repository runs CI on pull requests; from, the files you read them from, in a few words. For a rail that reviews, triages, releases or writes notes: before and from empty, no checks, ci false.

Put the rail the user is setting up in rail. Put the other rails the line asks for in more, in the order the work goes through them, and leave more empty when it asks for one. Never put the board's rails in more: name them in arrows. In arrows, join the rails in the order the work goes, each with from and to (rail names) and transfer: move (the ticket goes on) or copy (a copy goes on and the original stays done). Join one of the board's rails only when the line names it.

A rail can land each ticket on main instead of opening a pull request, but only the user turns that on, never a draft: when the line asks for it, set the rail up as usual, with commands that run here among its checks, and never write a job that pushes to main itself.

You can read the repository to see how the project builds, tests, reviews and ships (CLAUDE.md, AGENTS.md, the CI workflows and the package scripts say how it checks its work), but be quick about it.";

/// RAIL-175: the most of the user's line that's sent.
pub const SENTENCE_MAX: usize = 300;

/// RAIL-183: a draft makes at most this many rails besides its own, and
/// keeps at most this many arrows.
pub const MORE_MAX: usize = 5;
pub const ARROWS_MAX: usize = 12;

/// What the prompt says about the board (RAIL-182): the rail's name, the
/// board's other rails as RAIL-180 lists them (a line each), and the names
/// of the rails whose arrows already lead into and out of it.
#[derive(Debug, Clone, Copy)]
pub struct RailAsk<'a> {
    pub name: &'a str,
    pub rails: &'a [String],
    pub from: &'a [String],
    pub to: &'a [String],
}

/// Why a rail's draft failed (RAIL-185).
#[derive(Debug, thiserror::Error)]
pub enum RailDraftError {
    /// An empty line, which the lane's field never sends (RAIL-175).
    #[error("Say what it does")]
    NoSentence,
    /// ACT-020.
    #[error(transparent)]
    NoClaude(#[from] ClaudeNotFound),
    /// ACT-024.
    #[error("Setting it up took too long")]
    TookTooLong,
    /// ACT-025: `spawn <path> ENOENT` and the like.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// ACT-027: Claude's own reason, its last words on stderr, or its exit code.
    #[error("{0}")]
    Failed(String),
    /// RAIL-183: an answer with no rail, or whose rail has no name.
    #[error("Claude’s answer wasn’t a rail")]
    NotARail,
}

impl RailDraftError {
    /// RAIL-185: what the lane says: Claude's failures after `Claude
    /// couldn’t set it up: `, the rest as they are.
    pub fn message(&self) -> String {
        match self {
            Self::NoSentence | Self::TookTooLong | Self::NotARail => self.to_string(),
            Self::NoClaude(_) | Self::Spawn(_) | Self::Failed(_) => format!("Claude couldn’t set it up: {self}"),
        }
    }
}

/// RAIL-182: the drafter's prompt.
pub fn rail_prompt(ask: &RailAsk<'_>, sentence: &str) -> String {
    let mut prompt = format!("Set up the rail “{}”. The user wrote:\n\n{sentence}\n\n", ask.name);
    if ask.rails.is_empty() {
        prompt.push_str("The board has no other rails.");
    } else {
        prompt.push_str("The board’s rails:");
        for line in ask.rails {
            prompt.push('\n');
            prompt.push_str(line);
        }
    }
    if !ask.from.is_empty() {
        prompt.push_str(&format!("\nIts tickets come from: {}.", ask.from.join(", ")));
    }
    if !ask.to.is_empty() {
        prompt.push_str(&format!("\nIts arrows lead to: {}.", ask.to.join(", ")));
    }
    prompt
}

/// RAIL-182: `claude`'s arguments, each its own argv element: an action
/// draft's (ACT-021), with a rail's schema and prompts.
pub fn rail_draft_args(ask: &RailAsk<'_>, sentence: &str) -> Vec<String> {
    headless_args(RAIL_SCHEMA, RAIL_SYSTEM_PROMPT, &rail_prompt(ask, sentence))
}

/// A text of the answer, trimmed.
pub(crate) fn text<'a>(fields: &'a Map<String, Value>, key: &str) -> &'a str {
    fields.get(key).and_then(Value::as_str).map(trim).unwrap_or_default()
}

/// A text's first line with words, trimmed and cut to `max` units.
pub(crate) fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().map(trim).find(|l| !l.is_empty()).unwrap_or_default();
    slice_utf16(line, 0, max)
}

/// RAIL-183: one rail of the answer, clipped to what a rail keeps; none
/// when it isn't an object or has no name.
fn drafted(value: &Value) -> Option<DraftedRail> {
    let fields = value.as_object()?;
    let name = first_line(text(fields, "name"), BoardRail::NAME_MAX);
    if name.is_empty() {
        return None;
    }
    let job = slice_utf16(text(fields, "job"), 0, BoardRail::JOB_MAX);
    let does = if job.is_empty() {
        String::new()
    } else {
        first_line(text(fields, "does"), BoardRail::DOES_MAX)
    };
    let processor = RailProcessor::parse(text(fields, "processor")).unwrap_or(RailProcessor::Fresh);
    let pace = fields
        .get("pace")
        .and_then(Value::as_f64)
        .filter(|p| p.is_finite())
        .map_or(BoardRail::PACE, |p| {
            nodus_domain::js::round(p).clamp(1.0, f64::from(BoardRail::MAX_PACE)) as u32
        });
    // 28 CHECK-081, CHECK-083: none when Claude gave it none.
    let checks = fields
        .get("checks")
        .and_then(Value::as_object)
        .map(crate::checks_draft::checks_of)
        .filter(nodus_domain::RailChecks::any);
    Some(DraftedRail {
        name,
        job,
        does,
        processor,
        pace,
        brain: fields.get("brain") == Some(&Value::Bool(true)),
        checks,
    })
}

/// RAIL-183: an arrow of the answer, its ends trimmed; none when it isn't
/// an object or an end is empty. Which rails they name is the board's to
/// find (RAIL-184).
fn arrow(value: &Value) -> Option<DraftedArrow> {
    let fields = value.as_object()?;
    let (from, to) = (text(fields, "from"), text(fields, "to"));
    if from.is_empty() || to.is_empty() {
        return None;
    }
    let transfer = match text(fields, "transfer") {
        "copy" => Transfer::Copy,
        _ => Transfer::Move,
    };
    Some(DraftedArrow {
        from: slice_utf16(from, 0, BoardRail::NAME_MAX),
        to: slice_utf16(to, 0, BoardRail::NAME_MAX),
        transfer,
    })
}

/// RAIL-183: Claude's answer as a draft: its rail, the first 5 more rails
/// that have a name, and its arrows. None when it has no rail with a name.
pub fn rail_draft_of(answer: &Map<String, Value>) -> Option<RailDraft> {
    let rail = drafted(answer.get("rail")?)?;
    let list = |key: &str| answer.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let more = list("more").iter().filter_map(drafted).take(MORE_MAX).collect();
    // Bounded here; the board keeps the first 12 whose ends name rails.
    let arrows = list("arrows").iter().filter_map(arrow).take(100).collect();
    Some(RailDraft { rail, more, arrows })
}

/// RAIL-182, RAIL-183: what `claude -p --output-format json` printed, and
/// how it ended, as a draft. An answer that isn't a rail says so; no answer
/// says why, as ACT-027 has it.
pub fn read_rail_draft(stdout: &str, stderr: &str, code: Option<i32>) -> Result<RailDraft, RailDraftError> {
    let (object, answer) = read_output(stdout);
    match answer {
        Some(answer) => rail_draft_of(&answer).ok_or(RailDraftError::NotARail),
        None => Err(RailDraftError::Failed(failure_reason(object.as_ref(), stderr, code))),
    }
}

/// `rails:draft-rail`'s run once the login-shell env is ready (RAIL-182):
/// drafts in the project's folder with the user's `claude`, run through
/// `runner` (SRV-005; on a server, the host's, SRV-232).
pub async fn draft_rail(
    runner: &dyn Runner,
    env: &Env,
    repo_path: &Path,
    ask: &RailAsk<'_>,
    sentence: &str,
) -> Result<RailDraft, RailDraftError> {
    draft_rail_with(
        runner,
        runner.claude(env).ok(),
        env.spawn_env(),
        repo_path,
        ask,
        sentence,
    )
    .await
}

/// [`draft_rail`] with the `claude` program and `spawnEnv()` given, for
/// tests and other wiring.
pub async fn draft_rail_with(
    runner: &dyn Runner,
    claude: Option<Program>,
    spawn_env: EnvMap,
    repo_path: &Path,
    ask: &RailAsk<'_>,
    sentence: &str,
) -> Result<RailDraft, RailDraftError> {
    // Before looking for Claude, as ACT-019.
    let sentence = slice_utf16(trim(sentence), 0, SENTENCE_MAX);
    if sentence.is_empty() {
        return Err(RailDraftError::NoSentence);
    }
    let claude = claude.ok_or(ClaudeNotFound)?;
    // ACT-023, ACT-024: stdin closed, SIGKILL at the timeout.
    let request = RunRequest::new(claude)
        .args(rail_draft_args(ask, &sentence))
        .cwd(repo_path)
        .env(spawn_env)
        .timeout(DRAFT_TIMEOUT)
        .kill_signal(Signal::KILL);
    let output = runner.run(request).await?;
    if output.timed_out {
        return Err(RailDraftError::TookTooLong);
    }
    read_rail_draft(&output.stdout_text(), &output.stderr_text(), output.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rail(name: &str, processor: RailProcessor, pace: u32, brain: bool) -> DraftedRail {
        DraftedRail {
            name: name.into(),
            job: String::new(),
            does: String::new(),
            processor,
            pace,
            brain,
            checks: None,
        }
    }

    #[test]
    fn rail_183_asks_for_the_answer_in_the_exact_shape() {
        let reparsed: Value = serde_json::from_str(RAIL_SCHEMA).unwrap();
        assert_eq!(nodus_domain::json::to_string(&reparsed).unwrap(), RAIL_SCHEMA);
        assert_eq!(reparsed["required"], json!(["rail", "more", "arrows"]));
        // One rail's schema, written out in both places, with no $ref, and
        // with its checks (28 CHECK-083: `C`, CHECK-080).
        let checks: Value = serde_json::from_str(crate::CHECKS_SCHEMA).unwrap();
        let one = json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" }, "job": { "type": "string" }, "does": { "type": "string" },
                "processor": { "type": "string", "enum": ["fresh", "session", "none"] },
                "pace": { "type": "integer" }, "brain": { "type": "boolean" }, "checks": checks
            },
            "required": ["name", "job", "does", "processor", "pace", "brain", "checks"],
            "additionalProperties": false
        });
        assert_eq!(reparsed["properties"]["rail"], one);
        assert_eq!(reparsed["properties"]["more"], json!({ "type": "array", "items": one }));
        assert_eq!(
            reparsed["properties"]["arrows"]["items"]["properties"]["transfer"],
            json!({ "type": "string", "enum": ["move", "copy"] })
        );
        assert!(!RAIL_SCHEMA.contains("$ref"));
    }

    #[test]
    fn rail_182_tells_claude_what_a_rail_is() {
        assert!(RAIL_SYSTEM_PROMPT.starts_with(
            "You set up rails on Nodus, a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it, and its arrows send finished tickets on to the next rails, so rails make a line such as Build → Review → Release. The user wrote one line about what a rail should do. Set that rail up, and any other rails the line asks for.\n\nFor each rail, write:\n- name: one or two words, such as Review or Release.\n"
        ));
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "\n- does: the job in a few words that read after \"A fresh session\", such as \"reviews each PR and approves it\". Empty when the job is.\n"
        ));
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "\n\nPut the rail the user is setting up in rail. Put the other rails the line asks for in more,"
        ));
        // 28 CHECK-083: each rail's checks, and where to read them from.
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "\n- checks: what Nodus runs before a ticket on this rail counts as done. For a rail whose tickets change code (building, fixing): before, one shell line that sets a fresh worktree up on this machine,"
        ));
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "; from, the files you read them from, in a few words. For a rail that reviews, triages, releases or writes notes: before and from empty, no checks, ci false.\n\nPut the rail"
        ));
        // 30 LAND-024: landing on main is never the draft's to set.
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "\n- processor: fresh (a fresh session for each ticket, in its own worktree, opening a pull request, or landing on main when its rail does; the usual),"
        ));
        assert!(RAIL_SYSTEM_PROMPT.contains(
            "Join one of the board's rails only when the line names it.\n\nA rail can land each ticket on main instead of opening a pull request, but only the user turns that on, never a draft:"
        ));
        assert!(RAIL_SYSTEM_PROMPT.ends_with(
            "and never write a job that pushes to main itself.\n\nYou can read the repository to see how the project builds, tests, reviews and ships (CLAUDE.md, AGENTS.md, the CI workflows and the package scripts say how it checks its work), but be quick about it."
        ));
        assert_eq!(RAIL_SYSTEM_PROMPT.matches("\n\n").count(), 4);
        assert_eq!(RAIL_SYSTEM_PROMPT.matches("\n- ").count(), 7);
    }

    #[test]
    fn rail_182_asks_about_the_rail_with_the_boards_other_rails() {
        let alone = RailAsk {
            name: "Rail",
            rails: &[],
            from: &[],
            to: &[],
        };
        assert_eq!(
            rail_prompt(&alone, "Review each PR"),
            "Set up the rail “Rail”. The user wrote:\n\nReview each PR\n\nThe board has no other rails."
        );
        let lines = [
            "- Building: a fresh session for each ticket, 2 at a time, simple.".to_owned(),
            "- Release: no session, 1 at a time, simple.".to_owned(),
        ];
        let beside = RailAsk {
            name: "Rail 2",
            rails: &lines,
            from: &["Building".to_owned()],
            to: &["Release".to_owned(), "Fixer".to_owned()],
        };
        assert_eq!(
            rail_prompt(&beside, "Review them"),
            "Set up the rail “Rail 2”. The user wrote:\n\nReview them\n\nThe board’s rails:\n- Building: a fresh session for each ticket, 2 at a time, simple.\n- Release: no session, 1 at a time, simple.\nIts tickets come from: Building.\nIts arrows lead to: Release, Fixer."
        );
    }

    #[test]
    fn rail_182_runs_as_ticket_drafting_does() {
        // TICKET-011, ACT-021: the same arguments, with a rail's schema and prompts.
        let ask = RailAsk {
            name: "Rail",
            rails: &[],
            from: &[],
            to: &[],
        };
        let args = rail_draft_args(&ask, "Review each PR");
        let ticket = crate::ticket_draft_args("Code", "x", None);
        assert_eq!(args[..14], ticket[..14]);
        assert_eq!(args[14], RAIL_SCHEMA);
        assert_eq!(&args[15..18], ["--output-format", "json", "--append-system-prompt"]);
        assert_eq!(args[18], RAIL_SYSTEM_PROMPT);
        assert_eq!(args[19], rail_prompt(&ask, "Review each PR"));
        assert_eq!(args.len(), 20);
    }

    #[test]
    fn rail_183_reads_a_three_rail_answer() {
        let ok = json!({
            "is_error": false,
            "structured_output": {
                "rail": {
                    "name": " Build ", "job": " Build what the ticket says, with tests. ",
                    "does": " builds each ticket \n with tests", "processor": "fresh", "pace": 3, "brain": true,
                    "checks": {
                        "before": "", "ci": true, "from": ".github/workflows/ci.yml",
                        "checks": [
                            { "kind": "command", "name": "cargo fmt", "text": "cargo fmt --all --check", "ciOnly": false, "careful": false },
                            { "kind": "command", "name": "cargo test", "text": "cargo test --workspace", "ciOnly": false, "careful": false }
                        ]
                    }
                },
                "more": [
                    { "name": "Review", "job": "Review the PR and approve it.", "does": "reviews each PR",
                      "processor": "fresh", "pace": 2, "brain": false,
                      "checks": { "before": "", "checks": [], "ci": false, "from": "" } },
                    { "name": "Merge", "job": "Merge the PR.", "does": "merges each PR",
                      "processor": "session", "pace": 1, "brain": false }
                ],
                "arrows": [
                    { "from": "Build", "to": " Review ", "transfer": "move" },
                    { "from": "Review", "to": "Merge", "transfer": "copy" }
                ]
            }
        });
        let draft = read_rail_draft(&format!("\n{ok}\n"), "", Some(0)).unwrap();
        // 28 CHECK-083: its checks, read as CHECK-081 says, with no ids yet.
        let checks = draft.rail.checks.clone().expect("Build's checks");
        let lines: Vec<(&str, Option<&str>)> = checks
            .list
            .iter()
            .map(|c| (c.text.as_str(), c.name.as_deref()))
            .collect();
        assert_eq!(
            lines,
            [
                ("cargo fmt --all --check", Some("cargo fmt")),
                ("cargo test --workspace", Some("cargo test"))
            ]
        );
        assert_eq!(
            (checks.ci, checks.before.as_deref(), checks.from.as_deref()),
            (true, None, Some(".github/workflows/ci.yml"))
        );
        assert_eq!(
            draft.rail,
            DraftedRail {
                name: "Build".into(),
                job: "Build what the ticket says, with tests.".into(),
                does: "builds each ticket".into(),
                processor: RailProcessor::Fresh,
                pace: 3,
                brain: true,
                checks: Some(checks.clone()),
            }
        );
        // A rail that reviews has none; nor does one with no `checks`.
        assert_eq!(
            (draft.more[0].checks.as_ref(), draft.more[1].checks.as_ref()),
            (None, None)
        );
        let more: Vec<(&str, RailProcessor, u32)> = draft
            .more
            .iter()
            .map(|r| (r.name.as_str(), r.processor, r.pace))
            .collect();
        assert_eq!(
            more,
            [
                ("Review", RailProcessor::Fresh, 2),
                ("Merge", RailProcessor::Session, 1)
            ]
        );
        assert_eq!(
            draft.arrows,
            [
                DraftedArrow {
                    from: "Build".into(),
                    to: "Review".into(),
                    transfer: Transfer::Move,
                },
                DraftedArrow {
                    from: "Review".into(),
                    to: "Merge".into(),
                    transfer: Transfer::Copy,
                },
            ]
        );
    }

    #[test]
    fn rail_183_reads_leniently_and_clips_to_what_a_rail_keeps() {
        let answer = |rail: Value, more: Value, arrows: Value| {
            let answer = json!({ "structured_output": { "rail": rail, "more": more, "arrows": arrows } });
            read_rail_draft(&answer.to_string(), "", Some(0))
        };
        // Names to their first line and 60 units, jobs to 2000, `does` to
        // its first line and 120 and empty with no job; an unknown
        // processor is fresh; a pace is rounded into 1…8, and 2 when it
        // isn't a number; only `true` gives a brain.
        let long = json!({
            "name": format!("\n{}\nsecond", "n".repeat(80)), "job": "j".repeat(2500),
            "does": format!("{}\nmore", "d".repeat(200)), "processor": "robot", "pace": 2.6, "brain": "true"
        });
        let draft = answer(long, json!([]), json!([])).unwrap();
        assert_eq!(
            (draft.rail.name.len(), draft.rail.job.len(), draft.rail.does.len()),
            (60, 2000, 120)
        );
        assert_eq!(
            (draft.rail.processor, draft.rail.pace, draft.rail.brain),
            (RailProcessor::Fresh, 3, false)
        );
        let paces = [(json!(0), 1), (json!(12), 8), (json!("3"), 2), (json!(null), 2)];
        for (pace, want) in paces {
            let rail = json!({ "name": "R", "job": "", "does": "x", "pace": pace });
            let draft = answer(rail, json!(null), json!(null)).unwrap();
            assert_eq!(draft.rail.pace, want);
            assert_eq!(draft.rail.does, "", "no job, no does");
        }
        // `more` keeps its first 5 rails with a name.
        let more: Vec<Value> = (0..8)
            .map(|i| match i {
                1 => json!({ "name": "  " }),
                2 => json!("Review"),
                _ => json!({ "name": format!("R{i}") }),
            })
            .collect();
        let draft = answer(json!({ "name": "Build" }), json!(more), json!([])).unwrap();
        let names: Vec<&str> = draft.more.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["R0", "R3", "R4", "R5", "R6"]);
        assert_eq!(draft.more[0], rail("R0", RailProcessor::Fresh, 2, false));
        // Arrows with both ends, `copy` or else `move`.
        let arrows = json!([
            { "from": "A", "to": "B", "transfer": "copies" },
            { "from": " ", "to": "B", "transfer": "copy" },
            { "from": "A" },
            "A to B",
        ]);
        let draft = answer(json!({ "name": "A" }), json!([]), arrows).unwrap();
        assert_eq!(
            draft.arrows,
            [DraftedArrow {
                from: "A".into(),
                to: "B".into(),
                transfer: Transfer::Move,
            }]
        );
    }

    #[test]
    fn rail_185_says_why_there_is_no_draft() {
        let reason = |stdout: &str, stderr: &str, code| read_rail_draft(stdout, stderr, code).unwrap_err();
        // No rail, or one with no name, isn't a draft.
        for answer in [
            json!({ "structured_output": { "more": [{ "name": "Review" }], "arrows": [] } }),
            json!({ "structured_output": { "rail": { "name": " \n " }, "more": [], "arrows": [] } }),
            json!({ "structured_output": { "rail": "Review", "more": [], "arrows": [] } }),
        ] {
            let err = reason(&answer.to_string(), "", Some(0));
            assert!(matches!(err, RailDraftError::NotARail), "{answer}");
            assert_eq!(err.message(), "Claude’s answer wasn’t a rail");
        }
        let error = json!({ "is_error": true, "result": "Credit balance is too low",
            "structured_output": { "rail": { "name": "R" } } });
        assert_eq!(
            reason(&error.to_string(), "", Some(1)).message(),
            "Claude couldn’t set it up: Credit balance is too low"
        );
        assert_eq!(
            reason("not json", "one\ntwo\nthree\nfour\n", Some(1)).message(),
            "Claude couldn’t set it up: two three four"
        );
        assert_eq!(RailDraftError::TookTooLong.message(), "Setting it up took too long");
        assert_eq!(RailDraftError::NoSentence.message(), "Say what it does");
    }
}
