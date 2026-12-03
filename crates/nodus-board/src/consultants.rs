//! Consultants (spec 25): experts on one topic each, such as UX, written by
//! one of a project's people, that a session consults mid-work instead of
//! guessing or stopping for the user.
//!
//! Nodus keeps a project's consultants in its own data folder, never in the
//! repository: `<userData>/consultants/<project id>/<name>/`, with `brain.md`
//! (an `Owner:` line, an `Ask me about:` line, then the owner's thinking) and
//! `lessons.md`, the lines its owner accepted (CONS-001…CONS-003). Here they
//! are read, made and put away, and each has a card on its project's board
//! (CONS-050…CONS-059) that follows the folder.

use std::io;
use std::path::{Path, PathBuf};

use nodus_domain::{BoardConsult, BoardConsultant, ConsultantCard, Event, SessionKind, consultant_title, js};
use nodus_store::BoardState;

use crate::board::Board;
use crate::geometry::{GAP, Point, Size, dock_rect, find_free_spot, find_spot_beside};
use crate::notes::{obstacles, rightmost_card};

/// The consultants' folder in the app's data folder.
pub const CONSULTANTS_DIR: &str = "consultants";
/// CONS-058: where a deleted consultant's folder goes, beside that one.
pub const DELETED_DIR: &str = "consultants-deleted";

pub use nodus_domain::is_consultant_name;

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
    pub fn topics(&self) -> &str {
        self.ask_me_about.as_deref().unwrap_or(&self.name)
    }

    pub fn owner(&self) -> &str {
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
            read_consultant(&entry.path(), name)
        })
        .collect();
    consultants.sort_by(|a, b| a.name.cmp(&b.name));
    consultants
}

/// The consultant whose folder this is, read from its brain; none without one.
fn read_consultant(folder: &Path, name: String) -> Option<Consultant> {
    let brain = std::fs::read_to_string(folder.join("brain.md")).ok()?;
    Some(Consultant {
        owner: brain_line(&brain, "Owner:"),
        ask_me_about: brain_line(&brain, "Ask me about:"),
        name,
    })
}

/// The first line of `brain` that starts with `label`, case aside, after it
/// (CONS-003). An empty one counts as none.
pub(crate) fn brain_line(brain: &str, label: &str) -> Option<String> {
    brain.lines().find_map(|line| {
        let line = line.trim();
        let head = line.get(..label.len())?;
        head.eq_ignore_ascii_case(label)
            .then(|| line[label.len()..].trim().to_owned())
            .filter(|rest| !rest.is_empty())
    })
}

/// Why a consultant couldn't be made, in the words the dialog shows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConsultantError {
    #[error("name is required")]
    NoName,
    /// CONS-051.
    #[error("A consultant’s name is letters, digits, spaces and hyphens, up to 50")]
    BadName,
    /// CONS-051.
    #[error("This project already has a consultant named {0}")]
    Taken(String),
    /// CONS-017.
    #[error("Consultants aren’t on server boards yet")]
    NotHere,
    #[error("That consultant is gone")]
    Gone,
    #[error("This board already has 100 consultants")]
    TooMany,
    /// CONS-086: the line left the list meanwhile.
    #[error("That line was reviewed already")]
    Reviewed,
    /// CONS-087: Correct with nothing written.
    #[error("Write what it should have said first")]
    NoCorrection,
    #[error("{0}")]
    Failed(String),
}

impl From<io::Error> for ConsultantError {
    fn from(err: io::Error) -> Self {
        Self::Failed(err.to_string())
    }
}

/// CONS-051: the folder name a name typed in New › Consultant… makes:
/// lowercase, each run of spaces or underscores a hyphen. `UX` is `ux`,
/// `API design` is `api-design`.
pub fn consultant_name(given: &str) -> Result<String, ConsultantError> {
    let given = js::trim(given);
    if given.is_empty() {
        return Err(ConsultantError::NoName);
    }
    let mut name = String::new();
    for word in given
        .split(|c: char| c.is_whitespace() || c == '_')
        .filter(|w| !w.is_empty())
    {
        if !name.is_empty() {
            name.push('-');
        }
        name.push_str(&word.to_lowercase());
    }
    if is_consultant_name(&name) {
        Ok(name)
    } else {
        Err(ConsultantError::BadName)
    }
}

