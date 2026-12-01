//! Doc cards on the board (spec 24): putting a file's card up, or finding
//! the one it has, moving and opening it, and taking it off. The file is
//! never touched here; the core reads and follows it.

use std::path::{Component, Path, PathBuf};

use nodus_domain::{BoardDoc, Rect, is_markdown, js};
use nodus_store::BoardState;
use serde::Deserialize;
use serde_json::Map;

use crate::geometry::{GAP, Point, Size, card_size, dock_rect, find_free_spot, find_spot_beside};
use crate::notes::{active_cards, obstacles, rightmost_card};
use crate::{Board, BoardError};

/// DOC-031: the bounds of an open doc's text, once resized.
pub const DOC_MIN_W: f64 = 420.0;
pub const DOC_MAX_W: f64 = 2400.0;
pub const DOC_MIN_H: f64 = 320.0;
pub const DOC_MAX_H: f64 = 1800.0;

const DOC_SIZE: Size = Size {
    w: BoardDoc::W,
    h: BoardDoc::H,
};

/// DOC-006, DOC-135: what every doc command and tool says on a server's board.
pub const NOT_ON_SERVERS: &str = "Docs aren’t on server boards yet";

/// Why a doc couldn't be put up or changed, in the words the window shows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DocError {
    #[error("path is required")]
    NoPath,
    /// DOC-005.
    #[error("{0} isn’t a markdown file (.md)")]
    NotMarkdown(String),
    /// DOC-005.
    #[error("{0} is outside this project")]
    Outside(String),
    /// DOC-001.
    #[error("That path is too long")]
    TooLong,
    /// DOC-001.
    #[error("This board already has 200 docs")]
    TooMany,
    /// DOC-004.
    #[error("That doc is gone")]
    Gone,
}

/// Whether a doc's card was put up just now, or was there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocCard {
    New,
    Existing,
}

impl DocCard {
    /// As the tools answer it (DOC-130): `new` or `existing`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
        }
    }
}

/// A file's card, as [`Board::put_doc`] leaves it.
#[derive(Debug, Clone, PartialEq)]
pub struct PutDoc {
    pub doc: BoardDoc,
    pub card: DocCard,
}

/// What `docs:change` may change about a doc (DOC-004).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct DocPatch {
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default)]
    pub w: Option<f64>,
    #[serde(default)]
    pub h: Option<f64>,
    #[serde(default)]
    pub expanded: Option<bool>,
}

/// `path`'s parts with `.` and `..` worked out, none for one that climbs
/// above where it starts.
fn lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(name) => out.push(name),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// The real place of a path that may not be there yet: its nearest
/// ancestor that is, symbolic links resolved, and the rest after it.
fn resolved(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = std::fs::canonicalize(at) {
            return Some(rest.iter().rev().fold(real, |p, name| p.join(name)));
        }
        rest.push(at.file_name()?.to_owned());
        at = at.parent()?;
    }
}

/// DOC-005: a doc's path as a board keeps it, relative to the project's
/// `folder` with `/` between its parts: a relative path as given, or an
/// absolute one inside the folder. It must name a markdown file and stay
/// inside the folder, `..` and symbolic links included.
pub fn doc_path(folder: &Path, given: &str) -> Result<String, DocError> {
    let given = js::trim(given);
    if given.is_empty() {
        return Err(DocError::NoPath);
    }
    let outside = || DocError::Outside(given.to_owned());
    let as_given = Path::new(given);
    let relative = if as_given.is_absolute() {
        inside(folder, as_given).ok_or_else(outside)?
    } else {
        lexical(as_given).ok_or_else(outside)?
    };
    let parts: Vec<String> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let path = parts.join("/");
    if path.is_empty() {
        return Err(outside());
    }
    if !is_markdown(&path) {
        return Err(DocError::NotMarkdown(given.to_owned()));
    }
    if js::utf16_len(&path) > BoardDoc::MAX_PATH {
        return Err(DocError::TooLong);
    }
    // Symbolic links on the way may lead out of the folder.
    if let (Ok(real_folder), Some(real)) = (std::fs::canonicalize(folder), resolved(&folder.join(&relative)))
        && (!real.starts_with(&real_folder) || real == real_folder)
    {
        return Err(outside());
    }
    Ok(path)
}

