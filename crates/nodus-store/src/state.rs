//! What state.json holds: the projects, their boards and the app's settings.

use indexmap::IndexMap;
use nodus_domain::{
    AppSettings, BoardConsultant, BoardCoordinator, BoardDoc, BoardGoal, BoardGroup, BoardLink, BoardNode, BoardNote,
    BoardRail, BoardSection, BoardShape, BoardTicket, BoardTile, BoardView, CaptureKind, EdgeBuilds, InkStroke,
    Project, ProjectAction, ProjectGroup, Rect, ThemePreference, Viewport,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::records::Records;

/// Six 288px card columns with 24px gaps and 40px side padding.
pub const DEFAULT_ARCHIVE_W: f64 = 2.0 * 40.0 + 6.0 * 288.0 + 5.0 * 24.0;

/// Everything the app keeps in state.json.
///
/// The TypeScript drops top-level fields it doesn't know when it loads the
/// file. This keeps them in `extra`, as the types inside keep theirs, so a
/// file written by a newer version is never cut down by an older one.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub projects: Vec<Project>,
    pub groups: Vec<ProjectGroup>,
    pub boards: IndexMap<String, BoardState>,
    pub settings: AppSettings,
    /// Global actions, in every project's actions rail. A project's own are on the project.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ProjectAction>>,
    /// The xAI API key for voice prompts, encrypted with Electron's safeStorage (base64). Never shown in the UI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub voice_key: Option<String>,
    /// What floating capture made lately, newest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captures: Option<Vec<CaptureRecord>>,
    /// The Nodus servers this app connects to, in the order they were added
    /// (SRV-161). Added after 0.9.4; left out while there are none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<ServerRecord>,
    /// What's this person's own on the boards of server projects, by project
    /// id: kept here, never on the server (SRV-164).
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub server_boards: IndexMap<String, ServerBoardState>,
    /// The cards opened side by side in the session window (SPLIT-020), by
    /// project id: each list is one window's panes, in order. This person's
    /// own, kept here for server projects too. Added after 1.0.21.
    #[serde(skip_serializing_if = "IndexMap::is_empty")]
    pub panes: IndexMap<String, Vec<Vec<String>>>,
    /// What counting keeps (29 USAGE-015). Added after 1.0.63; left out
    /// while it's empty.
    #[serde(skip_serializing_if = "UsageRecord::is_empty")]
    pub usage: UsageRecord,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// What counting keeps between launches (29 USAGE-015): nothing anyone
/// typed or made, only its own bookkeeping.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRecord {
    /// The random install id every event is sent as (USAGE-008). Deleted
    /// when counting is turned off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_id: Option<String>,
    /// When the note was first on screen, in ms (USAGE-191). Sending waits
    /// for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_seen_at: Option<f64>,
    /// When the note was answered, **OK** or **Turn off**, in ms
    /// (USAGE-192). Until then it shows at every launch with counting on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_closed_at: Option<f64>,
    /// The local date `app_daily` was last recorded for, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_daily: Option<String>,
    /// The last day the app was open (USAGE-031, USAGE-032).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day: Option<UsageDay>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl UsageRecord {
    pub fn is_empty(&self) -> bool {
        self.install_id.is_none()
            && self.notice_seen_at.is_none()
            && self.note_closed_at.is_none()
            && self.last_daily.is_none()
            && self.day.is_none()
            && self.extra.is_empty()
    }
}

