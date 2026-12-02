//! `window.api.docs` (spec 24): doc cards, the markdown files they show, and
//! following those files as they change on disk. Docs aren't on a server's
//! board yet (DOC-006).

mod claude;
mod files;
mod tools;

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Weak};

use nodus_board::docs::{
    AddedDocs, DocCard, DocError, DocPatch, NOT_ON_SERVERS, NewDocKind, PutDoc, doc_path, new_doc_path, new_doc_text,
};
use nodus_board::geometry::Point;
use nodus_domain::{BoardDoc, DocAnchor, DocBy, DocComment, DocFile, SessionStatus, js};

use crate::error::OnChannel;
use crate::nodus::Inner;
use crate::{CommandError, CommandResult, Nodus};

pub use claude::DocAsked;
pub(crate) use claude::DocClaudes;
pub(crate) use files::DocFiles;
pub(crate) use tools::CoreDocTools;

/// DOC-004.
const GONE: &str = "That doc is gone";

/// What `docs:save` did (DOC-052, DOC-054).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DocSave {
    /// Written, the file modified at `mtime` (ms).
    Saved { mtime: f64 },
    /// The file wasn't what the edit started from (changed on disk, gone,
    /// or no longer text): nothing was written, and `ev:doc-file` brings
    /// what it is now.
    Changed,
}

