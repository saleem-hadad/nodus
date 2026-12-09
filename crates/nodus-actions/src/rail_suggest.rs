//! Claude's guesses at what a rail could do (spec 23, RAIL-179, RAIL-180):
//! a quick headless `claude -p` on Haiku with thinking off, which may read
//! the repository and only read it, as ticket drafting's run does
//! (TICKET-011: ACT-021's arguments, ACT-023's folder and environment),
//! stopped after 45 s. Each guess is a short label for a button and the
//! line it stands for, which goes to `rails:draft-rail` as typed words do.

use std::path::Path;
use std::time::Duration;

use nodus_platform::env::EnvMap;
use nodus_platform::process::{Signal, SpawnError};
use nodus_platform::runner::{Program, RunRequest, Runner};
use nodus_platform::{ClaudeNotFound, Env};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::draft::{failure_reason, headless_args, read_output};
use crate::rail_draft::{SENTENCE_MAX, first_line, text};

/// RAIL-180: the shape of the answer, as `--json-schema` takes it.
pub const GUESS_SCHEMA: &str = r#"{"type":"object","properties":{"guesses":{"type":"array","items":{"type":"object","properties":{"label":{"type":"string"},"sentence":{"type":"string"}},"required":["label","sentence"],"additionalProperties":false}}},"required":["guesses"],"additionalProperties":false}"#;

/// RAIL-180: what the guessing session is told (`--append-system-prompt`,
/// verbatim).
pub const GUESS_SYSTEM_PROMPT: &str = "You guess what a rail on Nodus could do. Nodus is a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it, and its arrows send finished tickets on to the next rails, so rails make a line such as Build → Review → Release.

Give three different guesses, from what the board's rails already do and what the repository shows about how the project is built, tested, reviewed and shipped. Don't guess a rail the board already has. Each has:
- label: 2 to 5 words for a button, such as Review the PRs.
- sentence: the one line the user would write to set the rail up, such as Review each pull request from Building, fix what you find and approve it.

Be quick: read only what you need.";

/// RAIL-180: how long guessing may take before it's stopped.
pub const GUESS_TIMEOUT: Duration = Duration::from_secs(45);

/// RAIL-179: at most this many guesses.
pub const GUESSES_MAX: usize = 3;

/// RAIL-180: the most of a guess's label that's kept.
pub const LABEL_MAX: usize = 40;

/// RAIL-180, BUBBLE-020: `JSON.stringify({ alwaysThinkingEnabled: false })`.
pub(crate) const THINKING_OFF: &str = r#"{"alwaysThinkingEnabled":false}"#;

/// What the prompt says about the board (RAIL-180): the rail's name,
/// whether the guesses are for the rail after it, the board's rails as
/// RAIL-180 lists them (a line each), and, for its own guesses, the names
/// of the rails whose arrows lead into it.
#[derive(Debug, Clone, Copy)]
pub struct GuessAsk<'a> {
    pub name: &'a str,
    pub next: bool,
    pub rails: &'a [String],
    pub from: &'a [String],
}

/// RAIL-179: one guess: a short label for a button, and the line it
/// stands for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailGuess {
    pub label: String,
    pub sentence: String,
}

/// RAIL-179: what `rails:suggest` answers: up to three guesses.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RailGuesses {
    pub guesses: Vec<RailGuess>,
}

