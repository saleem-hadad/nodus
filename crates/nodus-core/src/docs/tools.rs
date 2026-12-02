//! What the board tools' `create_doc`, `open_doc`, `list_board` and
//! `change_board` ask of the core (DOC-130…DOC-134, TOOL-126): the docs'
//! files, as it follows them.

use std::collections::HashMap;
use std::sync::Weak;

use nodus_domain::{BoardDoc, DocFace};

use crate::nodus::Inner;

/// The doc tools' side in the core.
pub(crate) struct CoreDocTools(pub(crate) Weak<Inner>);

impl nodus_tools::DocTools for CoreDocTools {
    fn follow(&self, project_id: &str) {
        if let Some(core) = self.0.upgrade() {
            core.follow_docs(project_id);
        }
    }

    fn written(&self, project_id: &str, doc_id: &str, by: &str) {
        if let Some(core) = self.0.upgrade() {
            core.docs.written_by(project_id, doc_id, by);
        }
    }

    /// TOOL-126, as `docs:remove` does (DOC-027).
    fn removed(&self, project_id: &str, gone: &[BoardDoc]) {
        if let Some(core) = self.0.upgrade() {
            core.stop_doc_claudes(gone);
            core.follow_docs(project_id);
        }
    }

    fn faces(&self, project_id: &str) -> HashMap<String, DocFace> {
        let Some(core) = self.0.upgrade() else {
            return HashMap::new();
        };
        let Ok(folder) = core.board.doc_folder(project_id) else {
            return HashMap::new();
        };
        core.board
            .docs(project_id)
            .into_iter()
            .map(|doc| {
                let face = DocFace::read(&doc.path, &core.docs.file(project_id, &folder, &doc));
                (doc.id, face)
            })
            .collect()
    }
}
