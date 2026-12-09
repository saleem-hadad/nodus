//! The listener any board machine runs (MOB-030): the HTTP side and the
//! WebSocket a server answers its apps on (SRV-021…SRV-028), around a core.
//! A server runs it around its own, behind its members' tokens (`serve`);
//! the Mac app can run it around the app's, behind its paired phones'.
//!
//! A [`BoardMachine`] is what every connection shares: the core, the
//! [`Gate`], who is on which board (SRV-180), each board's call (SRV-187),
//! whose size each terminal follows (SRV-144), the names it answers to
//! (SRV-021) and where uploads go (SRV-163). The gate is the machine's own
//! part: who gets in, what the machine says of itself, and the calls and
//! routes only it answers. [`listen`] serves a machine on an address.

use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::{Response, StatusCode};
use nodus_core::Nodus;
use nodus_domain::Event;
use nodus_wire::{CallError, Hello, Notice, Request};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::call::Calls;
use crate::net::{Hosts, Tailscale};
pub use crate::presence::Identity;
use crate::presence::Presences;
use crate::terminals::Terminals;
use crate::{dispatch, http};

/// An HTTP route's answer.
pub type Reply = Response<Full<Bytes>>;

/// A call's answer, on its way.
pub type Answering = Pin<Box<dyn Future<Output = Result<Value, CallError>> + Send>>;

/// A core on the network, and what its connections share.
pub struct BoardMachine<G: Gate> {
    pub(crate) core: Nodus,
    pub(crate) gate: G,
    /// Who is on which board (SRV-180).
    pub(crate) presences: Arc<Presences>,
    /// Each board's call (SRV-187).
    pub(crate) calls: Arc<Calls>,
    /// Whose size each session's terminal follows (SRV-144).
    pub(crate) terminals: Terminals,
    /// The names a request may call it by (SRV-021).
    pub(crate) hosts: Hosts,
    /// Where uploads are kept (SRV-163).
    pub(crate) uploads: PathBuf,
    /// Where the core keeps board pictures, which `/api/files` gives too.
    pub(crate) pictures: PathBuf,
    next_connection: AtomicU64,
    /// Each session's project, once looked up: a session never moves.
    sessions: Mutex<HashMap<String, String>>,
}

impl<G: Gate> BoardMachine<G> {
    /// `core`, whose data folder is `data`, behind `gate`, keeping uploads
    /// in `uploads`. It answers to `localhost` and `127.0.0.1`, and to the
    /// address it [`listen`]s on. In a Tokio runtime.
    pub fn new(core: Nodus, gate: G, data: &Path, uploads: PathBuf) -> Arc<Self> {
        let presences = Presences::start();
        // SRV-192: `ev:call` reaches the main sockets as the core's events do.
        let calls = Calls::start(Arc::clone(&presences), {
            let core = core.clone();
            move |event| core.emit(event)
        });
        let machine = Arc::new(Self {
            pictures: nodus_core::board_images_dir(data),
            core,
            gate,
            presences,
            calls,
            terminals: Terminals::default(),
            hosts: Hosts::new(&Tailscale::default(), IpAddr::V4(Ipv4Addr::LOCALHOST)),
            uploads,
            next_connection: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
        });
        tokio::spawn(follow_exits(Arc::downgrade(&machine), machine.core.subscribe()));
        machine
    }

    pub fn core(&self) -> &Nodus {
        &self.core
    }

    pub fn gate(&self) -> &G {
        &self.gate
    }

    /// The core's answer to a call `who` made, as the window would have it
    /// (SRV-024): what [`Gate::answer`] gives a call that isn't its own.
    pub fn on_core(&self, who: &G::Who, request: Request) -> Answering {
        Box::pin(dispatch::answer(self.core.clone(), self.gate.login(who), request))
    }

    /// The id a new connection is kept by: by the gate, presences, calls
    /// and terminals alike.
    pub(crate) fn connection(&self) -> u64 {
        self.next_connection.fetch_add(1, Ordering::Relaxed)
    }

    /// The project whose board has the session (SRV-026).
    pub(crate) fn session_project(&self, session_id: &str) -> Option<String> {
        let mut known = self.sessions.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(project_id) = known.get(session_id) {
            return Some(project_id.clone());
        }
        let project_id = self.core.board().session_project(session_id)?;
        known.insert(session_id.to_owned(), project_id.clone());
        Some(project_id)
    }
}

