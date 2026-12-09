//! The app's client for one Nodus server (SRV-027, SRV-028, SRV-160): the
//! connection `nodus-core` sends a server project's calls through, and
//! whose events it passes on as its own.
//!
//! A [`Remote`] keeps itself connected. It checks the server's hello first,
//! and talks only to one with this app's [`PROTOCOL`]; then it opens the
//! WebSocket with the device's token, sends `watch` for the projects it was
//! asked to watch, and hands out the server's events and notices. When the
//! connection drops it tries again after 1, 2, 4… seconds, at most every
//! 30, and on reconnecting it sends `watch` again before anything else. Its
//! [`Status`] says how that's going, and every change of it arrives in
//! [`RemoteEvents`] among the events.
//!
//! Calls wait at most [`timeout_for`] their kind, and fail at once while
//! it isn't connected, with [`OFFLINE`]. Frames, calls and the client under
//! all this are `nodus-wire`'s.
//!
//! A board's call has a socket of its own, which [`Remote::join_call`]
//! opens and keeps open, with its audio over UDP where the server offers it
//! and UDP gets through ([`call`]).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use nodus_domain::{Event, ServerState};
use nodus_wire::client::{Client, ConnectError, Events, Received, hello};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

mod call;

pub use call::{CALL_CHANNEL, CallEnd, CallLink, CallLinkEvent, CallLinkEvents, NO_CALLS, call_backoff};
/// The wire itself, for setting a server up and signing in (SRV-041,
/// SRV-060…063) outside a [`Remote`]: its routes, their helpers and types.
pub use nodus_wire as wire;
pub use nodus_wire::client::{DISCONNECTED, FileBody};
pub use nodus_wire::{
    CallError, Device, GithubRepo, Hello, MAX_UPLOAD, NOT_AVAILABLE, Notice, PRESENCE_EVERY, PROTOCOL, PairCode,
    PresenceFrame, Request, Upload,
};

/// What a call fails with while the server isn't connected.
pub const OFFLINE: &str = "Not connected to the server";

/// What a call fails with when the server doesn't answer in time.
pub const TIMED_OUT: &str = "The server didn't answer in time";

/// What a connection the server turned the token down for says.
pub const TOKEN_REFUSED: &str = "The server turned down this device's token";

/// What an upload over [`MAX_UPLOAD`] fails with, before anything is sent
/// (SRV-163).
pub use nodus_wire::TOO_BIG;

/// What attaching to a message on the board of a server whose hello
/// doesn't say `attachments` fails with, before anything is sent (SRV-252).
pub const NO_ATTACHMENTS: &str =
    "This server can’t take attachments yet. Update it in Settings → Servers, or send the words alone.";

/// How long an upload may take, and a download.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// How long a server gets to make a pairing code (27 MOB-051).
const PAIR_CODE_TIMEOUT: Duration = Duration::from_secs(10);

/// How long reaching the server may take: its hello, then the WebSocket.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The longest wait between two attempts (SRV-028).
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// How soon after a server has answered `server:update` the next attempt
/// to connect comes, whatever the backoff says: it's restarting.
const RECONNECT_AFTER_UPDATE: Duration = Duration::from_millis(1500);

/// How long a call waits for its answer. The calls that ask Claude
/// something in the background (a section's name, summaries, an action's
/// draft) take minutes; views may run commands; the rest are quick.
pub fn timeout_for(request: &Request) -> Duration {
    match request {
        // A clone takes as long as the repository's size (SRV-120), and an
        // update as long as downloading the server (SRV-200).
        Request::BoardNameSection { .. }
        | Request::SessionSummarize { .. }
        | Request::ActionsDraft { .. }
        | Request::ProjectsAddGithub { .. }
        | Request::ServerUpdate {} => Duration::from_secs(600),
        Request::ViewsCreate { .. }
        | Request::ViewsCall { .. }
        | Request::ViewsRefresh { .. }
        | Request::ViewsAsk { .. }
        | Request::ViewsBrain { .. }
        | Request::SessionCreate { .. }
        | Request::SessionOpen { .. }
        | Request::SessionSend { .. }
        // A new token is tried with one `claude -p` run first (SRV-100).
        | Request::AccountsAdd { .. } => Duration::from_secs(120),
        _ => Duration::from_secs(30),
    }
}

