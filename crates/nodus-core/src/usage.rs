//! Counting which features get used (docs/specs/29-usage.md): the core's
//! half. What's recorded and when, the switch and `DO_NOT_TRACK`, the
//! install id, and `app_daily`. The values, the queue and the sender are
//! `nodus-usage`'s.
//!
//! A core counts only when it's given a [`Setup`] (the app gives its own,
//! [`Setup::from_process`]); a server's core never does (USAGE-006).

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use nodus_store::{State, Store, UsageDay};
use nodus_usage::{Cards, Daily, Event, Few, Go, HoursOpen, Machine, OnceAMinute, Outbox, Projects, Prompts, Queue};
use nodus_usage::{QUIT_WAIT, ServerProjects};

pub use nodus_usage::{Board, By, Feature, Kind, Setup, Use, Via};

use crate::Nodus;
use crate::nodus::{Inner, lock};

/// How often the date is looked at and the day's open time saved (USAGE-030).
const TICK: Duration = Duration::from_secs(60);
/// The most events held in memory before the login shell's environment has
/// been read (USAGE-003).
const HELD: usize = 500;

/// Whether counting is on, as the UI shows it (USAGE-020).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageState {
    /// Every rule allows it (USAGE-001).
    pub on: bool,
    /// `DO_NOT_TRACK` is set, here or in the login shell (USAGE-003): the
    /// switch shows off, greyed out (USAGE-201).
    pub do_not_track: bool,
    /// The note is due (USAGE-190): counting is on, and the note hasn't
    /// been answered with OK or Turn off.
    pub note_due: bool,
}

/// `nodus.usage()`.
pub struct UsageApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl UsageApi<'_> {
    /// One `feature_used` (USAGE-050): recorded only while counting is on
    /// (USAGE-001), and at most once a minute with the same values
    /// (USAGE-012). It's queued, and sent once the note has been on screen
    /// (USAGE-007). Returns at once, and does nothing while counting is off.
    pub fn record(&self, feature: Feature, via: Via, kind: Option<Kind>, by: By, board: Board) {
        let inner = &self.nodus.inner;
        inner.usage.use_feature(
            inner,
            Use {
                feature,
                via,
                kind,
                by,
                board,
            },
        );
    }

    /// USAGE-191: the note has been drawn in a visible window, so sending
    /// can start.
    pub fn notice_seen(&self) {
        let inner = &self.nodus.inner;
        if inner.usage.setup.is_none() {
            return;
        }
        inner.store.update(|state| {
            state.usage.notice_seen_at.get_or_insert_with(crate::projects::now_ms);
        });
    }

    /// USAGE-192: the note was answered, OK or Turn off, so it doesn't show
    /// again. Turn off also turns the switch off, through settings.
    pub fn note_closed(&self) {
        let inner = &self.nodus.inner;
        if inner.usage.setup.is_none() {
            return;
        }
        inner.store.update(|state| {
            state.usage.note_closed_at.get_or_insert_with(crate::projects::now_ms);
        });
    }

    /// USAGE-032: a prompt the core doesn't send itself, for the day's
    /// count: a new session the bar starts with one. Messages sent through
    /// [`crate::SessionsApi::send`] and [`crate::SessionsApi::deliver`]
    /// are counted there.
    pub fn prompted(&self) {
        let inner = &self.nodus.inner;
        inner.usage.prompted(inner);
    }

    /// Whether counting is on, and whether the note is due (USAGE-020).
    /// Waits for the login shell's environment, which may set
    /// `DO_NOT_TRACK` (PLAT-128).
    pub async fn state(&self) -> UsageState {
        self.nodus.env().await;
        let inner = &self.nodus.inner;
        let usage = &inner.usage;
        if usage.setup.is_none() {
            return UsageState::default();
        }
        let do_not_track = usage.do_not_track(inner).unwrap_or(false);
        let on = usage.on(inner);
        let answered = inner.store.read(|state| state.usage.note_closed_at.is_some());
        UsageState {
            on,
            do_not_track,
            note_due: on && !answered,
        }
    }
}