/// Why there are no guesses (RAIL-180). The canvas shows none of them
/// (RAIL-179).
#[derive(Debug, thiserror::Error)]
pub enum GuessError {
    /// ACT-020.
    #[error(transparent)]
    NoClaude(#[from] ClaudeNotFound),
    /// ACT-024, at RAIL-180's 45 s.
    #[error("Guessing took too long")]
    TookTooLong,
    /// ACT-025: `spawn <path> ENOENT` and the like.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// ACT-027: Claude's own reason, its last words on stderr, or its exit code.
    #[error("{0}")]
    Failed(String),
    /// An answer with no guess that has both a label and a sentence.
    #[error("Claude had no guesses")]
    NoGuesses,
}

/// RAIL-180: the guesser's prompt.
pub fn guess_prompt(ask: &GuessAsk<'_>) -> String {
    let mut prompt = if ask.next {
        format!(
            "Guess the rail that comes after “{}”: its finished tickets go on to it.\n\n",
            ask.name
        )
    } else {
        format!("Guess what the new rail “{}” could do.\n\n", ask.name)
    };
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
    prompt
}

/// RAIL-180: `claude`'s arguments, each its own argv element: ACT-021's,
/// with Haiku and thinking off (BUBBLE-020) in place of Sonnet at low
/// effort, and the guesses' schema and prompts.
pub fn guess_args(ask: &GuessAsk<'_>) -> Vec<String> {
    let mut args = headless_args(GUESS_SCHEMA, GUESS_SYSTEM_PROMPT, &guess_prompt(ask));
    args.splice(
        1..5,
        ["--model", "haiku", "--settings", THINKING_OFF].map(str::to_owned),
    );
    args
}

/// RAIL-180: the answer's guesses: the first three that have both a label
/// and a sentence after trimming, the label's first line cut to 40 units
/// and the sentence's to 300, less a label the same as an earlier one's
/// (case aside).
pub fn guesses_of(answer: &serde_json::Map<String, Value>) -> Vec<RailGuess> {
    let mut out: Vec<RailGuess> = Vec::new();
    let items = answer.get("guesses").and_then(Value::as_array);
    for fields in items.into_iter().flatten().filter_map(Value::as_object) {
        let label = first_line(text(fields, "label"), LABEL_MAX);
        let sentence = first_line(text(fields, "sentence"), SENTENCE_MAX);
        if label.is_empty() || sentence.is_empty() {
            continue;
        }
        let same = label.to_lowercase();
        if out.iter().any(|g| g.label.to_lowercase() == same) {
            continue;
        }
        out.push(RailGuess { label, sentence });
        if out.len() == GUESSES_MAX {
            break;
        }
    }
    out
}

/// RAIL-180: what `claude -p --output-format json` printed, and how it
/// ended, as guesses. An answer with none says so; no answer says why, as
/// ACT-027 has it.
pub fn read_guesses(stdout: &str, stderr: &str, code: Option<i32>) -> Result<Vec<RailGuess>, GuessError> {
    let (object, answer) = read_output(stdout);
    match answer {
        Some(answer) => match guesses_of(&answer) {
            guesses if guesses.is_empty() => Err(GuessError::NoGuesses),
            guesses => Ok(guesses),
        },
        None => Err(GuessError::Failed(failure_reason(object.as_ref(), stderr, code))),
    }
}

/// `rails:suggest`'s run once the login-shell env is ready (RAIL-180):
/// guesses in the project's folder with the user's `claude`, run through
/// `runner` (SRV-005; on a server, the host's, SRV-232).
pub async fn guess_rails(
    runner: &dyn Runner,
    env: &Env,
    repo_path: &Path,
    ask: &GuessAsk<'_>,
) -> Result<Vec<RailGuess>, GuessError> {
    guess_rails_with(runner, runner.claude(env).ok(), env.spawn_env(), repo_path, ask).await
}

/// [`guess_rails`] with the `claude` program and `spawnEnv()` given, for
/// tests and other wiring.
pub async fn guess_rails_with(
    runner: &dyn Runner,
    claude: Option<Program>,
    spawn_env: EnvMap,
    repo_path: &Path,
    ask: &GuessAsk<'_>,
) -> Result<Vec<RailGuess>, GuessError> {
    let claude = claude.ok_or(ClaudeNotFound)?;
    // ACT-023, ACT-024: stdin closed, SIGKILL at the timeout.
    let request = RunRequest::new(claude)
        .args(guess_args(ask))
        .cwd(repo_path)
        .env(spawn_env)
        .timeout(GUESS_TIMEOUT)
        .kill_signal(Signal::KILL);
    let output = runner.run(request).await?;
    if output.timed_out {
        return Err(GuessError::TookTooLong);
    }
    read_guesses(&output.stdout_text(), &output.stderr_text(), output.code())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn guess(label: &str, sentence: &str) -> RailGuess {
        RailGuess {
            label: label.into(),
            sentence: sentence.into(),
        }
    }

    #[test]
    fn rail_180_asks_for_the_answer_in_the_exact_shape() {
        let reparsed: Value = serde_json::from_str(GUESS_SCHEMA).unwrap();
        assert_eq!(nodus_domain::json::to_string(&reparsed).unwrap(), GUESS_SCHEMA);
        assert_eq!(
            reparsed,
            json!({
                "type": "object",
                "properties": { "guesses": { "type": "array", "items": {
                    "type": "object",
                    "properties": { "label": { "type": "string" }, "sentence": { "type": "string" } },
                    "required": ["label", "sentence"],
                    "additionalProperties": false
                } } },
                "required": ["guesses"],
                "additionalProperties": false
            })
        );
    }

    #[test]
    fn rail_180_tells_claude_what_a_rail_is() {
        assert_eq!(
            GUESS_SYSTEM_PROMPT,
            [
                "You guess what a rail on Nodus could do. Nodus is a board of Claude Code sessions for one project. A rail is a work queue: a Claude Code session does each ticket on it, and its arrows send finished tickets on to the next rails, so rails make a line such as Build → Review → Release.",
                "",
                "Give three different guesses, from what the board's rails already do and what the repository shows about how the project is built, tested, reviewed and shipped. Don't guess a rail the board already has. Each has:",
                "- label: 2 to 5 words for a button, such as Review the PRs.",
                "- sentence: the one line the user would write to set the rail up, such as Review each pull request from Building, fix what you find and approve it.",
                "",
                "Be quick: read only what you need.",
            ]
            .join("\n")
        );
    }

    #[test]
    fn rail_180_asks_about_the_rail_with_the_boards_rails() {
        let alone = GuessAsk {
            name: "Rail",
            next: false,
            rails: &[],
            from: &[],
        };
        assert_eq!(
            guess_prompt(&alone),
            "Guess what the new rail “Rail” could do.\n\nThe board has no other rails."
        );
        let lines = [
            "- Building: a fresh session for each ticket, 2 at a time, simple. Arrows to: Rail 2.".to_owned(),
            "- Release: no session, 1 at a time, simple.".to_owned(),
        ];
        let own = GuessAsk {
            name: "Rail 2",
            next: false,
            rails: &lines,
            from: &["Building".to_owned()],
        };
        assert_eq!(
            guess_prompt(&own),
            "Guess what the new rail “Rail 2” could do.\n\nThe board’s rails:\n- Building: a fresh session for each ticket, 2 at a time, simple. Arrows to: Rail 2.\n- Release: no session, 1 at a time, simple.\nIts tickets come from: Building."
        );
    }

    #[test]
    fn rail_180_asks_for_the_rail_that_comes_next() {
        let lines =
            ["- Building: a fresh session for each ticket, 3 at a time, with a brain. Job: Build it.".to_owned()];
        let next = GuessAsk {
            name: "Building",
            next: true,
            rails: &lines,
            from: &[],
        };
        assert_eq!(
            guess_prompt(&next),
            "Guess the rail that comes after “Building”: its finished tickets go on to it.\n\nThe board’s rails:\n- Building: a fresh session for each ticket, 3 at a time, with a brain. Job: Build it."
        );
    }

    #[test]
    fn rail_180_runs_on_haiku_with_thinking_off_as_ticket_drafting_runs() {
        let ask = GuessAsk {
            name: "Rail",
            next: false,
            rails: &[],
            from: &[],
        };
        let args = guess_args(&ask);
        let ticket = crate::ticket_draft_args("Code", "x", None);
        // ACT-021's arguments, with Haiku and thinking off in place of
        // `--model sonnet --effort low`.
        assert_eq!(&ticket[1..5], ["--model", "sonnet", "--effort", "low"]);
        assert_eq!(args[0], "-p");
        assert_eq!(
            &args[1..5],
            ["--model", "haiku", "--settings", r#"{"alwaysThinkingEnabled":false}"#]
        );
        assert_eq!(args[5..14], ticket[5..14]);
        assert_eq!(&args[5..7], ["--tools", "Read,Glob,Grep"]);
        assert_eq!(args[14], GUESS_SCHEMA);
        assert_eq!(&args[15..18], ["--output-format", "json", "--append-system-prompt"]);
        assert_eq!(args[18], GUESS_SYSTEM_PROMPT);
        assert_eq!(args[19], guess_prompt(&ask));
        assert_eq!(args.len(), 20);
    }

    #[test]
    fn rail_180_reads_three_guesses() {
        let ok = json!({
            "is_error": false,
            "structured_output": { "guesses": [
                { "label": " Review the PRs ", "sentence": " Review each pull request, fix what you find and approve it. " },
                { "label": "Release", "sentence": "Tag a release once a week." },
                { "label": "Fix CI", "sentence": "Fix what breaks the build." }
            ] }
        });
        assert_eq!(
            read_guesses(&format!("\n{ok}\n"), "", Some(0)).unwrap(),
            [
                guess(
                    "Review the PRs",
                    "Review each pull request, fix what you find and approve it."
                ),
                guess("Release", "Tag a release once a week."),
                guess("Fix CI", "Fix what breaks the build."),
            ]
        );
    }

    #[test]
    fn rail_180_reads_leniently_and_clips() {
        let answer = |guesses: Value| {
            let answer = json!({ "structured_output": { "guesses": guesses } });
            read_guesses(&answer.to_string(), "", Some(0))
        };
        // Both a label and a sentence after trimming, each its first line,
        // the label cut to 40 and the sentence to 300; a label the same as
        // an earlier one's (case aside) is left out; at most three.
        let long = format!("{}\nmore", "s".repeat(400));
        let guesses = answer(json!([
            { "label": "  ", "sentence": "No label." },
            { "label": "No sentence", "sentence": "\n " },
            "Review the PRs",
            { "label": "Review", "sentence": 5 },
            { "label": format!("\n {} \nsecond", "l".repeat(60)), "sentence": long },
            { "label": "Review the PRs", "sentence": "Review each PR." },
            { "label": "review THE prs", "sentence": "Review them again." },
            { "label": "Merge", "sentence": "Merge it.\nThen tag it." },
            { "label": "Release", "sentence": "Release it." },
        ]))
        .unwrap();
        assert_eq!(
            guesses,
            [
                guess(&"l".repeat(40), &"s".repeat(300)),
                guess("Review the PRs", "Review each PR."),
                guess("Merge", "Merge it."),
            ]
        );
        // Cut in UTF-16 units, as the rest of a rail is.
        let wide = "✦".repeat(50);
        let guesses = answer(json!([{ "label": wide, "sentence": "x" }])).unwrap();
        assert_eq!(guesses[0].label, nodus_domain::js::slice_utf16(&wide, 0, 40));
    }

    #[test]
    fn rail_180_says_why_there_are_no_guesses() {
        let reason = |stdout: &str, stderr: &str, code| read_guesses(stdout, stderr, code).unwrap_err().to_string();
        for none in [
            json!({ "structured_output": { "guesses": [] } }),
            json!({ "structured_output": { "guesses": [{ "label": "Review", "sentence": " " }] } }),
            json!({ "structured_output": {} }),
        ] {
            assert_eq!(
                reason(&none.to_string(), "", Some(0)),
                "Claude had no guesses",
                "{none}"
            );
        }
        let error = json!({ "is_error": true, "result": "Credit balance is too low",
            "structured_output": { "guesses": [{ "label": "A", "sentence": "B" }] } });
        assert_eq!(reason(&error.to_string(), "", Some(1)), "Credit balance is too low");
        assert_eq!(reason("not json", "one\ntwo\nthree\nfour\n", Some(1)), "two three four");
        assert_eq!(reason("", "", Some(0)), "claude exited with code 0");
        assert_eq!(GuessError::TookTooLong.to_string(), "Guessing took too long");
    }
}
