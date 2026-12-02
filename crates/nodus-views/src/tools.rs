//! What the board tools do with views: `create_view`, `update_view`,
//! `get_view` and `list_views` (VIEW-102 to VIEW-115).

use nodus_board::geometry::{PartialSize, Size, VIEW_H, VIEW_W, clamp_view_size};
use nodus_board::rails::held::{self, PageTicket, Synced, ViewItem};
use nodus_domain::{BoardView, CreatedBy, ViewEvent, js};
use serde_json::{Map, Value, json};

use crate::ViewError;
use crate::check::{
    MAX_DATA_CHARS, MAX_DESCRIPTION_CHARS, MAX_TITLE_CHARS, check_html, check_json, clip, is_allowed,
    is_command_waiting, is_denied, js_number, normalize_commands, normalize_refresh,
};
use crate::runtime::{read_html, write_html};
use crate::views::{Views, set_title};

/// The names of the commands waiting for the user (VIEW-106).
fn waiting_names(view: &BoardView) -> Value {
    Value::Array(
        view.commands
            .iter()
            .flatten()
            .filter(|c| is_command_waiting(c))
            .map(|c| Value::String(c.name.clone()))
            .collect(),
    )
}

/// What a tool that may not let a view start sessions gets (VIEW-157).
const STARTS_SESSIONS_REFUSED: &str =
    "Only a session in auto mode, or the view’s own brain, can let a view start sessions";

/// What `create_view` without html says when it has no brief (VIEW-161).
const BRIEF_NEEDED: &str = "Describe the view for its brain, which builds it without this conversation: what it shows, where the data comes from and how fresh it should be. Or send the html to build it yourself";

/// What `create_view` without html answers: the brain is on it (VIEW-161).
const BUILDING: &str = "Its brain, a Claude session of its own, is building it now beside your card, and keeps it up to date. Tell the user it’s on its way, and carry on: don’t wait for it or build it yourself.";

/// `clampViewSize({w: Number(width), h: Number(height)})` (VIEW-104).
fn tool_size(args: &Value) -> PartialSize {
    clamp_view_size(PartialSize {
        w: Some(js_number(args.get("width"))),
        h: Some(js_number(args.get("height"))),
    })
}

/// Long output cut to 4000 UTF-16 units, saying how much more there was (VIEW-113).
fn brief(s: &str) -> String {
    let len = js::utf16_len(s);
    if len > 4000 {
        format!("{}… ({} more characters)", js::slice_utf16(s, 0, 4000), len - 4000)
    } else {
        s.to_owned()
    }
}

/// `new Date(ms).toISOString()`.
fn iso(ms: f64) -> String {
    nodus_transcripts::date::to_iso_string(ms)
}

/// VIEW-176: a tool's `tickets`, checked; None when it's left out.
fn tool_tickets(args: &Value) -> Result<Option<Vec<ViewItem>>, ViewError> {
    match args.get("tickets") {
        None | Some(Value::Null) => Ok(None),
        given => held::tool_items(given).map(Some).map_err(ViewError::new),
    }
}

/// VIEW-176: what syncing a tool's `tickets` did, for its answer.
fn synced_answer(done: &Synced) -> Value {
    json!({ "added": done.added, "updated": done.updated, "removed": done.removed, "skipped": done.skipped })
}

/// VIEW-177: a view's list for `get_view`: snake_case, without briefs,
/// checks and links.
fn listed(list: &[PageTicket]) -> Value {
    Value::Array(
        list.iter()
            .map(|t| {
                let mut item = Map::new();
                item.insert("id".into(), json!(t.id));
                if let Some(key) = &t.key {
                    item.insert("key".into(), json!(key));
                }
                item.insert("number".into(), json!(t.number));
                item.insert("title".into(), json!(t.title));
                item.insert("status".into(), json!(t.status));
                item.insert("place".into(), json!(t.place));
                if let Some(summary) = &t.summary {
                    item.insert("summary".into(), json!(summary));
                }
                if !t.pull_requests.is_empty() {
                    item.insert("pull_requests".into(), json!(t.pull_requests));
                }
                Value::Object(item)
            })
            .collect(),
    )
}

