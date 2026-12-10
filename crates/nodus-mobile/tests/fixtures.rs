//! The iOS app's fixtures in `apps/ios/Fixtures` (27 MOB-192, MOB-197),
//! written from real `nodus_domain` and `nodus_wire` values. The fake machine
//! serves them, and NodusKit's Swift tests decode them, so a change to the
//! domain's JSON that the app's Codable models don't follow fails there.
//!
//! The fixtures themselves are Studio, a Mac with a few things that need
//! you. `states/` holds the fake machine's other states (S10): `none`, with
//! nothing that needs you and nothing working; `many`, with more of both
//! than a phone's screen holds; and `box`, a server of its own. Each board's
//! cards make its project's counts and its waiting rows, so what the phone
//! shows agrees with itself.
//!
//! When they're out of date, this test writes them again and fails: commit
//! what it wrote.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use nodus_domain::{
    BoardNode, BoardSnapshot, Event, FolderColor, Need, NeedKind, Project, ProjectStats, QueuedPrompt, Rect,
    SessionCard, SessionKind, SessionMeta, SessionStatus, TranscribeResult,
};
use nodus_wire::{FEATURES, Hello, MachineKind, PROTOCOL};
use serde_json::{Map, Value, json};

/// When the fixtures happen, in ms since the epoch: 9 December 2025, 09:00
/// UTC, the fake machine's `FIXTURES_NOW`, which its live times move to now.
const DAY: f64 = 1_765_270_800_000.0;
const MINUTE: f64 = 60_000.0;
const HOUR: f64 = 60.0;

fn hello(name: &str, kind: MachineKind) -> Hello {
    Hello {
        name: name.into(),
        kind,
        // Not this crate's version, so a release doesn't change the fixtures.
        version: "1.0.0".into(),
        protocol: PROTOCOL,
        needs_setup: false,
        features: FEATURES.iter().map(|&feature| feature.to_owned()).collect(),
        calls: true,
    }
}

fn project(id: &str, name: &str, color: FolderColor) -> Project {
    Project {
        id: id.into(),
        name: name.into(),
        repo_path: format!("/Users/example/Code/{}", name.to_lowercase().replace(' ', "-")),
        color,
        created_at: DAY - 30.0 * 24.0 * HOUR * MINUTE,
        opened_at: None,
        group_id: None,
        actions: None,
        focused: None,
        archived: None,
        server: None,
        worktrees: None,
        extra: Map::new(),
    }
}

/// A project last opened `minutes` before now: the Mac's grid lists the most
/// recently opened first.
fn opened(project: Project, minutes: f64) -> Project {
    Project {
        opened_at: Some(DAY - minutes * MINUTE),
        ..project
    }
}

/// A Claude card in `status` since `minutes` before now, its transcript
/// titled `title`, with Claude's last words `last`. A card that's done has no
/// process running; [`live`] gives it one.
fn card(id: &str, title: &str, status: SessionStatus, minutes: f64, last: &str) -> SessionCard {
    let at = DAY - minutes * MINUTE;
    SessionCard {
        node: BoardNode {
            session_id: id.into(),
            kind: None,
            x: 0.0,
            y: 0.0,
            archived: false,
            title: None,
            parents: None,
            created_by_app: Some(true),
            run_of: None,
            expanded: None,
            view_of: None,
            auto_mode: Some(true),
            from_view: None,
            created_at: at - 20.0 * MINUTE,
            w: None,
            h: None,
            archived_at: None,
            section_id: None,
            extra: Map::new(),
        },
        meta: Some(SessionMeta {
            session_id: id.into(),
            title: title.into(),
            first_prompt: None,
            last_prompt: None,
            last_assistant_text: (!last.is_empty()).then(|| last.into()),
            git_branch: None,
            message_count: 8,
            created_at: at - 20.0 * MINUTE,
            updated_at: at,
            transcript_path: format!("/Users/example/.claude/projects/{id}.jsonl"),
        }),
        status,
        live: status != SessionStatus::Done,
        agents: None,
        agent_count: None,
        edited_files: None,
        usage: None,
        servers: Vec::new(),
    }
}