/// A day the app was open (USAGE-015).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageDay {
    /// The local date, `YYYY-MM-DD`.
    pub date: String,
    /// How long the app was open that day while the machine was awake.
    #[serde(default)]
    pub open_ms: f64,
    /// How many prompts were sent that day.
    #[serde(default)]
    pub prompts: f64,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A server this app connects to (SRV-161).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerRecord {
    pub id: String,
    /// `http://host:port`, as it was added.
    pub url: String,
    /// The server's name, from its hello when it was added.
    #[serde(default)]
    pub name: String,
    /// This device's token for it, sealed with safeStorage as the voice key
    /// is, in base64. Never shown.
    #[serde(default)]
    pub token: String,
    /// The GitHub login this device signed in as (SRV-161), for saying who
    /// "you" are: the cards it started are the ones whose "needs attention"
    /// it hears (SRV-185). None for a server added with the dev token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// That member's GitHub id (SRV-040).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_id: Option<u64>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A server project's board, as far as it's this person's own (SRV-164):
/// where they last looked, and which cards they have open in place. The rest
/// of the board is the server's, shared with everyone on it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBoardState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
    /// The cards expanded here, by session id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expanded: Vec<String>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A project's board as it's stored.
///
/// The TypeScript adds `hidden`, `sections`, `notes` and `views` to a board
/// the first time it reads it; here they're there from the start, in the
/// order it puts them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardState {
    pub nodes: IndexMap<String, BoardNode>,
    pub archive: Rect,
    /// Sessions removed from the board; never re-imported.
    #[serde(default)]
    pub hidden: Vec<String>,
    #[serde(default)]
    pub sections: IndexMap<String, BoardSection>,
    #[serde(default)]
    pub notes: IndexMap<String, BoardNote>,
    #[serde(default)]
    pub views: IndexMap<String, BoardView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub viewport: Option<Viewport>,
    /// Ink drawn on the board, oldest first.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ink: Option<Vec<InkStroke>>,
    /// Shapes on the board, oldest first. Added after 0.9.4; left out while
    /// there are none, so a board without any is written as before.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub shapes: Records<BoardShape>,
    /// Links between things on the board, oldest first.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub links: Records<BoardLink>,
    /// Things glued together, oldest first (spec 17). Added after 1.0.14.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub groups: Records<BoardGroup>,
    /// Scheduled actions' tiles, oldest first (spec 20). Added after 1.0.23.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub tiles: Records<BoardTile>,
    /// Goals, oldest first (spec 21). Added after 1.0.24.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub goals: Records<BoardGoal>,
    /// The board's coordinator, keyed by its session: at most one (spec
    /// 22). Added after 1.0.26.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub coordinators: Records<BoardCoordinator>,
    /// Rails, keyed by id (spec 23, RAIL-001). Added after 1.0.37.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub rails: Records<BoardRail>,
    /// Tickets on the rails, keyed by id (TICKET-001).
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub tickets: Records<BoardTicket>,
    /// The last ticket number given, so a deleted ticket's is never given
    /// again (TICKET-002).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_ticket: u32,
    /// Doc cards, keyed by id (spec 24, DOC-001). Added after 1.0.39.
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub docs: Records<BoardDoc>,
    /// Consultants' cards, keyed by id (CONS-050). Added after 1.0.44. The
    /// consultants themselves are in the data folder, never here (CONS-001).
    #[serde(default, skip_serializing_if = "Records::is_empty")]
    pub consultants: Records<BoardConsultant>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// Something made from the floating capture panel, and where it went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureRecord {
    pub id: String,
    pub kind: CaptureKind,
    pub project_id: String,
    /// What it was called when it was made. A session's own title wins once it has one.
    pub title: String,
    pub created_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_id: Option<String>,
    /// Fields this version doesn't know, written back as they were read.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A project or group asked for by an id that isn't there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotFound {
    #[error("Unknown project {0}")]
    Project(String),
    #[error("Unknown group {0}")]
    Group(String),
}

impl Default for State {
    /// The state before anything is loaded, and when nothing could be.
    fn default() -> Self {
        Self {
            projects: Vec::new(),
            groups: Vec::new(),
            boards: IndexMap::new(),
            settings: AppSettings::default(),
            actions: None,
            voice_key: None,
            captures: None,
            servers: Vec::new(),
            server_boards: IndexMap::new(),
            panes: IndexMap::new(),
            usage: UsageRecord::default(),
            extra: Map::new(),
        }
    }
}