/// How long a call by name waits for its answer: [`timeout_for`] it when
/// it's one of the wire's calls, two minutes for a Mac's `voice:transcribe`
/// (27 MOB-038), whose words come from xAI, and 30 seconds for the rest.
pub fn timeout_named(call: &str, args: &Value) -> Duration {
    let frame = serde_json::json!({ "call": call, "args": args });
    match serde_json::from_value::<Request>(frame) {
        Ok(request) => timeout_for(&request),
        Err(_) if call == nodus_wire::VOICE_TRANSCRIBE => Duration::from_secs(120),
        Err(_) => Duration::from_secs(30),
    }
}

/// The wait before attempt `attempt + 1`, counting from 0: 1, 2, 4… seconds,
/// at most 30 (SRV-028).
pub fn backoff(attempt: u32) -> Duration {
    Duration::from_secs(1u64 << attempt.min(5)).min(MAX_BACKOFF)
}

/// How the connection is doing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub state: ServerState,
    /// The server's last hello: its name, version and protocol.
    pub hello: Option<Hello>,
    /// Why it's offline, when it is.
    pub error: Option<String>,
}

/// What a [`Remote`] hands out, in the order it happened.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteEvent {
    /// The connection's [`Status`] changed.
    Status(Status),
    /// One of the server's events.
    Event(Event),
    /// The server's news for every member, such as a device signing in
    /// (SRV-042).
    Notice(Notice),
}

/// A [`Remote`]'s events and status changes, across reconnects. None once
/// the remote has been closed.
pub struct RemoteEvents(mpsc::UnboundedReceiver<RemoteEvent>);

impl RemoteEvents {
    pub async fn next(&mut self) -> Option<RemoteEvent> {
        self.0.recv().await
    }

    /// The next one that has arrived, without waiting.
    pub fn try_next(&mut self) -> Option<RemoteEvent> {
        self.0.try_recv().ok()
    }
}

/// Why [`check`] turned a server down.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CheckError {
    /// Nothing answered, or not as a Nodus server does.
    #[error("Can't reach a Nodus server at {url}: {reason}")]
    Unreachable { url: String, reason: String },
    /// SRV-027: it speaks another protocol.
    #[error("This server runs Nodus {}. Update it in Settings → Servers.", .0.version)]
    ProtocolMismatch(Hello),
    #[error("{TOKEN_REFUSED}")]
    TokenRefused,
}

/// Checks that `url` is a Nodus server with this app's protocol (SRV-027)
/// that takes `token`, by connecting once. Gives its hello.
///
/// A server that still needs setting up ([`Hello::needs_setup`], SRV-060)
/// passes when the token gets in, as `--dev-token` does on loopback for
/// development and tests. A person adding one meets the setup wizard
/// instead, which claims its setup code and signs in for a device token
/// (`nodus-core`'s `servers().claim` and `poll_sign_in`).
pub async fn check(url: &str, token: &str) -> Result<Hello, CheckError> {
    match attempt(url, token).await {
        Ok((hello, client, _events)) => {
            client.close();
            Ok(hello)
        }
        Err(Failed::Mismatch(hello)) => Err(CheckError::ProtocolMismatch(hello)),
        Err(Failed::Refused(_)) => Err(CheckError::TokenRefused),
        Err(Failed::Unreachable(reason, _)) => Err(CheckError::Unreachable {
            url: url.to_owned(),
            reason,
        }),
    }
}

/// One server, kept connected until it's closed or dropped.
pub struct Remote {
    shared: Arc<Shared>,
    task: AbortHandle,
}

struct Shared {
    url: String,
    token: String,
    runtime: Handle,
    /// The connection, while there is one.
    client: Mutex<Option<Arc<Client>>>,
    status: watch::Sender<Status>,
    /// The projects whose events it gets, sent again on every reconnect.
    /// Locked before `client` wherever both are.
    watched: Mutex<Vec<String>>,
    events: mpsc::UnboundedSender<RemoteEvent>,
    /// Cuts the wait before the next attempt short.
    wake: tokio::sync::Notify,
}

impl Remote {
    /// Starts connecting to the server at `url` (`http://host:port`) with
    /// `token`, on `runtime`, and keeps at it until closed. Its status starts
    /// as [`ServerState::Connecting`].
    pub fn start(runtime: &Handle, url: &str, token: &str) -> (Self, RemoteEvents) {
        let (events, received) = mpsc::unbounded_channel();
        let (status, _) = watch::channel(Status {
            state: ServerState::Connecting,
            hello: None,
            error: None,
        });
        let shared = Arc::new(Shared {
            url: url.to_owned(),
            token: token.to_owned(),
            runtime: runtime.clone(),
            client: Mutex::new(None),
            status,
            watched: Mutex::new(Vec::new()),
            events,
            wake: tokio::sync::Notify::new(),
        });
        let task = runtime.spawn(keep_connected(Arc::clone(&shared))).abort_handle();
        (Self { shared, task }, RemoteEvents(received))
    }

