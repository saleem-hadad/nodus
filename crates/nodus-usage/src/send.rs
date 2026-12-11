//! The sender (USAGE-011): the queue, in batches, to PostHog's `/batch/`.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;
use tokio::time::Instant;

use crate::queue::{Queue, uuid_of};

/// The most events a batch holds, and how many queued send one at once.
pub const BATCH: usize = 50;
/// How often a batch goes while there are events.
pub const SEND_EVERY: Duration = Duration::from_secs(60);
/// How long a batch may take.
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// How long quitting gives the last batch.
pub const QUIT_WAIT: Duration = Duration::from_secs(2);

/// What became of a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Posted {
    /// A 2xx: its events are out of the queue.
    Taken,
    /// No connection, a timeout, a 5xx or a 429: its events wait, and the
    /// sender backs off.
    Kept,
    /// Any other 4xx, which it would never take: its events are dropped.
    Refused(u16),
}

/// POSTs `batch` to `<host>/batch/` with the project's `key`, as
/// `{ "api_key", "batch" }` written through `nodus_domain::json`, with no
/// headers but `Content-Type`.
pub async fn post(client: &reqwest::Client, host: &str, key: &str, batch: &[Value]) -> Posted {
    let Ok(body) = nodus_domain::json::to_string(&json!({ "api_key": key, "batch": batch })) else {
        return Posted::Refused(0);
    };
    let sent = client
        .post(format!("{}/batch/", host.trim_end_matches('/')))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await;
    match sent.map(|response| response.status().as_u16()) {
        Ok(200..=299) => Posted::Taken,
        Ok(status @ 400..=499) if status != 429 => Posted::Refused(status),
        Ok(_) | Err(_) => Posted::Kept,
    }
}

/// USAGE-011: after a batch that couldn't go, the next try waits 1 minute,
/// then 2, 4 and so on up to 60.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Backoff {
    failures: u32,
}

impl Backoff {
    /// How long to wait now, with none after a batch went through.
    pub fn delay(&self) -> Duration {
        match self.failures {
            0 => Duration::ZERO,
            n => Duration::from_secs(60 * (1u64 << (n - 1).min(6)).min(60)),
        }
    }

    /// One more batch couldn't go: the next wait.
    pub fn failed(&mut self) -> Duration {
        self.failures = self.failures.saturating_add(1);
        self.delay()
    }

    /// A batch went through: back to normal.
    pub fn reset(&mut self) {
        self.failures = 0;
    }
}

/// Whether the outbox may send, asked before each batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Send,
    /// Not now: counting is off, or the note hasn't been on screen (USAGE-007).
    Hold,
    /// Never again: the app is gone.
    Stop,
}

/// Where batches go: PostHog, or a test's stub.
struct Target {
    host: String,
    key: String,
    client: reqwest::Client,
}

#[derive(Debug, Default)]
struct Retry {
    backoff: Backoff,
    not_before: Option<Instant>,
}

/// The queue and its sender (USAGE-010, USAGE-011). A batch goes every
/// [`SEND_EVERY`] while there are events, or as soon as [`BATCH`] are
/// queued, and once more as the app quits ([`Outbox::flush`]).
pub struct Outbox {
    queue: Mutex<Queue>,
    target: Option<Target>,
    every: Duration,
    /// Rung when a full batch is queued.
    full: Notify,
    retry: Mutex<Retry>,
    /// One batch at a time.
    sending: tokio::sync::Mutex<()>,
}

impl Outbox {
    /// `queue`, sent to `host` with `key` every `every`. With no key it
    /// never sends.
    pub fn new(queue: Queue, host: &str, key: Option<&str>, every: Duration) -> Self {
        let client = reqwest::Client::builder().timeout(TIMEOUT).build();
        let target = match (key, client) {
            (Some(key), Ok(client)) => Some(Target {
                host: host.to_owned(),
                key: key.to_owned(),
                client,
            }),
            _ => None,
        };
        Self {
            queue: Mutex::new(queue),
            target,
            every,
            full: Notify::new(),
            retry: Mutex::default(),
            sending: tokio::sync::Mutex::new(()),
        }
    }

    /// Queues `events`; a full batch goes at once.
    pub fn push(&self, events: &[Value]) {
        let mut queue = lock(&self.queue);
        if let Err(err) = queue.push(events) {
            tracing::warn!("[usage] couldn't queue: {err}");
        }
        if queue.len() >= BATCH {
            self.full.notify_one();
        }
    }