/// Every `feature_used` a core is asked to record that part B allows,
/// before any rule (USAGE-001, USAGE-012) decides whether it's kept: for
/// tests, which give one as [`crate::NodusConfig::usage_tap`] (T-226).
#[derive(Debug, Clone, Default)]
pub struct Recorded(Arc<Mutex<Vec<Use>>>);

impl Recorded {
    /// What was recorded since the last take, in order.
    pub fn take(&self) -> Vec<Use> {
        std::mem::take(&mut *lock(&self.0))
    }
}

/// USAGE-170: Claude's tool calls that succeeded, as `by: claude` on a
/// laptop board: a server board's calls run on its server, which counts
/// nothing (USAGE-006).
pub(crate) struct ClaudeUses(pub(crate) Weak<Inner>);

impl nodus_tools::ToolUse for ClaudeUses {
    fn used(&self, feature: Feature, via: Via, kind: Option<Kind>) {
        let Some(inner) = self.0.upgrade() else { return };
        inner.usage.use_feature(
            &inner,
            Use {
                feature,
                via,
                kind,
                by: By::Claude,
                board: Board::Laptop,
            },
        );
    }
}

/// The core's counting.
pub(crate) struct Usage {
    /// What this build and process allow; none for a core that never counts.
    setup: Option<Setup>,
    /// Tests' copy of what's recorded.
    tap: Option<Recorded>,
    /// The machine every event names; none where nothing is counted.
    machine: Option<Machine>,
    /// The queue and its sender, while there's a setup.
    outbox: Option<Arc<Outbox>>,
    memory: Mutex<Memory>,
}

#[derive(Default)]
struct Memory {
    once: OnceAMinute,
    /// Events recorded before the login shell's environment was read, with
    /// when (USAGE-003).
    held: Vec<(Event, f64)>,
    /// Open time and prompts since the day was last saved (USAGE-015).
    open_ms: u64,
    prompts: u64,
    /// When the open time was last counted.
    counted_at: Option<Instant>,
}

impl Usage {
    /// Counting for a core with `setup`, keeping its queue in `user_data`.
    /// A server never counts (USAGE-006).
    pub(crate) fn new(setup: Option<Setup>, tap: Option<Recorded>, user_data: &std::path::Path, server: bool) -> Self {
        let setup = setup.filter(|_| !server);
        let outbox = setup.as_ref().map(|setup| {
            Arc::new(Outbox::new(
                Queue::new(user_data),
                &setup.host,
                setup.key.as_deref(),
                setup.every,
            ))
        });
        Self {
            machine: setup.as_ref().and_then(|_| Machine::current(crate::VERSION)),
            setup,
            tap,
            outbox,
            memory: Mutex::default(),
        }
    }

    /// Whether this build and process may count at all: a key, no
    /// automation or CI, a machine it can name (USAGE-004, USAGE-005).
    fn can_count(&self) -> bool {
        self.machine.is_some() && self.setup.as_ref().is_some_and(Setup::can_count)
    }

    /// `DO_NOT_TRACK`, here or in the login shell; none until the login
    /// shell's environment has been read (USAGE-003).
    fn do_not_track(&self, inner: &Inner) -> Option<bool> {
        let here = self.setup.as_ref().is_some_and(|setup| setup.do_not_track);
        let env = inner.env.borrow();
        let shell = env.as_ref()?;
        Some(here || nodus_usage::do_not_track(shell.var("DO_NOT_TRACK")))
    }

    /// USAGE-001: every rule allows counting. False until the login shell's
    /// environment has been read.
    fn on(&self, inner: &Inner) -> bool {
        self.can_count()
            && inner.store.read(|state| state.settings.count_usage)
            && self.do_not_track(inner) == Some(false)
    }

    /// Whether batches may go: counting is on and the note has been on
    /// screen (USAGE-007).
    fn may_send(&self, inner: &Inner) -> bool {
        self.on(inner) && inner.store.read(|state| state.usage.notice_seen_at.is_some())
    }

    /// One `feature_used`, from [`UsageApi::record`] or a tool call:
    /// dropped (failing a debug build) when part B doesn't list its `via`
    /// or `kind` (USAGE-020).
    fn use_feature(&self, inner: &Inner, used: Use) {
        let Use { feature, via, kind, .. } = used;
        if !feature.allows(via, kind) {
            debug_assert!(false, "part B doesn't list {feature:?} via {via:?}, kind {kind:?}");
            return;
        }
        if let Some(tap) = &self.tap {
            lock(&tap.0).push(used);
        }
        self.record(inner, used);
    }