/// A card whose turn is over, with its process still running.
fn live(mut card: SessionCard) -> SessionCard {
    card.live = true;
    card
}

/// A terminal card, with its shell running.
fn terminal(id: &str) -> SessionCard {
    let mut card = live(card(id, "", SessionStatus::Done, 90.0, ""));
    card.node.kind = Some(SessionKind::Terminal);
    card.meta = None;
    card
}

/// A view's brain, which isn't drawn: its view is (MOB-066).
fn brain(id: &str, view: &str, status: SessionStatus, minutes: f64) -> SessionCard {
    let mut card = card(id, "", status, minutes, "");
    card.node.view_of = Some(view.into());
    card
}

/// A session working on a rail's ticket, kept off the board (RAIL-140).
fn on_rail(mut card: SessionCard, rail: &str, ticket: &str) -> SessionCard {
    card.node.set_rail(Some(rail));
    card.node.set_ticket(Some(ticket));
    card
}

fn archived(mut card: SessionCard) -> SessionCard {
    card.node.archived = true;
    card.node.archived_at = Some(card.meta.as_ref().map_or(DAY, |meta| meta.updated_at));
    card
}

/// A project's board, its cards laid out three to a row.
fn board(project: &Project, cards: Vec<SessionCard>) -> BoardSnapshot {
    let cards = cards
        .into_iter()
        .enumerate()
        .map(|(at, mut card)| {
            card.node.x = (at % 3) as f64 * 320.0;
            card.node.y = (at / 3) as f64 * 220.0;
            card
        })
        .collect();
    BoardSnapshot {
        project: project.clone(),
        cards,
        archive: Rect {
            x: -320.0,
            y: 0.0,
            w: 240.0,
            h: 160.0,
        },
        sections: Vec::new(),
        notes: Vec::new(),
        views: Vec::new(),
        ink: Vec::new(),
        shapes: Vec::new(),
        links: Vec::new(),
        groups: Vec::new(),
        talks: Vec::new(),
        tiles: Vec::new(),
        goals: Vec::new(),
        coordinator: None,
        rails: Vec::new(),
        tickets: Vec::new(),
        docs: Vec::new(),
        consultants: Vec::new(),
        consults: Vec::new(),
        viewport: None,
        offline: false,
    }
}

/// A project's counts from its board's cards, as the core counts them
/// (`stats` in crates/nodus-board/src/board.rs).
fn stats(board: &BoardSnapshot) -> ProjectStats {
    let mut stats = ProjectStats::default();
    for card in &board.cards {
        let node = &card.node;
        let background = node.view_of.is_some() || node.run_of.is_some();
        if card.live {
            if background {
                stats.running.background += 1;
            } else if node.kind == Some(SessionKind::Terminal) {
                stats.running.terminals += 1;
            } else {
                stats.running.sessions += 1;
            }
        }
        if node.view_of.is_some() {
            continue;
        }
        stats.total += 1;
        if node.archived {
            continue;
        }
        stats.active += 1;
        if card.live {
            match card.status {
                SessionStatus::Working => stats.working += 1,
                SessionStatus::Waiting => stats.waiting += 1,
                SessionStatus::Done => {}
            }
        }
    }
    stats
}

fn need(kind: NeedKind, project: &Project, title: &str, minutes: f64) -> Need {
    Need {
        kind,
        project_id: project.id.clone(),
        project_name: project.name.clone(),
        session_id: None,
        ticket_id: None,
        view_id: None,
        title: title.into(),
        since: DAY - minutes * MINUTE,
    }
}

fn form(project: &Project, session: &str, title: &str, minutes: f64) -> Need {
    Need {
        session_id: Some(session.into()),
        ..need(NeedKind::Form, project, title, minutes)
    }
}