/// CONS-052: a new consultant's brain: its two lines, then a heading and a
/// line saying what to write, which the owner writes over.
pub fn brain_text(name: &str, owner: &str, topics: &str) -> String {
    let line = |text: &str| js::trim(text).replace(['\n', '\r'], " ");
    let owner = line(owner);
    let topics = line(topics);
    let mut out = String::new();
    if !owner.is_empty() {
        out.push_str(&format!("Owner: {owner}\n"));
    }
    out.push_str(&format!(
        "Ask me about: {}\n",
        if topics.is_empty() {
            consultant_title(name)
        } else {
            topics
        }
    ));
    out.push_str(&format!(
        "\n# How we do {} here\n\n{BRAIN_PROMPT}\n",
        consultant_title(name)
    ));
    out
}

/// CONS-052: the line a new brain says what to write with.
pub const BRAIN_PROMPT: &str = "Write how you think, in your own words: what you always do, what you never do, and why. Every consultation reads this whole file before it answers.";

/// CONS-051, CONS-052: makes a consultant in its project's `folder`: its
/// folder, its brain and an empty `lessons.md`, so a copy's first read of it
/// doesn't fail. A folder already there is never written over.
pub fn make_consultant(folder: &Path, name: &str, owner: &str, topics: &str) -> Result<PathBuf, ConsultantError> {
    std::fs::create_dir_all(folder)?;
    let dir = folder.join(name);
    match std::fs::create_dir(&dir) {
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            return Err(ConsultantError::Taken(consultant_title(name)));
        }
        other => other?,
    }
    let brain = dir.join("brain.md");
    std::fs::write(&brain, brain_text(name, owner, topics))?;
    std::fs::write(dir.join("lessons.md"), "")?;
    Ok(brain)
}

/// CONS-058: a deleted consultant's folder, moved out of its project's
/// folder to `<userData>/consultants-deleted/<project id>/<name>-<ms>`, so
/// nothing reads it and its owner's writing can still be found.
pub fn put_away(user_data: &Path, project_id: &str, name: &str, now: f64) -> Result<(), ConsultantError> {
    let from = consultants_folder(user_data, project_id)
        .filter(|_| is_consultant_name(name))
        .map(|f| f.join(name))
        .ok_or(ConsultantError::Gone)?;
    if !from.is_dir() {
        return Ok(());
    }
    let to = user_data.join(DELETED_DIR).join(project_id);
    std::fs::create_dir_all(&to)?;
    std::fs::rename(&from, to.join(format!("{name}-{}", now as u64)))?;
    Ok(())
}

/// A consultant's brain, where its card says it is (CONS-001).
pub fn brain_path(folder: &Path, name: &str) -> PathBuf {
    folder.join(name).join("brain.md")
}

/// A brain's path as a doc card keeps it (CONS-056): absolute, with `/`
/// between its parts, so the doc follows the file outside the project.
pub fn brain_doc_path(brain: &Path) -> String {
    brain.to_string_lossy().replace('\\', "/")
}

const CARD: Size = Size {
    w: BoardConsultant::W,
    h: BoardConsultant::H,
};

/// CONS-050: where a consultant's card goes when it has none: right of the
/// rightmost card, else right of the dock, moved to the nearest free spot.
pub fn place_consultant(board: &BoardState, at: Option<Point>) -> Point {
    let obstacles = obstacles(board, None);
    let dock = dock_rect(board.archive);
    let preferred = at.unwrap_or_else(|| match rightmost_card(board) {
        Some(card) => Point {
            x: card.x + crate::geometry::card_size(Some(card)).w + GAP,
            y: card.y,
        },
        None => Point {
            x: dock.x + dock.w + 80.0,
            y: dock.y,
        },
    });
    let spot = find_free_spot(preferred, &obstacles, Some(dock), CARD);
    Point {
        x: js::round(spot.x),
        y: js::round(spot.y),
    }
}

