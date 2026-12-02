//! Nodus's own Claude Code plugin, `nodus`, with one skill: `nodus:views`,
//! on making views and pages. The app writes it into its data folder at
//! start, and every Claude process with the board tools loads it with
//! `--plugin-dir`, for that process alone, so nothing goes into the user's
//! `~/.claude` or the repository (VIEW-159, VIEW-160).
//!
//! The skill is one SKILL.md: when to use which tool, handing a view to its
//! brain, writing a page, the guide (`VIEW_GUIDE`) and worked examples. The
//! Skill tool loads it whole, so Claude never reads a file outside the
//! project for it, which would stop to ask the user.
//!
//! A project with consultants gets a copy of its own, with an agent for each
//! of them (CONS-010, [`write_project_plugin`]).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

use crate::consultants::{self, Consultant};
use crate::page::VIEW_GUIDE;

/// The plugin's folder in the app's data folder.
pub const PLUGIN_DIR: &str = "claude-plugin";

/// What comes before the guide: when to use it, the brief, the workflow.
const HEAD: &str = include_str!("skill/head.md");

/// Pages that follow the guide, each with what it shows how to do.
const EXAMPLES: [(&str, &str, &str); 6] = [
    (
        "A live table from a command",
        "Declares one command and draws every result, scheduled runs included. Handles the command waiting for the user to allow it, failing, and having nothing to show.",
        include_str!("skill/live-table.html"),
    ),
    (
        "Numbers and a chart that Claude keeps fresh",
        "Draws nodus.data, which the view's brain sends with update_view, as stat tiles and an inline SVG chart. Its Update button asks the brain, and shows Claude at work until the new data arrives.",
        include_str!("skill/stats-chart.html"),
    ),
    (
        "The board at a glance",
        "No data or commands: it reads the board's sessions with nodus.sessions(), shows each with the board's status dot, and opens one on a click.",
        include_str!("skill/board-sessions.html"),
    ),
    (
        "A choice sent back to the session (show_page)",
        "Two layouts as mockups side by side, a note and a Send button that calls nodus.submit.",
        include_str!("skill/choice.html"),
    ),
    (
        "Issues the user drags onto a rail as tickets",
        "Holds the issues its brain sends as tickets with nodus.tickets.sync, by each issue's id, and draws them itself in columns (ticket_tray: false): one still in the view hands its drag to the board with nodus.tickets.drag, and the others show where they went and how they're doing from nodus.on('tickets'). Without ticket_tray: false, sync alone is enough: the board draws the tickets under the page.",
        include_str!("skill/tickets.html"),
    ),
    (
        "Tickets the user drops in, filed as Linear issues",
        "Takes tickets (accepts_tickets: true): the drop area lights up while one is dragged over the page (nodus.on('ticketover')), and each one dropped in shows as being filed until the brain, told in a view report, files it and sends the issue as data; the page then lets it go with nodus.tickets.remove.",
        include_str!("skill/outbox.html"),
    ),
];

/// The skill's SKILL.md (VIEW-160).
pub fn skill_markdown() -> String {
    let mut out = String::from(HEAD);
    out.push_str("\n## How a page works\n\n");
    out.push_str(VIEW_GUIDE);
    out.push_str("\n\n## Examples\n");
    for (i, (title, about, html)) in EXAMPLES.iter().enumerate() {
        out.push_str(&format!(
            "\n### {n}. {title}\n\n{about}\n\n```html\n{html}\n```\n",
            n = i + 1,
            html = html.trim_end()
        ));
    }
    out
}

/// The plugin's `.claude-plugin/plugin.json`.
fn manifest(version: &str) -> String {
    let manifest = json!({
        "name": "nodus",
        "version": version,
        "description": "Nodus's own skills, for the Claude sessions it runs."
    });
    format!("{manifest:#}\n")
}

/// Writes the plugin into `user_data`, leaving files that already say the
/// same alone, and returns its folder (VIEW-159).
pub fn write_plugin(user_data: &Path, version: &str) -> io::Result<PathBuf> {
    let dir = user_data.join(PLUGIN_DIR);
    write_if_changed(&dir.join(".claude-plugin").join("plugin.json"), &manifest(version))?;
    write_if_changed(&dir.join("skills").join("views").join("SKILL.md"), &skill_markdown())?;
    Ok(dir)
}

/// A project's own plugin, for the sessions started in it (CONS-010).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPlugin {
    /// `--plugin-dir`: `<userData>/claude-plugin/<project id>`.
    pub plugin_dir: PathBuf,
    /// `--add-dir`: the consultants' folder, which their copies read (CONS-020).
    pub consultants_dir: PathBuf,
    /// What its sessions are told about its consultants (CONS-021).
    pub note: String,
}

