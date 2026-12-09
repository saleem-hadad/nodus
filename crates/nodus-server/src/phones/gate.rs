//! The Mac's gate (27 MOB-033…MOB-041): paired phones' tokens only, from
//! the Mac's own Tailscale user only; the Mac's own projects, never the
//! ones it links from servers; none of what only a server answers; and
//! `voice:transcribe`, which only a Mac answers.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hyper::body::Incoming;
use hyper::{Method, StatusCode};
use nodus_core::{Nodus, OnServer};
use nodus_wire::{
    ATTACHMENTS, CALLS, COORDINATORS, CallError, Hello, MachineKind, NOT_ON_A_MAC, PAIR_REDEEM_PATH, PROTOCOL,
    PairRedeem, PairRedeemed, RAIL_SETUP, RAILS, Request, VOICE_TRANSCRIBE, VoiceTranscribe,
};
use serde_json::Value;
use tokio::sync::watch;

use super::book::{Book, Phone, PhoneRecord};
use super::tailnet::Peers;
use crate::auth::{CODE_GONE, TOO_MANY_TRIES, clean_name};
use crate::http;
use crate::listener::{Admit, Answering, BoardMachine, Closer, Door, Gate, Refusal, Reply};
use crate::pairing::{Codes, Redeem};
use crate::store::{now_ms, random_hex, sha256_hex};

/// What a good code or token from someone else's device gets (MOB-034).
const NOT_YOURS: &str = "Sign in to Tailscale on this phone as you do on your Mac";
/// What a phone that's removed hears as its sockets close (MOB-046).
const REMOVED: &str = "This phone was removed from the Mac";

/// A Mac's board machine.
pub(crate) type MacMachine = BoardMachine<MacGate>;

/// Who may reach the Mac, and what it answers itself.
pub struct MacGate {
    core: Nodus,
    /// The Mac's computer name, once it's known.
    name: Mutex<String>,
    pub(crate) book: Book,
    /// The Mac's own codes, in memory (MOB-028).
    codes: Mutex<Codes<()>>,
    peers: Box<dyn Peers>,
    /// The pairing QR is up (MOB-032).
    showing: AtomicBool,
    /// Each open socket's phone, and how to close it (MOB-046).
    sockets: Mutex<HashMap<u64, (String, Closer)>>,
    /// Counts each change to the phones and to whether it should listen.
    changed: watch::Sender<u64>,
}

impl MacGate {
    pub(crate) fn new(core: Nodus, book: Book, peers: Box<dyn Peers>, changed: watch::Sender<u64>) -> Self {
        Self {
            core,
            name: Mutex::new("Mac".to_owned()),
            book,
            codes: Mutex::new(Codes::default()),
            peers,
            showing: AtomicBool::new(false),
            sockets: Mutex::new(HashMap::new()),
            changed,
        }
    }

    pub(crate) fn set_name(&self, name: String) {
        *lock(&self.name) = name;
    }

    /// Something changed that Settings → Phones or the listener cares about.
    pub(crate) fn bump(&self) {
        self.changed.send_modify(|count| *count += 1);
    }