impl Default for BoardState {
    /// A board no one has opened yet.
    fn default() -> Self {
        Self {
            nodes: IndexMap::new(),
            archive: Rect {
                x: 0.0,
                y: 0.0,
                w: DEFAULT_ARCHIVE_W,
                h: 320.0,
            },
            hidden: Vec::new(),
            sections: IndexMap::new(),
            notes: IndexMap::new(),
            views: IndexMap::new(),
            viewport: None,
            ink: None,
            shapes: Records::default(),
            links: Records::default(),
            groups: Records::default(),
            tiles: Records::default(),
            goals: Records::default(),
            coordinators: Records::default(),
            rails: Records::default(),
            tickets: Records::default(),
            last_ticket: 0,
            docs: Records::default(),
            consultants: Records::default(),
            extra: Map::new(),
        }
    }
}

impl State {
    /// Reads what state.json held as loadState does, taking what's usable:
    /// lists that aren't lists are empty, settings are normalized, and an
    /// empty voice key is none. Fails only when something it reads has a
    /// shape this version can't hold, which the TypeScript would have kept as
    /// it was.
    pub fn from_json(raw: Value) -> serde_json::Result<Self> {
        // Anything else has none of the fields.
        let Value::Object(mut raw) = raw else {
            return Ok(Self::default());
        };
        let projects = take_array(&mut raw, "projects")?.unwrap_or_default();
        let groups = take_array(&mut raw, "groups")?.unwrap_or_default();
        let boards = match raw.shift_remove("boards") {
            Some(boards @ Value::Object(_)) => serde_json::from_value(boards)?,
            _ => IndexMap::new(),
        };
        let settings = normalize_settings(raw.shift_remove("settings").as_ref().unwrap_or(&Value::Null));
        let actions = take_array(&mut raw, "actions")?;
        let voice_key = match raw.shift_remove("voiceKey") {
            Some(Value::String(key)) if !key.is_empty() => Some(key),
            _ => None,
        };
        let captures = take_array(&mut raw, "captures")?;
        let servers = take_array(&mut raw, "servers")?.unwrap_or_default();
        let server_boards = match raw.shift_remove("serverBoards") {
            Some(boards @ Value::Object(_)) => serde_json::from_value(boards)?,
            _ => IndexMap::new(),
        };
        // SPLIT-020: what can't be read is forgotten, never a reason to fail.
        let panes = match raw.shift_remove("panes") {
            Some(panes @ Value::Object(_)) => serde_json::from_value(panes).unwrap_or_default(),
            _ => IndexMap::new(),
        };
        // USAGE-015: and what counting kept, which starts afresh if it
        // can't be read.
        let usage = match raw.shift_remove("usage") {
            Some(usage @ Value::Object(_)) => serde_json::from_value(usage).unwrap_or_default(),
            _ => UsageRecord::default(),
        };
        Ok(Self {
            projects,
            groups,
            boards,
            settings,
            actions,
            voice_key,
            captures,
            servers,
            server_boards,
            panes,
            usage,
            extra: raw,
        })
    }