    fn record(&self, inner: &Inner, used: Use) {
        if !self.can_count() {
            return;
        }
        // Held across queueing, so turning off (which takes it first) never
        // races an event into the queue it deletes.
        let mut memory = lock(&self.memory);
        if !inner.store.read(|state| state.settings.count_usage) {
            return;
        }
        let ready = match self.do_not_track(inner) {
            Some(true) => return,
            Some(false) => true,
            None => false,
        };
        if !memory.once.allows(used, Instant::now()) {
            return;
        }
        let event = (Event::FeatureUsed(used), crate::projects::now_ms());
        if ready {
            self.queue(&inner.store, &[event]);
        } else if memory.held.len() < HELD {
            memory.held.push(event);
        }
    }

    fn prompted(&self, inner: &Inner) {
        if !self.can_count() || self.do_not_track(inner) == Some(true) {
            return;
        }
        if inner.store.read(|state| state.settings.count_usage) {
            lock(&self.memory).prompts += 1;
        }
    }

    /// Writes `events` to the queue under the install id, made now if
    /// there's none (USAGE-008).
    fn queue(&self, store: &Store, events: &[(Event, f64)]) {
        let (Some(outbox), Some(machine)) = (&self.outbox, &self.machine) else {
            return;
        };
        if events.is_empty() {
            return;
        }
        let id = store.update(|state| {
            state
                .usage
                .install_id
                .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
                .clone()
        });
        let events: Vec<serde_json::Value> = events
            .iter()
            .map(|(event, at)| event.to_json(&id, machine, *at, &uuid::Uuid::new_v4().to_string()))
            .collect();
        outbox.push(&events);
    }

    /// USAGE-009, and USAGE-003 while `DO_NOT_TRACK` is set: the queue and
    /// what's held go, the install id and the day are deleted, and the
    /// once-a-minute memory is cleared. When the note was seen and the last
    /// `app_daily` stay.
    pub(crate) fn forget(&self, store: &Store) {
        if self.setup.is_none() {
            return;
        }
        let mut memory = lock(&self.memory);
        *memory = Memory::default();
        if let Some(outbox) = &self.outbox {
            outbox.delete();
        }
        store.update(|state| {
            state.usage.install_id = None;
            state.usage.day = None;
        });
    }

    /// The login shell's environment has been read (USAGE-003): what was
    /// held goes to the queue, or everything is forgotten while
    /// `DO_NOT_TRACK` is set.
    fn env_read(&self, inner: &Inner) {
        if self.do_not_track(inner) == Some(true) {
            self.forget(&inner.store);
            return;
        }
        let mut memory = lock(&self.memory);
        let held = std::mem::take(&mut memory.held);
        if self.on(inner) {
            self.queue(&inner.store, &held);
        }
    }

    /// Counts the open time since the last count and saves it with the
    /// prompts to the day (USAGE-015); then, `daily`, records `app_daily`
    /// the first time the date isn't `lastDaily` (USAGE-030). `today` is
    /// the local date.
    fn tick(&self, inner: &Inner, today: &str, daily: bool) {
        let mut memory = lock(&self.memory);
        let now = Instant::now();
        // Capped, so a machine asleep between two ticks isn't counted open
        // where the clock goes on through sleep.
        let open = memory
            .counted_at
            .replace(now)
            .map_or(Duration::ZERO, |at| now.saturating_duration_since(at).min(2 * TICK));
        if !self.on(inner) {
            memory.open_ms = 0;
            memory.prompts = 0;
            return;
        }
        memory.open_ms += u64::try_from(open.as_millis()).unwrap_or(u64::MAX);
        let (open_ms, prompts) = (std::mem::take(&mut memory.open_ms), std::mem::take(&mut memory.prompts));
        let recorded = inner.store.update(|state| {
            let usage = &mut state.usage;
            let day = usage.day.get_or_insert_with(|| UsageDay {
                date: today.to_owned(),
                ..UsageDay::default()
            });
            day.open_ms += open_ms as f64;
            day.prompts += prompts as f64;
            let before = (day.date != today).then(|| {
                std::mem::replace(
                    day,
                    UsageDay {
                        date: today.to_owned(),
                        ..UsageDay::default()
                    },
                )
            });
            if !daily || usage.last_daily.as_deref() == Some(today) {
                return None;
            }
            usage.last_daily = Some(today.to_owned());
            Some(app_daily(state, before.as_ref()))
        });
        if let Some(daily) = recorded {
            self.queue(&inner.store, &[(Event::AppDaily(daily), crate::projects::now_ms())]);
        }
    }