fn ticket(project: &Project, ticket: &str, title: &str, session: Option<&str>, minutes: f64) -> Need {
    Need {
        ticket_id: Some(ticket.into()),
        session_id: session.map(Into::into),
        ..need(NeedKind::Ticket, project, title, minutes)
    }
}

fn view(project: &Project, view: &str, brain: &str, title: &str, minutes: f64) -> Need {
    Need {
        view_id: Some(view.into()),
        session_id: Some(brain.into()),
        ..need(NeedKind::View, project, title, minutes)
    }
}

/// What one state of a fake machine answers.
struct Machine {
    /// Its hello, or None for the fixtures' own.
    hello: Option<Hello>,
    /// Its projects; a state that leaves them out has the fixtures' own.
    projects: Vec<Project>,
    write_projects: bool,
    /// Each project's board. A project with none counts nothing.
    boards: Vec<BoardSnapshot>,
    /// Forms, tickets and views that need you: the waiting cards are added.
    needs: Vec<Need>,
    /// The events a socket gets as it opens, or None for the list of needs
    /// alone.
    events: Option<Vec<Event>>,
}

impl Machine {
    /// Everything that needs you, oldest first, as `needs:list` gives it
    /// (MOB-060, MOB-068): the waiting Claude cards, titled as the board
    /// titles them (MOB-062), and the rest. A session on a rail's ticket is
    /// the ticket's.
    fn needs(&self) -> Vec<Need> {
        let mut needs = self.needs.clone();
        for board in &self.boards {
            for card in &board.cards {
                let node = &card.node;
                if card.status != SessionStatus::Waiting
                    || node.archived
                    || node.view_of.is_some()
                    || node.rail().is_some()
                {
                    continue;
                }
                let meta = card.meta.as_ref().expect("a Claude card has a transcript");
                needs.push(Need {
                    session_id: Some(node.session_id.clone()),
                    since: meta.updated_at,
                    ..need(NeedKind::Waiting, &board.project, &meta.title, 0.0)
                });
            }
        }
        needs.sort_by(|a, b| a.since.total_cmp(&b.since));
        needs
    }

    fn stats(&self) -> Value {
        let mut all = Map::new();
        for project in &self.projects {
            let counted = self
                .boards
                .iter()
                .find(|board| board.project.id == project.id)
                .map(stats)
                .unwrap_or_default();
            all.insert(project.id.clone(), json!(counted));
        }
        Value::Object(all)
    }

    fn write(&self, writer: &mut Writer, folder: &str) {
        if let Some(hello) = &self.hello {
            writer.json(&format!("{folder}hello.json"), hello);
        }
        let needs = self.needs();
        let events = self
            .events
            .clone()
            .unwrap_or_else(|| vec![Event::Needs { needs: needs.clone() }]);
        writer.json(&format!("{folder}events.json"), &events);
        if self.write_projects {
            writer.json(&format!("{folder}answers/projects/list.json"), &self.projects);
        }
        writer.json(&format!("{folder}answers/projects/stats.json"), &self.stats());
        writer.json(&format!("{folder}answers/needs/list.json"), &needs);
        for board in &self.boards {
            writer.json(&format!("{folder}answers/board/load/{}.json", board.project.id), board);
        }
    }
}

fn shop() -> Project {
    Project {
        worktrees: Some(true),
        ..opened(project("p-shop", "Shop", FolderColor::Orange), 5.0)
    }
}

fn site() -> Project {
    Project {
        group_id: Some("g-web".into()),
        focused: Some(true),
        ..project("p-site", "Website", FolderColor::Blue)
    }
}

fn prototype() -> Project {
    Project {
        archived: Some(true),
        ..project("p-old", "Prototype", FolderColor::Graphite)
    }
}

