//! What needs the user on this machine (27 MOB-060…MOB-069), for the
//! phone's home screen: Claude sessions waiting on them, `ask` forms and
//! `show_page` pages nobody has answered, tickets that need them, and views
//! whose brains wait on them, oldest first.
//!
//! Sessions, tickets and views say it themselves. Forms don't: the board's
//! MCP tools are the core's, so each `ask` and `show_page` call that worked
//! is kept here ([`FormRelay`]) until its `<nodus-answers>` envelope reaches
//! Claude as a prompt, or its session leaves the board. A restart forgets
//! them (MOB-063).
//!
//! `ev:needs` carries the whole list whenever it changes ([`follow_needs`]).

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use nodus_domain::{Answers, BoardNode, CreatedBy, Event, Need, NeedKind, SessionKind, SessionStatus, TicketStatus};
use nodus_sessions::client::{BoardTools, BoxFuture};
use serde_json::Value;
use tokio::sync::{Notify, broadcast};

use crate::nodus::Inner;

/// Where Claude Code names the tool call an MCP request makes, which is
/// the id an `ask` form's answers are sent to (CHAT-007).
const TOOL_USE_ID: &str = "claudecode/toolUseId";

/// How often the list is worked out again when nothing said it changed:
/// what changes without an event (a card archived or removed in the window,
/// a project renamed) shows within this.
const RECHECK: Duration = Duration::from_secs(10);

/// What the core keeps to work out what needs the user.
#[derive(Default)]
pub(crate) struct Needs {
    state: Mutex<State>,
    /// Wakes [`follow_needs`] when a form comes or goes.
    changed: Arc<Notify>,
}

#[derive(Default)]
struct State {
    /// The forms and pages put up and not answered yet, oldest first.
    forms: Vec<OpenForm>,
    /// The number the next form gets.
    next_form: u64,
    /// When each session was first seen waiting, by id: cards and views'
    /// brains alike.
    waiting_since: HashMap<String, f64>,
}

/// An `ask` or `show_page` call nobody has answered (MOB-063).
#[derive(Debug, Clone)]
struct OpenForm {
    /// Its number here, in the order they came.
    n: u64,
    session_id: String,
    /// What its answers are sent `to`: the form's tool call, when Claude
    /// Code named it, or the page's view.
    to: Option<String>,
    /// A `show_page` page, whose `to` is its view's id.
    page: bool,
    title: String,
    since: f64,
}

impl Needs {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn shown(&self, mut form: OpenForm) {
        let mut state = self.lock();
        form.n = state.next_form;
        state.next_form += 1;
        state.forms.push(form);
        drop(state);
        self.changed.notify_one();
    }

    /// The form `answers` answers is answered: the one sent to by its id,
    /// else the session's oldest form of its title whose id isn't known.
    fn answered(&self, session_id: &str, answers: &Answers) {
        let mut state = self.lock();
        let forms = &mut state.forms;
        let mine = |f: &&OpenForm| f.session_id == session_id;
        let at = forms
            .iter()
            .position(|f| mine(&f) && f.to.as_deref() == Some(answers.to.as_str()))
            .or_else(|| {
                forms
                    .iter()
                    .position(|f| mine(&f) && f.to.is_none() && f.title.trim() == answers.title.trim())
            });
        if let Some(at) = at {
            forms.remove(at);
            drop(state);
            self.changed.notify_one();
        }
    }
}

/// The board tools as the session host relays them, noting each `ask` and
/// `show_page` call that worked as a form to answer (MOB-063).
pub(crate) struct FormRelay<T> {
    pub(crate) relay: T,
    pub(crate) core: Weak<Inner>,
}

impl<T: BoardTools> BoardTools for FormRelay<T> {
    fn answer(&self, session_id: &str, message: Value) -> BoxFuture<Result<Option<Value>, String>> {
        let asked = Asked::read(&message);
        let since = now();
        let answering = self.relay.answer(session_id, message);
        let core = self.core.clone();
        let session_id = session_id.to_owned();
        Box::pin(async move {
            let reply = answering.await;
            if let (Some(asked), Ok(Some(reply))) = (asked, &reply)
                && let Some(form) = asked.shown(session_id, reply, since)
                && let Some(core) = core.upgrade()
            {
                core.needs.shown(form);
            }
            reply
        })
    }
}