impl Views {
    /// The calling session's own view, when it's a view's brain (VIEW-109).
    fn own_view(&self, project_id: &str, self_id: &str) -> Result<BoardView, ViewError> {
        let view_of = self.inner.store.read(|state| {
            state
                .board(project_id)?
                .nodes
                .get(self_id)?
                .view_of
                .clone()
                .filter(|v| !v.is_empty())
        });
        let Some(view_of) = view_of else {
            return Err(ViewError::new("view_id is required: this session isn’t a view’s brain"));
        };
        self.find_view(project_id, Some(&Value::String(view_of)))
    }

    /// Whether the calling session runs in auto mode: an `autoMode` card, or
    /// an action run (VIEW-155). A session that isn't on the board doesn't.
    fn writer_runs_in_auto_mode(&self, project_id: &str, self_id: &str) -> bool {
        self.inner.store.read(|state| {
            state
                .board(project_id)
                .and_then(|b| b.nodes.get(self_id))
                .is_some_and(|n| n.auto_mode == Some(true) || n.run_of.is_some())
        })
    }

    /// The view a tool means: the one it names, or the caller's own when it
    /// names none (VIEW-109, VIEW-113).
    fn tool_view(&self, project_id: &str, self_id: &str, view_id: Option<&Value>) -> Result<BoardView, ViewError> {
        match view_id {
            None => self.own_view(project_id, self_id),
            Some(id) => self.find_view(project_id, Some(id)),
        }
    }