/// CONS-050: the board's consultants' cards following its folder: a card
/// for each consultant without one, placed as [`place_consultant`] does,
/// and none for one that's gone. True when the board changed.
pub fn sync_consultants(board: &mut BoardState, found: &[Consultant], now: f64) -> bool {
    let gone: Vec<String> = board
        .consultants
        .values()
        .filter(|c| !found.iter().any(|f| f.name == c.name))
        .map(|c| c.id.clone())
        .collect();
    let mut changed = !gone.is_empty();
    for id in gone {
        board.consultants.shift_remove(&id);
    }
    for consultant in found {
        if board.consultants.values().any(|c| c.name == consultant.name)
            || board.consultants.values().count() >= BoardConsultant::MAX
        {
            continue;
        }
        let spot = place_consultant(board, None);
        add_card(board, &consultant.name, spot, now);
        changed = true;
    }
    changed
}

fn add_card(board: &mut BoardState, name: &str, at: Point, now: f64) -> BoardConsultant {
    let card = BoardConsultant {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_owned(),
        x: at.x,
        y: at.y,
        created_at: now,
        extra: serde_json::Map::new(),
    };
    board.consultants.insert(card.id.clone(), card.clone());
    card
}

/// A card as the board draws it, with what its brain says.
fn face(record: &BoardConsultant, found: &[Consultant], folder: &Path) -> ConsultantCard {
    let consultant = found.iter().find(|c| c.name == record.name);
    ConsultantCard {
        id: record.id.clone(),
        name: record.name.clone(),
        x: record.x,
        y: record.y,
        owner: consultant.and_then(|c| c.owner.clone()),
        topics: consultant.and_then(|c| c.ask_me_about.clone()),
        brain: brain_doc_path(&brain_path(folder, &record.name)),
        review: Vec::new(),
        week: nodus_domain::ConsultWeek::default(),
        recent: Vec::new(),
    }
}

/// CONS-082: who consulted, as its card is titled, a ticket's session with
/// its ticket's number first when its title doesn't start with it:
/// `T-61 Settings sheet`.
pub fn asker_title(card: &nodus_domain::SessionCard, tickets: &[nodus_domain::BoardTicket]) -> String {
    let title = crate::cards::card_title(card);
    let number = card
        .node
        .ticket()
        .and_then(|id| tickets.iter().find(|t| t.id == id))
        .map(nodus_domain::BoardTicket::label);
    match number {
        Some(number) if !title.starts_with(&number) => format!("{number} {title}"),
        _ => title,
    }
}

/// CONS-056: where a consultant's brain goes on the board, right of its
/// card, or below it, at the nearest free spot.
pub fn brain_spot(board: &BoardState, card: &BoardConsultant) -> Point {
    let obstacles = obstacles(board, None);
    let anchor = nodus_domain::Rect {
        x: card.x,
        y: card.y,
        w: BoardConsultant::W,
        h: BoardConsultant::H,
    };
    let size = Size {
        w: nodus_domain::BoardDoc::W,
        h: nodus_domain::BoardDoc::H,
    };
    find_spot_beside(anchor, size, &obstacles, Some(dock_rect(board.archive)), GAP)
}

impl Board {
    /// Consultants are read from `user_data`'s `consultants` folder: on the
    /// app's own boards, never a server's (CONS-017).
    pub fn with_consultants(mut self, user_data: PathBuf) -> Self {
        self.consultants = Some(user_data);
        self
    }

    /// A project's consultants' folder, when they're read here.
    pub fn consultants_folder(&self, project_id: &str) -> Option<PathBuf> {
        consultants_folder(self.consultants.as_deref()?, project_id)
    }