/// An `ask` or `show_page` call, as its request says it.
struct Asked {
    page: bool,
    call: Option<String>,
    title: String,
}

impl Asked {
    fn read(message: &Value) -> Option<Self> {
        if message.get("method")?.as_str()? != "tools/call" {
            return None;
        }
        let params = message.get("params")?;
        let page = match params.get("name")?.as_str()? {
            "ask" => false,
            "show_page" => true,
            _ => return None,
        };
        let text = |value: Option<&Value>| value.and_then(Value::as_str).map(str::to_owned);
        Some(Self {
            page,
            call: text(params.get("_meta").and_then(|meta| meta.get(TOOL_USE_ID))),
            title: text(params.get("arguments").and_then(|args| args.get("title"))).unwrap_or_default(),
        })
    }

    /// The form it put up, once the reply says it worked: a page by the
    /// view id `show_page` answers (TOOLCHAT-003, in TOOL-023's text).
    fn shown(self, session_id: String, reply: &Value, since: f64) -> Option<OpenForm> {
        let result = reply.get("result")?;
        if result.get("isError") == Some(&Value::Bool(true)) {
            return None;
        }
        let to = if self.page {
            let text = result.get("content")?.get(0)?.get("text")?.as_str()?;
            let answer: Value = serde_json::from_str(text).ok()?;
            Some(answer.get("view_id")?.as_str()?.to_owned())
        } else {
            self.call
        };
        Some(OpenForm {
            n: 0,
            session_id,
            to,
            page: self.page,
            title: self.title,
            since,
        })
    }
}

impl Inner {
    /// A prompt reached a session's Claude: when it's a form's answers,
    /// that form is answered (MOB-063).
    pub(crate) fn prompt_answers(&self, session_id: &str, payload: &Value) {
        let prompt = payload.get("prompt").and_then(Value::as_str).unwrap_or_default();
        if let Some(answers) = Answers::from_message(prompt) {
            self.needs.answered(session_id, &answers);
        }
    }

    /// What needs `member` here, oldest first (MOB-067, MOB-068): a
    /// session's rows are its starter's, and a session nobody started,
    /// every ticket and every view are everyone's. None is everything.
    pub(crate) fn needs_of(&self, member: Option<&str>) -> Vec<Need> {
        self.all_needs()
            .into_iter()
            .filter(|(_, whose)| member.is_none() || whose.is_none() || whose.as_deref() == member)
            .map(|(need, _)| need)
            .collect()
    }