    pub(crate) fn changes(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// MOB-032: while a phone is paired or the QR is up.
    pub(crate) fn wanted(&self) -> bool {
        self.showing.load(Ordering::Relaxed) || !self.book.is_empty()
    }

    pub(crate) fn show(&self, showing: bool) {
        self.showing.store(showing, Ordering::Relaxed);
        self.bump();
    }

    pub(crate) fn make_code(&self) -> nodus_wire::PairCode {
        lock(&self.codes).make((), now_ms())
    }

    pub(crate) fn phones(&self) -> Vec<Phone> {
        let sockets = lock(&self.sockets);
        self.book
            .all()
            .into_iter()
            .map(|phone| Phone {
                connected: sockets.values().any(|(id, _)| *id == phone.id),
                id: phone.id,
                name: phone.name,
                platform: phone.platform,
                tailscale: phone.tailscale,
                paired_at: phone.paired_at,
                last_seen_at: phone.last_seen_at,
            })
            .collect()
    }

    /// Forgets a phone and closes its sockets at once (MOB-046).
    pub(crate) fn remove(&self, id: &str) -> bool {
        let Some(phone) = self.book.remove(id) else {
            return false;
        };
        for (of, closer) in lock(&self.sockets).values() {
            if *of == phone.id {
                closer.close(REMOVED);
            }
        }
        tracing::info!("[phones] {} removed", phone.name);
        self.bump();
        true
    }

    /// `POST /api/pair/redeem` (MOB-028): a code the Mac made, once, from
    /// the Mac's own Tailscale user (MOB-034), within MOB-023's limit.
    pub(crate) async fn redeem(&self, asked: &PairRedeem, peer: SocketAddr) -> Result<PairRedeemed, (u16, String)> {
        let name = clean_name(&asked.device_name).ok_or((400, "Give the device a name".to_owned()))?;
        let tailscale = match self.peers.check(peer.ip()).await {
            Ok(identity) => identity,
            Err(why) => {
                refused(peer, &why);
                return Err((403, NOT_YOURS.to_owned()));
            }
        };
        let (_, redeemed) = lock(&self.codes).redeem(&asked.code, now_ms());
        let why = match redeemed {
            Redeem::Live(()) => None,
            Redeem::TooMany => Some((429, TOO_MANY_TRIES, "too many tries")),
            Redeem::Expired => Some((401, CODE_GONE, "a code that's expired")),
            Redeem::Unknown => Some((401, CODE_GONE, "a code that's used or unknown")),
        };
        if let Some((status, message, why)) = why {
            refused(peer, why);
            return Err((status, message.to_owned()));
        }
        let token = random_hex(32);
        let now = now_ms();
        tracing::info!("[phones] {name} paired");
        self.book.add(PhoneRecord {
            id: random_hex(8),
            token_hash: sha256_hex(&token),
            name,
            platform: asked.platform,
            tailscale,
            paired_at: now,
            last_seen_at: now,
        });
        self.bump();
        Ok(PairRedeemed { token })
    }

    /// The first project a request is about that the Mac links from a
    /// server (MOB-040): by its id, a session's, or the projects watched.
    fn server_project(&self, request: &Request) -> Option<OnServer> {
        let args = request.args();
        let mut projects: Vec<String> = args["projectId"].as_str().map(str::to_owned).into_iter().collect();
        match request {
            Request::ProjectsUpdate { id, .. } | Request::ProjectsRemove { id } => projects.push(id.clone()),
            Request::Watch { projects: watched } => projects.extend(watched.iter().cloned()),
            _ => {}
        }
        let sessions = args["sessionIds"]
            .as_array()
            .into_iter()
            .flatten()
            .chain([&args["sessionId"]])
            .filter_map(Value::as_str);
        let board = self.core.board();
        projects.extend(sessions.filter_map(|session| board.session_project(session)));
        let api = self.core.projects();
        projects.iter().find_map(|project| api.on_server(project))
    }
}

impl Gate for MacGate {
    /// The phone, by its id.
    type Who = String;

    /// MOB-041: the Mac's name, and what its core does on its boards; no
    /// setup, and no calls (MOB-042).
    fn hello(&self) -> Hello {
        Hello {
            name: lock(&self.name).clone(),
            kind: MachineKind::Mac,
            version: nodus_core::VERSION.to_owned(),
            protocol: PROTOCOL,
            needs_setup: false,
            features: [RAILS, COORDINATORS, RAIL_SETUP, ATTACHMENTS]
                .map(str::to_owned)
                .to_vec(),
            calls: false,
        }
    }

    /// MOB-035: for the paired phones' tokens.
    fn prove(&self, nonce: &str, hint: &str) -> Option<String> {
        if !nodus_wire::is_hex(nonce, 32..=128) || !nodus_wire::is_hex(hint, 16..=16) {
            return None;
        }
        self.book
            .token_hashes()
            .iter()
            .find(|hash| nodus_wire::hint(hash) == hint)
            .map(|hash| nodus_wire::proof(hash, nonce))
    }

    /// MOB-033, MOB-034: a paired phone's token, from the Mac's own
    /// Tailscale user, at every door.
    fn admit(&self, token: &str, peer: SocketAddr, _door: Door) -> impl Future<Output = Admit<String>> + Send {
        let phone = self.book.by_token(token);
        async move {
            let Some(phone) = phone else {
                refused(peer, "a token it doesn't know");
                return Admit::Unknown;
            };
            match self.peers.check(peer.ip()).await {
                Ok(_) => {
                    self.book.seen(&phone.id, now_ms());
                    Admit::In(phone.id)
                }
                Err(why) => {
                    refused(peer, &why);
                    Admit::Forbidden
                }
            }
        }
    }