    /// What quitting does (USAGE-011, USAGE-015): the day's open time saved,
    /// and the queue sent, given [`QUIT_WAIT`] at most. Run on the quitting
    /// thread, outside the core's runtime.
    pub(crate) fn quit(&self, inner: &Inner) {
        if self.setup.is_none() {
            return;
        }
        self.tick(inner, &today(), false);
        let Some(outbox) = self.outbox.clone().filter(|o| !o.is_empty()) else {
            return;
        };
        if !self.may_send(inner) {
            return;
        }
        let (done, flushed) = std::sync::mpsc::channel();
        inner.runtime.spawn(async move {
            let _ = tokio::time::timeout(QUIT_WAIT, outbox.flush(|| Go::Send)).await;
            let _ = done.send(());
        });
        // A test quitting inside a one-thread runtime can't wait for it.
        let one_thread = tokio::runtime::Handle::try_current()
            .is_ok_and(|rt| rt.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread);
        if !one_thread {
            let _ = flushed.recv_timeout(QUIT_WAIT + Duration::from_millis(100));
        }
    }
}

/// `app_daily` (USAGE-030…USAGE-037): the day before, if there was one,
/// and the app as it is now.
fn app_daily(state: &State, before: Option<&UsageDay>) -> Daily {
    let laptop = || state.projects.iter().filter(|p| p.server.is_none());
    let boards = || laptop().filter_map(|p| state.board(&p.id));
    let cards = boards()
        .flat_map(|board| board.nodes.values())
        .filter(|node| !node.archived && node.run_of.is_none() && node.view_of.is_none())
        .count();
    Daily {
        hours_open: before.map(|day| HoursOpen::of(day.open_ms.max(0.0) as u64)),
        prompts: before.map(|day| Prompts::of(day.prompts.max(0.0) as u64)),
        cards: Cards::of(cards),
        projects: Projects::of(laptop().count()),
        server_projects: ServerProjects::of(state.projects.iter().filter(|p| p.server.is_some()).count()),
        rails: Few::of(boards().map(|board| board.rails.values().count()).sum()),
        views: Few::of(boards().map(|board| board.views.len()).sum()),
    }
}

/// The local date, `YYYY-MM-DD`.
fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// USAGE-003, USAGE-011, USAGE-030: once the login shell's environment has
/// been read, what was held is queued (or forgotten), the sender starts,
/// and every minute from then the open time is counted and the date looked
/// at, the first time at once.
pub(crate) async fn follow_usage(core: Weak<Inner>) {
    let mut env = {
        let Some(inner) = core.upgrade() else {
            return;
        };
        if inner.usage.setup.is_none() {
            return;
        }
        inner.env.clone()
    };
    if env.wait_for(Option::is_some).await.is_err() {
        return;
    }
    {
        let Some(inner) = core.upgrade() else {
            return;
        };
        inner.usage.env_read(&inner);
        if let Some(outbox) = inner.usage.outbox.clone() {
            let gate = core.clone();
            inner.runtime.spawn(async move {
                outbox
                    .run(|| match gate.upgrade() {
                        None => Go::Stop,
                        Some(inner) if inner.usage.may_send(&inner) => Go::Send,
                        Some(_) => Go::Hold,
                    })
                    .await;
            });
        }
    }
    let mut every = tokio::time::interval(TICK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let Some(inner) = core.upgrade() else {
            return;
        };
        inner.usage.tick(&inner, &today(), true);
    }
}