/// A session's process ended: its next one starts at its opener's
/// terminal size (SRV-144).
async fn follow_exits<G: Gate>(machine: Weak<BoardMachine<G>>, mut events: broadcast::Receiver<Event>) {
    loop {
        match events.recv().await {
            Ok(Event::PtyExit { session_id, .. }) => match machine.upgrade() {
                Some(machine) => machine.terminals.exited(&session_id),
                None => return,
            },
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Who may use a board machine, and its own part: what it says of itself,
/// and the calls and routes it answers rather than its core.
pub trait Gate: Send + Sync + Sized + 'static {
    /// Who a token is.
    type Who: Clone + Send + Sync + 'static;

    /// `GET /api/hello` (SRV-022).
    fn hello(&self) -> Hello;

    /// SRV-030: the proof for `nonce` that this machine keeps the secret
    /// `hint` names; none for a secret it doesn't keep.
    fn prove(&self, nonce: &str, hint: &str) -> Option<String>;

    /// Who a request's Bearer token is, from `peer`, at `door`. A Mac asks
    /// Tailscale who the peer is first (27 MOB-034).
    fn admit(&self, token: &str, peer: SocketAddr, door: Door) -> impl Future<Output = Admit<Self::Who>> + Send;

    /// A socket that came in as `who`, kept by `connection`: `closer`
    /// closes it, as when its token is revoked (SRV-042).
    fn connected(&self, connection: u64, who: &Self::Who, closer: Closer) {
        let _ = (connection, who, closer);
    }

    /// The socket kept by `connection` closed.
    fn disconnected(&self, connection: u64) {
        let _ = connection;
    }

    /// Why `who` may not make `call` now, when they may not.
    fn refuse(&self, who: &Self::Who, call: &str) -> Option<Refusal> {
        let _ = (who, call);
        None
    }

    /// Why `who` may not make this call, read: as a call about a project
    /// the machine doesn't answer for (27 MOB-040). Every call, `watch` and
    /// the terminal's too.
    fn refuse_request(&self, who: &Self::Who, request: &Request) -> Option<Refusal> {
        let _ = (who, request);
        None
    }

    /// A call the gate answers itself that the wire doesn't list (`CALLS`),
    /// which would otherwise get SRV-025's answer: a Mac's
    /// `voice:transcribe` (27 MOB-038). None for the rest.
    fn own_call(machine: &Arc<BoardMachine<Self>>, who: &Self::Who, call: &str, args: &Value) -> Option<Answering> {
        let _ = (machine, who, call, args);
        None
    }

    /// Who `who`'s connection is on a board (SRV-180) and in a call
    /// (SRV-189); none for one on no board.
    fn identity(&self, who: &Self::Who, connection: u64) -> Option<Identity> {
        let _ = (who, connection);
        None
    }

    /// The member whose device it is, so another of theirs in a call takes
    /// over from it (SRV-189); none when each connection is on its own.
    fn member(&self, who: &Self::Who) -> Option<u64> {
        let _ = who;
        None
    }

    /// Who what they add on a board records as its `createdBy` (SRV-183).
    fn login(&self, who: &Self::Who) -> Option<String> {
        let _ = who;
        None
    }

    /// What `who`'s socket is told, as toasts (SRV-042).
    fn notices(&self, who: &Self::Who) -> Option<broadcast::Receiver<Notice>> {
        let _ = who;
        None
    }

    /// Answers a call `who` made: every call but `watch`, `session:open`,
    /// `session:close` and `session:resize`, which the connection sees to.
    /// The core, unless the gate answers it.
    fn answer(machine: &Arc<BoardMachine<Self>>, who: &Self::Who, request: Request) -> Answering {
        machine.on_core(who, request)
    }

    /// A request on a route the listener doesn't answer itself, once its
    /// `Host` was checked: 404, unless the gate answers it.
    fn route(
        machine: Arc<BoardMachine<Self>>,
        req: hyper::Request<Incoming>,
        peer: SocketAddr,
    ) -> impl Future<Output = Reply> + Send {
        let _ = (machine, req, peer);
        std::future::ready(http::empty(StatusCode::NOT_FOUND))
    }
}

/// The way a request with a token comes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Door {
    /// `/api/ws`, an app's socket (SRV-022).
    Socket,
    /// `/api/call`, a board's call socket (SRV-188).
    Call,
    /// The files' routes (SRV-163).
    Files,
}

/// What a gate makes of a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit<W> {
    In(W),
    /// One it knows, but not for this door: 403.
    Forbidden,
    /// One it doesn't know: 401.
    Unknown,
}

/// A call a gate turns down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// What the call is answered.
    pub message: String,
    /// Whether the connection closes after.
    pub close: bool,
}

/// Closes a socket from outside it.
#[derive(Clone)]
pub struct Closer(pub(crate) watch::Sender<Option<CloseFrame>>);

impl Closer {
    /// Closes it as against the machine's policy, saying why.
    pub fn close(&self, why: &str) {
        self.0.send_replace(Some(CloseFrame {
            code: CloseCode::Policy,
            reason: why.to_owned().into(),
        }));
    }
}

/// A machine served on an address, until this is dropped. Connections
/// already open carry on.
pub struct Listening {
    address: SocketAddr,
    accepting: JoinHandle<()>,
}

impl Listening {
    /// Where it listens: the port too, when it was asked for port 0.
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

/// Listens on `address` and serves `machine` there, answering to that
/// address too (SRV-021).
pub async fn listen<G: Gate>(machine: &Arc<BoardMachine<G>>, address: SocketAddr) -> io::Result<Listening> {
    listen_on(machine, TcpListener::bind(address).await?)
}

/// [`listen`], on a listener bound already.
pub(crate) fn listen_on<G: Gate>(machine: &Arc<BoardMachine<G>>, listener: TcpListener) -> io::Result<Listening> {
    let address = listener.local_addr()?;
    machine.hosts.add(&Tailscale::default(), address.ip());
    let accepting = tokio::spawn(http::accept(Arc::clone(machine), listener));
    Ok(Listening { address, accepting })
}