/// `window.api.docs`.
pub struct DocsApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl DocsApi<'_> {
    /// DOC-006: every `docs:*` command fails on a server's board.
    fn local(&self, project_id: &str, channel: &'static str) -> CommandResult<()> {
        match self.nodus.route_project(project_id) {
            Some(_) => Err(CommandError::new(channel, NOT_ON_SERVERS)),
            None => Ok(()),
        }
    }

    /// `docs:put`, the step every way in shares (New doc, drops, the
    /// session tools): puts the file at `path` (DOC-005) on the board with
    /// its card's top left at `x`, `y`, moved to the nearest free spot, or,
    /// when the file has a card already, gives that one (`card: existing`)
    /// for the window to bring into view. The file needn't be there: its
    /// card says `File not found` until it is (DOC-056).
    pub async fn put(&self, project_id: &str, path: &str, x: f64, y: f64, from: Option<&str>) -> CommandResult<PutDoc> {
        self.local(project_id, "docs:put")?;
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let put = inner
                    .board
                    .put_doc(project_id, path, Point { x, y }, from)
                    .on("docs:put")?;
                if put.card == DocCard::New {
                    inner.follow_docs(project_id);
                }
                Ok(put)
            })
            .await
    }

    /// `docs:create` (DOC-062…DOC-064): New doc. Writes the new file, its
    /// folders made, an intent's template or a blank page's title, at
    /// `docs/work/<slug>/` (the slug stepping past files already there);
    /// never commits it. Its card goes with its top left at `x`, `y`,
    /// moved to the nearest free spot.
    pub async fn create(
        &self,
        project_id: &str,
        kind: NewDocKind,
        name: &str,
        x: f64,
        y: f64,
    ) -> CommandResult<BoardDoc> {
        const CHANNEL: &str = "docs:create";
        self.local(project_id, CHANNEL)?;
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                if js::trim(name).is_empty() {
                    return Err(DocError::NoName).on(CHANNEL);
                }
                let folder = inner.board.doc_folder(project_id).on(CHANNEL)?;
                let held: Vec<String> = inner.board.docs(project_id).into_iter().map(|d| d.path).collect();
                if held.len() >= BoardDoc::MAX {
                    return Err(DocError::TooMany).on(CHANNEL);
                }
                let path = new_doc_path(kind, name, |p| {
                    held.iter().any(|h| h == p) || folder.join(p).symlink_metadata().is_ok()
                });
                // Its folders may lead out of the project by a symbolic link.
                let path = doc_path(&folder, &path).on(CHANNEL)?;
                write_new(&folder.join(&path), &new_doc_text(kind, name))
                    .map_err(|err| CommandError::new(CHANNEL, format!("Couldn’t write {path}: {err}")))?;
                let put = inner
                    .board
                    .put_doc(project_id, &path, Point { x, y }, None)
                    .on(CHANNEL)?;
                inner.follow_docs(project_id);
                Ok(put.doc)
            })
            .await
    }

    /// `docs:add` (DOC-070, DOC-071): files dropped on the board, the first
    /// card's middle at `x`, `y`. Each markdown file in the project goes up
    /// (or gives the card it has); the rest are left out, with why.
    pub async fn add(&self, project_id: &str, paths: &[String], x: f64, y: f64) -> CommandResult<AddedDocs> {
        const CHANNEL: &str = "docs:add";
        self.local(project_id, CHANNEL)?;
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let added = inner.board.add_docs(project_id, paths, Point { x, y }).on(CHANNEL)?;
                if added.docs.iter().any(|d| d.card == DocCard::New) {
                    inner.follow_docs(project_id);
                }
                Ok(added)
            })
            .await
    }

    /// `docs:read` (DOC-004): the doc's file as the core last read it.
    pub async fn read(&self, project_id: &str, doc_id: &str) -> CommandResult<DocFile> {
        self.local(project_id, "docs:read")?;
        let inner = &self.nodus.inner;
        let doc = inner
            .board
            .doc(project_id, doc_id)
            .ok_or_else(|| CommandError::new("docs:read", GONE))?;
        let folder = inner.board.doc_folder(project_id).on("docs:read")?;
        Ok(inner.docs.file(project_id, &folder, &doc))
    }

    /// `docs:save` (DOC-052): the editor's text written into the file in
    /// the user's checkout, never committed, unless the file changed on
    /// disk since `base`, the text the edit started from (DOC-054).
    pub async fn save(&self, project_id: &str, doc_id: &str, text: &str, base: &str) -> CommandResult<DocSave> {
        self.save_now(project_id, doc_id, text, base)
    }

    /// [`Self::save`], written before it returns: for the app quitting
    /// (DOC-051), which can't wait on the core.
    pub fn save_now(&self, project_id: &str, doc_id: &str, text: &str, base: &str) -> CommandResult<DocSave> {
        const CHANNEL: &str = "docs:save";
        self.local(project_id, CHANNEL)?;
        let inner = &self.nodus.inner;
        let doc = inner
            .board
            .doc(project_id, doc_id)
            .ok_or_else(|| CommandError::new(CHANNEL, GONE))?;
        let folder = inner.board.doc_folder(project_id).on(CHANNEL)?;
        let saved = inner
            .docs
            .save(project_id, &folder, &doc, text, base)
            .map_err(|why| CommandError::new(CHANNEL, why))?;
        // DOC-114: its threads' lines kept where their words are now.
        if matches!(saved, DocSave::Saved { .. }) {
            inner.board.place_comments(project_id, doc_id, text);
        }
        Ok(saved)
    }

    /// `docs:comment` (DOC-110, DOC-112): a new thread on the words
    /// `anchor` holds, kept with the board, never in the file.
    pub async fn comment(
        &self,
        project_id: &str,
        doc_id: &str,
        anchor: &DocAnchor,
        text: &str,
    ) -> CommandResult<DocComment> {
        self.local(project_id, "docs:comment")?;
        self.nodus
            .inner
            .board
            .add_comment(project_id, doc_id, anchor, text)
            .on("docs:comment")
    }

    /// `docs:reply` (DOC-112): the user's reply at the end of a thread.
    pub async fn reply(
        &self,
        project_id: &str,
        doc_id: &str,
        comment_id: &str,
        text: &str,
    ) -> CommandResult<DocComment> {
        self.local(project_id, "docs:reply")?;
        self.nodus
            .inner
            .board
            .reply_to_comment(project_id, doc_id, comment_id, DocBy::You, text)
            .on("docs:reply")
    }

    /// `docs:resolve` (DOC-116): the thread goes.
    pub async fn resolve(&self, project_id: &str, doc_id: &str, comment_id: &str) -> CommandResult<()> {
        self.local(project_id, "docs:resolve")?;
        self.nodus
            .inner
            .board
            .resolve_comment(project_id, doc_id, comment_id)
            .on("docs:resolve")
    }

    /// DOC-052: whether git lists the doc's file as changed or untracked,
    /// for `Saved · not committed`. False when it's committed or ignored,
    /// when the project isn't a repository, and when git can't say.
    pub async fn uncommitted(&self, project_id: &str, doc_id: &str) -> bool {
        if self.nodus.route_project(project_id).is_some() {
            return false;
        }
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let (Some(doc), Ok(folder)) = (inner.board.doc(project_id, doc_id), inner.board.doc_folder(project_id))
                else {
                    return false;
                };
                let env = self.nodus.env().await;
                let args = [
                    "status",
                    "--porcelain",
                    "-z",
                    "--untracked-files=all",
                    "--",
                    doc.path.as_str(),
                ];
                inner
                    .git(&env)
                    .run(&folder, &args, 1 << 20)
                    .await
                    .is_ok_and(|res| res.code == 0 && !res.stdout.is_empty())
            })
            .await
    }

    /// `docs:change` (DOC-004): moved, opened or folded, resized.
    pub async fn change(&self, project_id: &str, doc_id: &str, patch: &DocPatch) -> CommandResult<BoardDoc> {
        self.local(project_id, "docs:change")?;
        self.nodus
            .inner
            .board
            .change_doc(project_id, doc_id, patch)
            .on("docs:change")
    }

    /// `docs:remove` (DOC-027): the cards go, with their links and group
    /// places, and their Claudes stop; the files stay as they are, and so
    /// do the Claudes' transcripts.
    pub async fn remove(&self, project_id: &str, doc_ids: &[String]) -> CommandResult<()> {
        self.local(project_id, "docs:remove")?;
        let inner = &self.nodus.inner;
        let gone = inner.board.remove_docs(project_id, doc_ids);
        inner.stop_doc_claudes(&gone);
        inner.follow_docs(project_id);
        Ok(())
    }

    /// `docs:restore` (DOC-139): removed cards back as they were, for ⌘Z,
    /// and their files followed again. The docs that came back.
    pub async fn restore(&self, project_id: &str, docs: &[BoardDoc]) -> CommandResult<Vec<BoardDoc>> {
        self.local(project_id, "docs:restore")?;
        let inner = &self.nodus.inner;
        let back = inner.board.restore_docs(project_id, docs).on("docs:restore")?;
        inner.follow_docs(project_id);
        Ok(back)
    }

    /// DOC-050: every doc's file read again, as the window gains focus, in
    /// case an event was missed. What changed arrives as `ev:doc-file`.
    pub async fn refresh(&self, project_id: &str) {
        if self.nodus.route_project(project_id).is_none() {
            self.nodus.inner.docs.refresh(project_id);
        }
    }
}