    /// `create_view`: a session puts up a view beside its card. Without html
    /// its brain builds it, starting at once (VIEW-161); with html the page is
    /// the session's own, and its brain starts when first needed (VIEW-102 to
    /// VIEW-107).
    pub async fn create_view_from_tool(
        &self,
        project_id: &str,
        self_id: &str,
        args: &Value,
    ) -> Result<Value, ViewError> {
        let title = clip(args.get("title"), MAX_TITLE_CHARS);
        if title.is_empty() {
            return Err(ViewError::new("A view needs a title"));
        }
        // VIEW-161: no html hands the building to the view's brain, which
        // goes on the description alone.
        let html = match args.get("html") {
            None | Some(Value::Null) => None,
            html => Some(check_html(html)?),
        };
        let description = clip(args.get("description"), MAX_DESCRIPTION_CHARS);
        if html.is_none() && description.is_empty() {
            return Err(ViewError::new(BRIEF_NEEDED));
        }
        let data = args.get("data").cloned();
        check_json(data.as_ref(), MAX_DATA_CHARS, "The data")?;
        let commands = args.get("commands").map(|c| normalize_commands(c, None)).transpose()?;
        let refresh = normalize_refresh(args.get("refresh"))?;
        // VIEW-155, VIEW-157
        let auto = self.writer_runs_in_auto_mode(project_id, self_id);
        let start_sessions = args.get("start_sessions") == Some(&Value::Bool(true));
        // Only `false` itself takes the panel away, or the tray (VIEW-166).
        let background = (args.get("background") == Some(&Value::Bool(false))).then_some(false);
        let ticket_tray = (args.get("ticket_tray") == Some(&Value::Bool(false))).then_some(false);
        // VIEW-173: only `true` itself, from any session.
        let accepts_tickets = (args.get("accepts_tickets") == Some(&Value::Bool(true))).then_some(true);
        if start_sessions && !auto {
            return Err(ViewError::new(STARTS_SESSIONS_REFUSED));
        }
        // VIEW-176: checked, and that the board has room, before anything changes.
        let view_id = uuid::Uuid::new_v4().to_string();
        let tickets = tool_tickets(args)?;
        if let Some(items) = &tickets {
            self.inner
                .board
                .check_view_tickets(project_id, &view_id, items)
                .map_err(|err| ViewError::new(err.to_string()))?;
        }
        let size = tool_size(args);
        let place = self.place_view(
            project_id,
            self_id,
            Size {
                w: size.w.unwrap_or(VIEW_W),
                h: size.h.unwrap_or(VIEW_H),
            },
        );
        let now = self.now();
        let view = BoardView {
            id: view_id,
            description: if description.is_empty() {
                title.clone()
            } else {
                description
            },
            title,
            x: place.x,
            y: place.y,
            w: size.w,
            h: size.h,
            from: Some(self_id.to_owned()),
            commands: commands.filter(|c| !c.is_empty()),
            refresh: refresh.clone(),
            // VIEW-115: only `true` itself.
            starts_sessions: start_sessions.then_some(true),
            auto_mode: Some(auto),
            // VIEW-161: no page until its brain sends one.
            version: if html.is_some() { 1 } else { 0 },
            created_at: now,
            updated_at: now,
            session_id: None,
            allowed_runs: None,
            denied_runs: None,
            background,
            ticket_tray,
            accepts_tickets,
            pending: Vec::new(),
            today: None,
            extra: Map::new(),
        };
        if let Some(html) = &html {
            write_html(&self.inner.user_data, &view.id, html)?;
        }
        self.with_runtime(&view.id, |rt| {
            rt.data = data;
            if refresh.is_some() {
                rt.refreshed_at = Some(now);
            }
        });
        self.save_runtime(&view.id);
        self.inner.store.update(|state| {
            // SRV-183: on a server, it's the session's starter's.
            let starter = state.session_starter(self_id).map(str::to_owned);
            let mut view = view.clone();
            view.set_created_by(starter.as_deref());
            state.board_mut(project_id).views.insert(view.id.clone(), view);
        });
        // VIEW-176: made in the view, before its page or its brain reads them.
        let synced = match &tickets {
            Some(items) => Some(
                self.inner
                    .board
                    .sync_view_tickets(project_id, &view.id, items, true)
                    .map_err(|err| ViewError::new(err.to_string()))?,
            ),
            None => None,
        };
        let mut out = Map::new();
        if html.is_none() {
            // VIEW-161: as for a view the user describes (VIEW-100), the
            // brain starts on building it, and the view goes if it can't,
            // with the tickets it was given.
            let prompt = format!("Build this view:\n\n{}", view.description);
            if let Err(err) = self.start_brain(project_id, &view.id, Some(prompt)).await {
                self.inner.board.delete_view_tickets(project_id, &view.id);
                self.inner.store.update(|state| {
                    state.board_mut(project_id).views.shift_remove(&view.id);
                });
                self.delete_files(&view.id);
                return Err(err);
            }
            let waiting = waiting_names(&self.view(project_id, &view.id).unwrap_or(view.clone()));
            out.insert("view_id".into(), Value::String(view.id));
            out.insert("waiting_for_approval".into(), waiting);
            out.insert("building".into(), Value::String(BUILDING.into()));
        } else {
            self.board_changed(project_id);
            let page = self.check_page(&view.id, now).await;
            let waiting = waiting_names(&self.view(project_id, &view.id).unwrap_or(view.clone()));
            out.insert("view_id".into(), Value::String(view.id));
            out.insert("waiting_for_approval".into(), waiting);
            out.extend(page);
        }
        if let Some(done) = &synced {
            out.insert("tickets".into(), synced_answer(done));
        }
        Ok(Value::Object(out))
    }

