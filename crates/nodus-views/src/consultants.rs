//! Consultants (spec 25): experts on one topic each, such as UX, written by
//! one of a project's people, that a session consults mid-work instead of
//! guessing or stopping for the user.
//!
//! Nodus keeps a project's consultants in its own data folder, never in the
//! repository: `<userData>/consultants/<project id>/<name>/`, with `brain.md`
//! (an `Owner:` line, an `Ask me about:` line, then the owner's thinking) and
//! `lessons.md`, the lines its owner accepted (CONS-001…CONS-003). Each one
//! becomes a Claude Code agent, `nodus:consult-<name>`, in the project's own
//! copy of Nodus's plugin ([`crate::write_project_plugin`], CONS-010). A
//! consultation is a fresh copy of that agent, which reads the brain and the
//! lessons when it starts: Claude Code reads agent files once, as a session
//! starts, so a lesson written into the file would never reach the sessions
//! already running (CONS-011).

use std::path::Path;

pub use nodus_board::consultants::{
    CONSULTANTS_DIR, Consultant, consultants_folder, is_consultant_name, read_consultants,
};

/// What a copy may use: it only reads (CONS-012). The board tools are
/// deferred, so it loads them with ToolSearch first.
pub const CONSULTANT_TOOLS: [&str; 7] = [
    "Read",
    "Grep",
    "Glob",
    "ToolSearch",
    "mcp__nodus__list_rails",
    "mcp__nodus__list_views",
    "mcp__nodus__get_view",
];

/// The strongest model Claude Code names (CONS-012).
pub const CONSULTANT_MODEL: &str = "opus";

/// How a copy answers, with `{{name}}`, `{{owner}}`, `{{brain}}`,
/// `{{lessons}}` and `{{accepted}}` to fill (CONS-013, CONS-014, CONS-089).
const RULES: &str = include_str!("consultants/agent.md");

/// CONS-089: the lessons its owner had accepted when the agent was written,
/// after the line that says to read them; nothing while there are none.
pub fn accepted_lessons(lessons: &str) -> String {
    let lessons = lessons.trim();
    if lessons.is_empty() {
        return String::new();
    }
    format!(
        "\nThe lessons your owner had accepted when this agent was written are below. lessons.md is the latest: where it differs, it wins.\n\n{lessons}\n"
    )
}

/// A consultant's agent file, for one whose brain is in `folder` (CONS-012),
/// with the lessons in its `lessons.md` (CONS-089).
pub fn agent_markdown(consultant: &Consultant, folder: &Path) -> String {
    let path = |file: &str| folder.join(file).to_string_lossy().into_owned();
    let lessons = std::fs::read_to_string(folder.join("lessons.md")).unwrap_or_default();
    let prompt = RULES
        .replace("{{name}}", &consultant.name)
        .replace("{{owner}}", consultant.owner())
        .replace("{{brain}}", &path("brain.md"))
        .replace("{{lessons}}", &path("lessons.md"))
        .replace("{{accepted}}", &accepted_lessons(&lessons));
    // A JSON string is a YAML double-quoted scalar, so any line reads back as written.
    let description = serde_json::to_string(&consultant.description()).unwrap_or_default();
    format!(
        "---\nname: {agent}\ndescription: {description}\ntools: {tools}\nmodel: {CONSULTANT_MODEL}\n---\n\n{prompt}",
        agent = consultant.agent(),
        tools = CONSULTANT_TOOLS.join(", "),
    )
}