    pub fn project(&self, id: &str) -> Result<&Project, NotFound> {
        self.projects
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| NotFound::Project(id.into()))
    }

    pub fn project_mut(&mut self, id: &str) -> Result<&mut Project, NotFound> {
        self.projects
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or_else(|| NotFound::Project(id.into()))
    }

    pub fn group(&self, id: &str) -> Result<&ProjectGroup, NotFound> {
        self.groups
            .iter()
            .find(|g| g.id == id)
            .ok_or_else(|| NotFound::Group(id.into()))
    }

    pub fn group_mut(&mut self, id: &str) -> Result<&mut ProjectGroup, NotFound> {
        self.groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or_else(|| NotFound::Group(id.into()))
    }

    /// A project's board, if it has one yet.
    pub fn board(&self, project_id: &str) -> Option<&BoardState> {
        self.boards.get(project_id)
    }

    /// A project's board, made empty if it has none, as getBoard does. That
    /// happens for any id, known project or not, and is saved with the rest.
    pub fn board_mut(&mut self, project_id: &str) -> &mut BoardState {
        self.boards.entry(project_id.to_owned()).or_default()
    }

    /// The project whose board has a view.
    pub fn project_id_for_view(&self, view_id: &str) -> Option<&str> {
        self.boards
            .iter()
            .find(|(_, board)| board.views.contains_key(view_id))
            .map(|(id, _)| id.as_str())
    }

    /// A server, by its id.
    pub fn server(&self, id: &str) -> Option<&ServerRecord> {
        self.servers.iter().find(|s| s.id == id)
    }

    /// The server a project lives on, for a server project.
    pub fn project_server(&self, project_id: &str) -> Option<&str> {
        self.projects
            .iter()
            .find(|p| p.id == project_id)
            .and_then(|p| p.server.as_deref())
    }

    /// The project that owns a session card.
    pub fn project_id_for_session(&self, session_id: &str) -> Option<&str> {
        self.boards
            .iter()
            .find(|(_, board)| board.nodes.contains_key(session_id))
            .map(|(id, _)| id.as_str())
    }

    /// The member who started a session, on a server board (SRV-183): what
    /// the session makes with its board tools is theirs too.
    pub fn session_starter(&self, session_id: &str) -> Option<&str> {
        use nodus_domain::CreatedBy as _;
        self.boards
            .values()
            .find_map(|board| board.nodes.get(session_id))
            .and_then(|node| node.created_by())
    }

    /// The member a server session works for now (SRV-249): its starter,
    /// else the member it's driven for (`drivenBy`), else, for a rail's one
    /// session, the maker of the ticket it's on now. None is the App's bot,
    /// as for a rail's brain, the coordinator, or a ticket nobody made.
    pub fn session_driver(&self, session_id: &str) -> Option<&str> {
        use nodus_domain::CreatedBy as _;
        let (board, node) = self
            .boards
            .values()
            .find_map(|board| Some((board, board.nodes.get(session_id)?)))?;
        if let Some(by) = node.driver() {
            return Some(by);
        }
        let rail = board.rails.get(&node.rail()?)?;
        if rail.session_id.as_deref() != Some(session_id) {
            return None;
        }
        board.tickets.get(&node.ticket()?)?.created_by()
    }
}