impl Nodus {
    /// Counting which features get used (spec 29).
    pub fn usage(&self) -> UsageApi<'_> {
        UsageApi { nodus: self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EnvSource, NodusConfig};
    use nodus_domain::SettingsPatch;
    use nodus_platform::Env;
    use nodus_platform::env::EnvMap;
    use serde_json::Value;

    /// A core that counts, sending to nowhere, with `vars` as the login
    /// shell's environment.
    fn counting(vars: &[(&str, &str)]) -> (tempfile::TempDir, Nodus) {
        let dir = tempfile::tempdir().unwrap();
        let vars: EnvMap = vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        let nodus = Nodus::start(NodusConfig {
            env: EnvSource::Given(Env::given(vars, None)),
            home: dir.path().join("home"),
            usage: Some(Setup::read(|name| match name {
                "NODUS_USAGE_URL" => Some("http://127.0.0.1:9".into()),
                "NODUS_USAGE_KEY" => Some("phc_test".into()),
                _ => None,
            })),
            ..NodusConfig::new(dir.path().join("userData"), tokio::runtime::Handle::current())
        })
        .unwrap();
        (dir, nodus)
    }

    fn queued(nodus: &Nodus) -> Vec<Value> {
        let queue = Queue::new(&nodus.inner.user_data);
        queue.oldest(usize::MAX)
    }