/// An absolute path's place in `dir`, relative to it: as written, or with
/// either's symbolic links resolved. None for one outside it.
fn inside(dir: &Path, abs: &Path) -> Option<PathBuf> {
    let real_dir = std::fs::canonicalize(dir).ok();
    let p = lexical_absolute(abs)?;
    p.strip_prefix(dir)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            real_dir
                .as_deref()
                .and_then(|d| p.strip_prefix(d).ok())
                .map(Path::to_path_buf)
        })
        .or_else(|| resolved(&p).and_then(|r| r.strip_prefix(real_dir.as_deref()?).ok().map(Path::to_path_buf)))
}

/// DOC-005 for a session's board tools: as [`doc_path`], but an absolute
/// path inside the session's own `worktree` (SESS-217) is taken as its
/// path relative to that, so a session in a worktree writes and opens docs
/// in the user's checkout.
pub fn session_doc_path(folder: &Path, worktree: Option<&Path>, given: &str) -> Result<String, DocError> {
    let as_given = Path::new(js::trim(given));
    if let Some(worktree) = worktree
        && as_given.is_absolute()
        && let Some(relative) = inside(worktree, as_given).filter(|r| !r.as_os_str().is_empty())
    {
        let parts: Vec<String> = relative
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        return doc_path(folder, &parts.join("/"));
    }
    doc_path(folder, given)
}

/// An absolute path with `.` and `..` worked out.
fn lexical_absolute(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    Some(out)
}

/// The doc that holds `path` on a board, if one does (DOC-001).
pub fn doc_of_path<'a>(board: &'a BoardState, path: &str) -> Option<&'a BoardDoc> {
    board.docs.values().find(|d| d.path == path)
}

/// Where a new doc goes: `at` (its top left), moved to the nearest spot
/// clear of what's on the board and the dock (NOTE-005).
pub fn place_doc(board: &BoardState, at: Point) -> Point {
    let obstacles = obstacles(board, None);
    let at = Point {
        x: js::round(at.x),
        y: js::round(at.y),
    };
    let spot = find_free_spot(at, &obstacles, Some(dock_rect(board.archive)), DOC_SIZE);
    Point {
        x: js::round(spot.x),
        y: js::round(spot.y),
    }
}

/// DOC-133: where a session's doc goes: under the newest doc it put up,
/// else beside its card, else right of the rightmost card, else right of
/// the dock (NOTE-006 (3)…(5)); each moved to the nearest free spot. A
/// session without a card here (a run, a brain, an inside session, a
/// rail's session) puts its docs beside the rightmost card.
pub fn session_doc_spot(board: &BoardState, from: &str) -> Point {
    let obstacles = obstacles(board, None);
    let dock = dock_rect(board.archive);
    // The newest; on a tie, the first put up.
    let last = board
        .docs
        .values()
        .filter(|d| d.from.as_deref() == Some(from))
        .fold(None, |a: Option<&BoardDoc>, b| match a {
            Some(a) if a.created_at >= b.created_at => Some(a),
            _ => Some(b),
        });
    if let Some(last) = last {
        let under = Point {
            x: last.x,
            y: last.y + BoardDoc::H + GAP,
        };
        return find_free_spot(under, &obstacles, Some(dock), DOC_SIZE);
    }
    if let Some(card) = active_cards(board).find(|n| n.session_id == from) {
        let size = card_size(Some(card));
        let anchor = Rect {
            x: card.x,
            y: card.y,
            w: size.w,
            h: size.h,
        };
        return find_spot_beside(anchor, DOC_SIZE, &obstacles, Some(dock), GAP);
    }
    let preferred = match rightmost_card(board) {
        Some(card) => Point {
            x: card.x + card_size(Some(card)).w + GAP,
            y: card.y,
        },
        None => Point {
            x: dock.x + dock.w + 80.0,
            y: dock.y,
        },
    };
    find_free_spot(preferred, &obstacles, Some(dock), DOC_SIZE)
}

