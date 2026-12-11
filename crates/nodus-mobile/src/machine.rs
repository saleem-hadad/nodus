//! One board machine the phone has paired with, a Nodus server or a Mac
//! (27 MOB-101, MOB-190), kept connected while the app wants it.
//!
//! A [`Machine`] is a `nodus-remote` [`Remote`]: it checks the machine's
//! hello, has it prove it keeps the token's hash before the token goes
//! (SRV-030), opens the WebSocket and reconnects after 1, 2, 4… seconds, at
//! most every 30 (SRV-028). Calls go by name with JSON arguments, so the
//! phone can make any of the wire's calls and a Mac's `voice:transcribe`,
//! and come back as JSON. Events, notices and status changes go to the
//! [`MachineListener`] Swift gives it.

use std::sync::Arc;

use nodus_domain::{Event, ServerState, Viewport};
use nodus_remote::{CallError, DISCONNECTED, Remote, RemoteEvent, Status, TOKEN_REFUSED};
use nodus_wire::PresenceFrame;
use serde_json::{Map, Value};
use tokio::task::AbortHandle;

use crate::call::Calls;
use crate::screen::{self, Screens};

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, uniffi::Error)]
pub enum MachineError {
    /// The machine turned the call down, or no answer came: it isn't
    /// connected, it didn't answer in time, or the connection closed.
    /// `channel` is the call's name, and `message` is what to show, in the
    /// machine's words where it answered.
    #[error("{message}")]
    Call { channel: String, message: String },
    /// The arguments weren't JSON, so nothing was sent.
    #[error("{message}")]
    BadArguments { message: String },
}

impl From<CallError> for MachineError {
    fn from(err: CallError) -> Self {
        Self::Call {
            channel: err.channel,
            message: err.message,
        }
    }
}

/// How the connection is doing: `nodus_domain::ServerState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    /// The first attempt since it was made.
    Connecting,
    Connected,
    /// It can't be reached, or turned the token down; tried again after
    /// 1, 2, 4… seconds, at most every 30.
    Offline,
    /// It speaks another protocol, so the two don't talk (SRV-027).
    ProtocolMismatch,
}

/// A [`Machine`]'s connection, as [`Machine::status`] gives it and its
/// listener hears each change of it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MachineStatus {
    pub state: ConnectionState,
    /// The machine's last hello, as JSON (`nodus_wire::Hello`): its name,
    /// kind, version and features. None until it has answered one.
    pub hello: Option<String>,
    /// Why it's offline, when it is.
    pub error: Option<String>,
    /// It's offline because it turned the token down: the phone was removed
    /// there, so it isn't asleep, and needs pairing again.
    pub token_refused: bool,
}

impl From<Status> for MachineStatus {
    fn from(status: Status) -> Self {
        Self {
            state: match status.state {
                ServerState::Connecting => ConnectionState::Connecting,
                ServerState::Connected => ConnectionState::Connected,
                ServerState::Offline => ConnectionState::Offline,
                ServerState::ProtocolMismatch => ConnectionState::ProtocolMismatch,
            },
            hello: status.hello.as_ref().map(json),
            token_refused: status.error.as_deref() == Some(TOKEN_REFUSED),
            error: status.error,
        }
    }
}

/// What a [`Machine`] tells the app, in the order it happened, from the
/// Rust runtime's threads.
#[uniffi::export(foreign)]
pub trait MachineListener: Send + Sync {
    /// The connection's status changed.
    fn status(&self, status: MachineStatus);
    /// One of the machine's events as the wire sends it, `{ "ev", "p" }`
    /// (`nodus_domain::Event`): a session's status, `needs`, a board that
    /// changed, others' presence, the call's roster… A session's output and
    /// its terminal's size go to its [`crate::Screen`] instead.
    fn event(&self, event: String);
    /// The machine's news for every member, `{ "kind", "message" }`, such
    /// as a device signing in (SRV-042).
    fn notice(&self, notice: String);
}

/// A file a machine served: its status, type, policy and bytes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PageFile {
    pub status: u16,
    /// `""` when it gave none.
    pub content_type: String,
    /// A page's own policy (`VIEW_CSP`), which the phone's web view keeps;
    /// `""` when it gave none.
    pub content_security_policy: String,
    pub body: Vec<u8>,
}

/// One board machine, kept connected until it's closed or dropped.
#[derive(uniffi::Object)]
pub struct Machine {
    remote: Arc<Remote>,
    /// Hands the remote's events to the listener, and its sessions' output
    /// to their screens.
    passing: AbortHandle,
    screens: Screens,
    /// Its board calls the phone is in, which its rosters go to.
    calls: Calls,
}

