//! How updating the app is going.

use serde::{Deserialize, Serialize};

/// How updating the app is going. `version` is the newer release, once one is
/// found. `Off` when this copy can't update itself: a development build, or
/// one in a folder it can't write to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum UpdateState {
    Off {
        reason: String,
    },
    Idle,
    Checking,
    Latest,
    Downloading {
        version: String,
        percent: u8,
    },
    /// A new version is staged. `edge` when it's a copy built on this Mac
    /// from main rather than a release (30 EDGE-008).
    Ready {
        version: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<EdgeBuild>,
    },
    Error {
        message: String,
    },
}

/// The update state, with the version running now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    #[serde(flatten)]
    pub state: UpdateState,
    pub current: String,
}

/// An edge build staged to restart into (30 EDGE-008): the commit of main
/// it was built from, how many commits that is past this copy's (`git
/// rev-list --count <this copy>..<built>`), and the newest of their
/// subjects, at most [`EDGE_SUBJECTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeBuild {
    pub commit: String,
    pub count: u32,
    pub subjects: Vec<String>,
}

/// EDGE-009: Settings lists at most this many of an edge build's changes,
/// then `and N more`.
pub const EDGE_SUBJECTS: usize = 10;

/// Edge builds as Settings › Updates shows them (30 EDGE-011).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EdgeStatus {
    /// EDGE-001: the section shows at all: a packaged Mac copy, a Nodus
    /// checkout among the projects, and a Developer ID Application
    /// identity of this copy's team in the keychain.
    pub offered: bool,
    /// The projects that are Nodus checkouts, by id. EDGE-002: Settings
    /// asks which one only when there are several.
    pub projects: Vec<String>,
    /// The one builds come from: the one picked, or the only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub state: EdgeState,
    /// EDGE-012: this copy's commit, when it was built from main rather
    /// than released (`1.0.60 · edge a1b2c3d`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_commit: Option<String>,
}

/// EDGE-011: the section's state line.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum EdgeState {
    /// Edge builds are off, or not offered.
    #[default]
    Off,
    /// On, with several checkouts and none picked yet (EDGE-002).
    ChooseProject,
    /// On, and main hasn't been looked at yet.
    Checking,
    /// `Up to date with main (a1b2c3d)`.
    UpToDate { commit: String },
    /// `Building a1b2c3d… 2:31`, from `since` (ms since the epoch).
    Building { commit: String, since: f64 },
    /// `Ready to restart`: the build is staged (EDGE-008).
    Ready { commit: String, count: u32 },
    /// EDGE-010: `The build of a1b2c3d failed`, with the log's last lines.
    /// A build staged before stays staged.
    Failed { commit: String, log: Vec<String> },
}
