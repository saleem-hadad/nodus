//! The board's actions rail: buttons that each start a session on their prompt.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::project::Project;

string_enum! {
    /// Icons an action can have, by lucide name. The UI maps each to its
    /// drawing; the main process asks Claude to pick one. `ALL` is the
    /// TypeScript's ACTION_ICONS, and `parse` its isActionIcon.
    pub enum ActionIcon {
        Zap = "zap",
        RefreshCw = "refresh-cw",
        GitMerge = "git-merge",
        GitPullRequest = "git-pull-request",
        GitCommitHorizontal = "git-commit-horizontal",
        Upload = "upload",
        Download = "download",
        Archive = "archive",
        BrushCleaning = "brush-cleaning",
        Eraser = "eraser",
        Sparkles = "sparkles",
        WandSparkles = "wand-sparkles",
        TestTube = "test-tube",
        Bug = "bug",
        Rocket = "rocket",
        Package = "package",
        FileText = "file-text",
        BookOpen = "book-open",
        ListChecks = "list-checks",
        Search = "search",
        ShieldCheck = "shield-check",
        Hammer = "hammer",
        SquareTerminal = "square-terminal",
        Gauge = "gauge",
        Lightbulb = "lightbulb",
        MessageSquare = "message-square",
    }
}

impl ActionIcon {
    /// DEFAULT_ACTION_ICON.
    pub const DEFAULT: Self = Self::Zap;
}

/// A button in the board's actions rail. Claude drafts it from what the user
/// describes; each press starts a session on its prompt, in auto mode, that
/// shows beside the button rather than on the board and goes once it finishes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAction {
    pub id: String,
    pub name: String,
    /// One of [`ActionIcon`]'s names. Kept as written, as the TypeScript does.
    pub icon: String,
    /// What the user asked for, kept so the action can be redrafted.
    pub description: String,
    /// The run's first prompt.
    pub prompt: String,
    pub created_at: f64,
    /// When it runs on its own, besides its button (SCHED-001).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<ActionSchedule>,
    /// Fields this version doesn't know, written back as they were read.
    /// Spec 05's `global` isn't one of them: it's dropped (BTN-002).
    #[serde(flatten, deserialize_with = "without_global")]
    pub extra: Map<String, Value>,
}

/// BTN-002: an action's other fields, less the `global` that buttons in
/// every project had.
fn without_global<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Map<String, Value>, D::Error> {
    let mut extra = Map::deserialize(deserializer)?;
    extra.remove("global");
    Ok(extra)
}

/// When a scheduled action runs (SCHED-001): on some days of the week, at a
/// time of day or every so many minutes from midnight, in local time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionSchedule {
    /// What the user typed, such as `every weekday at 9`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    /// The days it runs on, 0 for Sunday to 6 for Saturday as JavaScript's
    /// `getDay` counts them, in order. Empty means every day.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days: Vec<u8>,
    /// The time of day it runs, `HH:MM` on a 24-hour clock. Absent when it
    /// runs every so often instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    /// Minutes between runs, counted from midnight each day it runs on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<f64>,
    /// Only `true`, while the user has paused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
}

/// The project whose actions changed, as `actions:save` and `actions:remove`
/// return it (BTN-002).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionLists {
    pub project: Project,
}

/// Claude's draft of an action, for the user to review before saving.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionDraft {
    pub name: String,
    pub icon: String,
    pub prompt: String,
    /// When the description says the action should run on its own, in a few
    /// words (`every weekday at 9`); empty when it doesn't (SCHED-008).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub when: String,
}

/// An action run that finished and left the board, with Claude's last word on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionRunResult {
    pub project_id: String,
    pub session_id: String,
    pub action_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}