    /// The server's address, as it was given.
    pub fn url(&self) -> &str {
        &self.shared.url
    }

    pub fn status(&self) -> Status {
        self.shared.status.borrow().clone()
    }

    /// Each change of status from now on.
    pub fn subscribe(&self) -> watch::Receiver<Status> {
        self.shared.status.subscribe()
    }

    pub fn is_connected(&self) -> bool {
        self.shared.client().is_some()
    }

    /// Makes a call and waits for its answer, at most [`timeout_for`] it.
    pub async fn call(&self, request: &Request) -> Result<Value, CallError> {
        self.call_within(request, timeout_for(request)).await
    }

    /// Makes a call and waits at most `within` for its answer.
    pub async fn call_within(&self, request: &Request, within: Duration) -> Result<Value, CallError> {
        let Some(client) = self.shared.client() else {
            return Err(CallError::new(request.name(), OFFLINE));
        };
        let answer = client.begin(request);
        tokio::time::timeout(within, answer)
            .await
            .unwrap_or_else(|_| Err(CallError::new(request.name(), TIMED_OUT)))
    }

    /// Makes a call by any name, with its arguments as they are, and waits
    /// at most [`timeout_named`] it: the phone's calls, which come as JSON,
    /// and a Mac's `voice:transcribe`, which isn't a [`Request`] (27 MOB-190).
    /// Fails at once with [`OFFLINE`] while it isn't connected.
    pub async fn call_named(&self, call: &str, args: Value) -> Result<Value, CallError> {
        let within = timeout_named(call, &args);
        let Some(client) = self.shared.client() else {
            return Err(CallError::new(call, OFFLINE));
        };
        let answer = client.begin_named(call, args);
        tokio::time::timeout(within, answer)
            .await
            .unwrap_or_else(|_| Err(CallError::new(call, TIMED_OUT)))
    }

    /// Makes a call and reads its answer as `T`.
    pub async fn call_as<T: DeserializeOwned>(&self, request: &Request) -> Result<T, CallError> {
        let answer = self.call(request).await?;
        serde_json::from_value(answer)
            .map_err(|err| CallError::new(request.name(), format!("The server's answer didn't fit: {err}")))
    }

    /// Sends a call without waiting for its answer, in order with every
    /// call before and after it: keys typed, resizes, a view's reports. A
    /// failure is only logged. False while it isn't connected.
    pub fn send(&self, request: &Request) -> bool {
        let Some(client) = self.shared.client() else {
            return false;
        };
        let answer = client.begin(request);
        let within = timeout_for(request);
        self.shared.runtime.spawn(async move {
            if let Ok(Err(err)) = tokio::time::timeout(within, answer).await {
                tracing::warn!("[remote] {} failed: {}", err.channel, err.message);
            }
        });
        true
    }

    /// Says where this app is on one of the server's boards (SRV-180), or
    /// that it's on none. Nothing is waited for. False while it isn't
    /// connected: the server has forgotten it then, and the next frame
    /// after reconnecting puts it back.
    pub fn presence(&self, frame: &PresenceFrame) -> bool {
        self.shared
            .client()
            .is_some_and(|client| client.send_text(frame.to_text()))
    }

    /// `PUT /api/uploads` (SRV-163): keeps `bytes` on the server under a
    /// name it picks, `name` only a label. Fails with [`OFFLINE`] while it
    /// isn't connected and [`TOO_BIG`] over 50 MB, before sending anything.
    pub async fn upload(&self, bytes: &[u8], name: &str) -> Result<Upload, CallError> {
        const CHANNEL: &str = "files:upload";
        if bytes.len() as u64 > MAX_UPLOAD {
            return Err(CallError::new(CHANNEL, TOO_BIG));
        }
        if !self.is_connected() {
            return Err(CallError::new(CHANNEL, OFFLINE));
        }
        let sent = nodus_wire::client::upload(&self.shared.url, &self.shared.token, name, bytes);
        match tokio::time::timeout(UPLOAD_TIMEOUT, sent).await {
            Ok(Ok(upload)) => Ok(upload),
            Ok(Err(err)) => Err(CallError::new(CHANNEL, err.to_string())),
            Err(_) => Err(CallError::new(CHANNEL, TIMED_OUT)),
        }
    }

