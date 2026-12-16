//! `window.api.actions`: a project's buttons, Claude drafting one, and
//! copying one to another project (`actions:*` in `src/main/ipc.ts`). A
//! button is one project's (BTN-002).
//! An action runs through `sessions.create` with its `action_id`.

use std::path::PathBuf;
use std::sync::Weak;

use nodus_domain::{ActionDraft, ActionLists, ActionSchedule, BoardTile, ProjectAction};
use nodus_remote::Request;
use serde_json::Value;

use crate::error::OnChannel;
use crate::nodus::Inner;
use crate::{CommandResult, Nodus};

/// `window.api.actions`.
pub struct ActionsApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl ActionsApi<'_> {
    /// `actions:save` (ACT-001…ACT-015): adds an action to the project, or
    /// replaces the one with its id. `raw` is what the window sent, checked
    /// and trimmed as 0.9.4 does: `An action needs a prompt`, `Unknown
    /// project <id>`. A button ⌘Z brings back comes with its place as it
    /// was, `tile` (BTN-026).
    pub async fn save(&self, project_id: &str, raw: &Value) -> CommandResult<ActionLists> {
        if let Some(route) = self.nodus.route_project(project_id) {
            let (project_id, action) = (project_id.to_owned(), raw.clone());
            return route.call(Request::ActionsSave { project_id, action }).await;
        }
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let before = schedule_of(inner, project_id, raw);
                let lists = inner.actions.save(project_id, raw).on("actions:save")?;
                let id = raw.get("id").and_then(Value::as_str).unwrap_or_default();
                // BTN-026: a button brought back, with its place.
                let back = raw
                    .get("tile")
                    .and_then(|t| serde_json::from_value::<BoardTile>(t.clone()).ok())
                    .filter(|t| t.id == id);
                // SCHED-048: where the window asked a new button to go.
                let at = back.as_ref().map(|t| (id, t.x, t.y)).or_else(|| {
                    raw.get("tileAt")
                        .and_then(|at| Some((id, at.get("x")?.as_f64()?, at.get("y")?.as_f64()?)))
                });
                // BTN-001, SCHED-020: a new button gets its place, which
                // keeps its schedule's handling only while it has one, and a
                // schedule changed or resumed starts from now.
                inner.board.sync_tiles(project_id, at);
                if let Some(back) = &back {
                    inner.board.put_back_tile(project_id, back);
                }
                let after = lists
                    .project
                    .actions
                    .iter()
                    .flatten()
                    .find(|a| a.id == id)
                    .and_then(|a| a.schedule.clone())
                    .map(|s| ActionSchedule {
                        words: String::new(),
                        ..s
                    });
                if before != after {
                    inner.board.reset_tile(project_id, id);
                }
                Ok(lists)
            })
            .await
    }

    /// `actions:remove` (ACT-015): deletes one of the project's actions.
    pub async fn remove(&self, project_id: &str, action_id: &str) -> CommandResult<ActionLists> {
        if let Some(route) = self.nodus.route_project(project_id) {
            let (project_id, action_id) = (project_id.to_owned(), action_id.to_owned());
            return route.call(Request::ActionsRemove { project_id, action_id }).await;
        }
        self.nodus
            .on_core(async {
                let lists = self
                    .nodus
                    .inner
                    .actions
                    .remove(project_id, action_id)
                    .on("actions:remove")?;
                // BTN-001: its place goes with it.
                self.nodus.inner.board.sync_tiles(project_id, None);
                Ok(lists)
            })
            .await
    }

    /// `actions:copy` (BTN-005): copies one of the project's buttons to
    /// another project, where it gets a place beside the note pad (BTN-004)
    /// and its schedule is handled from now. On a server's board both are
    /// the server's projects. `Unknown project <id>`, `That button no longer
    /// exists`.
    pub async fn copy(&self, project_id: &str, action_id: &str, to_project_id: &str) -> CommandResult<ProjectAction> {
        if let Some(route) = self.nodus.route_project(project_id) {
            return route
                .call(Request::ActionsCopy {
                    project_id: project_id.to_owned(),
                    action_id: action_id.to_owned(),
                    to_project_id: to_project_id.to_owned(),
                })
                .await;
        }
        self.nodus
            .on_core(async {
                let inner = &self.nodus.inner;
                let copy = inner
                    .actions
                    .copy(project_id, action_id, to_project_id)
                    .on("actions:copy")?;
                inner.board.sync_tiles(to_project_id, None);
                Ok(copy)
            })
            .await
    }

    /// `actions:draft` (ACT-016…ACT-027): Claude turns a description into a
    /// name, icon and prompt, in the project's folder, once the login
    /// shell's environment is in.
    pub async fn draft(&self, project_id: &str, description: &str) -> CommandResult<ActionDraft> {
        if let Some(route) = self.nodus.route_project(project_id) {
            return route
                .call(Request::ActionsDraft {
                    project_id: project_id.to_owned(),
                    description: description.to_owned(),
                })
                .await;
        }
        self.nodus
            .on_core(async {
                const CHANNEL: &str = "actions:draft";
                let env = self.nodus.env().await;
                let repo = self
                    .nodus
                    .inner
                    .store
                    .read(|state| state.project(project_id).map(|p| PathBuf::from(&p.repo_path)))
                    .on(CHANNEL)?;
                nodus_actions::draft_action(&*self.nodus.inner.runner, &env, &repo, description)
                    .await
                    .on(CHANNEL)
            })
            .await
    }
}

/// 31 BTN-050: `create_button`'s draft and save, for the board tools'
/// handlers, on the paths the board's field takes (BTN-032).
pub(crate) struct CoreButtons(pub(crate) Weak<Inner>);

impl CoreButtons {
    fn nodus(&self) -> Result<Nodus, String> {
        self.0
            .upgrade()
            .map(|inner| Nodus { inner })
            .ok_or_else(|| "Nodus is closing".to_owned())
    }
}

impl nodus_tools::ButtonMaker for CoreButtons {
    fn draft<'a>(
        &'a self,
        project_id: &'a str,
        description: &'a str,
    ) -> nodus_tools::BoxFuture<'a, Result<ActionDraft, String>> {
        Box::pin(async move {
            let nodus = self.nodus()?;
            let draft = nodus.actions().draft(project_id, description).await;
            draft.map_err(|e| e.message().to_owned())
        })
    }

    fn save<'a>(&'a self, project_id: &'a str, raw: &'a Value) -> nodus_tools::BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let nodus = self.nodus()?;
            let saved = nodus.actions().save(project_id, raw).await;
            saved.map(|_| ()).map_err(|e| e.message().to_owned())
        })
    }
}

/// The schedule of the project's action that `raw` saves, before the save,
/// leaving out its words (SCHED-020).
fn schedule_of(inner: &Inner, project_id: &str, raw: &Value) -> Option<ActionSchedule> {
    let id = raw.get("id").and_then(Value::as_str)?;
    inner.store.read(|state| {
        let project = state.project(project_id).ok()?;
        let action = project.actions.iter().flatten().find(|a| a.id == id)?;
        action.schedule.clone().map(|s| ActionSchedule {
            words: String::new(),
            ..s
        })
    })
}