    /// Everything that needs someone here, each with whose it is, oldest
    /// first; forms whose sessions left the board are let go.
    fn all_needs(&self) -> Vec<(Need, Option<String>)> {
        let (forms, next_form) = {
            let state = self.needs.lock();
            (state.forms.clone(), state.next_form)
        };
        let mut found = Found::default();
        self.store.read(|state| {
            for project in state.projects.iter().filter(|p| p.server.is_none()) {
                let Some(board) = state.board(&project.id) else {
                    continue;
                };
                let at = |kind, title: String, since| Need {
                    kind,
                    project_id: project.id.clone(),
                    project_name: project.name.clone(),
                    session_id: None,
                    ticket_id: None,
                    view_id: None,
                    title,
                    since,
                };
                for node in board.nodes.values().filter(|node| !node.archived) {
                    let waiting = self.status.status(&node.session_id) == SessionStatus::Waiting;
                    // MOB-066: a view's brain only as its view.
                    if let Some(view_id) = node.view_of.as_deref().filter(|v| !v.is_empty()) {
                        if waiting {
                            let title = board.views.get(view_id).map(|v| v.title.clone()).unwrap_or_default();
                            found.waiting.push((
                                Need {
                                    session_id: Some(node.session_id.clone()),
                                    view_id: Some(view_id.to_owned()),
                                    ..at(NeedKind::View, title, 0.0)
                                },
                                None,
                            ));
                        }
                        continue;
                    }
                    if !is_card(node) {
                        continue;
                    }
                    found.cards.insert(node.session_id.clone());
                    let whose = node.created_by().map(str::to_owned);
                    let need = |kind, title, since| Need {
                        session_id: Some(node.session_id.clone()),
                        ..at(kind, title, since)
                    };
                    // MOB-066: once, as waiting while it waits, else as its
                    // oldest form.
                    if waiting {
                        found.waiting.push((need(NeedKind::Waiting, String::new(), 0.0), whose));
                    } else if let Some(form) = forms
                        .iter()
                        .find(|f| f.session_id == node.session_id && !gone(f, board))
                    {
                        let title = match &form.to {
                            Some(view_id) if form.page => board.views.get(view_id).map(|v| v.title.clone()),
                            _ => None,
                        };
                        let view_id = form.page.then(|| form.to.clone()).flatten();
                        found.ready.push((
                            Need {
                                view_id,
                                ..need(NeedKind::Form, title.unwrap_or_else(|| form.title.clone()), form.since)
                            },
                            whose,
                        ));
                    }
                }
                found.pages.extend(board.views.keys().cloned());
                for ticket in board.tickets.values().filter(|t| t.status == TicketStatus::NeedsYou) {
                    // MOB-064: `T-41 Export`, as the board labels it.
                    let title = format!("{} {}", ticket.label(), ticket.title);
                    found.ready.push((
                        Need {
                            session_id: ticket.sessions.last().cloned(),
                            ticket_id: Some(ticket.id.clone()),
                            ..at(NeedKind::Ticket, title, ticket.since)
                        },
                        None,
                    ));
                }
            }
        });

        // Their titles read the transcripts, outside the store.
        for (need, _) in &mut found.waiting {
            if need.kind == NeedKind::Waiting
                && let Some(session_id) = &need.session_id
            {
                need.title = self
                    .board
                    .session_title(&need.project_id, session_id)
                    .unwrap_or_else(|_| "New session".into());
            }
        }

        let now = now();
        let mut state = self.needs.lock();
        let waiting: HashSet<String> = found.waiting.iter().filter_map(|(n, _)| n.session_id.clone()).collect();
        state.waiting_since.retain(|id, _| waiting.contains(id));
        for (need, _) in &mut found.waiting {
            if let Some(session_id) = &need.session_id {
                need.since = *state.waiting_since.entry(session_id.clone()).or_insert(now);
            }
        }
        // MOB-063: a form goes with its session, and a page with its view;
        // one put up since the boards were read stays for the next pass.
        state.forms.retain(|f| {
            f.n >= next_form
                || (found.cards.contains(&f.session_id)
                    && (!f.page || f.to.as_ref().is_some_and(|v| found.pages.contains(v))))
        });
        drop(state);

        let mut all = found.waiting;
        all.append(&mut found.ready);
        all.sort_by(|(a, _), (b, _)| {
            a.since
                .total_cmp(&b.since)
                .then_with(|| a.kind.as_str().cmp(b.kind.as_str()))
                .then_with(|| a.project_id.cmp(&b.project_id))
                .then_with(|| (&a.session_id, &a.ticket_id, &a.view_id).cmp(&(&b.session_id, &b.ticket_id, &b.view_id)))
        });
        all
    }
}

/// What a pass over the boards found.
#[derive(Default)]
struct Found {
    /// Waiting sessions and views, whose `since` is when they were first
    /// seen waiting.
    waiting: Vec<(Need, Option<String>)>,
    /// Forms and tickets, which have their own.
    ready: Vec<(Need, Option<String>)>,
    /// The cards on the boards, whose forms are kept.
    cards: HashSet<String>,
    /// Every view on the boards, by id.
    pages: HashSet<String>,
}

/// MOB-066: a Claude card on the board, of those not archived. Terminals,
/// docs' Claudes (DOC-083) and answer bubbles' sessions (ASK-050) aren't;
/// an action run with a question is, as the Dock badge counts it (HOST-214).
fn is_card(node: &BoardNode) -> bool {
    node.kind != Some(SessionKind::Terminal) && node.doc_of().is_none() && !node.answer_bubble()
}

/// A page whose view has left the board.
fn gone(form: &OpenForm, board: &nodus_store::BoardState) -> bool {
    form.page
        && form
            .to
            .as_ref()
            .is_none_or(|view_id| !board.views.contains_key(view_id))
}