    /// `PUT /api/attachments` (SRV-251): a message's picture or file, kept
    /// on the server under `name` made safe; the answer's `path` is what
    /// Claude is given. Nothing is sent to a server whose hello doesn't say
    /// `attachments` ([`NO_ATTACHMENTS`], SRV-252), while it isn't connected
    /// ([`OFFLINE`]), or over 50 MB ([`TOO_BIG`]); otherwise it fails in the
    /// server's words.
    pub async fn attach(&self, bytes: &[u8], name: &str) -> Result<Upload, CallError> {
        const CHANNEL: &str = "files:attach";
        let Some(hello) = self.status().hello else {
            return Err(CallError::new(CHANNEL, OFFLINE));
        };
        if !hello.features.iter().any(|f| f == nodus_wire::ATTACHMENTS) {
            return Err(CallError::new(CHANNEL, NO_ATTACHMENTS));
        }
        if bytes.len() as u64 > MAX_UPLOAD {
            return Err(CallError::new(CHANNEL, TOO_BIG));
        }
        if !self.is_connected() {
            return Err(CallError::new(CHANNEL, OFFLINE));
        }
        let sent = nodus_wire::client::attach(&self.shared.url, &self.shared.token, name, bytes);
        match tokio::time::timeout(UPLOAD_TIMEOUT, sent).await {
            Ok(Ok(attached)) => Ok(attached),
            Ok(Err(ConnectError::Answered { status: 401, .. } | ConnectError::Refused(401))) => {
                Err(CallError::new(CHANNEL, TOKEN_REFUSED))
            }
            Ok(Err(err)) => Err(CallError::new(CHANNEL, err.to_string())),
            Err(_) => Err(CallError::new(CHANNEL, TIMED_OUT)),
        }
    }

    /// `GET /api/files/<id>` (SRV-163): an upload, a board picture or a
    /// view's page, with the server's status and headers. Fails with
    /// [`OFFLINE`] while it isn't connected.
    pub async fn download(&self, id: &str) -> Result<FileBody, CallError> {
        const CHANNEL: &str = "files:download";
        if !self.is_connected() {
            return Err(CallError::new(CHANNEL, OFFLINE));
        }
        let asked = nodus_wire::client::download(&self.shared.url, &self.shared.token, id);
        match tokio::time::timeout(DOWNLOAD_TIMEOUT, asked).await {
            Ok(Ok(file)) => Ok(file),
            Ok(Err(err)) => Err(CallError::new(CHANNEL, err.to_string())),
            Err(_) => Err(CallError::new(CHANNEL, TIMED_OUT)),
        }
    }

    /// `POST /api/pair/code` (27 MOB-021): a code that pairs a phone with
    /// the server as one more of this member's devices, over the device's
    /// token, which the connection has had the server prove it keeps
    /// (SRV-030). Fails with [`OFFLINE`] while it isn't connected, else in
    /// the server's words.
    pub async fn pair_code(&self) -> Result<PairCode, CallError> {
        const CHANNEL: &str = "pair:code";
        if !self.is_connected() {
            return Err(CallError::new(CHANNEL, OFFLINE));
        }
        let asked = nodus_wire::client::pair_code(&self.shared.url, &self.shared.token);
        match tokio::time::timeout(PAIR_CODE_TIMEOUT, asked).await {
            Ok(Ok(code)) => Ok(code),
            Ok(Err(ConnectError::Refused(401))) => Err(CallError::new(CHANNEL, TOKEN_REFUSED)),
            Ok(Err(err)) => Err(CallError::new(CHANNEL, err.to_string())),
            Err(_) => Err(CallError::new(CHANNEL, TIMED_OUT)),
        }
    }