/// Writes the plugin of a project with consultants: the shared plugin's
/// files, and an agent for each consultant in `agents/consult-<name>.md`
/// (CONS-010, CONS-012). As in [`write_plugin`], a file that already says
/// the same is left alone, and the agent of a consultant that's gone is
/// removed (CONS-015). A project without consultants has none: its sessions
/// load the shared plugin (CONS-016).
pub fn write_project_plugin(user_data: &Path, project_id: &str, version: &str) -> io::Result<Option<ProjectPlugin>> {
    let Some(folder) = consultants::consultants_folder(user_data, project_id) else {
        return Ok(None);
    };
    let found = consultants::read_consultants(&folder);
    let dir = user_data.join(PLUGIN_DIR).join(project_id);
    let agents = dir.join("agents");
    remove_gone_agents(&agents, &found)?;
    if found.is_empty() {
        return Ok(None);
    }
    write_if_changed(&dir.join(".claude-plugin").join("plugin.json"), &manifest(version))?;
    write_if_changed(&dir.join("skills").join("views").join("SKILL.md"), &skill_markdown())?;
    for consultant in &found {
        let file = agents.join(format!("{}.md", consultant.agent()));
        write_if_changed(
            &file,
            &consultants::agent_markdown(consultant, &folder.join(&consultant.name)),
        )?;
    }
    Ok(Some(ProjectPlugin {
        plugin_dir: dir,
        consultants_dir: folder,
        note: consultants::session_note(&found),
    }))
}