    fn note_new(nodus: &Nodus, via: Via) {
        nodus
            .usage()
            .record(Feature::NoteNew, via, None, By::You, Board::Laptop);
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_012_records_once_a_minute_under_one_install_id() {
        let (_dir, nodus) = counting(&[]);
        assert!(nodus.usage().state().await.on);
        note_new(&nodus, Via::Menu);
        note_new(&nodus, Via::Menu);
        note_new(&nodus, Via::Paste);
        let events = queued(&nodus);
        assert_eq!(events.len(), 2);
        let id = nodus.inner.store.read(|s| s.usage.install_id.clone()).unwrap();
        assert!(uuid::Uuid::parse_str(&id).is_ok());
        assert!(events.iter().all(|e| e["distinct_id"] == id.as_str()));
        assert_eq!(events[1]["properties"]["via"], "paste");
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_009_turning_off_deletes_the_queue_and_the_install_id() {
        let (_dir, nodus) = counting(&[]);
        nodus.usage().state().await;
        note_new(&nodus, Via::Menu);
        nodus.usage().notice_seen();
        nodus.inner.usage.tick(&nodus.inner, "2026-12-11", true);
        let file = Queue::new(&nodus.inner.user_data).file().to_owned();
        assert!(file.exists());
        let first = nodus.inner.store.read(|s| s.usage.install_id.clone()).unwrap();
        nodus
            .settings()
            .update(SettingsPatch {
                count_usage: Some(false),
                ..SettingsPatch::default()
            })
            .await;
        assert!(!file.exists(), "the queue is deleted");
        let usage = nodus.inner.store.read(|s| s.usage.clone());
        assert_eq!((usage.install_id, usage.day), (None, None));
        assert!(
            usage.notice_seen_at.is_some() && usage.last_daily.is_some(),
            "the note doesn't come back"
        );
        // Off, nothing is recorded and no id is made.
        note_new(&nodus, Via::Paste);
        nodus.usage().prompted();
        assert!(!file.exists());
        assert!(!nodus.usage().state().await.on);
        // On again: a new id, the first time it's needed.
        nodus
            .settings()
            .update(SettingsPatch {
                count_usage: Some(true),
                ..SettingsPatch::default()
            })
            .await;
        assert_eq!(nodus.inner.store.read(|s| s.usage.install_id.clone()), None);
        note_new(&nodus, Via::Menu);
        let second = nodus.inner.store.read(|s| s.usage.install_id.clone()).unwrap();
        assert_ne!(first, second);
        assert_eq!(queued(&nodus).len(), 1, "the minute starts afresh");
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_003_do_not_track_in_the_login_shell_turns_it_off_and_forgets() {
        let (_dir, nodus) = counting(&[("DO_NOT_TRACK", "1")]);
        nodus
            .inner
            .store
            .update(|s| s.usage.install_id = Some("left-over".into()));
        let state = nodus.usage().state().await;
        assert_eq!(
            state,
            UsageState {
                on: false,
                do_not_track: true,
                note_due: false
            }
        );
        nodus.inner.usage.env_read(&nodus.inner);
        assert_eq!(nodus.inner.store.read(|s| s.usage.install_id.clone()), None);
        note_new(&nodus, Via::Menu);
        assert!(queued(&nodus).is_empty());
        assert!(nodus.settings().get().await.count_usage, "the switch is left as it is");
        let (_dir, zero) = counting(&[("DO_NOT_TRACK", "0")]);
        assert!(zero.usage().state().await.on);
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_030_app_daily_tells_of_the_day_before_once_a_day() {
        let (_dir, nodus) = counting(&[]);
        nodus.usage().state().await;
        let inner = &nodus.inner;
        let usage = &inner.usage;
        // A first day: no day before, so no hours or prompts.
        usage.tick(inner, "2026-12-10", true);
        let first = queued(&nodus);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["event"], "app_daily");
        let properties = first[0]["properties"].as_object().unwrap();
        assert!(!properties.contains_key("hours_open") && !properties.contains_key("prompts"));
        assert_eq!(properties["projects"], "1");
        assert_eq!(properties["cards"], "0");
        // The rest of that day: prompts, and open time.
        for _ in 0..12 {
            nodus.usage().prompted();
        }
        lock(&usage.memory).open_ms = 5 * 60 * 60 * 1000;
        usage.tick(inner, "2026-12-10", true);
        assert_eq!(queued(&nodus).len(), 1, "once a day");
        let day = inner.store.read(|s| s.usage.day.clone()).unwrap();
        assert_eq!((day.date.as_str(), day.prompts), ("2026-12-10", 12.0));
        assert!(day.open_ms >= 5.0 * 60.0 * 60.0 * 1000.0);
        // The next day it opens: the day before's hours and prompts.
        usage.tick(inner, "2026-12-12", true);
        let events = queued(&nodus);
        assert_eq!(events.len(), 2);
        assert_eq!(events[1]["properties"]["hours_open"], "4-8");
        assert_eq!(events[1]["properties"]["prompts"], "11-50");
        let after = inner.store.read(|s| s.usage.clone());
        assert_eq!(after.last_daily.as_deref(), Some("2026-12-12"));
        assert_eq!(after.day.map(|d| (d.date, d.prompts)), Some(("2026-12-12".into(), 0.0)));
    }

    #[tokio::test]
    #[cfg_attr(
        not(any(target_os = "macos", windows)),
        ignore = "the app counts only on macOS and Windows (USAGE-013)"
    )]
    async fn usage_190_the_note_is_due_until_it_is_answered() {
        let (_dir, nodus) = counting(&[]);
        assert!(nodus.usage().state().await.note_due);
        // Seen, but the app quit before OK: it shows again next launch.
        nodus.usage().notice_seen();
        assert!(nodus.usage().state().await.note_due);
        nodus.usage().note_closed();
        assert!(!nodus.usage().state().await.note_due);
        // USAGE-192: turned off and on again, it doesn't come back.
        for on in [false, true] {
            nodus
                .settings()
                .update(SettingsPatch {
                    count_usage: Some(on),
                    ..SettingsPatch::default()
                })
                .await;
        }
        let state = nodus.usage().state().await;
        assert!(state.on && !state.note_due);
        let usage = nodus.inner.store.read(|s| s.usage.clone());
        assert!(usage.notice_seen_at.is_some() && usage.note_closed_at.is_some());
    }

    #[tokio::test]
    async fn usage_006_a_server_or_a_core_without_a_setup_never_counts() {
        let (_dir, plain) = crate::tests::nodus();
        note_new(&plain, Via::Menu);
        plain.usage().notice_seen();
        plain.usage().note_closed();
        plain.inner.usage.tick(&plain.inner, "2026-12-11", true);
        assert!(queued(&plain).is_empty());
        assert!(plain.inner.store.read(|s| s.usage.is_empty()));
        assert_eq!(plain.usage().state().await, UsageState::default());
        let server = Usage::new(Some(Setup::read(|_| None)), None, plain.inner.user_data.as_path(), true);
        assert!(server.setup.is_none() && server.outbox.is_none());
    }
}