    /// `server:update` (SRV-200): the server installs the newest release
    /// and restarts. Over the connection when there is one. A server that
    /// speaks another protocol, which this remote won't otherwise talk to
    /// (SRV-027), gets it over a connection of its own that makes only this
    /// call and passes on its `server-update` events. Once the server has
    /// answered, the next attempt to connect comes soon, not after the
    /// backoff's wait, so the new version shows as soon as it's up.
    pub async fn update(&self) -> Result<Value, CallError> {
        let request = Request::ServerUpdate {};
        let answer = if self.is_connected() {
            self.call(&request).await
        } else if self.status().state == ServerState::ProtocolMismatch {
            self.update_aside(&request).await
        } else {
            Err(CallError::new(request.name(), OFFLINE))
        };
        if answer.is_ok() {
            let shared = Arc::clone(&self.shared);
            self.shared.runtime.spawn(async move {
                tokio::time::sleep(RECONNECT_AFTER_UPDATE).await;
                shared.wake.notify_one();
            });
        }
        answer
    }

    /// `server:update` on a connection of its own, whatever the server's
    /// protocol: the call's frame and its answer are the same in every one.
    async fn update_aside(&self, request: &Request) -> Result<Value, CallError> {
        let connect = Client::connect(&self.shared.url, &self.shared.token);
        let (client, mut events) = match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
            Ok(Ok(connected)) => connected,
            Ok(Err(ConnectError::Refused(401))) => return Err(CallError::new(request.name(), TOKEN_REFUSED)),
            Ok(Err(err)) => return Err(CallError::new(request.name(), err.to_string())),
            Err(_) => return Err(CallError::new(request.name(), TIMED_OUT)),
        };
        let answer = tokio::time::timeout(timeout_for(request), client.begin(request));
        let pass = |event: Event| {
            if matches!(event, Event::ServerUpdate { .. }) {
                let _ = self.shared.events.send(RemoteEvent::Event(event));
            }
        };
        let pass_on = async {
            while let Some(received) = events.next_received().await {
                if let Received::Event(event) = received {
                    pass(event);
                }
            }
            std::future::pending::<()>().await;
        };
        let answer = tokio::select! {
            answer = answer => answer.unwrap_or_else(|_| Err(CallError::new(request.name(), TIMED_OUT))),
            () = pass_on => unreachable!("passing on never ends"),
        };
        // What came before the answer, and wasn't passed on yet.
        while let Some(event) = events.try_next() {
            pass(event);
        }
        client.close();
        answer
    }

    /// Gets these projects' events from now on, and no others' (SRV-026),
    /// on this connection and every one after it (SRV-028).
    pub fn watch(&self, projects: Vec<String>) {
        let mut watched = lock(&self.shared.watched);
        if *watched == projects {
            return;
        }
        watched.clone_from(&projects);
        if let Some(client) = self.shared.client() {
            drop(client.begin(&Request::Watch { projects }));
        }
    }

    /// The projects it watches.
    pub fn watched(&self) -> Vec<String> {
        lock(&self.shared.watched).clone()
    }

    /// Whether [`Remote::join_call`] can go ahead now: [`OFFLINE`] while it
    /// isn't connected, [`NO_CALLS`] when the server's hello doesn't say
    /// `calls`.
    pub fn can_call(&self) -> Result<(), CallError> {
        let status = self.status();
        if status.state != ServerState::Connected {
            return Err(CallError::new(CALL_CHANNEL, OFFLINE));
        }
        if !status.hello.is_some_and(|hello| hello.calls) {
            return Err(CallError::new(CALL_CHANNEL, NO_CALLS));
        }
        Ok(())
    }

    /// Into `project`'s call (SRV-189) on a call socket of its own, opened
    /// with the device's token and kept open until it leaves, the server's
    /// connection goes, or this remote is closed ([`CallLink`]). Fails at
    /// once with [`OFFLINE`] while it isn't connected, and [`NO_CALLS`] when
    /// the server's hello doesn't say `calls`.
    pub fn join_call(&self, project: &str) -> Result<(CallLink, CallLinkEvents), CallError> {
        self.can_call()?;
        Ok(call::start(
            &self.shared.runtime,
            (&self.shared.url, &self.shared.token),
            project,
            self.subscribe(),
        ))
    }

    /// Stops: the connection closes, calls waiting fail, no more attempts,
    /// and its board call ends.
    pub fn close(&self) {
        self.task.abort();
        if let Some(client) = lock(&self.shared.client).take() {
            tracing::info!("[remote] {}: closing the socket", self.shared.url);
            client.close();
        }
        self.shared.status.send_if_modified(|status| {
            let was = status.state == ServerState::Connected;
            if was {
                status.state = ServerState::Offline;
                status.error = Some(DISCONNECTED.to_owned());
            }
            was
        });
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.close();
    }
}

