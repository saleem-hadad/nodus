//! An agent check's run (spec 28, part C, CHECK-062…CHECK-066): a quick
//! headless `claude -p` in the ticket's worktree that may only read (its
//! files, its changes through `git diff`, `git log` and `git show`, and its
//! pull request through `gh pr view` and `gh pr diff`), on Haiku with
//! thinking off, or Sonnet for a check marked careful. It runs as a rail's
//! guesses do (RAIL-180: ACT-021's arguments, ACT-023's environment), with
//! its own tools, schema and prompts and a draft's 2-minute timeout
//! (ACT-024), and answers `{ passed, reason }`. The core gathers the pull
//! request and runs the checks (`nodus-core` `rails/agents.rs`).

use std::path::Path;
use std::time::Duration;

use nodus_domain::js::{slice_utf16, trim};
use nodus_platform::env::EnvMap;
use nodus_platform::process::{Signal, SpawnError};
use nodus_platform::runner::{Program, RunRequest, Runner};
use nodus_platform::{ClaudeNotFound, Env};
use serde_json::{Map, Value};

use crate::draft::{DRAFT_TIMEOUT, failure_reason, headless_args, read_output};
use crate::rail_draft::first_line;
use crate::rail_suggest::THINKING_OFF;

/// CHECK-065: the shape of the answer, as `--json-schema` takes it.
pub const AGENT_SCHEMA: &str = r#"{"type":"object","properties":{"passed":{"type":"boolean"},"reason":{"type":"string"}},"required":["passed","reason"],"additionalProperties":false}"#;

/// CHECK-063: what the judging session is told (`--append-system-prompt`,
/// verbatim).
pub const AGENT_SYSTEM_PROMPT: &str = "You judge one check on a piece of work for Nodus, a board of Claude Code sessions. A Claude Code session did a ticket in this worktree and opened a pull request. Judge the check you're given, and only that, from what you can read: the changes against the ticket's base (git diff), the files, and the pull request (gh pr view, gh pr diff) with its pictures. Don't change anything.

Answer passed true only when the work clearly meets the check; when you can't tell, it doesn't. Give the reason in one sentence that the session that did the work can act on.

Be quick: start from the changes, and read only what the check needs.";

/// 30 LAND-013: [`AGENT_SYSTEM_PROMPT`] on a rail that lands on main, whose
/// tickets have no pull request: the diff against the default branch and
/// the session's report stand in for it.
pub const AGENT_LANDING_SYSTEM_PROMPT: &str = "You judge one check on a piece of work for Nodus, a board of Claude Code sessions. A Claude Code session did a ticket in this worktree, and Nodus lands its commits on the default branch once its checks pass. Judge the check you're given, and only that, from what you can read: the changes against the default branch (git diff), the files, and the session's report. Don't change anything.

Answer passed true only when the work clearly meets the check; when you can't tell, it doesn't. Give the reason in one sentence that the session that did the work can act on.

Be quick: start from the changes, and read only what the check needs.";

/// CHECK-062: the tools it has, and those it may use without asking:
/// reading, and only git's and gh's commands that read.
pub const AGENT_TOOLS: &str = "Read,Glob,Grep,Bash";
pub const AGENT_ALLOWED_TOOLS: &str =
    "Read,Glob,Grep,Bash(git diff:*),Bash(git log:*),Bash(git show:*),Bash(gh pr view:*),Bash(gh pr diff:*)";

/// CHECK-062: how long a check may take before it's stopped (ACT-024's).
pub const AGENT_TIMEOUT: Duration = DRAFT_TIMEOUT;

/// CHECK-065: the most of a reason that's kept.
pub const REASON_MAX: usize = 300;
/// CHECK-064: the most of the ticket's brief, and of its pull request's
/// words, that's sent.
pub const BRIEF_MAX: usize = 4000;
pub const PR_WORDS_MAX: usize = 8000;

/// CHECK-064: where the ticket's changes start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changes<'a> {
    /// Its worktree's base, as git knows it: `origin/main`, or `main`.
    Base(&'a str),
    /// Outside a worktree: the commit its first try on the rail started
    /// from.
    Since(&'a str),
    /// Neither is known.
    Unknown,
}

/// CHECK-061, CHECK-064: what Nodus gathered of the ticket's pull request.
#[derive(Debug, Clone, Copy)]
pub struct PullRequest<'a> {
    pub url: &'a str,
    /// Its description, then its comments and reviews as `<login>: <words>`.
    pub words: &'a str,
    /// The folder its pictures were downloaded into, and their files'
    /// names; none when none were.
    pub pictures: Option<(&'a Path, &'a [String])>,
    /// How many pictures couldn't be downloaded.
    pub missed: usize,
}