/// Puts a file's card on a board in hand (DOC-001, DOC-005), or finds the
/// one it has. `path` is already as [`doc_path`] gives it.
pub fn put_doc(
    board: &mut BoardState,
    path: &str,
    at: Point,
    from: Option<&str>,
    now: f64,
) -> Result<PutDoc, DocError> {
    if let Some(doc) = doc_of_path(board, path) {
        return Ok(PutDoc {
            doc: doc.clone(),
            card: DocCard::Existing,
        });
    }
    if board.docs.values().count() >= BoardDoc::MAX {
        return Err(DocError::TooMany);
    }
    let spot = place_doc(board, at);
    let doc = BoardDoc {
        id: uuid::Uuid::new_v4().to_string(),
        path: path.to_owned(),
        x: spot.x,
        y: spot.y,
        expanded: None,
        w: None,
        h: None,
        session_id: None,
        from: from.filter(|f| !f.is_empty()).map(str::to_owned),
        created_at: now,
        extra: Map::new(),
    };
    board.docs.insert(doc.id.clone(), doc.clone());
    Ok(PutDoc {
        doc,
        card: DocCard::New,
    })
}

/// `docs:change` on a board in hand: moved (rounded), opened or folded,
/// resized within bounds (DOC-001, DOC-031).
pub fn change_doc(board: &mut BoardState, id: &str, patch: &DocPatch) -> Result<BoardDoc, DocError> {
    let doc = board.docs.get_mut(id).ok_or(DocError::Gone)?;
    patch_doc(doc, patch);
    Ok(doc.clone())
}

/// A patch on a doc in hand: its spot rounded, its open size rounded and
/// kept within DOC-001's bounds, `expanded` left out unless it's open.
pub fn patch_doc(doc: &mut BoardDoc, patch: &DocPatch) {
    let finite = |v: Option<f64>| v.filter(|n| n.is_finite());
    if let Some(x) = finite(patch.x) {
        doc.x = js::round(x);
    }
    if let Some(y) = finite(patch.y) {
        doc.y = js::round(y);
    }
    if let Some(w) = finite(patch.w) {
        doc.w = Some(js::round(w.clamp(DOC_MIN_W, DOC_MAX_W)));
    }
    if let Some(h) = finite(patch.h) {
        doc.h = Some(js::round(h.clamp(DOC_MIN_H, DOC_MAX_H)));
    }
    if let Some(expanded) = patch.expanded {
        doc.expanded = expanded.then_some(true);
    }
}

/// DOC-027: takes docs off a board in hand, with the links and group places
/// they held. Their files stay as they are.
pub fn remove_docs(board: &mut BoardState, ids: &[String]) -> Vec<BoardDoc> {
    let gone: Vec<BoardDoc> = ids.iter().filter_map(|id| board.docs.shift_remove(id)).collect();
    if !gone.is_empty() {
        crate::shapes::prune_links(board);
        crate::frames::prune_groups(board);
    }
    gone
}

impl Board {
    /// The project's folder, where its docs' paths start (SESS-119).
    pub fn doc_folder(&self, project_id: &str) -> Result<PathBuf, BoardError> {
        Ok(PathBuf::from(self.project(project_id)?.repo_path))
    }

    /// The shared step every way in uses (DOC-064, DOC-070, DOC-130,
    /// DOC-132): puts the file's card on the board with its top left at
    /// `at`, moved to the nearest free spot, or, when the file has a card
    /// already, gives that one.
    pub fn put_doc(&self, project_id: &str, path: &str, at: Point, from: Option<&str>) -> Result<PutDoc, BoardError> {
        let path = doc_path(&self.doc_folder(project_id)?, path)?;
        let now = self.now();
        Ok(self
            .store
            .update(|state| put_doc(state.board_mut(project_id), &path, at, from, now))?)
    }

    /// DOC-005 for a session's board tools: `given` as the board keeps
    /// docs' paths, an absolute path in the session's own worktree taken as
    /// the same path in the user's checkout.
    pub fn session_doc_path(&self, project_id: &str, session_id: &str, given: &str) -> Result<String, BoardError> {
        let folder = self.doc_folder(project_id)?;
        let worktree = self.store.read(|state| {
            state
                .board(project_id)
                .and_then(|b| b.nodes.get(session_id))
                .and_then(nodus_domain::BoardNode::worktree)
                .map(|w| PathBuf::from(w.path))
        });
        Ok(session_doc_path(&folder, worktree.as_deref(), given)?)
    }