    /// CONS-050: the board's consultants' cards, kept in step with its
    /// folder, as the board shows them. Run as a board loads.
    pub(crate) fn sync_consultant_cards(&self, project_id: &str, board: &mut BoardState) -> Vec<ConsultantCard> {
        let Some(folder) = self.consultants_folder(project_id) else {
            return Vec::new();
        };
        let found = read_consultants(&folder);
        sync_consultants(board, &found, self.now());
        let mut cards: Vec<&BoardConsultant> = board.consultants.values().collect();
        cards.sort_by(|a, b| a.created_at.total_cmp(&b.created_at));
        cards.into_iter().map(|c| face(c, &found, &folder)).collect()
    }

    /// CONS-060: the consultations going on now: for each running Claude
    /// card on the board, the consultants its chat is consulting, read as
    /// the chat reads them. Nothing while the board has no consultants.
    /// CONS-080: also the consultations that got an answer since the last
    /// read, each with its session and its card's title (CONS-082), for
    /// the consultants' logs.
    pub(crate) fn live_consults(
        &self,
        cards: &[nodus_domain::SessionCard],
        tickets: &[nodus_domain::BoardTicket],
        repo_path: &str,
        consultants: &[ConsultantCard],
    ) -> (Vec<BoardConsult>, Vec<(String, String, nodus_transcripts::Answered)>) {
        let mut out = Vec::new();
        let mut answered = Vec::new();
        for card in cards {
            let node = &card.node;
            let folder = node.worktree().map_or_else(|| repo_path.to_owned(), |w| w.path);
            let running = !consultants.is_empty()
                && !node.archived
                && node.kind != Some(SessionKind::Terminal)
                && self.sessions.is_live(&node.session_id);
            if !running {
                self.transcripts.forget_consulting(&folder, &node.session_id);
                continue;
            }
            let read = self.transcripts.consulting_now(&folder, &node.session_id);
            for name in read.working {
                if consultants.iter().any(|c| c.name == name) {
                    out.push(BoardConsult {
                        session: node.session_id.clone(),
                        consultant: name,
                    });
                }
            }
            if !read.answered.is_empty() {
                let asker = asker_title(card, tickets);
                for answer in read.answered {
                    if consultants.iter().any(|c| c.name == answer.consult.consultant) {
                        answered.push((node.session_id.clone(), asker.clone(), answer));
                    }
                }
            }
        }
        (out, answered)
    }