impl Inner {
    /// DOC-050: a local board's docs followed as the board has them now.
    pub(crate) fn follow_docs(&self, project_id: &str) {
        let Ok(folder) = self.board.doc_folder(project_id) else {
            return;
        };
        self.docs.follow(project_id, &folder, &self.board.docs(project_id));
    }

    /// DOC-053: who's changing this file: its doc's Claude while it works
    /// (`claude`, DOC-100), else the working session on the board whose
    /// edits include it, if one is.
    fn session_editing(&self, project_id: &str, abs: &Path) -> Option<String> {
        if self.doc_claude_writing(project_id, abs) {
            return Some(nodus_domain::DOC_BY_CLAUDE.to_owned());
        }
        let project = self.store.read(|state| state.project(project_id).cloned()).ok()?;
        let working: Vec<(String, String)> = self.store.read(|state| {
            state
                .board(project_id)
                .map(|board| {
                    nodus_board::notes::active_cards(board)
                        .filter(|n| self.status.status(&n.session_id) == SessionStatus::Working)
                        .map(|n| {
                            let folder = n.worktree().map_or_else(|| project.repo_path.clone(), |w| w.path);
                            (n.session_id.clone(), folder)
                        })
                        .collect()
                })
                .unwrap_or_default()
        });
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
        let abs = real(abs);
        working.into_iter().find_map(|(session_id, folder)| {
            let root = Path::new(&folder).ancestors().find(|dir| dir.join(".git").exists())?;
            let edited = self.board.transcripts().edited_files(&folder, &session_id);
            edited
                .iter()
                .any(|file| real(&root.join(file)) == abs)
                .then_some(session_id)
        })
    }
}

/// DOC-064: a new doc's file written, its folders made. One that appeared
/// meanwhile is never written over.
fn write_new(abs: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = abs.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(abs)?;
    file.write_all(text.as_bytes())
}

/// Who changed a doc's file, for the files' events (DOC-053).
pub(crate) fn editing_session(core: Weak<Inner>) -> files::Who {
    Arc::new(move |project_id: &str, abs: &Path| core.upgrade()?.session_editing(project_id, abs))
}