    /// DOC-130, DOC-132: puts the card of the file at `path` (as
    /// [`Board::session_doc_path`] gives it) up for session `from`, where
    /// DOC-133 says, or gives the card the file has.
    pub fn put_session_doc(&self, project_id: &str, path: &str, from: &str) -> Result<PutDoc, BoardError> {
        self.project(project_id)?;
        let now = self.now();
        Ok(self.store.update(|state| {
            let board = state.board_mut(project_id);
            let at = session_doc_spot(board, from);
            put_doc(board, path, at, Some(from), now)
        })?)
    }

    /// `docs:change` (DOC-004).
    pub fn change_doc(&self, project_id: &str, id: &str, patch: &DocPatch) -> Result<BoardDoc, BoardError> {
        self.project(project_id)?;
        Ok(self
            .store
            .update(|state| change_doc(state.board_mut(project_id), id, patch))?)
    }

    /// `docs:remove` (DOC-027): the cards go; the files stay.
    pub fn remove_docs(&self, project_id: &str, ids: &[String]) -> Vec<BoardDoc> {
        self.store.update(|state| remove_docs(state.board_mut(project_id), ids))
    }

    /// A doc on the board, by id.
    pub fn doc(&self, project_id: &str, id: &str) -> Option<BoardDoc> {
        self.store
            .read(|state| state.board(project_id).and_then(|b| b.docs.get(id).cloned()))
    }