/// The fixtures themselves: Studio, a Mac, with one of each kind of need.
fn studio() -> Machine {
    let (shop, site) = (shop(), site());
    let needs = vec![
        ticket(&shop, "t-4", "T-4 Add the CSV export", Some("s-4"), 42.0),
        form(&site, "s-2", "Pick the hero image", 6.0),
        view(&site, "v-sales", "s-6", "Sales this week", 1.0),
    ];
    let shop_board = board(
        &shop,
        vec![
            card(
                "s-1",
                "Fix the checkout total",
                SessionStatus::Waiting,
                12.0,
                "Each line is rounded before the lines are added up, so the cents drift. Shall I make the change?",
            ),
            card(
                "s-3",
                "Move the totals into one place",
                SessionStatus::Working,
                2.0,
                "Moving the rounding into total.ts, then its callers.",
            ),
            on_rail(
                card("s-4", "T-4 Add the CSV export", SessionStatus::Waiting, 42.0, ""),
                "r-build",
                "t-4",
            ),
            card(
                "s-5",
                "Tidy the README",
                SessionStatus::Done,
                3.0 * HOUR,
                "The README now starts with how to run the shop on your Mac.",
            ),
            terminal("s-7"),
            archived(card(
                "s-8",
                "Try a one-page checkout",
                SessionStatus::Done,
                3.0 * 24.0 * HOUR,
                "",
            )),
        ],
    );
    let site_board = board(
        &site,
        vec![
            live(card(
                "s-2",
                "Refresh the landing page",
                SessionStatus::Done,
                6.0,
                "I've put three hero images up for you to pick from.",
            )),
            card(
                "s-9",
                "Write the pricing page",
                SessionStatus::Working,
                4.0,
                "Drafting the copy for the three plans.",
            ),
            brain("s-6", "v-sales", SessionStatus::Waiting, 1.0),
            card(
                "s-10",
                "Fix the footer links",
                SessionStatus::Done,
                26.0 * HOUR,
                "All 14 footer links point at live pages now.",
            ),
            terminal("s-11"),
        ],
    );
    let mut machine = Machine {
        hello: Some(hello("Studio", MachineKind::Mac)),
        projects: vec![shop, site, prototype()],
        write_projects: true,
        boards: vec![shop_board, site_board],
        needs,
        events: None,
    };
    machine.events = Some(vec![
        Event::Status {
            session_id: "s-1".into(),
            status: SessionStatus::Waiting,
            live: true,
        },
        Event::Needs { needs: machine.needs() },
        Event::Queue {
            session_id: "s-1".into(),
            items: queue(),
        },
        Event::BoardChanged {
            project_id: "p-shop".into(),
        },
    ]);
    machine
}

/// `states/none`: Studio with nothing that needs you and nothing working.
fn none() -> Machine {
    let (shop, site) = (shop(), site());
    let shop_board = board(
        &shop,
        vec![
            live(card(
                "s-1",
                "Fix the checkout total",
                SessionStatus::Done,
                9.0,
                "The total is rounded once, at the end, and the tests pass.",
            )),
            card(
                "s-3",
                "Move the totals into one place",
                SessionStatus::Done,
                40.0,
                "Every total goes through total.ts now.",
            ),
            card(
                "s-5",
                "Tidy the README",
                SessionStatus::Done,
                3.0 * HOUR,
                "The README now starts with how to run the shop on your Mac.",
            ),
        ],
    );
    let site_board = board(
        &site,
        vec![card(
            "s-9",
            "Write the pricing page",
            SessionStatus::Done,
            2.0 * HOUR,
            "The pricing page is up at /pricing.",
        )],
    );
    // As a machine says it when the fixtures' Studio comes to this: nothing
    // needs you, the waiting and working sessions are done, and Shop's
    // board changed.
    let events = vec![
        Event::Needs { needs: Vec::new() },
        Event::Status {
            session_id: "s-1".into(),
            status: SessionStatus::Done,
            live: true,
        },
        Event::Status {
            session_id: "s-3".into(),
            status: SessionStatus::Done,
            live: false,
        },
        Event::BoardChanged {
            project_id: shop.id.clone(),
        },
    ];
    Machine {
        hello: None,
        projects: vec![shop, site, prototype()],
        write_projects: false,
        boards: vec![shop_board, site_board],
        needs: Vec::new(),
        events: Some(events),
    }
}