    fn connected(&self, connection: u64, who: &String, closer: Closer) {
        lock(&self.sockets).insert(connection, (who.clone(), closer));
        self.bump();
    }

    fn disconnected(&self, connection: u64) {
        lock(&self.sockets).remove(&connection);
        self.bump();
    }

    /// MOB-039 and MOB-040.
    fn refuse_request(&self, _who: &String, request: &Request) -> Option<Refusal> {
        let message = if request.is_server_call() {
            NOT_ON_A_MAC.to_owned()
        } else {
            let on = self.server_project(request)?;
            format!("{} is on {}. Your phone reaches it there.", on.project, on.server)
        };
        Some(Refusal { message, close: false })
    }

    /// The Mac's own projects only (MOB-040): the ones it links from
    /// servers are left out, and no server is asked.
    fn answer(machine: &Arc<MacMachine>, who: &String, request: Request) -> Answering {
        let channel = request.name();
        let projects = machine.core.projects();
        match request {
            Request::ProjectsList {} => ready(give(channel, projects.local())),
            Request::ProjectsStats {} => ready(give(channel, projects.local_stats())),
            request => machine.on_core(who, request),
        }
    }

    /// MOB-038: `voice:transcribe` with the Mac's key; the rest of the
    /// app's own calls, `updates:*` among them, aren't the phone's
    /// (MOB-039).
    fn own_call(machine: &Arc<MacMachine>, _who: &String, call: &str, args: &Value) -> Option<Answering> {
        if call == VOICE_TRANSCRIBE {
            return Some(Box::pin(transcribe(machine.core.clone(), args.clone())));
        }
        (!CALLS.contains(&call)).then(|| ready(Err(CallError::new(call, NOT_ON_A_MAC))))
    }

    /// MOB-028: `POST /api/pair/redeem`, and no `POST /api/pair/code`.
    fn route(
        machine: Arc<MacMachine>,
        req: hyper::Request<Incoming>,
        peer: SocketAddr,
    ) -> impl Future<Output = Reply> + Send {
        async move {
            if req.method() != Method::POST || req.uri().path() != PAIR_REDEEM_PATH {
                // Read, or closing on a body unread would cut the answer off.
                if let Err(reply) = http::read_body(req).await {
                    return *reply;
                }
                return http::empty(StatusCode::NOT_FOUND);
            }
            let asked: PairRedeem = match http::read_json(req).await {
                Ok(asked) => asked,
                Err(reply) => return *reply,
            };
            match machine.gate.redeem(&asked, peer).await {
                Ok(redeemed) => http::json(&redeemed),
                Err((status, message)) => http::failed(status, &message),
            }
        }
    }
}

/// `voice:transcribe { audio, mimeType, projectId? }`: the recording to
/// text with the Mac's key, or VOICE-011's error without one.
async fn transcribe(core: Nodus, args: Value) -> Result<Value, CallError> {
    let bad = |err: String| CallError::new(VOICE_TRANSCRIBE, format!("Bad arguments: {err}"));
    let asked: VoiceTranscribe = serde_json::from_value(args).map_err(|err| bad(err.to_string()))?;
    let audio = STANDARD
        .decode(asked.audio.as_bytes())
        .map_err(|err| bad(err.to_string()))?;
    let result = core
        .voice()
        .transcribe_for_phone(asked.project_id.as_deref(), audio, &asked.mime_type)
        .await;
    give(VOICE_TRANSCRIBE, result)
}

/// MOB-047: why a peer was turned away, never with its token or code.
fn refused(peer: SocketAddr, why: &str) {
    tracing::info!("[phones] refused {}: {why}", peer.ip());
}

fn give<T: serde::Serialize>(channel: &str, value: T) -> Result<Value, CallError> {
    serde_json::to_value(value).map_err(|err| CallError::new(channel, err.to_string()))
}

fn ready(result: Result<Value, CallError>) -> Answering {
    Box::pin(std::future::ready(result))
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