    /// The board's docs, oldest first.
    pub fn docs(&self, project_id: &str) -> Vec<BoardDoc> {
        let mut docs: Vec<BoardDoc> = self
            .store
            .read(|state| state.board(project_id).map(|b| b.docs.values().cloned().collect()))
            .unwrap_or_default();
        docs.sort_by(|a, b| {
            a.created_at
                .partial_cmp(&b.created_at)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        docs
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodus_domain::{BoardLink, LinkEnd};

    fn at(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    #[test]
    fn doc_005_keeps_paths_relative_and_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("repo");
        std::fs::create_dir_all(folder.join("docs/specs")).unwrap();
        let ok = |given: &str| doc_path(&folder, given);
        assert_eq!(ok("docs/specs/24.md").unwrap(), "docs/specs/24.md");
        assert_eq!(ok(" ./docs/../CLAUDE.md ").unwrap(), "CLAUDE.md");
        assert_eq!(
            ok("new/folder/intent.MD").unwrap(),
            "new/folder/intent.MD",
            "it needn't be there yet"
        );
        let abs = folder.join("docs/a.markdown");
        assert_eq!(ok(abs.to_str().unwrap()).unwrap(), "docs/a.markdown");
        assert_eq!(ok("docs/a.txt"), Err(DocError::NotMarkdown("docs/a.txt".into())));
        assert_eq!(ok("../other.md"), Err(DocError::Outside("../other.md".into())));
        let elsewhere = dir.path().join("other.md");
        assert_eq!(
            ok(elsewhere.to_str().unwrap()),
            Err(DocError::Outside(elsewhere.to_string_lossy().into_owned()))
        );
        assert_eq!(ok("  "), Err(DocError::NoPath));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path(), folder.join("out")).unwrap();
            assert_eq!(ok("out/x.md"), Err(DocError::Outside("out/x.md".into())));
        }
        let long = format!("{}x.md", "a/".repeat(600));
        assert_eq!(ok(&long), Err(DocError::TooLong));
    }

    #[test]
    fn doc_001_a_board_holds_a_file_once() {
        let mut board = BoardState::default();
        let first = put_doc(&mut board, "docs/a.md", at(1000.4, 600.6), None, 5.0).unwrap();
        assert_eq!(first.card, DocCard::New);
        assert_eq!((first.doc.x, first.doc.y, first.doc.created_at), (1000.0, 601.0, 5.0));
        assert_eq!(first.doc.id.len(), 36);
        assert_eq!(first.doc.id, first.doc.id.to_lowercase());
        let again = put_doc(&mut board, "docs/a.md", at(0.0, 0.0), Some("s1"), 9.0).unwrap();
        assert_eq!(
            again,
            PutDoc {
                doc: first.doc.clone(),
                card: DocCard::Existing
            }
        );
        assert_eq!(board.docs.values().count(), 1);
        // The next goes clear of the first.
        let second = put_doc(&mut board, "docs/b.md", at(1000.0, 600.0), Some("s1"), 6.0).unwrap();
        assert!(!Rect::eq(&second.doc.rect(), &first.doc.rect()));
        assert!(!crate::geometry::intersects(second.doc.rect(), first.doc.rect(), 0.0));
        assert_eq!(second.doc.from.as_deref(), Some("s1"));
    }

    #[test]
    fn doc_001_keeps_at_most_200() {
        let mut board = BoardState::default();
        for i in 0..200 {
            put_doc(&mut board, &format!("d{i}.md"), at(0.0, 0.0), None, 1.0).unwrap();
        }
        assert_eq!(
            put_doc(&mut board, "one-more.md", at(0.0, 0.0), None, 1.0),
            Err(DocError::TooMany)
        );
        assert_eq!(
            put_doc(&mut board, "d7.md", at(0.0, 0.0), None, 1.0).unwrap().card,
            DocCard::Existing
        );
    }

    #[test]
    fn doc_004_changes_where_it_is_and_its_open_size() {
        let mut board = BoardState::default();
        let id = put_doc(&mut board, "a.md", at(2000.0, 2000.0), None, 1.0)
            .unwrap()
            .doc
            .id;
        let patch = DocPatch {
            x: Some(10.6),
            y: Some(f64::NAN),
            w: Some(9000.0),
            h: Some(100.0),
            expanded: Some(true),
        };
        let doc = change_doc(&mut board, &id, &patch).unwrap();
        assert_eq!(
            (doc.x, doc.y, doc.w, doc.h, doc.expanded),
            (11.0, 2000.0, Some(2400.0), Some(320.0), Some(true))
        );
        let folded = change_doc(
            &mut board,
            &id,
            &DocPatch {
                expanded: Some(false),
                ..DocPatch::default()
            },
        )
        .unwrap();
        assert_eq!(folded.expanded, None);
        assert_eq!(
            change_doc(&mut board, "nope", &DocPatch::default()),
            Err(DocError::Gone)
        );
    }

    #[test]
    fn doc_027_removing_a_card_takes_its_links_and_group_place() {
        let mut board = BoardState::default();
        let a = put_doc(&mut board, "a.md", at(2000.0, 2000.0), None, 1.0)
            .unwrap()
            .doc
            .id;
        let b = put_doc(&mut board, "b.md", at(2400.0, 2000.0), None, 1.0)
            .unwrap()
            .doc
            .id;
        let c = put_doc(&mut board, "c.md", at(2800.0, 2000.0), None, 1.0)
            .unwrap()
            .doc
            .id;
        assert!(crate::shapes::holds(&board, &a));
        assert_eq!(
            crate::shapes::item_rect(&board, &a),
            Some(board.docs.get(&a).unwrap().rect())
        );
        crate::shapes::save_links(
            &mut board,
            &[BoardLink {
                id: "l1".into(),
                from: LinkEnd::on(a.clone()),
                to: LinkEnd::on(b.clone()),
                color: nodus_domain::InkColor::Graphite,
                label: String::new(),
                by: None,
                transfer: None,
                created_at: 1.0,
                style: Default::default(),
                extra: Map::new(),
            }],
            1.0,
        );
        crate::frames::save_groups(
            &mut board,
            &[nodus_domain::BoardGroup {
                id: "g1".into(),
                members: vec![a.clone(), b.clone(), c.clone()],
                created_at: 1.0,
                extra: Map::new(),
            }],
            1.0,
        );
        assert_eq!(board.links.values().count(), 1, "docs hold links");
        assert_eq!(
            board.groups.values().next().unwrap().members.len(),
            3,
            "and join groups"
        );
        let gone = remove_docs(&mut board, std::slice::from_ref(&a));
        assert_eq!(gone.len(), 1);
        assert!(board.links.values().next().is_none());
        assert_eq!(board.groups.values().next().unwrap().members, [b, c]);
    }

    #[test]
    fn doc_005_a_sessions_worktree_path_is_taken_as_the_users_checkouts() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("repo");
        // Claude Code's worktrees sit inside the checkout (SESS-217).
        let worktree = folder.join(".claude/worktrees/w1");
        std::fs::create_dir_all(&worktree).unwrap();
        let in_worktree = worktree.join("docs/work/billing/spec.md");
        assert_eq!(
            session_doc_path(&folder, Some(&worktree), in_worktree.to_str().unwrap()).unwrap(),
            "docs/work/billing/spec.md"
        );
        assert_eq!(
            session_doc_path(&folder, None, in_worktree.to_str().unwrap()).unwrap(),
            ".claude/worktrees/w1/docs/work/billing/spec.md",
            "without its worktree it's a path in the folder like any other"
        );
        assert_eq!(
            session_doc_path(&folder, Some(&worktree), "docs/plan.md").unwrap(),
            "docs/plan.md"
        );
        let abs = folder.join("CLAUDE.md");
        assert_eq!(
            session_doc_path(&folder, Some(&worktree), abs.to_str().unwrap()).unwrap(),
            "CLAUDE.md"
        );
        assert_eq!(
            session_doc_path(&folder, Some(&worktree), worktree.join("a.txt").to_str().unwrap()),
            Err(DocError::NotMarkdown("a.txt".into()))
        );
    }