/// MOB-069: works the list out again whenever something it's made of may
/// have changed, and sends `ev:needs` when it differs from `last`, the
/// list as it was when `events` were subscribed to.
pub(crate) async fn follow_needs(core: Weak<Inner>, mut events: broadcast::Receiver<Event>, mut last: Vec<Need>) {
    let Some(changed) = core.upgrade().map(|inner| Arc::clone(&inner.needs.changed)) else {
        return;
    };
    let mut recheck = tokio::time::interval_at(tokio::time::Instant::now() + RECHECK, RECHECK);
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) if moves_needs(&event) => {}
                Ok(_) => continue,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(broadcast::error::RecvError::Closed) => return,
            },
            () = changed.notified() => {}
            _ = recheck.tick() => {}
        }
        // Once for everything that came together.
        while events.try_recv().is_ok() {}
        let Some(inner) = core.upgrade() else {
            return;
        };
        let needs = inner.needs_of(None);
        if needs != last {
            last = needs.clone();
            let _ = inner.events.send(Event::Needs { needs });
        }
    }
}

/// An event after which what needs the user may differ.
fn moves_needs(event: &Event) -> bool {
    matches!(
        event,
        Event::Status { .. }
            | Event::PtyExit { .. }
            | Event::BoardChanged { .. }
            | Event::BoardToolChange { .. }
            | Event::ProjectsChanged
            | Event::RunFinished(_)
    )
}

/// `Date.now()`.
fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

#[cfg(test)]
mod tests {
    use nodus_domain::{BoardTicket, BoardView, Project};
    use nodus_sessions::hooks::SessionInput;
    use serde_json::{Map, json};

    use super::*;
    use crate::Nodus;

    /// View ids are UUIDs: they end up in paths.
    const VIEW: &str = "0b0e9c3e-1f7a-4d1e-9a51-6c2f3b8d4e10";

    fn shop(dir: &tempfile::TempDir, nodus: &Nodus) -> Project {
        let folder = dir.path().join("shop");
        std::fs::create_dir_all(&folder).unwrap();
        nodus
            .projects()
            .add_project(folder.to_str().unwrap(), Some("Shop"))
            .unwrap()
            .0
    }

    fn card(session_id: &str, title: Option<&str>) -> BoardNode {
        BoardNode {
            session_id: session_id.into(),
            kind: None,
            x: 0.0,
            y: 0.0,
            archived: false,
            title: title.map(str::to_owned),
            parents: None,
            created_by_app: Some(true),
            run_of: None,
            expanded: None,
            view_of: None,
            auto_mode: None,
            from_view: None,
            created_at: 1.0,
            w: None,
            h: None,
            archived_at: None,
            section_id: None,
            extra: Map::new(),
        }
    }

    fn view(id: &str, title: &str) -> BoardView {
        serde_json::from_value(json!({
            "id": id, "title": title, "description": title, "x": 0, "y": 0,
            "version": 1, "createdAt": 1, "updatedAt": 1
        }))
        .unwrap()
    }

    fn put(nodus: &Nodus, project_id: &str, node: BoardNode) {
        nodus.inner.store.update(|state| {
            state.board_mut(project_id).nodes.insert(node.session_id.clone(), node);
        });
    }

    /// The session's Claude stopped at a permission prompt.
    fn waits(nodus: &Nodus, session_id: &str) {
        nodus.inner.status.process_started(session_id, SessionStatus::Working);
        nodus
            .inner
            .status
            .receive_hook("PermissionRequest", session_id, &json!({}), None);
    }

    /// The session's Claude finished its turn.
    fn stops(nodus: &Nodus, session_id: &str) {
        nodus.inner.status.receive_hook("Stop", session_id, &json!({}), None);
    }

    /// The next `ev:needs`.
    async fn heard(events: &mut broadcast::Receiver<Event>) -> Vec<Need> {
        loop {
            let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
                .await
                .expect("ev:needs in time")
                .unwrap();
            if let Event::Needs { needs } = event {
                return needs;
            }
        }
    }

    /// Board tools that answer every request with one reply.
    struct Replies(Value);

    impl BoardTools for Replies {
        fn answer(&self, _: &str, _: Value) -> BoxFuture<Result<Option<Value>, String>> {
            let reply = self.0.clone();
            Box::pin(async move { Ok(Some(reply)) })
        }
    }