/// `states/many`: Studio with more than a phone's screen holds.
fn many() -> Machine {
    let shop = opened(shop(), 5.0);
    let site = opened(site(), 20.0);
    let billing = opened(project("p-billing", "Billing", FolderColor::Red), 45.0);
    let design = opened(project("p-design", "Design system", FolderColor::Purple), 3.0 * HOUR);
    let data = opened(project("p-data", "Data pipeline", FolderColor::Yellow), 5.0 * HOUR);
    let infra = opened(project("p-infra", "Infra", FolderColor::Graphite), 26.0 * HOUR);
    let mobile = opened(project("p-mobile", "Mobile app", FolderColor::Pink), 2.0 * 24.0 * HOUR);
    let needs = vec![
        ticket(&billing, "t-12", "T-12 Retry failed payments", None, 3.0 * 24.0 * HOUR),
        view(&data, "v-signups", "s-d9", "Daily signups", 26.0 * HOUR),
        form(&shop, "s-5", "Pick the shipping options", 3.0 * HOUR),
        ticket(&shop, "t-9", "T-9 Gift cards", Some("s-s9"), 2.0 * HOUR + 5.0),
        form(&design, "s-g1", "Name the new colour tokens", 41.0),
        ticket(&data, "t-31", "T-31 Backfill March", Some("s-d4"), 15.0),
        view(&billing, "v-refunds", "s-b9", "Refunds this month", 8.0),
        form(&site, "s-2", "Pick the hero image", 1.0),
    ];
    let boards = vec![
        board(
            &shop,
            vec![
                card(
                    "s-1",
                    "Fix the checkout total",
                    SessionStatus::Waiting,
                    3.0,
                    "Shall I round once, at the end?",
                ),
                card(
                    "s-3",
                    "Move the totals into one place",
                    SessionStatus::Working,
                    2.0,
                    "Moving the rounding into total.ts, then its callers.",
                ),
                live(card(
                    "s-5",
                    "Shipping for Europe",
                    SessionStatus::Done,
                    3.0 * HOUR,
                    "Three ways to ship to Europe are up for you to pick from.",
                )),
                on_rail(
                    card("s-s9", "T-9 Gift cards", SessionStatus::Done, 2.0 * HOUR + 5.0, ""),
                    "r-build",
                    "t-9",
                ),
            ],
        ),
        board(
            &site,
            vec![
                live(card(
                    "s-2",
                    "Refresh the landing page",
                    SessionStatus::Done,
                    1.0,
                    "I've put three hero images up for you to pick from.",
                )),
                card(
                    "s-9",
                    "Write the pricing page",
                    SessionStatus::Working,
                    4.0,
                    "Drafting the copy for the three plans.",
                ),
                card(
                    "s-12",
                    "Rewrite the pricing FAQ",
                    SessionStatus::Waiting,
                    27.0,
                    "Can I drop the question about invoices?",
                ),
            ],
        ),
        board(
            &billing,
            vec![
                card(
                    "s-b1",
                    "Split invoices by currency",
                    SessionStatus::Working,
                    11.0,
                    "Adding a currency column to the invoices table.",
                ),
                brain("s-b9", "v-refunds", SessionStatus::Waiting, 8.0),
            ],
        ),
        board(
            &design,
            vec![live(card(
                "s-g1",
                "New colour tokens",
                SessionStatus::Done,
                41.0,
                "The tokens are up for you to name.",
            ))],
        ),
        board(
            &data,
            vec![
                card(
                    "s-d1",
                    "Load the March events",
                    SessionStatus::Working,
                    34.0,
                    "Loading day 18 of 31.",
                ),
                on_rail(
                    card("s-d4", "T-31 Backfill March", SessionStatus::Done, 15.0, ""),
                    "r-data",
                    "t-31",
                ),
                brain("s-d9", "v-signups", SessionStatus::Waiting, 26.0 * HOUR),
            ],
        ),
        board(
            &infra,
            vec![card(
                "s-i1",
                "Upgrade the Postgres cluster",
                SessionStatus::Waiting,
                5.0 * HOUR,
                "May I restart the replica now?",
            )],
        ),
        board(
            &mobile,
            vec![
                card(
                    "s-m1",
                    "Fix the login screen on small phones",
                    SessionStatus::Waiting,
                    65.0,
                    "Shall I shrink the logo, or move it up?",
                ),
                card(
                    "s-m2",
                    "Add dark mode to Settings",
                    SessionStatus::Working,
                    6.0,
                    "Going through the Settings screens one by one.",
                ),
            ],
        ),
    ];
    Machine {
        hello: None,
        projects: vec![shop, site, billing, design, data, infra, mobile, prototype()],
        write_projects: true,
        boards,
        needs,
        events: None,
    }
}