/// What every session started in the project is told about its
/// consultants, after `--append-system-prompt` (CONS-021). Claude Code
/// shows a session only its agents' descriptions, and in a test none of two
/// sessions consulted on its own without being told it had consultants.
pub fn session_note(consultants: &[Consultant]) -> String {
    let mut out = String::from("This project has consultants, experts on one topic each that its people wrote:\n");
    for consultant in consultants {
        out.push_str(&format!(
            "- {name} (the nodus:{agent} agent): {topics}\n",
            name = consultant.name,
            agent = consultant.agent(),
            topics = consultant.topics()
        ));
    }
    out.push_str("When your work needs a choice on a consultant's topic that your task and the project's docs don't settle, consult it with the Agent tool instead of guessing or asking the user, and whenever the user tells you to. Say what you're working on and what you need decided. Its answer comes back to you as a message: wait for it before you make that choice, and carry the talk on with SendMessage to the same agent until it's settled.");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ux() -> Consultant {
        Consultant {
            name: "ux".into(),
            owner: Some("Saleem".into()),
            ask_me_about: Some("how Nodus looks, moves and reads".into()),
        }
    }

    #[test]
    fn the_agent_file_has_its_description_tools_model_and_rules() {
        let folder = Path::new("/data/consultants/p1/ux");
        let file = agent_markdown(&ux(), folder);
        let (front, prompt) = file.strip_prefix("---\n").unwrap().split_once("\n---\n\n").unwrap();
        let lines: Vec<&str> = front.lines().collect();
        assert_eq!(lines[0], "name: consult-ux");
        let description: String = serde_json::from_str(lines[1].strip_prefix("description: ").unwrap()).unwrap();
        assert!(description.contains("written by Saleem. Ask me about: how Nodus looks, moves and reads."));
        assert_eq!(
            lines[2],
            "tools: Read, Grep, Glob, ToolSearch, mcp__nodus__list_rails, mcp__nodus__list_views, mcp__nodus__get_view"
        );
        assert_eq!(lines[3], "model: opus");
        assert_eq!(lines.len(), 4);
        // It reads its brain and lessons where Nodus keeps them (joined with `\` on Windows).
        let at = |file: &str| folder.join(file).display().to_string();
        assert!(prompt.contains(&format!(
            "Read your brain, {}, and the lessons your owner accepted, {}",
            at("brain.md"),
            at("lessons.md")
        )));
        assert!(prompt.starts_with("You are the ux consultant on this project's Nodus board, written by Saleem"));
        assert!(!prompt.contains("{{"));
        // The answering rules and the closing block.
        assert!(prompt.contains("You only read."));
        assert!(prompt.contains("(brain.md), (lessons.md 2026-11-14)"));
        assert!(prompt.contains("marked \"Assumption:\""));
        assert!(prompt.ends_with(
            "<consultation>\nsettled: yes\nlesson: one line your owner could accept as a rule, learned from this question\nassumption: one line for each guess you made that isn't written anywhere\n</consultation>\n\n`settled` is `no` only when a question is still open that only your owner can answer; say which just before the block. Give a `lesson` line for each new rule worth keeping, none when there's nothing new to learn, and an `assumption` line for each guess, none when you made no guesses.\n"
        ));
    }

    #[test]
    fn cons_089_the_agent_carries_the_accepted_lessons() {
        assert_eq!(accepted_lessons(" \n"), "");
        let dir = tempfile::tempdir().unwrap();
        let bare = agent_markdown(&ux(), dir.path());
        assert!(bare.contains("(there may be none yet). They are your owner's own thinking, kept by Nodus outside the project, and your first source.\n\nHow you work:"));
        std::fs::write(
            dir.path().join("lessons.md"),
            "- 2026-12-02: Narrow sheets take a link in the sentence.\n",
        )
        .unwrap();
        let file = agent_markdown(&ux(), dir.path());
        assert!(file.contains("your first source.\n\nThe lessons your owner had accepted when this agent was written are below. lessons.md is the latest: where it differs, it wins.\n\n- 2026-12-02: Narrow sheets take a link in the sentence.\n\nHow you work:"));
    }

    #[test]
    fn a_description_survives_quotes_and_a_brain_without_its_lines() {
        let odd = Consultant {
            name: "copy".into(),
            owner: None,
            ask_me_about: Some("words: \"buttons\", menus\tand # headings".into()),
        };
        let file = agent_markdown(&odd, Path::new("/d"));
        let line = file.lines().nth(2).unwrap();
        let description: String = serde_json::from_str(line.strip_prefix("description: ").unwrap()).unwrap();
        assert_eq!(description, odd.description());
        assert!(description.contains("written by one of this project's people. Ask me about: words: \"buttons\""));

        let bare = Consultant {
            name: "security".into(),
            owner: None,
            ask_me_about: None,
        };
        assert!(bare.description().contains("Ask me about: security."));
    }

    #[test]
    fn the_session_note_names_each_consultant() {
        let api = Consultant {
            name: "api".into(),
            owner: None,
            ask_me_about: None,
        };
        let note = session_note(&[api, ux()]);
        assert!(note.contains("\n- api (the nodus:consult-api agent): api\n- ux (the nodus:consult-ux agent): how Nodus looks, moves and reads\n"));
        assert!(note.contains("consult it with the Agent tool instead of guessing or asking the user"));
        assert!(note.contains("SendMessage"));
    }
}