    /// CONS-051, CONS-052: New › Consultant…: makes the consultant in the
    /// data folder and its card, its top left at `at` (moved to the nearest
    /// free spot). Gives the card, and its brain, to open.
    pub fn create_consultant(
        &self,
        project_id: &str,
        name: &str,
        owner: &str,
        topics: &str,
        at: Option<Point>,
    ) -> Result<ConsultantCard, ConsultantError> {
        let folder = self.consultants_folder(project_id).ok_or(ConsultantError::NotHere)?;
        let name = consultant_name(name)?;
        let full = self.store.read(|state| {
            state
                .board(project_id)
                .is_some_and(|b| b.consultants.values().count() >= BoardConsultant::MAX)
        });
        if full {
            return Err(ConsultantError::TooMany);
        }
        make_consultant(&folder, &name, owner, topics)?;
        let now = self.now();
        let card = self.store.update(|state| {
            let board = state.board_mut(project_id);
            // A card the folder's consultant already had, from a board
            // loaded meanwhile, moves to where it was asked for.
            let spot = place_consultant(board, at);
            if let Some(card) = board.consultants.values_mut().find(|c| c.name == name) {
                (card.x, card.y) = (spot.x, spot.y);
                return card.clone();
            }
            add_card(board, &name, spot, now)
        });
        self.events.emit(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
        Ok(face(&card, &read_consultants(&folder), &folder))
    }

    /// A consultant's card, by id.
    pub fn consultant(&self, project_id: &str, id: &str) -> Option<BoardConsultant> {
        self.store
            .read(|state| state.board(project_id)?.consultants.get(id).cloned())
    }

    /// CONS-054: consultants' cards dragged to new spots.
    pub fn move_consultants(&self, project_id: &str, moved: &[(String, f64, f64)]) {
        self.store.update(|state| {
            let board = state.board_mut(project_id);
            for (id, x, y) in moved {
                if let Some(card) = board.consultants.get_mut(id) {
                    (card.x, card.y) = (js::round(*x), js::round(*y));
                }
            }
        });
        self.events.emit(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
    }

    /// CONS-058: Delete consultant…: its folder put away ([`put_away`]),
    /// its card and its brain's doc cards gone. Gives the docs that went.
    pub fn delete_consultant(&self, project_id: &str, id: &str) -> Result<Vec<String>, ConsultantError> {
        let user_data = self.consultants.clone().ok_or(ConsultantError::NotHere)?;
        let card = self.consultant(project_id, id).ok_or(ConsultantError::Gone)?;
        put_away(&user_data, project_id, &card.name, self.now())?;
        let brain = self
            .consultants_folder(project_id)
            .map(|f| brain_doc_path(&brain_path(&f, &card.name)));
        let docs: Vec<String> = self.store.read(|state| {
            state
                .board(project_id)
                .map(|b| {
                    b.docs
                        .values()
                        .filter(|d| Some(&d.path) == brain.as_ref())
                        .map(|d| d.id.clone())
                        .collect()
                })
                .unwrap_or_default()
        });
        self.store.update(|state| {
            state.board_mut(project_id).consultants.shift_remove(id);
        });
        self.events.emit(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
        Ok(docs)
    }

    /// CONS-056: Edit brain: the brain's doc card, put beside the
    /// consultant's card when the board hasn't one for it yet.
    pub fn put_brain_doc(&self, project_id: &str, id: &str) -> Result<crate::docs::PutDoc, ConsultantError> {
        let folder = self.consultants_folder(project_id).ok_or(ConsultantError::NotHere)?;
        let card = self.consultant(project_id, id).ok_or(ConsultantError::Gone)?;
        let path = brain_doc_path(&brain_path(&folder, &card.name));
        let now = self.now();
        let put = self.store.update(|state| {
            let board = state.board_mut(project_id);
            let at = brain_spot(board, &card);
            crate::docs::put_doc(board, &path, at, None, now)
        });
        let put = put.map_err(|err| ConsultantError::Failed(err.to_string()))?;
        self.events.emit(Event::BoardChanged {
            project_id: project_id.to_owned(),
        });
        Ok(put)
    }

    /// CONS-070: Ask on a consultant's card: a new session beside the card,
    /// `Ask <title>`, that runs as a fresh copy of its agent (marked
    /// `consultantOf`, which its launch reads).
    pub async fn ask_consultant(
        &self,
        project_id: &str,
        id: &str,
        launcher: &dyn crate::Launcher,
    ) -> Result<nodus_domain::SessionCard, ConsultantError> {
        if self.consultants.is_none() {
            return Err(ConsultantError::NotHere);
        }
        let card = self.consultant(project_id, id).ok_or(ConsultantError::Gone)?;
        let spot = self.consultant_chat_spot(project_id, &card);
        let opts = nodus_domain::CreateSessionOptions {
            x: spot.x,
            y: spot.y,
            name: Some(format!("Ask {}", consultant_title(&card.name))),
            ..nodus_domain::CreateSessionOptions::default()
        };
        let name = card.name.clone();
        self.create_session_with(project_id, &opts, None, launcher, &move |_, node| {
            node.set_consultant_of(Some(&name));
        })
        .await
        .map_err(|err| ConsultantError::Failed(err.to_string()))
    }

    /// CONS-070: where a chat with a consultant goes: beside its card.
    pub fn consultant_chat_spot(&self, project_id: &str, card: &BoardConsultant) -> Point {
        self.store.read(|state| {
            let Some(board) = state.board(project_id) else {
                return Point { x: card.x, y: card.y };
            };
            let obstacles = obstacles(board, None);
            let anchor = nodus_domain::Rect {
                x: card.x,
                y: card.y,
                w: BoardConsultant::W,
                h: BoardConsultant::H,
            };
            let size = crate::geometry::card_size(None);
            find_spot_beside(anchor, size, &obstacles, Some(dock_rect(board.archive)), GAP)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn a_description_survives_a_brain_without_its_lines() {
        let bare = Consultant {
            name: "security".into(),
            owner: None,
            ask_me_about: None,
        };
        assert!(
            bare.description()
                .contains("written by one of this project's people. Ask me about: security.")
        );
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
    fn cons_051_a_typed_name_becomes_a_folders() {
        assert_eq!(consultant_name("UX").as_deref(), Ok("ux"));
        assert_eq!(consultant_name("  API   design ").as_deref(), Ok("api-design"));
        assert_eq!(consultant_name("copy_writing").as_deref(), Ok("copy-writing"));
        assert_eq!(consultant_name(" "), Err(ConsultantError::NoName));
        for bad in ["UX!", "-ux", "ux/..", "ü", &"a".repeat(51)] {
            assert_eq!(consultant_name(bad), Err(ConsultantError::BadName), "{bad}");
        }
    }

    #[test]
    fn cons_052_a_new_brain_has_its_two_lines_and_a_place_to_write() {
        assert_eq!(
            brain_text("ux", " Saleem ", "UI, layout,\ncopy"),
            format!("Owner: Saleem\nAsk me about: UI, layout, copy\n\n# How we do UX here\n\n{BRAIN_PROMPT}\n")
        );
        let bare = brain_text("api-design", "", " ");
        assert!(bare.starts_with("Ask me about: API design\n\n# How we do API design here\n"));
        // What CONS-003 reads back.
        assert_eq!(brain_line(&bare, "Owner:"), None);
    }

    #[test]
    fn cons_051_058_makes_a_consultant_once_and_puts_one_away() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        let folder = consultants_folder(data, "p1").unwrap();
        let brain = make_consultant(&folder, "ux", "Saleem", "colour").unwrap();
        assert_eq!(brain, folder.join("ux/brain.md"));
        assert_eq!(
            read_consultants(&folder),
            [Consultant {
                name: "ux".into(),
                owner: Some("Saleem".into()),
                ask_me_about: Some("colour".into()),
            }]
        );
        assert_eq!(
            make_consultant(&folder, "ux", "Someone", "x"),
            Err(ConsultantError::Taken("UX".into()))
        );
        assert!(std::fs::read_to_string(&brain).unwrap().starts_with("Owner: Saleem\n"));
        assert_eq!(std::fs::read_to_string(folder.join("ux/lessons.md")).unwrap(), "");
        put_away(data, "p1", "ux", 1_800_000_000_000.0).unwrap();
        assert!(read_consultants(&folder).is_empty());
        assert!(data.join("consultants-deleted/p1/ux-1800000000000/brain.md").is_file());
        assert_eq!(put_away(data, "p1", "../x", 1.0), Err(ConsultantError::Gone));
    }

    #[test]
    fn cons_050_cards_follow_the_folder() {
        let mut board = BoardState::default();
        let ux = Consultant {
            name: "ux".into(),
            owner: None,
            ask_me_about: None,
        };
        let api = Consultant {
            name: "api".into(),
            ..ux.clone()
        };
        assert!(sync_consultants(&mut board, &[ux.clone(), api.clone()], 5.0));
        let names: Vec<&str> = board.consultants.values().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ux", "api"]);
        let (a, b) = {
            let cards: Vec<&BoardConsultant> = board.consultants.values().collect();
            (cards[0].rect(), cards[1].rect())
        };
        let apart = a.x + a.w <= b.x || b.x + b.w <= a.x || a.y + a.h <= b.y || b.y + b.h <= a.y;
        assert!(apart, "each at a free spot");
        assert!(!sync_consultants(&mut board, &[ux.clone(), api], 6.0), "nothing new");
        assert!(sync_consultants(&mut board, &[ux], 7.0));
        let names: Vec<&str> = board.consultants.values().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ux"], "a card goes with its consultant");
    }
}