/// `states/box`: Box, a server of its own.
fn server() -> Machine {
    let api = opened(project("p-api", "API", FolderColor::Green), 30.0);
    let docs = opened(project("p-docs", "Docs", FolderColor::Purple), 4.0 * HOUR);
    let support = project("p-support", "Support bot", FolderColor::Blue);
    let needs = vec![
        ticket(&docs, "t-7", "T-7 Document the webhooks", Some("s-x4"), 50.0),
        form(&support, "s-x7", "Choose the escalation rules", 4.0),
    ];
    let boards = vec![
        board(
            &api,
            vec![
                card(
                    "s-x1",
                    "Rate-limit the export endpoint",
                    SessionStatus::Waiting,
                    18.0,
                    "Should the limit be per member or per server?",
                ),
                card(
                    "s-x2",
                    "Add pagination to /orders",
                    SessionStatus::Working,
                    7.0,
                    "Writing the tests for the next-page cursor.",
                ),
            ],
        ),
        board(
            &docs,
            vec![on_rail(
                card("s-x4", "T-7 Document the webhooks", SessionStatus::Done, 50.0, ""),
                "r-docs",
                "t-7",
            )],
        ),
        board(
            &support,
            vec![live(card(
                "s-x7",
                "Escalate angry customers",
                SessionStatus::Done,
                4.0,
                "Three ways to escalate are up for you to choose from.",
            ))],
        ),
    ];
    Machine {
        hello: Some(hello("Box", MachineKind::Server)),
        projects: vec![api, docs, support],
        write_projects: true,
        boards,
        needs,
        events: None,
    }
}

fn queue() -> Vec<QueuedPrompt> {
    vec![QueuedPrompt {
        id: "q-1".into(),
        text: "Then add a test for it".into(),
        at: DAY - 2.0 * MINUTE,
    }]
}

/// A short session as Claude Code writes its transcript: a prompt, words,
/// a tool call and its result, and a question back.
fn transcript() -> Vec<Value> {
    let at = |second: u32| format!("2026-12-09T09:{:02}:{:02}Z", 50 + second / 60, second % 60);
    let user = |uuid: &str, second: u32, content: Value| json!({ "type": "user", "uuid": uuid, "timestamp": at(second), "message": { "role": "user", "content": content } });
    let assistant = |uuid: &str, second: u32, block: Value| json!({ "type": "assistant", "uuid": uuid, "timestamp": at(second), "message": { "role": "assistant", "content": [block] } });
    vec![
        user(
            "u-1",
            0,
            json!("The checkout total is a cent off sometimes. Can you find out why?"),
        ),
        assistant(
            "a-1",
            4,
            json!({ "type": "text", "text": "I'll look at how the total is rounded." }),
        ),
        assistant(
            "a-2",
            5,
            json!({ "type": "tool_use", "id": "toolu_01", "name": "Read", "input": { "file_path": "/Users/example/Code/shop/src/checkout/total.ts" } }),
        ),
        user(
            "u-2",
            6,
            json!([{ "type": "tool_result", "tool_use_id": "toolu_01", "is_error": false, "content": [{ "type": "text", "text": "export const total = (lines: Line[]) =>\n  lines.reduce((sum, line) => sum + round(line.price * line.qty), 0);" }] }]),
        ),
        assistant(
            "a-3",
            15,
            json!({ "type": "text", "text": "Each line is **rounded before** the lines are added up, so the cents drift. Rounding once, at the end, fixes it.\n\nShall I make the change?" }),
        ),
    ]
}