    /// `update_view`: changes a view's page, data, title, commands or refresh
    /// schedule, checking everything before it changes anything (VIEW-109 to
    /// VIEW-112, VIEW-115).
    pub async fn update_view_from_tool(
        &self,
        project_id: &str,
        self_id: &str,
        args: &Value,
    ) -> Result<Value, ViewError> {
        let view = self.tool_view(project_id, self_id, args.get("view_id"))?;
        let html = args.get("html").map(|h| check_html(Some(h))).transpose()?;
        let data = args.get("data").cloned();
        check_json(data.as_ref(), MAX_DATA_CHARS, "The data")?;
        let commands = args
            .get("commands")
            .map(|c| normalize_commands(c, Some(&view)))
            .transpose()?;
        let refresh = args.get("refresh").map(|r| normalize_refresh(Some(r))).transpose()?;
        let title = clip(args.get("title"), MAX_TITLE_CHARS);
        let now = self.now();
        let size = tool_size(args);
        let description = args.get("description").map(|d| clip(Some(d), MAX_DESCRIPTION_CHARS));
        let start_sessions = args.get("start_sessions").and_then(Value::as_bool);
        let background = args.get("background").and_then(Value::as_bool);
        let ticket_tray = args.get("ticket_tray").and_then(Value::as_bool);
        let accepts_tickets = args.get("accepts_tickets").and_then(Value::as_bool);
        // VIEW-156, VIEW-157: its own brain runs in the view's mode, so it may
        // turn starting sessions on when the user asks it to.
        let auto = self.writer_runs_in_auto_mode(project_id, self_id);
        let own_brain = view.session_id.as_deref() == Some(self_id);
        if start_sessions == Some(true) && !auto && !own_brain {
            return Err(ViewError::new(STARTS_SESSIONS_REFUSED));
        }
        // VIEW-176: checked, and that the view and the board have room,
        // before anything changes.
        let tickets = tool_tickets(args)?;
        if let Some(items) = &tickets {
            self.inner
                .board
                .check_view_tickets(project_id, &view.id, items)
                .map_err(|err| ViewError::new(err.to_string()))?;
        }

        if let Some(html) = &html {
            write_html(&self.inner.user_data, &view.id, html)?;
        }
        let downgraded = self.update_view(project_id, &view.id, |board, id| {
            if !title.is_empty() {
                set_title(board, id, &title);
            }
            let v = &mut board.views[id];
            // VIEW-156: a session not in auto mode takes the view out of it.
            let downgraded = !auto && v.runs_in_auto_mode();
            if downgraded {
                v.auto_mode = Some(false);
            }
            if let Some(description) = description.filter(|d| !d.is_empty()) {
                v.description = description;
            }
            if let Some(commands) = commands {
                v.commands = (!commands.is_empty()).then_some(commands);
            }
            if let Some(refresh) = &refresh {
                v.refresh = refresh.clone();
            }
            if size.w.is_some() {
                v.w = size.w;
            }
            if size.h.is_some() {
                v.h = size.h;
            }
            match start_sessions {
                Some(true) => v.starts_sessions = Some(true),
                Some(false) => v.starts_sessions = None,
                None => {}
            }
            // A page that gains or loses its panel loads again, drawn on
            // the board's ground or on its own.
            let restyled = background.is_some_and(|b| b != v.has_background()) && v.version > 0;
            if let Some(b) = background {
                v.background = (!b).then_some(false);
            }
            // VIEW-166: and one whose tickets the page draws, or no longer
            // does, with the new boot.
            let retrayed = ticket_tray.is_some_and(|t| t != v.has_ticket_tray()) && v.version > 0;
            if let Some(t) = ticket_tray {
                v.ticket_tray = (!t).then_some(false);
            }
            // VIEW-173: and one that comes to take tickets, or stops, so
            // its boot says so.
            let retaken = accepts_tickets.is_some_and(|a| a != v.takes_tickets()) && v.version > 0;
            if let Some(a) = accepts_tickets {
                v.accepts_tickets = a.then_some(true);
            }
            let restyled = restyled || retrayed || retaken;
            if html.is_some() || restyled {
                v.version += 1;
            }
            v.updated_at = now;
            Ok(downgraded)
        })?;
        let synced = match &tickets {
            Some(items) => Some(
                self.inner
                    .board
                    .sync_view_tickets(project_id, &view.id, items, true)
                    .map_err(|err| ViewError::new(err.to_string()))?,
            ),
            None => None,
        };
        // And its brain with it; one that won't stop yet is stopped when it's next asked.
        if downgraded
            && let Some(now_view) = self.view(project_id, &view.id)
            && let Some(brain) = self.brain_node(project_id, &now_view)
        {
            let _ = self.settle_brain_mode(project_id, &now_view, brain).await;
        }
        self.with_runtime(&view.id, |rt| {
            if refresh.is_some() {
                rt.refreshed_at = Some(now);
            }
            if let Some(data) = &data {
                rt.data = Some(data.clone());
            }
        });
        // A page about to reload reads the data as it starts.
        if let Some(data) = &data
            && html.is_none()
        {
            self.notify(project_id, &view.id, ViewEvent::Data, data.clone());
        }
        self.save_runtime(&view.id);
        self.board_changed(project_id);
        let page = match html {
            Some(_) => self.check_page(&view.id, now).await,
            None => Map::new(),
        };
        let now_view = self.view(project_id, &view.id).unwrap_or(view);
        let mut out = Map::new();
        out.insert("view_id".into(), Value::String(now_view.id.clone()));
        out.insert("version".into(), Value::from(now_view.version));
        out.insert("waiting_for_approval".into(), waiting_names(&now_view));
        out.extend(page);
        if let Some(done) = &synced {
            out.insert("tickets".into(), synced_answer(done));
        }
        Ok(Value::Object(out))
    }