    /// A tool's result, as TOOL-023 writes one that worked.
    fn worked(answer: &Value) -> Value {
        json!({ "jsonrpc": "2.0", "id": 1, "result": {
            "content": [{ "type": "text", "text": serde_json::to_string_pretty(answer).unwrap() }]
        } })
    }

    /// A session calls a board tool, named `call` by Claude Code when it's
    /// given, and is answered `reply`.
    async fn call(nodus: &Nodus, session_id: &str, tool: &str, args: Value, call: Option<&str>, reply: Value) {
        let relay = FormRelay {
            relay: Replies(reply),
            core: Arc::downgrade(&nodus.inner),
        };
        let mut params = json!({ "name": tool, "arguments": args });
        if let Some(call) = call {
            params["_meta"] = json!({ TOOL_USE_ID: call });
        }
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params });
        relay.answer(session_id, request).await.unwrap();
    }

    fn form(title: &str) -> Value {
        json!({ "title": title, "questions": [{ "title": "Which?", "choices": ["Tabs", "One page"] }] })
    }

    /// A prompt reaches the session's Claude, as its hook says.
    fn prompt(nodus: &Nodus, session_id: &str, text: &str) {
        let input = crate::prompts::PromptInput {
            status: nodus.inner.status.clone(),
            core: Arc::downgrade(&nodus.inner),
        };
        input.hook("UserPromptSubmit", session_id, &json!({ "prompt": text }), None);
    }

    fn answers(to: &str, title: &str) -> String {
        Answers {
            to: to.into(),
            title: title.into(),
            answers: json!({ "Which?": "Tabs" }),
        }
        .to_message()
    }

    /// MOB-061, MOB-062, MOB-066: a Claude card waiting on the user, by its
    /// title, from when it began; not a terminal, an archived card or an
    /// answer bubble's session.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_waiting_session_shows_until_it_carries_on() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        let mut events = nodus.subscribe();
        put(&nodus, &shop.id, card("s1", Some("Fix the build")));
        let mut terminal = card("t1", None);
        terminal.kind = Some(SessionKind::Terminal);
        let mut archived = card("s2", None);
        archived.archived = true;
        let mut bubble = card("s3", None);
        bubble.set_answer_bubble(true);
        for node in [terminal, archived, bubble] {
            put(&nodus, &shop.id, node);
        }
        let before = now();
        for id in ["t1", "s2", "s3", "s1"] {
            waits(&nodus, id);
        }

        let needs = heard(&mut events).await;
        assert_eq!(
            needs,
            [Need {
                kind: NeedKind::Waiting,
                project_id: shop.id.clone(),
                project_name: "Shop".into(),
                session_id: Some("s1".into()),
                ticket_id: None,
                view_id: None,
                title: "Fix the build".into(),
                since: needs[0].since,
            }]
        );
        assert!(needs[0].since >= before, "{} {before}", needs[0].since);
        assert_eq!(nodus.needs(), needs);

        stops(&nodus, "s1");
        assert_eq!(heard(&mut events).await, []);
        assert!(nodus.needs().is_empty());
    }

    /// MOB-063: an `ask` form and a `show_page` page that worked stay until
    /// their answers reach Claude: a form by its tool call, a page by its
    /// view. A session listed as waiting isn't listed for its form too
    /// (MOB-066).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn forms_and_pages_show_until_their_answers_come() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        put(&nodus, &shop.id, card("s1", None));
        put(&nodus, &shop.id, card("s2", None));
        nodus.inner.store.update(|state| {
            state
                .board_mut(&shop.id)
                .views
                .insert(VIEW.into(), view(VIEW, "Two layouts"));
        });
        let mut events = nodus.subscribe();

        let shown = worked(&json!({ "shown": true, "questions": 1 }));
        call(&nodus, "s1", "ask", form("Layout"), Some("toolu_1"), shown.clone()).await;
        let needs = heard(&mut events).await;
        assert_eq!(
            needs,
            [Need {
                kind: NeedKind::Form,
                project_id: shop.id.clone(),
                project_name: "Shop".into(),
                session_id: Some("s1".into()),
                ticket_id: None,
                view_id: None,
                title: "Layout".into(),
                since: needs[0].since,
            }]
        );
        // One that failed put nothing up, and nor did another tool.
        let failed = json!({ "jsonrpc": "2.0", "id": 1, "result": {
            "content": [{ "type": "text", "text": "The questions can’t be shown" }], "isError": true
        } });
        call(&nodus, "s2", "ask", form("Broken"), Some("toolu_2"), failed).await;
        call(
            &nodus,
            "s2",
            "show_visual",
            json!({ "title": "Chart" }),
            None,
            shown.clone(),
        )
        .await;
        call(
            &nodus,
            "s2",
            "show_page",
            json!({ "title": "Two layouts", "html": "<p>" }),
            Some("toolu_3"),
            worked(&json!({ "view_id": VIEW, "waiting_for_approval": [] })),
        )
        .await;
        let needs = heard(&mut events).await;
        let rows: Vec<_> = needs
            .iter()
            .map(|n| (n.kind, n.session_id.as_deref(), n.view_id.as_deref(), n.title.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                (NeedKind::Form, Some("s1"), None, "Layout"),
                (NeedKind::Form, Some("s2"), Some(VIEW), "Two layouts"),
            ]
        );

        // Waiting, s1 is listed as that alone, and its form is back after.
        waits(&nodus, "s1");
        let needs = heard(&mut events).await;
        assert_eq!((needs.len(), needs[1].kind), (2, NeedKind::Waiting));
        stops(&nodus, "s1");
        let needs = heard(&mut events).await;
        assert_eq!(needs.iter().map(|n| n.kind).collect::<Vec<_>>(), [NeedKind::Form; 2]);

        // Answers to something else, or a prompt of words, answer neither.
        prompt(&nodus, "s1", &answers("toolu_9", "Layout"));
        prompt(&nodus, "s2", "Tabs, please");
        prompt(&nodus, "s1", &answers(VIEW, "Two layouts"));
        assert_eq!(nodus.needs().len(), 2);

        prompt(&nodus, "s1", &answers("toolu_1", "Layout"));
        let needs = heard(&mut events).await;
        assert_eq!(
            needs.iter().map(|n| n.session_id.as_deref()).collect::<Vec<_>>(),
            [Some("s2")]
        );
        prompt(&nodus, "s2", &answers(VIEW, "Two layouts"));
        assert_eq!(heard(&mut events).await, []);

        // An `ask` Claude Code didn't name is answered by its title.
        call(&nodus, "s1", "ask", form("Plan"), None, shown).await;
        assert_eq!(heard(&mut events).await.len(), 1);
        prompt(&nodus, "s1", &answers("message-7", "Something else"));
        prompt(&nodus, "s1", &answers("message-8", "Plan"));
        assert_eq!(heard(&mut events).await, []);
    }

    /// MOB-063: a form goes with its session when it leaves the board, and
    /// a page with its view.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn forms_go_with_their_sessions_and_pages_with_their_views() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        put(&nodus, &shop.id, card("s1", None));
        put(&nodus, &shop.id, card("s2", None));
        nodus.inner.store.update(|state| {
            state
                .board_mut(&shop.id)
                .views
                .insert(VIEW.into(), view(VIEW, "Mockups"));
        });
        let mut events = nodus.subscribe();
        let shown = worked(&json!({ "shown": true }));
        call(&nodus, "s1", "ask", form("Layout"), Some("toolu_1"), shown).await;
        let page = worked(&json!({ "view_id": VIEW }));
        call(&nodus, "s2", "show_page", json!({ "title": "Mockups" }), None, page).await;
        while heard(&mut events).await.len() < 2 {}

        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).views.shift_remove(VIEW);
        });
        nodus.emit(Event::BoardChanged {
            project_id: shop.id.clone(),
        });
        let needs = heard(&mut events).await;
        assert_eq!(
            needs.iter().map(|n| n.session_id.as_deref()).collect::<Vec<_>>(),
            [Some("s1")]
        );

        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).nodes.get_mut("s1").unwrap().archived = true;
        });
        nodus.emit(Event::BoardChanged {
            project_id: shop.id.clone(),
        });
        assert_eq!(heard(&mut events).await, []);
        // Gone, not hidden: back on the board, it has no form.
        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).nodes.get_mut("s1").unwrap().archived = false;
        });
        assert!(nodus.needs().is_empty());
    }

    /// MOB-064: a ticket that needs the user, labelled as the board labels
    /// it, from its own `since`, with its latest session; until it doesn't.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_ticket_shows_while_it_needs_you() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        let ticket: BoardTicket = serde_json::from_value(json!({
            "id": "t1", "number": 41, "title": "Export", "brief": "Add CSV export.",
            "source": { "kind": "you" }, "rail": "r1", "status": "working", "since": 5.0,
            "sessions": ["s8", "s9"], "createdAt": 1.0
        }))
        .unwrap();
        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).tickets.insert("t1".into(), ticket);
        });
        let mut events = nodus.subscribe();

        nodus
            .inner
            .board
            .ticket_needs_you(&shop.id, "t1", "Not done: tests fail");
        assert_eq!(
            heard(&mut events).await,
            [Need {
                kind: NeedKind::Ticket,
                project_id: shop.id.clone(),
                project_name: "Shop".into(),
                session_id: Some("s9".into()),
                ticket_id: Some("t1".into()),
                view_id: None,
                title: "T-41 Export".into(),
                since: 5.0,
            }]
        );

        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).tickets.get_mut("t1").unwrap().status = TicketStatus::Done;
        });
        nodus.emit(Event::BoardChanged {
            project_id: shop.id.clone(),
        });
        assert_eq!(heard(&mut events).await, []);
    }

    /// MOB-065, MOB-066: a view whose brain waits on the user, by the
    /// view's title; the brain is never listed as a session, nor its forms.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_view_shows_while_its_brain_waits() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        let mut brain = card("b1", None);
        brain.view_of = Some(VIEW.into());
        put(&nodus, &shop.id, brain);
        nodus.inner.store.update(|state| {
            state
                .board_mut(&shop.id)
                .views
                .insert(VIEW.into(), view(VIEW, "Sales this week"));
        });
        let shown = worked(&json!({ "shown": true }));
        call(&nodus, "b1", "ask", form("Which chart?"), Some("toolu_1"), shown).await;
        assert!(nodus.needs().is_empty());
        let mut events = nodus.subscribe();

        waits(&nodus, "b1");
        let needs = heard(&mut events).await;
        assert_eq!(
            needs,
            [Need {
                kind: NeedKind::View,
                project_id: shop.id.clone(),
                project_name: "Shop".into(),
                session_id: Some("b1".into()),
                ticket_id: None,
                view_id: Some(VIEW.into()),
                title: "Sales this week".into(),
                since: needs[0].since,
            }]
        );

        stops(&nodus, "b1");
        assert_eq!(heard(&mut events).await, []);
    }

    /// MOB-067, MOB-068: a member gets the rows of the sessions they
    /// started or nobody did, and every ticket; without one, everything.
    /// Oldest first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn each_member_gets_their_own_oldest_first() {
        let (dir, nodus) = crate::tests::nodus();
        let shop = shop(&dir, &nodus);
        for (id, by) in [("alices", Some("alice")), ("bobs", Some("bob")), ("nobodys", None)] {
            let mut node = card(id, None);
            node.set_created_by(by);
            put(&nodus, &shop.id, node);
        }
        let ticket: BoardTicket = serde_json::from_value(json!({
            "id": "t1", "number": 3, "title": "Export", "brief": "b", "source": { "kind": "you" },
            "rail": "r1", "status": "needsYou", "since": 5.0, "createdAt": 1.0
        }))
        .unwrap();
        nodus.inner.store.update(|state| {
            state.board_mut(&shop.id).tickets.insert("t1".into(), ticket);
        });
        // Each first seen waiting after the one before.
        for id in ["bobs", "nobodys", "alices"] {
            waits(&nodus, id);
            nodus.needs();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let rows = |needs: Vec<Need>| -> Vec<String> {
            needs
                .into_iter()
                .map(|n| n.ticket_id.or(n.session_id).unwrap_or_default())
                .collect()
        };
        assert_eq!(rows(nodus.needs()), ["t1", "bobs", "nobodys", "alices"]);
        assert_eq!(rows(nodus.by(None).needs()), ["t1", "bobs", "nobodys", "alices"]);
        assert_eq!(rows(nodus.by(Some("alice")).needs()), ["t1", "nobodys", "alices"]);
        assert_eq!(rows(nodus.by(Some("bob")).needs()), ["t1", "bobs", "nobodys"]);
    }
}