    /// How many events wait.
    pub fn len(&self) -> usize {
        lock(&self.queue).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Deletes every queued event (USAGE-009).
    pub fn delete(&self) {
        lock(&self.queue).delete();
    }

    /// Sends batches as [`Outbox`] says while `gate` lets it, until it says
    /// [`Go::Stop`].
    pub async fn run(&self, gate: impl Fn() -> Go) {
        let mut every = tokio::time::interval_at(Instant::now() + self.every, self.every);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                () = self.full.notified() => {}
            }
            loop {
                match gate() {
                    Go::Stop => return,
                    Go::Hold => break,
                    Go::Send => {}
                }
                match self.send(false).await {
                    Some(Posted::Taken | Posted::Refused(_)) if self.len() >= BATCH => {}
                    _ => break,
                }
            }
        }
    }

    /// What quitting sends (USAGE-011): batches until the queue is empty or
    /// one can't go, backing off or not. The caller gives it
    /// [`QUIT_WAIT`] at most.
    pub async fn flush(&self, gate: impl Fn() -> Go) {
        while gate() == Go::Send && !self.is_empty() {
            match self.send(true).await {
                Some(Posted::Taken | Posted::Refused(_)) => {}
                _ => return,
            }
        }
    }

    /// The oldest batch, posted unless the sender backs off; none when
    /// there was nothing to send or nowhere to send it.
    async fn send(&self, now: bool) -> Option<Posted> {
        let target = self.target.as_ref()?;
        let _one = self.sending.lock().await;
        if !now && lock(&self.retry).not_before.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        let batch = lock(&self.queue).oldest(BATCH);
        if batch.is_empty() {
            return None;
        }
        let posted = post(&target.client, &target.host, &target.key, &batch).await;
        let uuids: Vec<String> = batch.iter().filter_map(uuid_of).map(str::to_owned).collect();
        match posted {
            Posted::Taken => {
                *lock(&self.retry) = Retry::default();
                self.take(&uuids);
            }
            Posted::Kept => {
                let mut retry = lock(&self.retry);
                let wait = retry.backoff.failed();
                retry.not_before = Some(Instant::now() + wait);
            }
            Posted::Refused(status) => {
                tracing::warn!("[usage] batch refused: {status}");
                self.take(&uuids);
            }
        }
        Some(posted)
    }

    fn take(&self, uuids: &[String]) {
        if let Err(err) = lock(&self.queue).remove(uuids) {
            tracing::warn!("[usage] couldn't take sent events out of the queue: {err}");
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;

    #[test]
    fn usage_011_backs_off_1_2_4_up_to_60_minutes() {
        let mut backoff = Backoff::default();
        assert_eq!(backoff.delay(), Duration::ZERO);
        let minutes: Vec<u64> = (0..9).map(|_| backoff.failed().as_secs() / 60).collect();
        assert_eq!(minutes, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        backoff.reset();
        assert_eq!(backoff.delay(), Duration::ZERO);
        assert_eq!(backoff.failed(), Duration::from_secs(60));
    }

    /// A request as the stub got it: its head and body.
    struct Got {
        head: String,
        body: String,
    }

    /// A stub of PostHog answering every request with `status`, and the
    /// requests it got.
    async fn stub(status: u16) -> (String, mpsc::UnboundedReceiver<Got>, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::unbounded_channel();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&count);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let mut got = Vec::new();
                let mut buf = [0u8; 65536];
                let (head, body) = loop {
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break (String::new(), String::new());
                    }
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).into_owned();
                    let Some(end) = text.find("\r\n\r\n") else {
                        continue;
                    };
                    let head = text[..end].to_owned();
                    let length = head
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>()))
                        .and_then(Result::ok)
                        .unwrap_or(0);
                    if got.len() >= end + 4 + length {
                        break (head, text[end + 4..].to_owned());
                    }
                };
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = tx.send(Got { head, body });
                let reply = format!("HTTP/1.1 {status} X\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}");
                let _ = socket.write_all(reply.as_bytes()).await;
                let _ = socket.shutdown().await;
            }
        });
        (url, rx, count)
    }

    fn events(n: usize) -> Vec<Value> {
        (0..n)
            .map(|i| json!({ "event": "feature_used", "uuid": format!("u{i}") }))
            .collect()
    }

    #[tokio::test]
    async fn usage_011_posts_the_oldest_fifty_and_takes_them_out() {
        let (url, mut got, _) = stub(200).await;
        let dir = tempfile::tempdir().unwrap();
        let outbox = Outbox::new(Queue::new(dir.path()), &format!("{url}/"), Some("phc_test"), SEND_EVERY);
        outbox.push(&events(60));
        assert_eq!(outbox.send(false).await, Some(Posted::Taken));
        let request = got.recv().await.unwrap();
        assert!(
            request.head.starts_with("POST /batch/ HTTP/1.1\r\n"),
            "{}",
            request.head
        );
        let head = request.head.to_ascii_lowercase();
        assert!(head.contains("content-type: application/json"));
        assert!(!head.contains("cookie") && !head.contains("user-agent"), "{head}");
        let body: Value = serde_json::from_str(&request.body).unwrap();
        assert_eq!(body["api_key"], "phc_test");
        let batch = body["batch"].as_array().unwrap();
        assert_eq!(batch.len(), BATCH);
        assert_eq!(batch[0]["uuid"], "u0");
        assert_eq!(outbox.len(), 10);
        // The rest go with the quit's flush.
        outbox.flush(|| Go::Send).await;
        assert_eq!(got.recv().await.unwrap().body.matches("\"uuid\"").count(), 10);
        assert!(outbox.is_empty());
    }

    #[tokio::test]
    async fn usage_011_keeps_what_couldnt_go_and_drops_what_was_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (busy, _got, tries) = stub(503).await;
        let outbox = Outbox::new(Queue::new(dir.path()), &busy, Some("k"), SEND_EVERY);
        outbox.push(&events(3));
        assert_eq!(outbox.send(false).await, Some(Posted::Kept));
        assert_eq!(outbox.len(), 3);
        // Backing off: no try until a minute has gone.
        assert_eq!(outbox.send(false).await, None);
        assert_eq!(tries.load(Ordering::SeqCst), 1);
        let (limited, _got, _) = stub(429).await;
        let outbox = Outbox::new(Queue::new(dir.path()), &limited, Some("k"), SEND_EVERY);
        assert_eq!(outbox.send(false).await, Some(Posted::Kept));
        // Nothing listens on port 9 here.
        let offline = Outbox::new(Queue::new(dir.path()), "http://127.0.0.1:9", Some("k"), SEND_EVERY);
        assert_eq!(offline.send(false).await, Some(Posted::Kept));
        assert_eq!(offline.len(), 3);
        let (refusing, _got, _) = stub(400).await;
        let outbox = Outbox::new(Queue::new(dir.path()), &refusing, Some("k"), SEND_EVERY);
        assert_eq!(outbox.send(false).await, Some(Posted::Refused(400)));
        assert!(outbox.is_empty());
    }

    #[tokio::test]
    async fn sends_nothing_without_a_key_or_while_held() {
        let (url, _got, tries) = stub(200).await;
        let dir = tempfile::tempdir().unwrap();
        let keyless = Outbox::new(Queue::new(dir.path()), &url, None, SEND_EVERY);
        keyless.push(&events(2));
        assert_eq!(keyless.send(true).await, None);
        let outbox = Outbox::new(Queue::new(dir.path()), &url, Some("k"), SEND_EVERY);
        outbox.flush(|| Go::Hold).await;
        assert_eq!(outbox.len(), 2);
        assert_eq!(tries.load(Ordering::SeqCst), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn usage_011_a_full_batch_goes_at_once_and_the_rest_on_the_tick() {
        let (url, mut got, _) = stub(200).await;
        let dir = tempfile::tempdir().unwrap();
        let outbox = Arc::new(Outbox::new(
            Queue::new(dir.path()),
            &url,
            Some("k"),
            Duration::from_secs(3),
        ));
        let running = Arc::clone(&outbox);
        let stop = Arc::new(AtomicUsize::new(0));
        let stopped = Arc::clone(&stop);
        let task = tokio::spawn(async move {
            running
                .run(|| {
                    if stopped.load(Ordering::SeqCst) == 1 {
                        Go::Stop
                    } else {
                        Go::Send
                    }
                })
                .await;
        });
        outbox.push(&events(BATCH));
        let full = tokio::time::timeout(Duration::from_secs(2), got.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(full.body.matches("\"uuid\"").count(), BATCH);
        // Its own uuid: the first batch's are taken out by theirs.
        outbox.push(&[json!({ "event": "feature_used", "uuid": "last" })]);
        let one = tokio::time::timeout(Duration::from_secs(6), got.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(one.body.matches("\"uuid\"").count(), 1);
        stop.store(1, Ordering::SeqCst);
        // It stops at the next tick.
        tokio::time::timeout(Duration::from_secs(6), task)
            .await
            .unwrap()
            .unwrap();
    }
}
