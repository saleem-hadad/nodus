//! Counting which features you use (docs/specs/29-usage.md, part B): the
//! one helper every place in the UI records through, as `by: you`, with
//! `board` worked out from the project (USAGE-051). Recording returns at
//! once, and does nothing while counting is off.

use nodus_core::Nodus;
use nodus_core::usage::{Board, By};
pub use nodus_core::usage::{Feature, Kind, Via};

use crate::state::AppState;

/// One use of `feature` by you (USAGE-051), on `project_id`'s board:
/// `server` for a project on a Nodus server (`Project::server`, which the
/// core routes there), `laptop` for one of this app's own, or for no board
/// at all (Settings, the capture panel).
pub fn used(nodus: &Nodus, project_id: Option<&str>, feature: Feature, via: Via, kind: Option<Kind>) {
    let server = project_id.is_some_and(|id| nodus.projects().on_server(id).is_some());
    used_on(nodus, server, feature, via, kind);
}

/// [`used`] where it's known whether the board is a server's: a terminal
/// knows its session, not its project.
pub fn used_on(nodus: &Nodus, server: bool, feature: Feature, via: Via, kind: Option<Kind>) {
    let board = if server { Board::Server } else { Board::Laptop };
    nodus.usage().record(feature, via, kind, By::You, board);
}

impl AppState {
    /// [`used`], on the board on show.
    pub fn used(&self, feature: Feature, via: Via, kind: Option<Kind>) {
        used(&self.nodus, self.route.project_id(), feature, via, kind);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_core::usage::{Recorded, Use};
    use nodus_core::{EnvSource, NodusConfig};

    const HERE: &str = "p-here";
    const THERE: &str = "p-there";

    /// A headless core whose state has a project of its own and one on a
    /// server, and that tells `tap` what it's asked to record. It counts
    /// nothing itself (no setup), which the tap doesn't mind.
    fn core(dir: &std::path::Path, tap: &Recorded) -> Nodus {
        let user_data = dir.join("userData");
        std::fs::create_dir_all(&user_data).unwrap();
        let project = |id: &str, server: Option<&str>| {
            let mut p = serde_json::json!({
                "id": id, "name": id, "repoPath": "", "color": "blue", "createdAt": 1
            });
            if let Some(server) = server {
                p["server"] = server.into();
            }
            p
        };
        let state = serde_json::json!({ "projects": [project(HERE, None), project(THERE, Some("srv-1"))] });
        std::fs::write(user_data.join("state.json"), state.to_string()).unwrap();
        Nodus::start(NodusConfig {
            env: EnvSource::Given(nodus_platform::Env::given(Default::default(), None)),
            home: dir.join("home"),
            usage_tap: Some(tap.clone()),
            ..NodusConfig::new(user_data, tokio::runtime::Handle::current())
        })
        .unwrap()
    }

    fn you(feature: Feature, via: Via, kind: Option<Kind>, board: Board) -> Use {
        Use {
            feature,
            via,
            kind,
            by: By::You,
            board,
        }
    }

    #[tokio::test]
    async fn usage_051_you_on_a_laptop_board_a_server_board_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let tap = Recorded::default();
        let nodus = core(dir.path(), &tap);
        used(&nodus, Some(HERE), Feature::SessionFork, Via::Chat, None);
        used(&nodus, Some(THERE), Feature::SessionFork, Via::Chat, None);
        used(&nodus, None, Feature::CaptureSend, Via::Panel, None);
        used(&nodus, Some("gone"), Feature::Search, Via::Shortcut, None);
        used_on(&nodus, true, Feature::Attach, Via::Terminal, None);
        used_on(&nodus, false, Feature::Attach, Via::Terminal, None);
        assert_eq!(
            tap.take(),
            [
                you(Feature::SessionFork, Via::Chat, None, Board::Laptop),
                you(Feature::SessionFork, Via::Chat, None, Board::Server),
                you(Feature::CaptureSend, Via::Panel, None, Board::Laptop),
                you(Feature::Search, Via::Shortcut, None, Board::Laptop),
                you(Feature::Attach, Via::Terminal, None, Board::Server),
                you(Feature::Attach, Via::Terminal, None, Board::Laptop),
            ]
        );
    }