impl Shared {
    fn client(&self) -> Option<Arc<Client>> {
        lock(&self.client).clone()
    }

    /// Changes the status, telling the events when it changed.
    fn set(&self, status: Status) {
        let changed = self.status.send_if_modified(|current| {
            let changed = *current != status;
            if changed {
                current.clone_from(&status);
            }
            changed
        });
        if changed {
            let _ = self.events.send(RemoteEvent::Status(status));
        }
    }

    fn hello(&self) -> Option<Hello> {
        self.status.borrow().hello.clone()
    }
}

/// Why one attempt to connect failed.
enum Failed {
    /// Unreachable, with the hello when it answered one.
    Unreachable(String, Option<Hello>),
    Mismatch(Hello),
    /// The token was turned down.
    Refused(Hello),
}

/// The hello, checked, then the WebSocket. Each step is logged with how
/// long it took (SRV-248); the socket's own steps are the wire's.
async fn attempt(url: &str, token: &str) -> Result<(Hello, Client, Events), Failed> {
    let started = Instant::now();
    let said = match tokio::time::timeout(CONNECT_TIMEOUT, hello(url)).await {
        Ok(Ok(said)) => said,
        Ok(Err(err)) => {
            tracing::warn!("[remote] {url}: no hello ({} ms): {err}", ms(started));
            return Err(Failed::Unreachable(err.to_string(), None));
        }
        Err(_) => {
            tracing::warn!("[remote] {url}: no hello ({} ms): {TIMED_OUT}", ms(started));
            return Err(Failed::Unreachable(TIMED_OUT.to_owned(), None));
        }
    };
    tracing::info!(
        "[remote] {url}: hello ({} ms): Nodus {}, protocol {}{}",
        ms(started),
        said.version,
        said.protocol,
        if said.needs_setup { ", waiting to be set up" } else { "" }
    );
    if said.protocol != PROTOCOL {
        tracing::warn!("[remote] {url}: the app speaks protocol {PROTOCOL}, so it won't connect");
        return Err(Failed::Mismatch(said));
    }
    let started = Instant::now();
    match tokio::time::timeout(CONNECT_TIMEOUT, Client::connect(url, token)).await {
        Ok(Ok((client, events))) => Ok((said, client, events)),
        Ok(Err(ConnectError::Refused(401))) => Err(Failed::Refused(said)),
        Ok(Err(err)) => Err(Failed::Unreachable(err.to_string(), Some(said))),
        Err(_) => {
            // The wire logs each step as it ends, so the last of them says
            // where this one stopped.
            tracing::warn!("[remote] {url}: no socket ({} ms): {TIMED_OUT}", ms(started));
            Err(Failed::Unreachable(TIMED_OUT.to_owned(), Some(said)))
        }
    }
}

/// Milliseconds since `started`, for a log line.
fn ms(started: Instant) -> u128 {
    started.elapsed().as_millis()
}

/// Connects, passes the events on until the connection drops, and does it
/// again after a wait, for as long as the remote is open (SRV-028).
async fn keep_connected(shared: Arc<Shared>) {
    let mut failures = 0u32;
    loop {
        match failures {
            0 => tracing::info!("[remote] {}: connecting", shared.url),
            n => tracing::info!("[remote] {}: connecting, try {}", shared.url, n.saturating_add(1)),
        }
        let status = match attempt(&shared.url, &shared.token).await {
            Ok((said, client, events)) => {
                if connected(&shared, said.clone(), client, events).await {
                    failures = 0;
                }
                Status {
                    state: ServerState::Offline,
                    hello: Some(said),
                    error: Some(DISCONNECTED.to_owned()),
                }
            }
            Err(Failed::Mismatch(said)) => Status {
                state: ServerState::ProtocolMismatch,
                hello: Some(said),
                error: None,
            },
            Err(Failed::Refused(said)) => Status {
                state: ServerState::Offline,
                hello: Some(said),
                error: Some(TOKEN_REFUSED.to_owned()),
            },
            Err(Failed::Unreachable(reason, said)) => Status {
                state: ServerState::Offline,
                hello: said.or_else(|| shared.hello()),
                error: Some(reason),
            },
        };
        shared.set(status);
        tokio::select! {
            () = tokio::time::sleep(backoff(failures)) => failures = failures.saturating_add(1),
            // SRV-200: the server is restarting on a new version.
            () = shared.wake.notified() => failures = 0,
        }
    }
}

