//! Sessions go on by themselves after a dropped connection (16 QUEUE-015…
//! QUEUE-018). A session's turn that ends on an error another request can
//! get past (`StopFailure` with a passing `error`, CHAT-016), with nothing
//! queued, is sent `Continue.` after a wait, as CHAT-053's Continue sends
//! it: 10 s, then 30 s, then 90 s, at most three times in a row. A turn
//! that runs to its end ends the streak, and so does a prompt that isn't
//! that `Continue.`. While a session waits, `Event::Continuing` says how
//! long is left; Cancel, anything sent into it, its working again or its
//! process ending stop the wait. On a server its core does this, and its
//! events reach the apps watching the board (18 SRV-026).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nodus_domain::{Event, SessionStatus, is_passing_api_error};
use serde_json::Value;

use crate::Nodus;
use crate::nodus::{Inner, lock};
use crate::pool::CONTINUE;

/// QUEUE-016: the wait before each `Continue.` in a row.
pub(crate) const WAITS: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(90),
];

/// A session's turns ended on passing errors, one after another.
#[derive(Default)]
struct Streak {
    /// The `Continue.`s sent since its last turn that ran.
    sent: usize,
    /// The one waiting to go, by its number.
    waiting: Option<u64>,
    /// The next prompt is the `Continue.` just sent, which keeps the streak.
    sending: bool,
}

/// What the core keeps of sessions going on by themselves.
pub(crate) struct Continuing {
    waits: Vec<Duration>,
    streaks: Mutex<HashMap<String, Streak>>,
    next: AtomicU64,
}

impl Continuing {
    pub(crate) fn new(waits: Vec<Duration>) -> Self {
        Self {
            waits,
            streaks: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }
}

impl Inner {
    /// QUEUE-015, QUEUE-017: a live hook from a session's own thread (not
    /// an agent's, nor one replayed from a welcome), before the session
    /// host client types a queued prompt at a failed turn (QUEUE-014). A
    /// passing `StopFailure` with nothing queued waits to send `Continue.`
    /// while the streak has tries left; any other ends the wait. A prompt
    /// ends it too, and the streak unless it's the `Continue.` sent. A
    /// `Stop` ends both.
    pub(crate) fn continue_hook(self: &Arc<Self>, event: &str, session_id: &str, payload: &Value) {
        match event {
            "StopFailure" => {
                let passing = payload
                    .get("error")
                    .and_then(Value::as_str)
                    .is_some_and(is_passing_api_error);
                let queued = !self.host.queue(session_id).is_empty();
                let (was, wait) = {
                    let mut streaks = lock(&self.continuing.streaks);
                    let streak = streaks.entry(session_id.to_owned()).or_default();
                    streak.sending = false;
                    let was = streak.waiting.take().is_some();
                    let wait = self.continuing.waits.get(streak.sent).copied();
                    let wait = wait.filter(|_| passing && !queued).map(|wait| {
                        let id = self.continuing.next.fetch_add(1, Ordering::Relaxed);
                        streak.waiting = Some(id);
                        (id, wait)
                    });
                    (was, wait)
                };
                match wait {
                    Some((id, wait)) => {
                        self.said_continuing(session_id, Some(wait));
                        let (core, session_id) = (Arc::downgrade(self), session_id.to_owned());
                        self.runtime.spawn(async move {
                            tokio::time::sleep(wait).await;
                            if let Some(core) = core.upgrade() {
                                core.continue_now(session_id, id).await;
                            }
                        });
                    }
                    None if was => self.said_continuing(session_id, None),
                    None => {}
                }
            }
            "UserPromptSubmit" => {
                let was = {
                    let mut streaks = lock(&self.continuing.streaks);
                    let Some(streak) = streaks.get_mut(session_id) else {
                        return;
                    };
                    if !std::mem::take(&mut streak.sending) {
                        streak.sent = 0;
                    }
                    streak.waiting.take().is_some()
                };
                if was {
                    self.said_continuing(session_id, None);
                }
            }
            "Stop" => self.continuing_over(session_id),
            _ => {}
        }
    }

    /// QUEUE-017: the session's process ended, or its turn ran to its end:
    /// nothing waits for it, and its streak is over.
    pub(crate) fn continuing_over(&self, session_id: &str) {
        let was = lock(&self.continuing.streaks)
            .remove(session_id)
            .is_some_and(|streak| streak.waiting.is_some());
        if was {
            self.said_continuing(session_id, None);
        }
    }

    /// QUEUE-017: Cancel, or something sent into the session: the
    /// `Continue.` it waits for isn't sent. The streak stays.
    pub(crate) fn stop_continuing(&self, session_id: &str) {
        let was = lock(&self.continuing.streaks)
            .get_mut(session_id)
            .is_some_and(|streak| streak.waiting.take().is_some());
        if was {
            self.said_continuing(session_id, None);
        }
    }

    /// `ev:continuing`: how long until the session is sent `Continue.`, or
    /// that nothing waits.
    fn said_continuing(&self, session_id: &str, wait: Option<Duration>) {
        let _ = self.events.send(Event::Continuing {
            session_id: session_id.to_owned(),
            wait_ms: wait.map(|wait| u64::try_from(wait.as_millis()).unwrap_or(u64::MAX)),
        });
    }

    /// QUEUE-015: the wait is up. Unless it was ended meanwhile, a running
    /// Claude that's idle is sent its next queued prompt (QUEUE-014), else
    /// `Continue.`, as CHAT-053's Continue sends it.
    async fn continue_now(self: Arc<Self>, session_id: String, id: u64) {
        let idle = self.host.is_live(&session_id)
            && !matches!(
                self.status.status(&session_id),
                SessionStatus::Working | SessionStatus::Waiting
            );
        {
            let mut streaks = lock(&self.continuing.streaks);
            let Some(streak) = streaks.get_mut(&session_id).filter(|s| s.waiting == Some(id)) else {
                return;
            };
            streak.waiting = None;
            if idle {
                streak.sent += 1;
                streak.sending = true;
            }
        }
        self.said_continuing(&session_id, None);
        if !idle || self.host.send_next_queued(&session_id) {
            return;
        }
        let project_id = self
            .store
            .read(|state| state.project_id_for_session(&session_id).map(str::to_owned));
        let Some(project_id) = project_id else { return };
        let nodus = Nodus { inner: self };
        if let Err(err) = nodus.sessions().send(&project_id, &session_id, CONTINUE).await {
            tracing::warn!("[sessions] couldn’t continue {session_id}: {}", err.message());
        }
    }
}