    /// What each place part B's sessions, chat, bar, capture and voice
    /// entries name records (USAGE-060…USAGE-083), as the code calls
    /// [`used`]: each goes through the core as it is, which drops (and
    /// fails a debug build on) a `via` or `kind` part B doesn't list, and
    /// comes back as you on the project's board.
    #[tokio::test]
    async fn usage_060_to_083_each_place_records_a_use_part_b_lists() {
        use crate::board::bar::Submission;
        use crate::voice::MicVariant;
        use Feature as F;
        use Via as V;
        let claude = Some(Kind::Claude);
        let terminal = Some(Kind::Terminal);
        let submissions = [
            Submission::Session {
                text: "a".into(),
                mentions: Vec::new(),
                attachments: Vec::new(),
            },
            Submission::Into {
                session_id: "s".into(),
                text: "a".into(),
                mentions: Vec::new(),
                attachments: Vec::new(),
            },
            Submission::View { text: "a".into() },
            Submission::Note {
                text: "a".into(),
                color: nodus_domain::FolderColor::Yellow,
            },
        ];
        let mut places: Vec<(F, V, Option<Kind>)> = vec![
            // USAGE-060: each caller of start_session, the bar, the actions rail.
            (F::SessionNew, V::Button, claude),
            (F::SessionNew, V::Grid, terminal),
            (F::SessionNew, V::Shortcut, claude),
            (F::SessionNew, V::Shortcut, terminal),
            (F::SessionNew, V::Menu, claude),
            (F::SessionNew, V::Menu, terminal),
            (F::SessionNew, V::Ring, claude),
            (F::SessionNew, V::Ring, terminal),
            (F::SessionNew, V::Bar, claude),
            // USAGE-061…USAGE-063
            (F::SessionFork, V::Chat, None),
            (F::ModelSwitch, V::Chat, None),
            (F::ModelSwitch, V::Bar, None),
            (F::PaneSplit, V::Window, None),
            (F::PaneSplit, V::Chat, None),
            (F::PaneSplit, V::Doc, None),
            // USAGE-064, USAGE-065
            (F::CardExpand, V::Shortcut, None),
            (F::CardExpand, V::Card, None),
            (F::CardExpand, V::Menu, None),
            (F::SessionArchive, V::Menu, None),
            (F::SessionArchive, V::Shortcut, None),
            (F::SessionArchive, V::Card, None),
            (F::SessionArchive, V::Selection, None),
            (F::SessionArchive, V::Window, None),
            (F::SessionArchive, V::Drag, None),
            // USAGE-066…USAGE-071
            (F::PromptQueued, V::Chat, None),
            (F::SendNow, V::Chat, None),
            (F::Attach, V::Chat, None),
            (F::Attach, V::Bar, None),
            (F::Attach, V::Terminal, None),
            (F::Attach, V::Capture, None),
            (F::Search, V::Shortcut, None),
            (F::Search, V::Menu, None),
            (F::AgentsOpen, V::Menu, None),
            (F::AgentsOpen, V::Card, None),
            (F::FocusMode, V::Menu, None),
            (F::FocusMode, V::Button, None),
            // USAGE-080…USAGE-083
            (F::BarSend, V::Bar, Some(Kind::Merge)),
            (F::CaptureSend, V::Panel, None),
            (F::Voice, V::Bar, None),
            (F::Voice, V::Ring, None),
            (F::Voice, V::Capture, None),
            (F::SpeakHere, V::Ring, None),
        ];
        // USAGE-080: what the bar sent; USAGE-082: each mic's own via.
        places.extend(submissions.iter().map(|s| (F::BarSend, V::Bar, Some(s.kind()))));
        places.extend(
            [
                MicVariant::Composer,
                MicVariant::Card,
                MicVariant::Window,
                MicVariant::Bar,
            ]
            .map(|m| (F::Voice, m.via(), None)),
        );

        let dir = tempfile::tempdir().unwrap();
        let tap = Recorded::default();
        let nodus = core(dir.path(), &tap);
        for (project, board) in [(HERE, Board::Laptop), (THERE, Board::Server)] {
            for &(feature, via, kind) in &places {
                used(&nodus, Some(project), feature, via, kind);
            }
            let want: Vec<Use> = places
                .iter()
                .map(|&(feature, via, kind)| you(feature, via, kind, board))
                .collect();
            assert_eq!(tap.take(), want);
        }
    }
}