/// One connection, from `watch` to its end. False when it went before it
/// was up.
async fn connected(shared: &Shared, said: Hello, client: Client, mut events: Events) -> bool {
    let url = &shared.url;
    let started = Instant::now();
    let client = Arc::new(client);
    // `watch` goes first, before the client is anyone else's, so every call
    // made on this connection comes after it.
    let watching = {
        let watched = lock(&shared.watched);
        let watching = (!watched.is_empty()).then(|| {
            client.begin(&Request::Watch {
                projects: watched.clone(),
            })
        });
        *lock(&shared.client) = Some(Arc::clone(&client));
        watching
    };
    let up = match watching {
        Some(answer) => {
            let watched = tokio::time::timeout(timeout_for(&Request::Watch { projects: Vec::new() }), answer).await;
            match watched {
                Ok(Ok(_)) => true,
                Ok(Err(err)) => {
                    tracing::warn!("[remote] {url}: watch failed ({} ms): {}", ms(started), err.message);
                    false
                }
                Err(_) => {
                    tracing::warn!("[remote] {url}: watch failed ({} ms): {TIMED_OUT}", ms(started));
                    false
                }
            }
        }
        None => true,
    };
    if up {
        let watching = lock(&shared.watched).len();
        tracing::info!(
            "[remote] {url}: connected ({} ms); projects watched: {watching}",
            ms(started)
        );
        shared.set(Status {
            state: ServerState::Connected,
            hello: Some(said),
            error: None,
        });
        while let Some(received) = events.next_received().await {
            let _ = shared.events.send(match received {
                Received::Event(event) => RemoteEvent::Event(event),
                Received::Notice(notice) => RemoteEvent::Notice(notice),
            });
        }
        let closed = client.closed().await;
        let code = closed.code.map(|code| format!(", code {code}")).unwrap_or_default();
        let why = if closed.reason.is_empty() { "" } else { ": " };
        tracing::warn!(
            "[remote] {url}: socket closed after {} s{code}{why}{}",
            started.elapsed().as_secs(),
            closed.reason
        );
    }
    let mut current = lock(&shared.client);
    if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &client)) {
        *current = None;
    }
    drop(current);
    client.close();
    up
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[test]
    fn waits_1_2_4_seconds_and_at_most_30() {
        let waits: Vec<u64> = (0..8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 30, 30, 30]);
        assert_eq!(backoff(u32::MAX), MAX_BACKOFF);
    }

    #[test]
    fn gives_claudes_calls_minutes_and_the_rest_seconds() {
        let summarize = Request::SessionSummarize {
            project_id: "p".into(),
            session_ids: vec![],
            request_id: "r".into(),
            focus: None,
        };
        assert_eq!(timeout_for(&summarize), Duration::from_secs(600));
        let write = Request::SessionWrite {
            session_id: "s".into(),
            data: "x".into(),
        };
        assert_eq!(timeout_for(&write), Duration::from_secs(30));
    }

    #[test]
    fn times_calls_by_name_as_their_requests_and_transcribing_in_minutes() {
        let summarize = serde_json::json!({ "projectId": "p", "sessionIds": [], "requestId": "r" });
        assert_eq!(timeout_named("session:summarize", &summarize), Duration::from_secs(600));
        let audio = serde_json::json!({ "audio": "", "mimeType": "audio/mp4" });
        assert_eq!(timeout_named("voice:transcribe", &audio), Duration::from_secs(120));
        assert_eq!(timeout_named("whatever:else", &Value::Null), Duration::from_secs(30));
    }

    /// A server that answers every request with this hello, and nothing else.
    async fn hello_server(protocol: u32) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request).await;
                let body = format!(r#"{{"name":"old","version":"0.1.0","protocol":{protocol},"needsSetup":false}}"#);
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
            }
        });
        format!("http://{address}")
    }

    /// SRV-027
    #[tokio::test]
    async fn wont_talk_to_a_server_with_another_protocol() {
        let url = hello_server(PROTOCOL + 1).await;
        let err = check(&url, "t").await.unwrap_err();
        assert_eq!(
            err.to_string(),
            "This server runs Nodus 0.1.0. Update it in Settings → Servers."
        );

        let (remote, mut events) = Remote::start(&Handle::current(), &url, "t");
        assert_eq!(remote.status().state, ServerState::Connecting);
        let next = tokio::time::timeout(Duration::from_secs(10), events.next())
            .await
            .unwrap()
            .unwrap();
        let RemoteEvent::Status(status) = next else {
            panic!("a status first: {next:?}");
        };
        assert_eq!(status.state, ServerState::ProtocolMismatch);
        assert_eq!(status.hello.unwrap().version, "0.1.0");
        let err = remote.call(&Request::ProjectsList {}).await.unwrap_err();
        assert_eq!((err.channel.as_str(), err.message.as_str()), ("projects:list", OFFLINE));
        assert!(!remote.send(&Request::ProjectsList {}));
        remote.close();
    }

    /// A server of another protocol that answers `server:update` on its
    /// WebSocket, as every protocol does, with a `server-update` event first.
    /// It proves it keeps the token `t` first, on the same connection, as
    /// every server since SRV-030 does.
    async fn old_server_that_updates() -> String {
        use futures_util::{SinkExt as _, StreamExt as _};
        use tokio_tungstenite::tungstenite::Message;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                // The request's head, byte by byte, so nothing after it is read.
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
                    head.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                if let Some(query) = head.strip_prefix("GET /api/prove?") {
                    let nonce = query
                        .split(['&', ' '])
                        .find_map(|part| part.strip_prefix("nonce="))
                        .unwrap();
                    let body = format!(
                        r#"{{"proof":"{}"}}"#,
                        nodus_wire::proof(&nodus_wire::secret_hash("t"), nonce)
                    );
                    let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                    stream.write_all(answer.as_bytes()).await.unwrap();
                } else {
                    let body = format!(
                        r#"{{"name":"old","version":"0.1.0","protocol":{},"needsSetup":false}}"#,
                        PROTOCOL + 1
                    );
                    let answer = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(answer.as_bytes()).await;
                    continue;
                }
                tokio::spawn(async move {
                    // The upgrade comes next on the same connection.
                    let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
                    while let Some(Ok(Message::Text(text))) = socket.next().await {
                        let call: Value = serde_json::from_str(text.as_str()).unwrap();
                        assert_eq!(call["call"], "server:update");
                        let event = r#"{"ev":"server-update","p":{"status":{"state":"checking"}}}"#;
                        socket.send(Message::Text(event.into())).await.unwrap();
                        let answer = format!(
                            r#"{{"id":{},"ok":{{"state":"restarting","version":"9.0.0"}}}}"#,
                            call["id"]
                        );
                        socket.send(Message::Text(answer.into())).await.unwrap();
                    }
                });
            }
        });
        format!("http://{address}")
    }

    /// SRV-200, SRV-027: a server the app won't talk to for its protocol
    /// still takes `server:update`, on a connection of its own.
    #[tokio::test]
    async fn updates_a_server_of_another_protocol() {
        let url = old_server_that_updates().await;
        let (remote, mut events) = Remote::start(&Handle::current(), &url, "t");
        let next = tokio::time::timeout(Duration::from_secs(10), events.next())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(&next, RemoteEvent::Status(s) if s.state == ServerState::ProtocolMismatch),
            "{next:?}"
        );
        let answer = remote.update().await.unwrap();
        assert_eq!(answer, serde_json::json!({ "state": "restarting", "version": "9.0.0" }));
        let next = tokio::time::timeout(Duration::from_secs(10), events.next())
            .await
            .unwrap()
            .unwrap();
        let RemoteEvent::Event(Event::ServerUpdate { status, .. }) = next else {
            panic!("its event: {next:?}");
        };
        assert_eq!(status, nodus_domain::ServerUpdateStatus::Checking);
        // Still another protocol, so nothing else goes through.
        assert!(!remote.is_connected());
        remote.close();
    }

    #[tokio::test]
    async fn says_why_nothing_answered() {
        // A port nothing listens on.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        let err = check(&url, "t").await.unwrap_err();
        assert!(matches!(err, CheckError::Unreachable { .. }), "{err:?}");

        let (remote, mut events) = Remote::start(&Handle::current(), &url, "t");
        let next = tokio::time::timeout(Duration::from_secs(10), events.next())
            .await
            .unwrap();
        let Some(RemoteEvent::Status(status)) = next else {
            panic!("a status: {next:?}");
        };
        assert_eq!(status.state, ServerState::Offline);
        assert!(status.error.is_some());
        drop(remote);
        // Closed, it hands out nothing more.
        assert!(
            tokio::time::timeout(Duration::from_secs(5), events.next())
                .await
                .unwrap()
                .is_none()
        );
    }
}