/// Removes the `consult-*.md` agents in `agents` whose consultant isn't in
/// `found`, leaving every other file alone.
fn remove_gone_agents(agents: &Path, found: &[Consultant]) -> io::Result<()> {
    let Ok(entries) = std::fs::read_dir(agents) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(agent) = file
            .to_str()
            .and_then(|f| f.strip_suffix(".md"))
            .filter(|f| f.starts_with("consult-"))
        else {
            continue;
        };
        if !found.iter().any(|c| c.agent() == agent) {
            match std::fs::remove_file(entry.path()) {
                Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
    }
    Ok(())
}

/// Through `<name>.<pid>.<n>.tmp` and a rename, so a session loading the
/// skill never sees it half written, and two sessions starting at once
/// never share a temporary file.
fn write_if_changed(path: &Path, text: &str) -> io::Result<()> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{name}.{}.{n}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_skill_has_its_name_the_guide_and_every_example() {
        let skill = skill_markdown();
        assert!(skill.starts_with("---\nname: views\ndescription: "));
        assert!(skill.contains(VIEW_GUIDE));
        assert_eq!(skill.matches("```html\n<!doctype html>").count(), EXAMPLES.len());
        // Every example closes its fence.
        assert_eq!(skill.matches("\n```\n").count(), EXAMPLES.len());
    }

    #[test]
    fn writing_it_twice_leaves_it_alone_and_a_new_version_rewrites_it() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = write_plugin(dir.path(), "1.0.0").unwrap();
        assert_eq!(plugin, dir.path().join(PLUGIN_DIR));
        let manifest_path = plugin.join(".claude-plugin/plugin.json");
        let skill_path = plugin.join("skills/views/SKILL.md");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
        assert_eq!(manifest["name"], "nodus");
        assert_eq!(manifest["version"], "1.0.0");
        assert_eq!(std::fs::read_to_string(&skill_path).unwrap(), skill_markdown());

        let written = std::fs::metadata(&skill_path).unwrap().modified().unwrap();
        write_plugin(dir.path(), "1.0.1").unwrap();
        assert_eq!(std::fs::metadata(&skill_path).unwrap().modified().unwrap(), written);
        assert!(std::fs::read_to_string(&manifest_path).unwrap().contains("\"1.0.1\""));
        // No temporary files left behind.
        let leftovers = std::fs::read_dir(plugin.join("skills/views")).unwrap().count();
        assert_eq!(leftovers, 1);
    }

    const PROJECT: &str = "74eca52d-a9c9-4bc7-b0eb-95da576d448b";

    fn write_consultant(data: &Path, name: &str, brain: &str, lessons: &str) {
        let folder = data.join("consultants").join(PROJECT).join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("brain.md"), brain).unwrap();
        std::fs::write(folder.join("lessons.md"), lessons).unwrap();
    }

    fn modified(path: &Path) -> std::time::SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn a_consultants_brain_and_lessons_become_its_agent() {
        // CONS-010, CONS-012
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        write_consultant(
            data,
            "ux",
            "Owner: Saleem\nAsk me about: how Nodus looks, moves and reads\n\n## Colour\n\nNeutral first.\n",
            "- 2026-11-14: Ambient motion stays at about 30% of the tertiary text colour.\n",
        );
        let plugin = write_project_plugin(data, PROJECT, "1.0.0").unwrap().unwrap();
        assert_eq!(plugin.plugin_dir, data.join("claude-plugin").join(PROJECT));
        assert_eq!(plugin.consultants_dir, data.join("consultants").join(PROJECT));
        assert!(
            plugin
                .note
                .contains("- ux (the nodus:consult-ux agent): how Nodus looks, moves and reads\n")
        );

        // The shared plugin's files, so nodus:views is there too.
        let dir = &plugin.plugin_dir;
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".claude-plugin/plugin.json")).unwrap()).unwrap();
        assert_eq!(manifest["name"], "nodus");
        assert_eq!(
            std::fs::read_to_string(dir.join("skills/views/SKILL.md")).unwrap(),
            skill_markdown()
        );

        let agent = std::fs::read_to_string(dir.join("agents/consult-ux.md")).unwrap();
        let brain = data.join("consultants").join(PROJECT).join("ux");
        assert!(agent.starts_with("---\nname: consult-ux\ndescription: \"The ux consultant for this project, written by Saleem. Ask me about: how Nodus looks, moves and reads. Consult me mid-work"));
        assert!(agent.contains("\ntools: Read, Grep, Glob, ToolSearch, mcp__nodus__list_rails, mcp__nodus__list_views, mcp__nodus__get_view\nmodel: opus\n---\n\n"));
        assert!(agent.contains(&format!(
            "Read your brain, {}, and the lessons your owner accepted, {}",
            brain.join("brain.md").display(),
            brain.join("lessons.md").display()
        )));
        assert!(agent.contains("Every point says where it came from"));
        assert!(agent.contains("\n<consultation>\nsettled: yes\nlesson: "));
        // The brain is read when a copy starts, never written in (CONS-011);
        // the lessons are both (CONS-089).
        assert!(!agent.contains("Neutral first"));
        assert!(agent.contains("lessons.md is the latest: where it differs, it wins.\n\n- 2026-11-14: Ambient motion stays at about 30% of the tertiary text colour.\n\nHow you work:"));
        // Nothing left half written.
        let names: Vec<String> = std::fs::read_dir(dir.join("agents"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec!["consult-ux.md"]);
    }

    #[test]
    fn an_unchanged_consultant_isnt_rewritten() {
        // CONS-015, CONS-089
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        write_consultant(
            data,
            "ux",
            "Owner: Saleem\nAsk me about: colour\n\nNeutral first.\n",
            "",
        );
        let plugin = write_project_plugin(data, PROJECT, "1.0.0").unwrap().unwrap();
        let agent = plugin.plugin_dir.join("agents/consult-ux.md");
        let skill = plugin.plugin_dir.join("skills/views/SKILL.md");
        let (agent_at, skill_at) = (modified(&agent), modified(&skill));
        std::thread::sleep(std::time::Duration::from_millis(20));

        // Started again, and with new thinking, which copies read themselves.
        write_consultant(
            data,
            "ux",
            "Owner: Saleem\nAsk me about: colour\n\nNeutral, always.\n",
            "",
        );
        assert_eq!(
            write_project_plugin(data, PROJECT, "1.0.0").unwrap(),
            Some(plugin.clone())
        );
        assert_eq!(modified(&agent), agent_at);
        assert_eq!(modified(&skill), skill_at);

        // A new lesson is written in too (CONS-089).
        write_consultant(
            data,
            "ux",
            "Owner: Saleem\nAsk me about: colour\n\nNeutral, always.\n",
            "- a lesson\n",
        );
        write_project_plugin(data, PROJECT, "1.0.0").unwrap();
        assert_ne!(modified(&agent), agent_at);
        assert!(std::fs::read_to_string(&agent).unwrap().contains("\n- a lesson\n"));
        let agent_at = modified(&agent);
        std::thread::sleep(std::time::Duration::from_millis(20));

        // A new "Ask me about" line is a new description.
        write_consultant(data, "ux", "Owner: Saleem\nAsk me about: colour and motion\n", "");
        write_project_plugin(data, PROJECT, "1.0.0").unwrap();
        assert_ne!(modified(&agent), agent_at);
        assert!(
            std::fs::read_to_string(&agent)
                .unwrap()
                .contains("Ask me about: colour and motion.")
        );
        assert_eq!(modified(&skill), skill_at);
    }

    #[test]
    fn a_removed_consultants_agent_goes() {
        // CONS-015, CONS-016
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        write_consultant(data, "ux", "Ask me about: colour\n", "");
        write_consultant(data, "api", "Ask me about: endpoints\n", "");
        let plugin = write_project_plugin(data, PROJECT, "1.0.0").unwrap().unwrap();
        let agents = plugin.plugin_dir.join("agents");
        // A file of someone else's stays.
        std::fs::write(agents.join("notes.md"), "mine").unwrap();
        assert!(agents.join("consult-api.md").exists());

        std::fs::remove_dir_all(data.join("consultants").join(PROJECT).join("api")).unwrap();
        let plugin = write_project_plugin(data, PROJECT, "1.0.0").unwrap().unwrap();
        assert!(!agents.join("consult-api.md").exists());
        assert!(agents.join("consult-ux.md").exists());
        assert!(!plugin.note.contains("consult-api"));

        // The last one gone: no agents, and the shared plugin again.
        std::fs::remove_dir_all(data.join("consultants").join(PROJECT).join("ux")).unwrap();
        assert_eq!(write_project_plugin(data, PROJECT, "1.0.0").unwrap(), None);
        assert!(!agents.join("consult-ux.md").exists());
        assert!(agents.join("notes.md").exists());
    }

    #[test]
    fn a_project_without_consultants_writes_nothing() {
        // CONS-016
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(write_project_plugin(dir.path(), PROJECT, "1.0.0").unwrap(), None);
        assert_eq!(write_project_plugin(dir.path(), "../x", "1.0.0").unwrap(), None);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