#[uniffi::export]
impl Machine {
    /// Starts connecting to the machine at `url` (`http://host:port`) with
    /// the device's `token`, and keeps at it until closed. Its status starts
    /// as connecting, and the listener hears every change after that.
    #[uniffi::constructor]
    pub fn connect(url: &str, token: &str, listener: Arc<dyn MachineListener>) -> Arc<Self> {
        let runtime = crate::runtime();
        let (remote, mut events) = Remote::start(runtime.handle(), url, token);
        let screens = Screens::default();
        let theirs = Arc::clone(&screens);
        let calls = Calls::default();
        let rosters = calls.clone();
        let passing = runtime
            .spawn(async move {
                let mut connected = false;
                while let Some(event) = events.next().await {
                    match event {
                        RemoteEvent::Status(status) => {
                            // MOB-145: the machine forgot the screens the
                            // last connection had open.
                            let now = status.state == ServerState::Connected;
                            if now && !connected {
                                screen::reconnected(&theirs);
                            }
                            connected = now;
                            listener.status(status.into());
                        }
                        RemoteEvent::Event(event) => {
                            // Who's in a call the phone is in, for its jitter
                            // buffers; the app draws it too (MOB-247).
                            if let Event::Call(roster) = &event {
                                rosters.hand(roster);
                            }
                            if !screen::hand(&theirs, &event) {
                                listener.event(json(&event));
                            }
                        }
                        RemoteEvent::Notice(notice) => listener.notice(json(&notice)),
                    }
                }
            })
            .abort_handle();
        Arc::new(Self {
            remote: Arc::new(remote),
            passing,
            screens,
            calls,
        })
    }

    /// The machine's address, as it was given.
    pub fn url(&self) -> String {
        self.remote.url().to_owned()
    }

    pub fn status(&self) -> MachineStatus {
        self.remote.status().into()
    }

    /// Makes the call `name` with `args`, a JSON object (`""` for none),
    /// and gives its answer's JSON. It waits as long as the Mac app waits
    /// for that call (`nodus_remote::timeout_named`), and fails at once
    /// while the machine isn't connected.
    pub async fn call(&self, name: String, args: String) -> Result<String, MachineError> {
        let args = arguments(&args)?;
        let remote = Arc::clone(&self.remote);
        let channel = name.clone();
        let answer = crate::runtime()
            .spawn(async move { remote.call_named(&name, args).await })
            .await;
        match answer {
            Ok(answer) => Ok(json(&answer?)),
            Err(_) => Err(MachineError::Call {
                channel,
                message: DISCONNECTED.to_owned(),
            }),
        }
    }

    /// `GET /api/files/<id>` (MOB-194): an upload, a board picture, or a
    /// view's page as the machine serves it, with the board's theme and the
    /// page's bridge already in it (VIEW-022). Its status is the machine's,
    /// so a 404 comes back as a file to show; it fails only when no answer
    /// came: the machine isn't connected, or it didn't answer in time.
    pub async fn download(&self, id: String) -> Result<PageFile, MachineError> {
        let remote = Arc::clone(&self.remote);
        let answer = crate::runtime().spawn(async move { remote.download(&id).await }).await;
        let file = match answer {
            Ok(file) => file?,
            Err(_) => {
                return Err(MachineError::Call {
                    channel: "files:download".to_owned(),
                    message: DISCONNECTED.to_owned(),
                });
            }
        };
        let header = |name: &str| file.header(name).unwrap_or_default().to_owned();
        Ok(PageFile {
            status: file.status,
            content_type: header("content-type"),
            content_security_policy: header("content-security-policy"),
            body: file.body,
        })
    }

    /// Gets these projects' events from now on, and no others' (SRV-026),
    /// on this connection and every one after it.
    pub fn watch(&self, projects: Vec<String>) {
        self.remote.watch(projects);
    }

    /// MOB-206: says this phone has `project`'s board open, looking at
    /// `viewport`, with no pointer, as SRV-180's presence; none takes it
    /// off every board. False while it isn't connected: the next one after
    /// it connects again puts it back.
    pub fn presence(&self, project: Option<String>, viewport: Option<crate::BoardViewport>) -> bool {
        self.remote.presence(&PresenceFrame {
            project,
            cursor: None,
            viewport: viewport.map(|v| Viewport {
                x: v.x,
                y: v.y,
                zoom: v.zoom,
            }),
        })
    }

    /// Stops: the connection closes, calls waiting fail, and the listener
    /// hears nothing more.
    pub fn close(&self) {
        self.passing.abort();
        self.remote.close();
    }
}

impl Machine {
    /// Its connection, for what reads through it: a [`crate::ChatReader`].
    pub(crate) fn remote(&self) -> Arc<Remote> {
        Arc::clone(&self.remote)
    }

    /// The screens open on it, by session (MOB-145).
    pub(crate) fn screens(&self) -> Screens {
        Arc::clone(&self.screens)
    }

    /// Its board calls the phone is in (MOB-242).
    pub(crate) fn calls(&self) -> &Calls {
        &self.calls
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        self.close();
    }
}

/// A call's arguments: an empty object for `""` or `null`, as the wire's
/// calls with none take.
fn arguments(args: &str) -> Result<Value, MachineError> {
    if args.trim().is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    match nodus_domain::json::from_str(args) {
        Ok(Value::Null) => Ok(Value::Object(Map::new())),
        Ok(args) => Ok(args),
        Err(err) => Err(MachineError::BadArguments {
            message: format!("The call's arguments aren't JSON: {err}"),
        }),
    }
}

/// JSON as the wire writes it (`nodus_domain::json`).
fn json<T: serde::Serialize>(value: &T) -> String {
    nodus_domain::json::to_string(value).expect("the wire's values are always JSON")
}
