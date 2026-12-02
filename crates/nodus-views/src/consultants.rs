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

use std::path::{Path, PathBuf};

/// The consultants' folder in the app's data folder.
pub const CONSULTANTS_DIR: &str = "consultants";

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

/// How a copy answers, with `{{name}}`, `{{owner}}`, `{{brain}}` and
/// `{{lessons}}` to fill (CONS-013, CONS-014).
const RULES: &str = include_str!("consultants/agent.md");

/// One of a project's consultants, as its brain's first lines say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consultant {
    /// Its folder's name, which names its agent.
    pub name: String,
    /// Its brain's `Owner:` line, when it has one.
    pub owner: Option<String>,
    /// Its brain's `Ask me about:` line, when it has one.
    pub ask_me_about: Option<String>,
}

impl Consultant {
    /// The agent's file name without `.md`, and the name after `nodus:`.
    pub fn agent(&self) -> String {
        format!("consult-{}", self.name)
    }

    /// What the agent says it knows: its `Ask me about:` line, else its name.
    fn topics(&self) -> &str {
        self.ask_me_about.as_deref().unwrap_or(&self.name)
    }

    fn owner(&self) -> &str {
        self.owner.as_deref().unwrap_or("one of this project's people")
    }

    /// The agent's description, which is how the asking session knows when
    /// to consult it (CONS-012).
    pub fn description(&self) -> String {
        format!(
            "The {name} consultant for this project, written by {owner}. Ask me about: {topics}. Consult me mid-work when your task touches any of these, instead of guessing or stopping to ask the user, or when the user tells you to. I only read, and say where each answer comes from.",
            name = self.name,
            owner = self.owner(),
            topics = self.topics()
        )
    }

    /// Its agent file, for a consultant whose brain is in `folder` (CONS-012).
    pub fn agent_markdown(&self, folder: &Path) -> String {
        let path = |file: &str| folder.join(file).to_string_lossy().into_owned();
        let prompt = RULES
            .replace("{{name}}", &self.name)
            .replace("{{owner}}", self.owner())
            .replace("{{brain}}", &path("brain.md"))
            .replace("{{lessons}}", &path("lessons.md"));
        // A JSON string is a YAML double-quoted scalar, so any line reads back as written.
        let description = serde_json::to_string(&self.description()).unwrap_or_default();
        format!(
            "---\nname: {agent}\ndescription: {description}\ntools: {tools}\nmodel: {CONSULTANT_MODEL}\n---\n\n{prompt}",
            agent = self.agent(),
            tools = CONSULTANT_TOOLS.join(", "),
        )
    }
}

/// A project's consultants' folder, `<userData>/consultants/<project id>`.
/// None for an id that could reach outside it.
pub fn consultants_folder(user_data: &Path, project_id: &str) -> Option<PathBuf> {
    let safe = !project_id.is_empty()
        && project_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| user_data.join(CONSULTANTS_DIR).join(project_id))
}

/// Whether a folder's name can name an agent: lowercase letters, digits and
/// hyphens, starting with a letter or digit, up to 50 (CONS-002).
pub fn is_consultant_name(name: &str) -> bool {
    name.len() <= 50
        && name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The consultants in `folder`, by name: each folder with a well-named
/// `brain.md` in it (CONS-002). A missing folder has none.
pub fn read_consultants(folder: &Path) -> Vec<Consultant> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut consultants: Vec<Consultant> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_str()?.to_owned();
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                return None;
            }
            if !is_consultant_name(&name) {
                tracing::warn!("[consultants] left out {name}: a consultant's folder is named with a-z, 0-9 and -");
                return None;
            }
            let brain = std::fs::read_to_string(entry.path().join("brain.md")).ok()?;
            Some(Consultant {
                owner: brain_line(&brain, "Owner:"),
                ask_me_about: brain_line(&brain, "Ask me about:"),
                name,
            })
        })
        .collect();
    consultants.sort_by(|a, b| a.name.cmp(&b.name));
    consultants
}

/// The first line of `brain` that starts with `label`, case aside, after it
/// (CONS-003). An empty one counts as none.
fn brain_line(brain: &str, label: &str) -> Option<String> {
    brain.lines().find_map(|line| {
        let line = line.trim();
        let head = line.get(..label.len())?;
        head.eq_ignore_ascii_case(label)
            .then(|| line[label.len()..].trim().to_owned())
            .filter(|rest| !rest.is_empty())
    })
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
    fn reads_the_owner_and_topics_from_the_brain() {
        let brain = "Owner: Saleem (for now)\n  ask me about:  colour, motion \n\n## Colour\n\nOwner: someone else\n";
        assert_eq!(brain_line(brain, "Owner:").as_deref(), Some("Saleem (for now)"));
        assert_eq!(brain_line(brain, "Ask me about:").as_deref(), Some("colour, motion"));
        assert_eq!(brain_line("Owner:\n", "Owner:"), None);
        assert_eq!(brain_line("Own", "Owner:"), None);
        assert_eq!(brain_line("Ownér: x", "Owner:"), None);
    }

    #[test]
    fn names_are_what_an_agent_can_be_called() {
        for name in ["ux", "api-design", "a11y", "2d"] {
            assert!(is_consultant_name(name), "{name}");
        }
        for name in ["", "UX", "-ux", "ux design", "ux/..", "ux.md", "ü", &"a".repeat(51)] {
            assert!(!is_consultant_name(name), "{name}");
        }
    }

    #[test]
    fn a_project_id_stays_inside_the_folder() {
        let data = Path::new("/data");
        assert_eq!(
            consultants_folder(data, "74eca52d-a9c9"),
            Some(PathBuf::from("/data/consultants/74eca52d-a9c9"))
        );
        for id in ["", "..", "a/b", "a\\b", "."] {
            assert_eq!(consultants_folder(data, id), None, "{id}");
        }
    }

    #[test]
    fn the_agent_file_has_its_description_tools_model_and_rules() {
        let folder = Path::new("/data/consultants/p1/ux");
        let file = ux().agent_markdown(folder);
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
    fn a_description_survives_quotes_and_a_brain_without_its_lines() {
        let odd = Consultant {
            name: "copy".into(),
            owner: None,
            ask_me_about: Some("words: \"buttons\", menus\tand # headings".into()),
        };
        let file = odd.agent_markdown(Path::new("/d"));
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
    fn reads_a_projects_consultants_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        for (name, brain) in [
            ("ux", Some("Owner: Saleem\nAsk me about: colour\n")),
            ("api", Some("Just thoughts.\n")),
            ("empty", None),
            ("Bad Name", Some("Owner: x\n")),
        ] {
            std::fs::create_dir_all(folder.join(name)).unwrap();
            if let Some(brain) = brain {
                std::fs::write(folder.join(name).join("brain.md"), brain).unwrap();
            }
        }
        std::fs::write(folder.join("notes.md"), "not a consultant").unwrap();
        let names: Vec<String> = read_consultants(folder).into_iter().map(|c| c.name).collect();
        assert_eq!(names, vec!["api", "ux"]);
        assert_eq!(read_consultants(folder)[1].ask_me_about.as_deref(), Some("colour"));
        assert!(read_consultants(&folder.join("missing")).is_empty());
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