    /// `get_view`: a view as it is now, for Claude to work on (VIEW-113).
    pub fn get_view_for_tool(
        &self,
        project_id: &str,
        self_id: &str,
        view_id: Option<&Value>,
    ) -> Result<Value, ViewError> {
        let view = self.tool_view(project_id, self_id, view_id)?;
        let (data, state, results, errors) = self.with_runtime(&view.id, |rt| {
            let skip = rt.errors.len().saturating_sub(10);
            (
                rt.data.clone(),
                rt.state.clone(),
                rt.results.clone(),
                rt.errors[skip..].to_vec(),
            )
        });
        let mut out = json!({
            "id": view.id,
            "title": view.title,
            "description": view.description,
            "html": read_html(&self.inner.user_data, &view.id),
        });
        if let Some(data) = data {
            out["data"] = data;
        }
        if let Some(state) = state {
            out["state"] = state;
        }
        let commands: Vec<Value> = view
            .commands
            .iter()
            .flatten()
            .map(|c| {
                let mut item = json!({ "name": c.name, "run": c.run });
                if let Some(every) = c.every {
                    item["every"] = Value::from(every);
                }
                // SCHED-064: its schedule turned off by the user, as a refresh says it.
                if c.paused == Some(true) {
                    item["paused"] = Value::Bool(true);
                }
                item["allowed"] = Value::from(if is_allowed(c) {
                    "yes"
                } else if is_denied(c) {
                    "no, the user turned it down"
                } else {
                    "waiting for the user"
                });
                if let Some(Value::Object(last)) = results.get(&c.name) {
                    let mut last = last.clone();
                    for key in ["stdout", "stderr"] {
                        if let Some(Value::String(text)) = last.get(key) {
                            let cut = brief(text);
                            last.insert(key.into(), Value::String(cut));
                        }
                    }
                    item["last"] = Value::Object(last);
                }
                item
            })
            .collect();
        out["commands"] = Value::Array(commands);
        if let Some(refresh) = &view.refresh {
            out["refresh"] = serde_json::to_value(refresh).unwrap_or(Value::Null);
        }
        out["start_sessions"] = Value::Bool(view.starts_sessions == Some(true));
        out["background"] = Value::Bool(view.has_background());
        out["ticket_tray"] = Value::Bool(view.has_ticket_tray());
        out["accepts_tickets"] = Value::Bool(view.takes_tickets());
        // VIEW-177
        out["tickets"] = listed(&self.inner.board.view_tickets(project_id, &view.id));
        out["errors"] = Value::Array(
            errors
                .iter()
                .map(|e| json!({ "message": e.message, "at": iso(e.at) }))
                .collect(),
        );
        Ok(out)
    }

    /// `list_views`: the board's views, oldest first, saying which are the
    /// caller's: it's their brain, or it put them up (VIEW-114).
    pub fn list_views_for_tool(&self, project_id: &str, self_id: &str) -> Value {
        let mut views: Vec<BoardView> = self.inner.store.read(|state| {
            state
                .board(project_id)
                .map(|b| b.views.values().cloned().collect())
                .unwrap_or_default()
        });
        views.sort_by(|a, b| {
            a.created_at
                .partial_cmp(&b.created_at)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Value::Array(
            views
                .iter()
                .map(|v| {
                    let mut item = json!({ "id": v.id, "title": v.title, "description": v.description });
                    if v.session_id.as_deref() == Some(self_id) || v.from.as_deref() == Some(self_id) {
                        item["yours"] = Value::Bool(true);
                    }
                    item
                })
                .collect(),
        )
    }
}