/// Settings as normalizeSettings reads them: defaults for what's missing, and
/// a value this version doesn't understand read as the default. The switches
/// that start on stay on unless they're `false`; the ones that start off stay
/// off unless they're `true`. Settings it doesn't know are kept, where the
/// TypeScript drops them, so a newer version's survive.
pub fn normalize_settings(raw: &Value) -> AppSettings {
    const KNOWN: [&str; 12] = [
        "theme",
        "autoUpdate",
        "notify",
        "dockBadge",
        "pinProjectRail",
        "focusFeature",
        "focusMode",
        "capture",
        "wheelZoom",
        "remoteControl",
        "edgeBuilds",
        "countUsage",
    ];
    let empty = Map::new();
    let raw = raw.as_object().unwrap_or(&empty);
    let unless_false = |key: &str| raw.get(key) != Some(&Value::Bool(false));
    let only_if_true = |key: &str| raw.get(key) == Some(&Value::Bool(true));
    AppSettings {
        theme: raw
            .get("theme")
            .and_then(Value::as_str)
            .and_then(ThemePreference::parse)
            .unwrap_or(ThemePreference::System),
        auto_update: unless_false("autoUpdate"),
        notify: unless_false("notify"),
        dock_badge: unless_false("dockBadge"),
        pin_project_rail: only_if_true("pinProjectRail"),
        focus_feature: only_if_true("focusFeature"),
        focus_mode: only_if_true("focusMode"),
        capture: unless_false("capture"),
        wheel_zoom: unless_false("wheelZoom"),
        remote_control: only_if_true("remoteControl"),
        edge_builds: normalize_edge_builds(raw.get("edgeBuilds")),
        count_usage: unless_false("countUsage"),
        extra: raw
            .iter()
            .filter(|(key, _)| !KNOWN.contains(&key.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    }
}

/// 30 EDGE-002: `edgeBuilds` is on only when its `on` is `true`, and has a
/// project only when that's a non-empty string.
fn normalize_edge_builds(raw: Option<&Value>) -> EdgeBuilds {
    let Some(raw) = raw.and_then(Value::as_object) else {
        return EdgeBuilds::default();
    };
    EdgeBuilds {
        on: raw.get("on") == Some(&Value::Bool(true)),
        project: raw
            .get("project")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_owned),
    }
}

/// A top-level list, when it is one.
fn take_array<T: serde::de::DeserializeOwned>(
    raw: &mut Map<String, Value>,
    key: &str,
) -> serde_json::Result<Option<T>> {
    match raw.shift_remove(key) {
        Some(list @ Value::Array(_)) => serde_json::from_value(list).map(Some),
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_nothing_to_the_defaults() {
        for raw in [Value::Null, json!([]), json!("dark"), json!(5), json!({})] {
            assert_eq!(normalize_settings(&raw), AppSettings::default(), "{raw}");
        }
    }

    #[test]
    fn takes_only_the_themes_it_knows() {
        for (theme, expected) in [
            (json!("light"), ThemePreference::Light),
            (json!("dark"), ThemePreference::Dark),
            (json!("system"), ThemePreference::System),
            (json!("Dark"), ThemePreference::System),
            (json!(""), ThemePreference::System),
            (json!(1), ThemePreference::System),
        ] {
            assert_eq!(
                normalize_settings(&json!({ "theme": theme })).theme,
                expected,
                "{theme}"
            );
        }
    }

    #[test]
    fn turns_switches_off_only_with_false_and_on_only_with_true() {
        let all = |value: &Value| {
            json!({
                "autoUpdate": value, "notify": value, "dockBadge": value, "capture": value, "wheelZoom": value,
                "pinProjectRail": value, "focusFeature": value, "focusMode": value, "remoteControl": value,
                "countUsage": value
            })
        };
        let off = normalize_settings(&all(&json!(false)));
        assert!(!off.auto_update && !off.notify && !off.dock_badge && !off.capture && !off.wheel_zoom);
        assert!(!off.count_usage);
        let on = normalize_settings(&all(&json!(true)));
        assert!(on.pin_project_rail && on.focus_feature && on.focus_mode && on.remote_control);
        for value in [json!(0), json!(1), json!("false"), json!("true"), Value::Null] {
            assert_eq!(normalize_settings(&all(&value)), AppSettings::default(), "{value}");
        }
    }

    /// 30 EDGE-002: off unless `on` is `true`, and written back only once set.
    #[test]
    fn reads_edge_builds_and_writes_them_only_once_set() {
        let read = |raw: Value| normalize_settings(&json!({ "edgeBuilds": raw })).edge_builds;
        assert_eq!(
            read(json!({ "on": true, "project": "p1" })),
            EdgeBuilds {
                on: true,
                project: Some("p1".into())
            }
        );
        for raw in [
            json!(true),
            json!({ "on": 1, "project": "" }),
            json!({ "project": 5 }),
            Value::Null,
        ] {
            assert_eq!(read(raw.clone()), EdgeBuilds::default(), "{raw}");
        }
        let fresh = serde_json::to_value(AppSettings::default()).unwrap();
        assert!(fresh.get("edgeBuilds").is_none());
        let on = normalize_settings(&json!({ "edgeBuilds": { "on": true } }));
        assert_eq!(serde_json::to_value(&on).unwrap()["edgeBuilds"], json!({ "on": true }));
        assert!(on.extra.is_empty());
    }

    #[test]
    fn keeps_servers_and_their_boards_and_leaves_them_out_while_there_are_none() {
        let raw = json!({
            "projects": [{
                "id": "p1", "name": "Shop", "repoPath": "", "color": "blue", "createdAt": 1,
                "server": "s1", "later": true
            }],
            "servers": [{
                "id": "s1", "url": "http://nodus:7420", "name": "nodus", "token": "djEw", "login": "sam",
                "githubId": 7, "later": 1
            }],
            "serverBoards": { "p1": { "viewport": { "x": 1, "y": 2, "zoom": 0.5 }, "expanded": ["c1"] } }
        });
        let state = State::from_json(raw.clone()).unwrap();
        assert_eq!(state.project_server("p1"), Some("s1"));
        let server = state.server("s1").unwrap();
        assert_eq!((server.login.as_deref(), server.github_id), (Some("sam"), Some(7)));
        assert_eq!(server.extra["later"], 1);
        assert_eq!(state.server_boards["p1"].expanded, ["c1"]);
        assert_eq!(state.projects[0].extra["later"], true);
        let written: Value = serde_json::to_value(&state).unwrap();
        let text = |value: &Value| nodus_domain::json::to_string(value).unwrap();
        for key in ["servers", "serverBoards"] {
            assert_eq!(text(&written[key]), text(&raw[key]), "{key}");
        }
        assert_eq!(written["projects"][0]["server"], "s1");
        let empty = serde_json::to_value(State::default()).unwrap();
        assert!(empty.get("servers").is_none() && empty.get("serverBoards").is_none());
    }

    #[test]
    fn split_020_keeps_pane_lists_and_forgets_what_it_cant_read() {
        let raw = json!({ "panes": { "p1": [["c1", "c2"], ["c3", "c4", "c5"]] } });
        let state = State::from_json(raw.clone()).unwrap();
        assert_eq!(state.panes["p1"], [vec!["c1", "c2"], vec!["c3", "c4", "c5"]]);
        let written: Value = serde_json::to_value(&state).unwrap();
        assert_eq!(written["panes"], raw["panes"]);
        // A shape this version can't hold is dropped, and the rest still loads.
        let state = State::from_json(json!({ "panes": { "p1": "c1" }, "groups": [] })).unwrap();
        assert!(state.panes.is_empty());
        let empty = serde_json::to_value(State::default()).unwrap();
        assert!(empty.get("panes").is_none());
    }

    #[test]
    fn rail_001_keeps_rails_and_tickets_and_leaves_them_out_while_there_are_none() {
        let empty = serde_json::to_value(BoardState::default()).unwrap();
        for key in ["rails", "tickets", "lastTicket"] {
            assert!(empty.get(key).is_none(), "{key}");
        }
        let mut board = empty.clone();
        board["rails"] = json!({
            "r1": { "id": "r1", "name": "Code", "x": 0, "y": 0, "w": 286, "h": 470, "mode": "simple",
                    "pace": 2, "processor": "fresh", "createdAt": 1 },
            "r2": { "id": "r2", "name": "Later", "mode": "teleport" }
        });
        board["tickets"] = json!({
            "t1": { "id": "t1", "number": 1, "title": "T", "brief": "B", "source": { "kind": "you" },
                    "rail": "r1", "status": "waiting", "since": 2, "createdAt": 2 },
            "t2": { "id": "t2", "number": 2, "title": "T", "brief": "B", "source": { "kind": "you" },
                    "rail": "r1", "status": "parked", "since": 2, "createdAt": 2 }
        });
        board["lastTicket"] = json!(2);
        let read: BoardState = serde_json::from_value(board.clone()).unwrap();
        assert_eq!(read.rails.values().count(), 1);
        assert_eq!(
            read.tickets.values().count(),
            1,
            "a status it doesn't know is kept unread"
        );
        assert!(read.tickets.contains_key("t2"));
        assert_eq!(read.last_ticket, 2);
        let text = |value: &Value| nodus_domain::json::to_string(value).unwrap();
        assert_eq!(text(&serde_json::to_value(&read).unwrap()), text(&board));
    }

    #[test]
    fn srv_249_a_sessions_driver_is_its_starter_whom_its_driven_for_or_its_tickets_maker() {
        let node = |id: &str, extra: Value| {
            let mut node = json!({ "sessionId": id, "x": 0, "y": 0, "archived": false, "createdAt": 1 });
            node.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            node
        };
        let mut board = serde_json::to_value(BoardState::default()).unwrap();
        board["nodes"] = json!({
            "card": node("card", json!({ "createdBy": "alice" })),
            "ticket": node("ticket", json!({ "rail": "r1", "ticket": "t2", "drivenBy": "bob" })),
            "one": node("one", json!({ "rail": "r1", "ticket": "t1" })),
            "brain": node("brain", json!({ "rail": "r1" })),
            "left": node("left", json!({ "rail": "r1", "ticket": "t1" })),
            "bot": node("bot", json!({}))
        });
        board["rails"] = json!({
            "r1": { "id": "r1", "name": "Code", "x": 0, "y": 0, "w": 286, "h": 470, "mode": "brain",
                    "pace": 1, "processor": "session", "sessionId": "one", "brainId": "brain", "createdAt": 1 }
        });
        let ticket = |id: &str, number: u32, by: Option<&str>| {
            let mut ticket = json!({ "id": id, "number": number, "title": "T", "brief": "B", "source": { "kind": "you" },
                                     "rail": "r1", "status": "working", "since": 2, "createdAt": 2 });
            if let Some(by) = by {
                ticket["createdBy"] = json!(by);
            }
            ticket
        };
        board["tickets"] = json!({ "t1": ticket("t1", 1, Some("carol")), "t2": ticket("t2", 2, None) });
        let state = State::from_json(json!({ "boards": { "p1": board } })).unwrap();
        let drivers: Vec<_> = ["card", "ticket", "one", "brain", "left", "bot", "gone"]
            .map(|id| state.session_driver(id))
            .into();
        assert_eq!(
            drivers,
            [Some("alice"), Some("bob"), Some("carol"), None, None, None, None]
        );
    }

    #[test]
    fn doc_001_keeps_docs_after_last_ticket_and_leaves_them_out_while_there_are_none() {
        let empty = serde_json::to_value(BoardState::default()).unwrap();
        assert!(empty.get("docs").is_none());
        let mut board = empty.clone();
        board["lastTicket"] = json!(3);
        // DOC-110: a doc's comments are kept with it.
        let thread = json!({
            "id": "c1",
            "anchor": { "text": "teams", "before": "", "after": "", "line": 1 },
            "text": "Which teams?",
            "at": 1
        });
        board["docs"] = json!({
            "d1": { "id": "d1", "path": "docs/intent.md", "x": 1, "y": 2, "comments": [thread], "createdAt": 1 },
            "d2": { "id": "d2", "path": 7 }
        });
        let read: BoardState = serde_json::from_value(board.clone()).unwrap();
        assert_eq!(read.docs.values().count(), 1, "one it can't read is kept unread");
        assert_eq!(read.docs.get("d1").unwrap().path, "docs/intent.md");
        let written = serde_json::to_value(&read).unwrap();
        let text = |value: &Value| nodus_domain::json::to_string(value).unwrap();
        assert_eq!(text(&written), text(&board));
        let keys: Vec<&String> = written.as_object().unwrap().keys().collect();
        let at = |k: &str| keys.iter().position(|key| *key == k).unwrap();
        assert_eq!(at("docs"), at("lastTicket") + 1);
    }

    #[test]
    fn cons_050_keeps_consultants_after_docs_and_leaves_them_out_while_there_are_none() {
        let empty = serde_json::to_value(BoardState::default()).unwrap();
        assert!(empty.get("consultants").is_none());
        let mut board = empty.clone();
        board["docs"] = json!({ "d1": { "id": "d1", "path": "docs/intent.md", "x": 1, "y": 2, "createdAt": 1 } });
        board["consultants"] = json!({
            "c1": { "id": "c1", "name": "ux", "x": 400, "y": 120, "createdAt": 3 },
            // A newer version's, with a field this one can't read.
            "c2": { "id": "c2", "name": { "en": "copy" }, "x": 0, "y": 0, "createdAt": 4 },
            "c3": { "id": "c3", "name": "api-design", "x": -80.5, "y": 9, "createdAt": 5, "pinned": true }
        });
        let read: BoardState = serde_json::from_value(board.clone()).unwrap();
        let names: Vec<&str> = read.consultants.values().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ux", "api-design"], "one it can't read is kept unread");
        assert!(read.consultants.contains_key("c2"));
        assert_eq!(read.consultants.get("c3").unwrap().extra["pinned"], true);
        let written = serde_json::to_value(&read).unwrap();
        let text = |value: &Value| nodus_domain::json::to_string(value).unwrap();
        assert_eq!(text(&written), text(&board), "written back as it was read");
        let keys: Vec<&String> = written.as_object().unwrap().keys().collect();
        let at = |k: &str| keys.iter().position(|key| *key == k).unwrap();
        assert_eq!(at("consultants"), at("docs") + 1);
    }

    #[test]
    fn cons_050_an_older_version_keeps_a_boards_consultants() {
        // Before consultants, `consultants` was a field a board didn't know,
        // kept in `extra` and written back where it was.
        #[derive(Deserialize, Serialize)]
        struct Older {
            nodes: IndexMap<String, BoardNode>,
            archive: Rect,
            #[serde(default)]
            docs: Records<BoardDoc>,
            #[serde(flatten)]
            extra: Map<String, Value>,
        }
        let mut board = serde_json::to_value(BoardState::default()).unwrap();
        board["consultants"] = json!({ "c1": { "id": "c1", "name": "ux", "x": 400, "y": 120, "createdAt": 3 } });
        let current: BoardState = serde_json::from_value(board.clone()).unwrap();
        let older: Older = serde_json::from_value(serde_json::to_value(&current).unwrap()).unwrap();
        assert_eq!(older.extra["consultants"]["c1"]["name"], "ux");
        let back: BoardState = serde_json::from_value(serde_json::to_value(&older).unwrap()).unwrap();
        assert_eq!(back.consultants.get("c1").map(|c| c.name.as_str()), Some("ux"));
        assert_eq!(back, current);
    }

    #[test]
    fn usage_015_keeps_what_counting_keeps_and_leaves_it_out_while_empty() {
        let empty = serde_json::to_value(State::default()).unwrap();
        assert!(empty.get("usage").is_none());
        let raw = json!({
            "panes": { "p1": [["c1"]] },
            "usage": {
                "installId": "0b7f3c1e-8f1a-4d2b-9c3e-5a6b7c8d9e0f",
                "noticeSeenAt": 1796981400250.5,
                "lastDaily": "2026-12-11",
                "day": { "date": "2026-12-11", "openMs": 3600000, "prompts": 12, "later": 1 },
                "later": true
            }
        });
        let state = State::from_json(raw.clone()).unwrap();
        assert_eq!(
            state.usage.install_id.as_deref(),
            Some("0b7f3c1e-8f1a-4d2b-9c3e-5a6b7c8d9e0f")
        );
        assert_eq!(state.usage.day.as_ref().map(|d| d.prompts), Some(12.0));
        let text = |value: &Value| nodus_domain::json::to_string(value).unwrap();
        let written = serde_json::to_value(&state).unwrap();
        assert_eq!(
            text(&written["usage"]),
            text(&raw["usage"]),
            "written back as it was read"
        );
        let keys: Vec<&String> = written.as_object().unwrap().keys().collect();
        assert_eq!(keys.last().map(|k| k.as_str()), Some("usage"), "after panes");
        // What can't be read starts afresh, and the rest still loads.
        for odd in [json!("x"), json!({ "installId": 7 }), json!({ "day": { "openMs": 1 } })] {
            let state = State::from_json(json!({ "usage": odd, "groups": [] })).unwrap();
            assert!(state.usage.is_empty(), "{odd}");
        }
    }

    #[test]
    fn reads_anything_but_an_object_as_empty_state() {
        for raw in [Value::Null, json!([]), json!("state"), json!(1)] {
            assert_eq!(State::from_json(raw).unwrap(), State::default());
        }
    }
}
