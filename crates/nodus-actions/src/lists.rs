//! Where actions are kept: each on its own project (ACT-002, BTN-002), and
//! the `actions:save` and `actions:remove` commands (ACT-014, ACT-015).

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use nodus_domain::{ActionLists, Project, ProjectAction};
use nodus_store::{State, Store};
use serde_json::Value;

use crate::ActionError;
use crate::normalize::normalize_action;

/// The actions in state.json.
pub struct Actions {
    store: Arc<Store>,
}

impl std::fmt::Debug for Actions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Actions")
    }
}

/// Now, in ms, as `Date.now()` gives it.
pub(crate) fn now_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// One of the project's actions, by id (BTN-002).
pub fn find_action<'a>(project: &'a Project, id: &str) -> Option<&'a ProjectAction> {
    project.actions.iter().flatten().find(|a| a.id == id)
}

/// ACT-033's `isRun`: whether the session's card is an action run, which
/// gives it the board's session tools (04 asks per call).
pub fn is_run(state: &State, session_id: &str) -> bool {
    state
        .project_id_for_session(session_id)
        .and_then(|p| state.board(p))
        .and_then(|b| b.nodes.get(session_id))
        .is_some_and(|n| n.run_of.as_deref().is_some_and(|r| !r.is_empty()))
}

/// Into the list, in place if it's there already.
fn put(list: Vec<ProjectAction>, action: &ProjectAction) -> Vec<ProjectAction> {
    if list.iter().any(|a| a.id == action.id) {
        list.into_iter()
            .map(|a| if a.id == action.id { action.clone() } else { a })
            .collect()
    } else {
        let mut list = list;
        list.push(action.clone());
        list
    }
}

/// `setActions`: stores the project's list, leaving it out when it's empty.
fn set_actions(state: &mut State, project_id: &str, own: Vec<ProjectAction>) -> ActionLists {
    let project = state.project_mut(project_id).expect("the project was found");
    project.actions = (!own.is_empty()).then_some(own);
    ActionLists {
        project: project.clone(),
    }
}

impl Actions {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }

    /// ACT-014: `actions:save(projectId, raw)`: the action, normalized, put in
    /// the project's list.
    pub fn save(&self, project_id: &str, raw: &Value) -> Result<ActionLists, ActionError> {
        self.save_at(project_id, raw, now_ms())
    }

    /// [`Actions::save`] at a given time, for tests.
    pub fn save_at(&self, project_id: &str, raw: &Value, now: f64) -> Result<ActionLists, ActionError> {
        self.store.update(|state| {
            let project = state.project(project_id)?;
            let own = project.actions.clone().unwrap_or_default();
            let raw_id = raw.get("id").and_then(Value::as_str);
            let existing = raw_id.and_then(|id| own.iter().find(|a| a.id == id));
            // `raw ?? {}`: null is nothing.
            let action = normalize_action(raw, existing, now)?;
            let own = put(own, &action);
            Ok(set_actions(state, project_id, own))
        })
    }

    /// ACT-015: `actions:remove(projectId, actionId)`: from the project's
    /// list. A run already going keeps going.
    pub fn remove(&self, project_id: &str, action_id: &str) -> Result<ActionLists, ActionError> {
        self.store.update(|state| {
            let project = state.project(project_id)?;
            let own = project
                .actions
                .iter()
                .flatten()
                .filter(|a| a.id != action_id)
                .cloned()
                .collect();
            Ok(set_actions(state, project_id, own))
        })
    }

    /// BTN-005: `actions:copy(projectId, actionId, toProjectId)`: the
    /// button, put on the other project with a new id, made now. Its name,
    /// icon, description, prompt and schedule are copied as they are.
    /// Returns the copy. `Unknown project <id>` for either project, `That
    /// button no longer exists` when the button has gone.
    pub fn copy(&self, project_id: &str, action_id: &str, to_project_id: &str) -> Result<ProjectAction, ActionError> {
        self.copy_at(project_id, action_id, to_project_id, now_ms())
    }

    /// [`Actions::copy`] at a given time, for tests.
    pub fn copy_at(
        &self,
        project_id: &str,
        action_id: &str,
        to_project_id: &str,
        now: f64,
    ) -> Result<ProjectAction, ActionError> {
        self.store.update(|state| {
            let action = find_action(state.project(project_id)?, action_id).ok_or(ActionError::Gone)?;
            let copy = ProjectAction {
                id: uuid::Uuid::new_v4().to_string(),
                created_at: now,
                ..action.clone()
            };
            let own = state.project(to_project_id)?.actions.clone().unwrap_or_default();
            set_actions(state, to_project_id, put(own, &copy));
            Ok(copy)
        })
    }
}