/// Writes the fixtures that differ from what's there, removes the ones it
/// no longer writes, and says which.
struct Writer {
    dir: PathBuf,
    written: BTreeSet<String>,
    changed: Vec<String>,
}

impl Writer {
    fn json<T: serde::Serialize>(&mut self, path: &str, value: &T) {
        let text = nodus_domain::json::to_string_pretty(value).unwrap();
        self.file(path, &format!("{text}\n"));
    }

    fn file(&mut self, path: &str, text: &str) {
        self.written.insert(path.to_owned());
        let file = self.dir.join(path);
        let was = fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
        if was != text {
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
            self.changed.push(path.to_owned());
        }
    }

    /// Removes every file under the folder it didn't write.
    fn remove_the_rest(&mut self) {
        let mut found = Vec::new();
        files(&self.dir, &self.dir, &mut found);
        for path in found {
            if !self.written.contains(&path) {
                fs::remove_file(self.dir.join(&path)).unwrap();
                self.changed.push(format!("{path} (removed)"));
            }
        }
    }
}

/// Every file under `dir`, as paths from `root` with `/` between folders.
fn files(root: &Path, dir: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, found);
        } else {
            let relative = path.strip_prefix(root).unwrap();
            let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
            found.push(parts.join("/"));
        }
    }
}

#[test]
fn the_ios_fixtures_are_the_domains_own_values() {
    let mut writer = Writer {
        dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/ios/Fixtures"),
        written: BTreeSet::new(),
        changed: Vec::new(),
    };
    studio().write(&mut writer, "");
    none().write(&mut writer, "states/none/");
    many().write(&mut writer, "states/many/");
    server().write(&mut writer, "states/box/");
    writer.json("answers/session/queue.json", &queue());
    writer.json(
        "answers/voice/transcribe.json",
        &TranscribeResult::Text {
            text: "Round the total once, at the end".into(),
        },
    );
    let lines: String = transcript().iter().map(|line| format!("{line}\n")).collect();
    writer.file("chats/s-1.jsonl", &lines);
    writer.remove_the_rest();
    assert!(
        writer.changed.is_empty(),
        "The iOS fixtures were out of date, so they've been written again; commit them: {}",
        writer.changed.join(", ")
    );
}

/// What each state shows agrees with itself: its counts, its waiting rows
/// and its boards come from the same cards.
#[test]
fn each_state_agrees_with_itself() {
    for (name, machine) in [
        ("studio", studio()),
        ("none", none()),
        ("many", many()),
        ("box", server()),
    ] {
        let needs = machine.needs();
        let waiting = needs.iter().filter(|need| need.kind == NeedKind::Waiting).count() as u32;
        let stats = machine.stats();
        let counted: u32 = machine
            .projects
            .iter()
            .map(|project| stats[&project.id]["waiting"].as_u64().unwrap() as u32)
            .sum();
        let on_rails = machine
            .boards
            .iter()
            .flat_map(|board| &board.cards)
            .filter(|card| card.status == SessionStatus::Waiting && card.live && card.node.rail().is_some())
            .count() as u32;
        assert_eq!(counted, waiting + on_rails, "{name}: waiting counts");
        for need in &needs {
            assert!(
                machine.projects.iter().any(|project| project.id == need.project_id
                    && project.name == need.project_name
                    && project.archived != Some(true)),
                "{name}: {need:?} is for a project it doesn't list"
            );
        }
        assert!(
            needs.windows(2).all(|pair| pair[0].since <= pair[1].since),
            "{name}: order"
        );
    }
    assert!(none().needs().is_empty());
    assert!(many().needs().len() >= 12, "more than a phone's screen holds");
}