/// What the judge is asked (CHECK-064).
#[derive(Debug, Clone, Copy)]
pub struct AgentAsk<'a> {
    /// The check's sentence.
    pub sentence: &'a str,
    /// CHECK-062: judged by Sonnet instead of Haiku.
    pub careful: bool,
    /// The ticket's label, `T-41`, its title and its brief.
    pub ticket: &'a str,
    pub title: &'a str,
    pub brief: &'a str,
    pub changes: Changes<'a>,
    /// None when it has no pull request.
    pub pr: Option<PullRequest<'a>>,
    /// 30 LAND-013: on a rail that lands on main, what its session
    /// reported, read in place of a pull request.
    pub report: Option<&'a str>,
}

/// CHECK-065: the judge's answer: only `true` passes, and the reason is
/// one sentence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub passed: bool,
    pub reason: String,
}

/// Why a check couldn't run (CHECK-066).
#[derive(Debug, thiserror::Error)]
pub enum AgentCheckError {
    /// ACT-020.
    #[error(transparent)]
    NoClaude(#[from] ClaudeNotFound),
    /// ACT-024.
    #[error("Checking it took over 2 minutes")]
    TookTooLong,
    /// ACT-025: `spawn <path> ENOENT` and the like.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// ACT-027: Claude's own reason, its last words on stderr, or its exit code.
    #[error("{0}")]
    Failed(String),
    /// CHECK-065: an answer that doesn't fit the schema.
    #[error("Claude’s answer wasn’t a verdict")]
    NotAVerdict,
}

impl AgentCheckError {
    /// CHECK-066: the words a check that couldn't run keeps as its reason:
    /// Claude's failures after `Claude couldn’t check it: `, the rest as
    /// they are.
    pub fn message(&self) -> String {
        match self {
            Self::TookTooLong | Self::NotAVerdict => self.to_string(),
            Self::NoClaude(_) | Self::Spawn(_) | Self::Failed(_) => format!("Claude couldn’t check it: {self}"),
        }
    }
}

/// `n` and a noun, `1 picture` or `2 pictures`.
fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// CHECK-064: the judge's prompt, sections a blank line apart: the check,
/// the ticket, where its changes start, and its pull request.
pub fn agent_prompt(ask: &AgentAsk<'_>) -> String {
    let mut sections = vec![format!("The check: {}", ask.sentence)];
    let brief = slice_utf16(trim(ask.brief), 0, BRIEF_MAX);
    let mut ticket = format!("The ticket, {}: {}", ask.ticket, ask.title);
    if !brief.is_empty() {
        ticket.push('\n');
        ticket.push_str(&brief);
    }
    sections.push(ticket);
    match ask.changes {
        Changes::Base(base) => sections.push(format!(
            "Its base is {base}: see its changes with git diff {base}...HEAD."
        )),
        Changes::Since(commit) => sections.push(format!(
            "Its changes are the commits since {commit}: see them with git diff {commit}...HEAD."
        )),
        Changes::Unknown => {}
    }
    sections.push(match (&ask.pr, ask.report) {
        (_, Some(report)) => {
            let report = slice_utf16(trim(report), 0, PR_WORDS_MAX);
            match report.is_empty() {
                true => "It lands on the default branch without a pull request.".to_owned(),
                false => {
                    format!("It lands on the default branch without a pull request. Its session reported:\n{report}")
                }
            }
        }
        (Some(pr), None) => {
            let mut lines = vec![format!("Its pull request: {}", pr.url)];
            let words = slice_utf16(trim(pr.words), 0, PR_WORDS_MAX);
            if !words.is_empty() {
                lines.push("Its description and comments:".to_owned());
                lines.push(words);
            }
            match pr.pictures {
                Some((folder, names)) if !names.is_empty() => {
                    let mut line = format!("Pictures from them are in {}: {}.", folder.display(), names.join(", "));
                    if pr.missed > 0 {
                        line.push_str(&format!(" {} more couldn’t be downloaded.", pr.missed));
                    }
                    lines.push(line);
                }
                _ if pr.missed > 0 => {
                    lines.push(format!(
                        "{} in them couldn’t be downloaded.",
                        count(pr.missed, "picture")
                    ));
                }
                _ => {}
            }
            lines.join("\n")
        }
        (None, None) => "It has no pull request.".to_owned(),
    });
    sections.join("\n\n")
}

/// CHECK-062: `claude`'s arguments, each its own argv element: ACT-021's,
/// with Haiku and thinking off (or Sonnet at medium effort for a careful
/// check), the tools that read, the pictures' folder, and the check's
/// schema and prompts.
pub fn agent_args(ask: &AgentAsk<'_>) -> Vec<String> {
    let system = match ask.report {
        Some(_) => AGENT_LANDING_SYSTEM_PROMPT,
        None => AGENT_SYSTEM_PROMPT,
    };
    let mut args = headless_args(AGENT_SCHEMA, system, &agent_prompt(ask));
    let model = if ask.careful {
        ["--model", "sonnet", "--effort", "medium"]
    } else {
        ["--model", "haiku", "--settings", THINKING_OFF]
    };
    args.splice(1..5, model.map(str::to_owned));
    args[6] = AGENT_TOOLS.to_owned();
    args[8] = AGENT_ALLOWED_TOOLS.to_owned();
    // After `--permission-mode dontAsk`: `--add-dir` takes every word up
    // to the next flag.
    if let Some((folder, names)) = ask.pr.and_then(|pr| pr.pictures)
        && !names.is_empty()
    {
        args.splice(11..11, ["--add-dir".to_owned(), folder.to_string_lossy().into_owned()]);
    }
    args
}

/// CHECK-065: the answer as a verdict: `passed` a boolean and `reason` a
/// string, its first line trimmed and cut to 300 units. None when it
/// doesn't fit.
pub fn verdict_of(answer: &Map<String, Value>) -> Option<Verdict> {
    let passed = answer.get("passed")?.as_bool()?;
    let reason = answer.get("reason")?.as_str()?;
    Some(Verdict {
        passed,
        reason: first_line(reason, REASON_MAX),
    })
}

/// CHECK-065, CHECK-066: what `claude -p --output-format json` printed, and
/// how it ended, as a verdict. An answer that doesn't fit says so; no
/// answer says why, as ACT-027 has it.
pub fn read_verdict(stdout: &str, stderr: &str, code: Option<i32>) -> Result<Verdict, AgentCheckError> {
    let (object, answer) = read_output(stdout);
    match answer {
        Some(answer) => verdict_of(&answer).ok_or(AgentCheckError::NotAVerdict),
        None => Err(AgentCheckError::Failed(failure_reason(object.as_ref(), stderr, code))),
    }
}

/// An agent check's run once the login-shell env is ready (CHECK-062):
/// judged in the ticket's worktree `dir` with the user's `claude`, run
/// through `runner` (SRV-005).
pub async fn judge(runner: &dyn Runner, env: &Env, dir: &Path, ask: &AgentAsk<'_>) -> Result<Verdict, AgentCheckError> {
    judge_with(runner, runner.claude(env).ok(), env.spawn_env(), dir, ask).await
}

/// [`judge`] with the `claude` program and `spawnEnv()` given, for tests
/// and other wiring.
pub async fn judge_with(
    runner: &dyn Runner,
    claude: Option<Program>,
    spawn_env: EnvMap,
    dir: &Path,
    ask: &AgentAsk<'_>,
) -> Result<Verdict, AgentCheckError> {
    let claude = claude.ok_or(ClaudeNotFound)?;
    // ACT-023, ACT-024: stdin closed, SIGKILL at the timeout.
    let request = RunRequest::new(claude)
        .args(agent_args(ask))
        .cwd(dir)
        .env(spawn_env)
        .timeout(AGENT_TIMEOUT)
        .kill_signal(Signal::KILL);
    let output = runner.run(request).await?;
    if output.timed_out {
        return Err(AgentCheckError::TookTooLong);
    }
    read_verdict(&output.stdout_text(), &output.stderr_text(), output.code())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use nodus_platform::process::{Exit, Output};
    use nodus_platform::runner::BoxFuture;
    use serde_json::json;

    use super::*;

    fn ask<'a>(sentence: &'a str, changes: Changes<'a>, pr: Option<PullRequest<'a>>) -> AgentAsk<'a> {
        AgentAsk {
            sentence,
            careful: false,
            ticket: "T-41",
            title: "Add an export",
            brief: "Add a CSV export to the orders page.",
            changes,
            pr,
            report: None,
        }
    }

    #[test]
    fn land_013_on_a_landing_rail_it_reads_the_diff_against_main_and_the_report() {
        let landing = AgentAsk {
            report: Some(" Showed the pace in the footer. "),
            ..ask("The pace has a test", Changes::Base("origin/main"), None)
        };
        assert_eq!(
            agent_prompt(&landing),
            "The check: The pace has a test\n\n\
             The ticket, T-41: Add an export\nAdd a CSV export to the orders page.\n\n\
             Its base is origin/main: see its changes with git diff origin/main...HEAD.\n\n\
             It lands on the default branch without a pull request. Its session reported:\n\
             Showed the pace in the footer."
        );
        let args = agent_args(&landing);
        assert!(args.contains(&AGENT_LANDING_SYSTEM_PROMPT.to_owned()));
        assert!(!args.contains(&AGENT_SYSTEM_PROMPT.to_owned()));
        assert!(!AGENT_LANDING_SYSTEM_PROMPT.contains("pull request"));
        let silent = AgentAsk {
            report: Some(""),
            ..landing
        };
        assert!(agent_prompt(&silent).ends_with("\n\nIt lands on the default branch without a pull request."));
    }

    #[test]
    fn check_065_asks_for_the_answer_in_the_exact_shape() {
        let reparsed: Value = serde_json::from_str(AGENT_SCHEMA).unwrap();
        assert_eq!(nodus_domain::json::to_string(&reparsed).unwrap(), AGENT_SCHEMA);
        assert_eq!(
            reparsed,
            json!({
                "type": "object",
                "properties": { "passed": { "type": "boolean" }, "reason": { "type": "string" } },
                "required": ["passed", "reason"],
                "additionalProperties": false
            })
        );
    }

    #[test]
    fn check_063_tells_claude_what_it_judges() {
        assert_eq!(
            AGENT_SYSTEM_PROMPT,
            [
                "You judge one check on a piece of work for Nodus, a board of Claude Code sessions. A Claude Code session did a ticket in this worktree and opened a pull request. Judge the check you're given, and only that, from what you can read: the changes against the ticket's base (git diff), the files, and the pull request (gh pr view, gh pr diff) with its pictures. Don't change anything.",
                "",
                "Answer passed true only when the work clearly meets the check; when you can't tell, it doesn't. Give the reason in one sentence that the session that did the work can act on.",
                "",
                "Be quick: start from the changes, and read only what the check needs.",
            ]
            .join("\n")
        );
    }

    #[test]
    fn check_064_asks_about_the_check_the_ticket_and_its_changes() {
        assert_eq!(
            agent_prompt(&ask("The export has a test", Changes::Base("origin/main"), None)),
            "The check: The export has a test\n\n\
             The ticket, T-41: Add an export\nAdd a CSV export to the orders page.\n\n\
             Its base is origin/main: see its changes with git diff origin/main...HEAD.\n\n\
             It has no pull request."
        );
        // Outside a worktree, the commits since its first try began; with
        // neither, nothing. A long brief is cut, an empty one left out.
        let long = "b".repeat(5000);
        let since = AgentAsk {
            brief: &long,
            ..ask("x", Changes::Since("abc1234"), None)
        };
        let prompt = agent_prompt(&since);
        assert!(prompt.contains(&format!("T-41: Add an export\n{}\n\n", "b".repeat(4000))));
        assert!(
            prompt
                .contains("\n\nIts changes are the commits since abc1234: see them with git diff abc1234...HEAD.\n\n")
        );
        let bare = AgentAsk {
            brief: "  ",
            ..ask("x", Changes::Unknown, None)
        };
        assert_eq!(
            agent_prompt(&bare),
            "The check: x\n\nThe ticket, T-41: Add an export\n\nIt has no pull request."
        );
    }

    #[test]
    fn check_064_gives_the_pull_request_with_its_words_and_pictures() {
        let folder = PathBuf::from("/tmp/nodus-check-1");
        let names = ["picture-1.png".to_owned(), "picture-2.jpg".to_owned()];
        let pr = PullRequest {
            url: "https://github.com/o/shop/pull/93",
            words: "Adds the export.\n\nalice: Looks good.",
            pictures: Some((&folder, &names)),
            missed: 1,
        };
        let prompt = agent_prompt(&ask("Light and dark", Changes::Base("main"), Some(pr)));
        assert!(
            prompt.ends_with(
                "Its base is main: see its changes with git diff main...HEAD.\n\n\
                 Its pull request: https://github.com/o/shop/pull/93\n\
                 Its description and comments:\n\
                 Adds the export.\n\nalice: Looks good.\n\
                 Pictures from them are in /tmp/nodus-check-1: picture-1.png, picture-2.jpg. 1 more couldn’t be downloaded."
            ),
            "{prompt}"
        );
        // None downloaded, no words: the link, and what couldn't be had.
        let bare = PullRequest {
            url: "https://github.com/o/shop/pull/93",
            words: " ",
            pictures: Some((&folder, &[])),
            missed: 2,
        };
        assert!(agent_prompt(&ask("x", Changes::Unknown, Some(bare))).ends_with(
            "\n\nIts pull request: https://github.com/o/shop/pull/93\n2 pictures in them couldn’t be downloaded."
        ));
        let one = PullRequest {
            missed: 1,
            pictures: None,
            ..bare
        };
        assert!(
            agent_prompt(&ask("x", Changes::Unknown, Some(one)))
                .ends_with("\n1 picture in them couldn’t be downloaded.")
        );
        // Words are cut to 8000 units.
        let words = "w".repeat(9000);
        let long = PullRequest {
            words: &words,
            missed: 0,
            pictures: None,
            ..bare
        };
        assert!(
            agent_prompt(&ask("x", Changes::Unknown, Some(long)))
                .ends_with(&format!("Its description and comments:\n{}", "w".repeat(8000)))
        );
    }

    #[test]
    fn check_062_runs_on_haiku_and_may_only_read() {
        let a = ask("The export has a test", Changes::Base("origin/main"), None);
        let args = agent_args(&a);
        let ticket = crate::ticket_draft_args("Code", "x", None);
        assert_eq!(
            args,
            [
                "-p",
                "--model",
                "haiku",
                "--settings",
                r#"{"alwaysThinkingEnabled":false}"#,
                "--tools",
                "Read,Glob,Grep,Bash",
                "--allowedTools",
                "Read,Glob,Grep,Bash(git diff:*),Bash(git log:*),Bash(git show:*),Bash(gh pr view:*),Bash(gh pr diff:*)",
                "--permission-mode",
                "dontAsk",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--json-schema",
                AGENT_SCHEMA,
                "--output-format",
                "json",
                "--append-system-prompt",
                AGENT_SYSTEM_PROMPT,
                &agent_prompt(&a),
            ]
        );
        // As ticket drafting runs, besides the model and tools.
        assert_eq!(args[9..14], ticket[9..14]);
        assert_eq!(args[15..18], ticket[15..18]);
        // A careful check is Sonnet's, and pictures are a folder it may read.
        let folder = PathBuf::from("/tmp/nodus-check-1");
        let names = ["picture-1.png".to_owned()];
        let careful = AgentAsk {
            careful: true,
            pr: Some(PullRequest {
                url: "https://github.com/o/shop/pull/93",
                words: "",
                pictures: Some((&folder, &names)),
                missed: 0,
            }),
            ..a
        };
        let args = agent_args(&careful);
        assert_eq!(&args[1..5], ["--model", "sonnet", "--effort", "medium"]);
        assert_eq!(
            &args[10..15],
            [
                "dontAsk",
                "--add-dir",
                "/tmp/nodus-check-1",
                "--strict-mcp-config",
                "--no-session-persistence"
            ]
        );
        assert_eq!(args.len(), 22);
        assert_eq!(args[21], agent_prompt(&careful));
        // With no picture downloaded there's no folder to add.
        let none = AgentAsk {
            pr: Some(PullRequest {
                pictures: Some((&folder, &[])),
                ..careful.pr.unwrap()
            }),
            ..careful
        };
        assert!(!agent_args(&none).contains(&"--add-dir".to_owned()));
    }

    #[test]
    fn check_065_reads_a_verdict() {
        let answer = |passed: Value, reason: Value| {
            let out = json!({ "type": "result", "is_error": false,
                "structured_output": { "passed": passed, "reason": reason } });
            read_verdict(&format!("\n{out}\n"), "", Some(0))
        };
        assert_eq!(
            answer(json!(true), json!(" The export has a test in orders.test.ts. ")).unwrap(),
            Verdict {
                passed: true,
                reason: "The export has a test in orders.test.ts.".into(),
            }
        );
        // Its first line with words, cut to 300 units.
        let long = format!("\n {} \nmore", "r".repeat(400));
        let failed = answer(json!(false), json!(long)).unwrap();
        assert_eq!((failed.passed, failed.reason.len()), (false, 300));
        // Only a boolean passes or fails, and a reason is words.
        for (passed, reason) in [
            (json!("true"), json!("x")),
            (json!(1), json!("x")),
            (json!(null), json!("x")),
            (json!(true), json!(null)),
            (json!(true), json!(["x"])),
        ] {
            let err = answer(passed.clone(), reason).unwrap_err();
            assert!(matches!(err, AgentCheckError::NotAVerdict), "{passed}");
            assert_eq!(err.message(), "Claude’s answer wasn’t a verdict");
        }
    }

    #[test]
    fn check_066_says_why_a_check_couldnt_run() {
        let reason = |stdout: &str, stderr: &str, code| read_verdict(stdout, stderr, code).unwrap_err().message();
        let error = json!({ "is_error": true, "result": "Credit balance is too low",
            "structured_output": { "passed": true, "reason": "x" } });
        assert_eq!(
            reason(&error.to_string(), "", Some(1)),
            "Claude couldn’t check it: Credit balance is too low"
        );
        assert_eq!(
            reason("not json", "one\ntwo\nthree\nfour\n", Some(1)),
            "Claude couldn’t check it: two three four"
        );
        assert_eq!(
            reason("", "", Some(0)),
            "Claude couldn’t check it: claude exited with code 0"
        );
        assert_eq!(
            AgentCheckError::TookTooLong.message(),
            "Checking it took over 2 minutes"
        );
        assert_eq!(
            AgentCheckError::NoClaude(ClaudeNotFound).message(),
            format!("Claude couldn’t check it: {ClaudeNotFound}")
        );
    }

    /// A `claude` that answers every run as it's told, keeping each request.
    struct StandIn {
        answer: Output,
        asked: Mutex<Vec<RunRequest>>,
    }

    impl Runner for StandIn {
        fn run(&self, request: RunRequest) -> BoxFuture<Result<Output, SpawnError>> {
            self.asked.lock().unwrap().push(request);
            let answer = self.answer.clone();
            Box::pin(async move { Ok(answer) })
        }

        fn claude(&self, _env: &Env) -> Result<Program, ClaudeNotFound> {
            Ok(Program::Claude)
        }
    }

    fn stand_in(stdout: &str, timed_out: bool) -> StandIn {
        StandIn {
            answer: Output {
                stdout: stdout.as_bytes().to_vec(),
                stderr: Vec::new(),
                exit: if timed_out {
                    Exit::Signal(Signal::KILL)
                } else {
                    Exit::Code(0)
                },
                timed_out,
                overflow: None,
                command: String::new(),
            },
            asked: Mutex::default(),
        }
    }

    #[tokio::test]
    async fn check_062_judges_in_the_worktree_within_2_minutes() {
        let dir = PathBuf::from("/work/shop/.claude/worktrees/nodus-1");
        let a = ask("The export has a test", Changes::Base("origin/main"), None);
        let said = json!({ "is_error": false, "structured_output": { "passed": false, "reason": "No test." } });
        let runner = stand_in(&said.to_string(), false);
        let env = EnvMap::from([("PATH".to_owned(), "/usr/bin".to_owned())]);
        let verdict = judge_with(&runner, Some(Program::Claude), env.clone(), &dir, &a)
            .await
            .unwrap();
        assert_eq!(
            verdict,
            Verdict {
                passed: false,
                reason: "No test.".into(),
            }
        );
        let asked = runner.asked.lock().unwrap().pop().unwrap();
        assert_eq!(
            (asked.program, asked.args, asked.cwd, asked.env, asked.timeout),
            (
                Program::Claude,
                agent_args(&a),
                Some(dir.clone()),
                Some(env),
                Some(AGENT_TIMEOUT)
            )
        );
        assert_eq!(AGENT_TIMEOUT, Duration::from_secs(120));
        // CHECK-066: stopped at its limit, it couldn't run.
        let runner = stand_in("", true);
        let err = judge_with(&runner, Some(Program::Claude), EnvMap::new(), &dir, &a)
            .await
            .unwrap_err();
        assert!(matches!(err, AgentCheckError::TookTooLong), "{err:?}");
        let err = judge_with(&runner, None, EnvMap::new(), &dir, &a).await.unwrap_err();
        assert!(matches!(err, AgentCheckError::NoClaude(_)), "{err:?}");
    }
}