    fn card(id: &str, x: f64, y: f64) -> nodus_domain::BoardNode {
        serde_json::from_value(
            serde_json::json!({ "sessionId": id, "x": x, "y": y, "archived": false, "createdAt": 1 }),
        )
        .unwrap()
    }

    #[test]
    fn doc_133_a_sessions_docs_go_beside_its_card_then_one_under_another() {
        let mut board = BoardState::default();
        board.nodes.insert("s1".into(), card("s1", 2000.0, 2000.0));
        board.nodes.insert("s2".into(), card("s2", 4000.0, 2000.0));
        let card_rect = crate::shapes::item_rect(&board, "s1").unwrap();
        let first = session_doc_spot(&board, "s1");
        assert_eq!(
            (first.x, first.y),
            (card_rect.x + card_rect.w + GAP, card_rect.y),
            "beside its card, lined up with it"
        );
        put_doc(&mut board, "docs/intent.md", first, Some("s1"), 1.0).unwrap();
        // Another session's doc doesn't count as this one's.
        let theirs = session_doc_spot(&board, "s2");
        put_doc(&mut board, "other.md", theirs, Some("s2"), 2.0).unwrap();
        let second = session_doc_spot(&board, "s1");
        assert_eq!((second.x, second.y), (first.x, first.y + BoardDoc::H + GAP));
        let spec = put_doc(&mut board, "docs/spec.md", second, Some("s1"), 3.0)
            .unwrap()
            .doc;
        assert_eq!((spec.x, spec.y), (second.x, second.y), "where it was put");
        let third = session_doc_spot(&board, "s1");
        assert_eq!(
            (third.x, third.y),
            (spec.x, spec.y + BoardDoc::H + GAP),
            "under the newest"
        );
    }

    #[test]
    fn doc_133_a_session_without_a_card_puts_its_docs_beside_the_rightmost_card() {
        let mut board = BoardState::default();
        let dock = dock_rect(board.archive);
        let empty = session_doc_spot(&board, "run");
        assert_eq!(
            (empty.x, empty.y),
            (dock.x + dock.w + 80.0, dock.y),
            "right of the dock"
        );
        board.nodes.insert("s1".into(), card("s1", 2000.0, 2000.0));
        board.nodes.insert("s2".into(), card("s2", 3000.0, 2400.0));
        let mut run = card("run", 0.0, 0.0);
        run.run_of = Some("a1".into());
        board.nodes.insert("run".into(), run);
        let s2 = crate::shapes::item_rect(&board, "s2").unwrap();
        let spot = session_doc_spot(&board, "run");
        assert_eq!((spot.x, spot.y), (s2.x + s2.w + GAP, s2.y));
    }

    #[test]
    fn doc_023_a_doc_is_an_obstacle_for_what_goes_up_next() {
        let mut board = BoardState::default();
        let doc = put_doc(&mut board, "a.md", at(2000.0, 2000.0), None, 1.0).unwrap().doc;
        assert!(obstacles(&board, None).contains(&doc.rect()));
    }
}
