//! The fake machine itself (27 MOB-197), which `main.rs` runs and
//! `tests/machine.rs` starts and stops: a board machine's hello, its proof
//! (SRV-030) and its WebSocket, answering from a fixtures folder.
//!
//! ```text
//! <fixtures>/hello.json                               what GET /api/hello answers (nodus_wire::Hello)
//! <fixtures>/events.json                              events sent as each socket opens (nodus_domain::Event[]), if any
//! <fixtures>/answers/<group>/<name>.json              a call's answer: `projects:list` → answers/projects/list.json
//! <fixtures>/answers/<group>/<name>/<projectId>.json  one project's answer, before the one for all: `board:load`
//! <fixtures>/chats/<sessionId>.jsonl                  a session's transcript, which `session:chat` reads in chunks
//! <fixtures>/states/<state>/…                         a state of its own: each file it has stands in for one above
//! ```
//!
//! Answers are read on each call, so a test can change one as it runs. `watch`
//! answers null, and a call with no answer fails in the fake machine's words.
//! Every call is appended to the record file, when there is one, as a JSON
//! line `{ "call", "args" }`.
//!
//! It answers from one state at a time: the fixtures as they are, or one of
//! `states/` (`--state`, a spare's `?state=`, or `POST /fake/state`). With
//! live times ([`Fixtures::live_times`]), every time it sends is moved on by
//! as long as it's been since [`FIXTURES_NOW`], when the fixtures happen, so
//! a need from 12 minutes before then has waited 12 minutes now.
//!
//! It pairs phones as a Mac or a server does (MOB-011…MOB-022), and has a few
//! routes of its own for tests, outside the wire:
//!
//! ```text
//! GET  /fake/pair-link[?as=mac|server]  a pairing link with a fresh code, as text: nodus://pair#…
//! POST /api/pair/redeem                 { code, deviceName, platform } → { token }, a token it takes from then on
//! POST /fake/spare[?state=<state>]      → { url }: another fake machine on a free port, with tokens of its own
//! POST /fake/state[?name=<state>]       answers from that state from now on (no name: the fixtures as they
//!                                       are), and sends every open socket the state's events
//! POST /fake/stop                       stops this one, as a machine that went to sleep
//! ```
//!
//! The link names it as the Mac when its hello says `mac`, else as a server.
//! Each code works once, for 10 minutes. A redeem is recorded as the call
//! `pair:redeem`, with the phone's name and platform but not the code.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{SinkExt as _, StreamExt as _};
use nodus_domain::Event;
use nodus_transcripts::chat::{CHAT_CHUNK_BYTES, read_chunk};
use nodus_wire::{
    Answer, CallError, CallFrame, Frame, HELLO_PATH, Hello, HttpError, MAX_FRAME, MachineKind, PAIR_LINK_VERSION,
    PAIR_REDEEM_PATH, PROVE_PATH, PairLink, PairMachine, PairRedeem, PairRedeemed, Proof, SOCKET_PATH, hint, proof,
    secret_hash,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, broadcast};
use tokio::task::{AbortHandle, JoinSet};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

/// The token a fake machine takes unless it's told another.
pub const TOKEN: &str = "dev";

/// When the fixtures happen, in ms since the epoch: 9 December 2025, 09:00
/// UTC, `DAY` in tests/fixtures.rs.
pub const FIXTURES_NOW: f64 = 1_765_270_800_000.0;

/// The fields that hold a time, which live times move: a need's `since`, a
/// queued prompt's `at`, a project's or card's `createdAt` and `openedAt`, a
/// transcript's `updatedAt`.
const TIMES: [&str; 6] = ["since", "at", "createdAt", "openedAt", "updatedAt", "archivedAt"];

/// The longest request head it reads, and the longest body.
const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 64 * 1024;

/// How long a pairing code lives (MOB-012).
const CODE_LIVES: Duration = Duration::from_secs(10 * 60);

/// What a code that's unknown, used or expired gets, in a server's words
/// (MOB-022).
const CODE_GONE: &str = "That code has expired or was used. Show a new one on your Mac.";

/// The fake machine's routes for tests.
const PAIR_LINK_PATH: &str = "/fake/pair-link";
const SPARE_PATH: &str = "/fake/spare";
const STATE_PATH: &str = "/fake/state";
const STOP_PATH: &str = "/fake/stop";

/// What a fake machine answers from, and with which token.
pub struct Fixtures {
    dir: PathBuf,
    token: String,
    /// The state it answers from: one of `states/`, or the fixtures as
    /// they are.
    state: Mutex<Option<String>>,
    /// How far live times move the fixtures' times, in ms.
    shift: Option<f64>,
    record: Option<Mutex<File>>,
    record_path: Option<PathBuf>,
}

impl Fixtures {
    /// Reads `dir`'s hello and events, so a fixture that doesn't fit the
    /// wire fails here, not halfway through a test. `record`, when given,
    /// is a file the calls are appended to.
    pub fn load(dir: &Path, token: &str, record: Option<&Path>) -> io::Result<Self> {
        let file = match record {
            Some(path) => Some(Mutex::new(OpenOptions::new().create(true).append(true).open(path)?)),
            None => None,
        };
        let fixtures = Self {
            dir: dir.to_owned(),
            token: token.to_owned(),
            state: Mutex::new(None),
            shift: None,
            record: file,
            record_path: record.map(Path::to_owned),
        };
        fixtures.check()?;
        Ok(fixtures)
    }

    /// The same, answering from `state` in `states/`.
    pub fn in_state(self, state: Option<&str>) -> io::Result<Self> {
        self.set_state(state)?;
        Ok(self)
    }

    /// The same, with every time it sends moved on from [`FIXTURES_NOW`] to
    /// now.
    pub fn live_times(mut self) -> Self {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        self.shift = Some(now.as_millis() as f64 - FIXTURES_NOW);
        self
    }

    /// The same fixtures again, for a spare machine, with the same record
    /// file, in `state`. With live times, its times are now as it starts, so
    /// a test that starts one sees the fixtures' waits as they are.
    fn again(&self, state: Option<&str>) -> io::Result<Self> {
        let again = Self::load(&self.dir, &self.token, self.record_path.as_deref())?.in_state(state)?;
        Ok(if self.shift.is_some() {
            again.live_times()
        } else {
            again
        })
    }

    /// Answers from `state` from now on: one of `states/`, or with none,
    /// the fixtures as they are. One that isn't there, or whose hello or
    /// events don't read, leaves it as it was.
    fn set_state(&self, state: Option<&str>) -> io::Result<()> {
        let state = state.filter(|name| !name.is_empty());
        if let Some(name) = state
            && (name.contains(['/', '\\', '.']) || !self.dir.join("states").join(name).is_dir())
        {
            return Err(io::Error::new(io::ErrorKind::NotFound, format!("No state {name}")));
        }
        let was = std::mem::replace(&mut *self.lock_state(), state.map(str::to_owned));
        if let Err(err) = self.check() {
            *self.lock_state() = was;
            return Err(err);
        }
        Ok(())
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the state's hello and events read.
    fn check(&self) -> io::Result<()> {
        self.hello()?;
        self.events()?;
        Ok(())
    }

    /// Where a fixture is in the state it answers from: the state's own, or
    /// the one it stands in for. None when neither is there.
    fn find(&self, path: &str) -> Option<PathBuf> {
        let own = self
            .lock_state()
            .as_ref()
            .map(|state| self.dir.join("states").join(state).join(path));
        own.into_iter().chain([self.dir.join(path)]).find(|file| file.exists())
    }

    /// What `GET /api/hello` answers in this state.
    fn hello(&self) -> io::Result<Hello> {
        let file = self
            .find("hello.json")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "No hello.json"))?;
        read_json(&file)
    }

    /// The events each socket gets as it opens, in this state.
    fn events(&self) -> io::Result<Vec<Event>> {
        match self.find("events.json") {
            Some(file) => read_json(&file),
            None => Ok(Vec::new()),
        }
    }

    /// The answer to one call.
    fn answer(&self, call: &CallFrame) -> Result<Value, CallError> {
        let name = call.call.as_str();
        match name {
            "watch" => Ok(Value::Null),
            "session:chat" => Ok(self.chat(&call.args)),
            _ => {
                let answer = match name.split_once(':') {
                    Some((group, rest)) => format!("answers/{group}/{rest}"),
                    None => format!("answers/{name}"),
                };
                let project = call
                    .args
                    .get("projectId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty() && !id.contains(['/', '\\', '.']));
                let file = project
                    .and_then(|id| self.find(&format!("{answer}/{id}.json")))
                    .or_else(|| self.find(&format!("{answer}.json")))
                    .ok_or_else(|| CallError::new(name, format!("The fake machine has no answer for {name}")))?;
                let mut value: Value =
                    read_json(&file).map_err(|err| CallError::new(name, format!("{}: {err}", file.display())))?;
                self.move_times(&mut value);
                Ok(value)
            }
        }
    }

    /// An event as it goes over the socket, its times moved.
    fn event_text(&self, event: &Event) -> Message {
        let text = Frame::Event(event.clone()).to_text();
        if self.shift.is_none() {
            return Message::Text(Utf8Bytes::from(text));
        }
        let mut value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        self.move_times(&mut value);
        Message::Text(Utf8Bytes::from(value.to_string()))
    }

    /// Moves every time in `value` on to now, with live times.
    fn move_times(&self, value: &mut Value) {
        if let Some(shift) = self.shift {
            move_times(value, shift);
        }
    }

    /// `session:chat` (SRV-166) from `chats/<sessionId>.jsonl`, in a
    /// server's chunks: no file is no text yet.
    fn chat(&self, args: &Value) -> Value {
        let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or_default();
        let path = self.dir.join("chats").join(format!("{}.jsonl", text("sessionId")));
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let chunk = read_chunk(&path, text("file"), offset, CHAT_CHUNK_BYTES);
        serde_json::to_value(chunk).unwrap_or(Value::Null)
    }

    fn record(&self, call: &str, args: &Value) {
        if let Some(file) = &self.record {
            let line = json!({ "call": call, "args": args });
            let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = writeln!(file, "{line}");
        }
    }
}

/// Adds `shift` ms to every time in `value`: a number in one of [`TIMES`]
/// that's a time in ms since the epoch, not a count.
fn move_times(value: &mut Value, shift: f64) {
    match value {
        Value::Object(fields) => {
            for (key, field) in fields.iter_mut() {
                match field.as_f64() {
                    Some(time) if TIMES.contains(&key.as_str()) && time > 1e12 => {
                        *field = json!((time + shift).round());
                    }
                    _ => move_times(field, shift),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| move_times(item, shift)),
        _ => {}
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let text = fs::read_to_string(path)?;
    nodus_domain::json::from_str(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// One running fake machine: its fixtures, the tokens it takes (its own,
/// and each one a phone redeemed), the codes it made, and its spares.
struct State {
    fixtures: Fixtures,
    url: String,
    tokens: Mutex<Vec<String>>,
    codes: Mutex<Vec<(String, Instant)>>,
    minted: AtomicU64,
    spares: Mutex<Vec<FakeMachine>>,
    /// Events for every open socket, as a state comes in.
    events: broadcast::Sender<Event>,
    stopping: Notify,
}

impl State {
    /// The token whose hash's hint this is (SRV-030).
    fn token_hinted(&self, given: &str) -> Option<String> {
        let tokens = self.tokens.lock().unwrap_or_else(PoisonError::into_inner);
        tokens.iter().find(|token| hint(&secret_hash(token)) == given).cloned()
    }

    fn takes(&self, token: &str) -> bool {
        let tokens = self.tokens.lock().unwrap_or_else(PoisonError::into_inner);
        tokens.iter().any(|kept| kept == token)
    }

    /// Something no other code or token is: not secret, as nothing a fake
    /// machine keeps is.
    fn mint(&self, kind: &str) -> String {
        let n = self.minted.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        format!("fake-{kind}-{n}-{nanos:x}")
    }

    /// A pairing link with a fresh code (MOB-011), naming this machine as
    /// the Mac or as a server.
    fn pair_link(&self, query: &str) -> io::Result<String> {
        let hello = self.fixtures.hello()?;
        let code = self.mint("code");
        self.codes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((code.clone(), Instant::now()));
        let me = PairMachine {
            url: self.url.clone(),
            name: hello.name,
            code,
        };
        let as_mac = match query_value(query, "as") {
            "mac" => true,
            "server" => false,
            _ => hello.kind == MachineKind::Mac,
        };
        let link = if as_mac {
            PairLink {
                v: PAIR_LINK_VERSION,
                mac: Some(me),
                servers: Vec::new(),
            }
        } else {
            PairLink {
                v: PAIR_LINK_VERSION,
                mac: None,
                servers: vec![me],
            }
        };
        Ok(link.to_link())
    }

    /// `POST /api/pair/redeem` (MOB-022): a live code, used up, for a new
    /// token this machine takes from now on.
    fn redeem(&self, body: &[u8]) -> Result<PairRedeemed, (&'static str, String)> {
        let redeem: PairRedeem = serde_json::from_slice(body).map_err(|err| ("400 Bad Request", err.to_string()))?;
        self.fixtures.record(
            "pair:redeem",
            &json!({ "deviceName": redeem.device_name, "platform": redeem.platform }),
        );
        let mut codes = self.codes.lock().unwrap_or_else(PoisonError::into_inner);
        codes.retain(|(_, made)| made.elapsed() < CODE_LIVES);
        let at = codes
            .iter()
            .position(|(code, _)| *code == redeem.code)
            .ok_or(("401 Unauthorized", CODE_GONE.to_owned()))?;
        codes.remove(at);
        let token = self.mint("token");
        self.tokens
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(token.clone());
        Ok(PairRedeemed { token })
    }

    /// `POST /fake/state`: answers from `name` from now on, and tells every
    /// open socket, with the state's events.
    fn switch(&self, name: Option<&str>) -> io::Result<()> {
        self.fixtures.set_state(name)?;
        for event in self.fixtures.events()? {
            // No socket open is no one to tell.
            let _ = self.events.send(event);
        }
        Ok(())
    }
}

/// A fake machine, listening until it's stopped or dropped.
pub struct FakeMachine {
    address: SocketAddr,
    serving: AbortHandle,
}

impl FakeMachine {
    /// Listens on `bind` (`127.0.0.1:7420`; port 0 picks one) and answers
    /// from `fixtures`.
    pub async fn start(bind: &str, fixtures: Fixtures) -> io::Result<Self> {
        Self::listen(TcpListener::bind(bind).await?, fixtures)
    }

    /// Answers on `listener`. Not async, so a fake machine's own route can
    /// start a spare.
    fn listen(listener: TcpListener, fixtures: Fixtures) -> io::Result<Self> {
        let address = listener.local_addr()?;
        let state = Arc::new(State {
            tokens: Mutex::new(vec![fixtures.token.clone()]),
            fixtures,
            url: format!("http://{address}"),
            codes: Mutex::new(Vec::new()),
            minted: AtomicU64::new(0),
            spares: Mutex::new(Vec::new()),
            events: broadcast::channel(64).0,
            stopping: Notify::new(),
        });
        let serving = tokio::spawn(async move {
            // Dropped with the task, which ends every connection with it.
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break };
                        connections.spawn(serve(stream, Arc::clone(&state)));
                        while connections.try_join_next().is_some() {}
                    }
                    () = state.stopping.notified() => break,
                }
            }
            // A stopped machine's spares go with it.
            state.spares.lock().unwrap_or_else(PoisonError::into_inner).clear();
        })
        .abort_handle();
        Ok(Self { address, serving })
    }

    /// Its address, as a phone is given it: `http://127.0.0.1:7420`.
    pub fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Stops listening and closes every connection.
    pub fn stop(&self) {
        self.serving.abort();
    }
}

impl Drop for FakeMachine {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One connection: its proof, then its socket, as the wire's client opens
/// them on one connection (SRV-030). The socket opens only after a proof.
/// The other routes answer once and close, as the client expects.
async fn serve(mut stream: TcpStream, state: Arc<State>) {
    let mut proved = None;
    while let Some(head) = read_head(&mut stream).await {
        let method = head.split(' ').next().unwrap_or_default();
        let target = head.split(' ').nth(1).unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        match (method, path) {
            (_, HELLO_PATH) => {
                let _ = match state.fixtures.hello() {
                    Ok(hello) => {
                        let body = nodus_domain::json::to_string(&hello).unwrap_or_default();
                        respond(&mut stream, "200 OK", &body).await
                    }
                    Err(err) => failed(&mut stream, &err).await,
                };
                return;
            }
            (_, PROVE_PATH) => {
                let Some(token) = state.token_hinted(query_value(query, "hint")) else {
                    // As a server does for a token it doesn't keep.
                    let _ = respond(&mut stream, "404 Not Found", "").await;
                    return;
                };
                let body = json!(Proof {
                    proof: proof(&secret_hash(&token), query_value(query, "nonce"))
                });
                if respond(&mut stream, "200 OK", &body.to_string()).await.is_err() {
                    return;
                }
                proved = Some(token);
            }
            (_, SOCKET_PATH) => {
                let authorized = header(&head, "authorization")
                    .and_then(|value| {
                        value
                            .get(..7)
                            .filter(|b| b.eq_ignore_ascii_case("bearer "))
                            .map(|_| &value[7..])
                    })
                    .is_some_and(|token| proved.as_deref() == Some(token) && state.takes(token));
                let Some(key) = header(&head, "sec-websocket-key").filter(|_| authorized) else {
                    let _ = respond(&mut stream, "401 Unauthorized", "").await;
                    return;
                };
                let accept = derive_accept_key(key.as_bytes());
                let upgrade = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                );
                if stream.write_all(upgrade.as_bytes()).await.is_err() {
                    return;
                }
                let config = WebSocketConfig::default()
                    .max_message_size(Some(MAX_FRAME))
                    .max_frame_size(Some(MAX_FRAME));
                let socket = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
                talk(socket, &state).await;
                return;
            }
            ("POST", PAIR_REDEEM_PATH) => {
                let Some(body) = read_body(&mut stream, &head).await else {
                    return;
                };
                let _ = match state.redeem(&body) {
                    Ok(redeemed) => respond(&mut stream, "200 OK", &json!(redeemed).to_string()).await,
                    Err((status, message)) => {
                        respond(&mut stream, status, &json!(HttpError { message }).to_string()).await
                    }
                };
                return;
            }
            ("GET", PAIR_LINK_PATH) => {
                let _ = match state.pair_link(query) {
                    Ok(link) => respond_as(&mut stream, "200 OK", "text/plain; charset=utf-8", &link).await,
                    Err(err) => failed(&mut stream, &err).await,
                };
                return;
            }
            ("POST", SPARE_PATH) => {
                let spare = match (
                    state.fixtures.again(Some(query_value(query, "state"))),
                    TcpListener::bind("127.0.0.1:0").await,
                ) {
                    (Ok(fixtures), Ok(listener)) => FakeMachine::listen(listener, fixtures),
                    (Err(err), _) | (_, Err(err)) => Err(err),
                };
                let _ = match spare {
                    Ok(spare) => {
                        let body = json!({ "url": spare.url() }).to_string();
                        state.spares.lock().unwrap_or_else(PoisonError::into_inner).push(spare);
                        respond(&mut stream, "200 OK", &body).await
                    }
                    Err(err) => failed(&mut stream, &err).await,
                };
                return;
            }
            ("POST", STATE_PATH) => {
                let _ = match state.switch(Some(query_value(query, "name"))) {
                    Ok(()) => respond(&mut stream, "200 OK", "{}").await,
                    Err(err) => failed(&mut stream, &err).await,
                };
                return;
            }
            ("POST", STOP_PATH) => {
                let _ = respond(&mut stream, "200 OK", "{}").await;
                let _ = stream.shutdown().await;
                state.stopping.notify_one();
                return;
            }
            _ => {
                let _ = respond(&mut stream, "404 Not Found", "").await;
                return;
            }
        }
    }
}

/// The socket: the state's events first, then an answer to each call, and
/// the events of each state that comes in after.
async fn talk(socket: WebSocketStream<TcpStream>, state: &State) {
    let fixtures = &state.fixtures;
    let (mut sink, mut stream) = socket.split();
    let mut later = state.events.subscribe();
    for event in fixtures.events().unwrap_or_default() {
        if sink.send(fixtures.event_text(&event)).await.is_err() {
            return;
        }
    }
    loop {
        let sending = tokio::select! {
            message = stream.next() => match message {
                Some(Ok(Message::Text(frame))) => match Frame::parse(frame.as_str()) {
                    Ok(Frame::Call(call)) => {
                        fixtures.record(&call.call, &call.args);
                        text(&Frame::Answer(Answer {
                            id: call.id,
                            result: fixtures.answer(&call),
                        }))
                    }
                    _ => continue,
                },
                Some(Ok(_)) => continue,
                _ => return,
            },
            event = later.recv() => match event {
                Ok(event) => fixtures.event_text(&event),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            },
        };
        if sink.send(sending).await.is_err() {
            return;
        }
    }
}

fn text(frame: &Frame) -> Message {
    Message::Text(Utf8Bytes::from(frame.to_text()))
}

/// A query's value by its key, or empty.
fn query_value<'a>(query: &'a str, key: &str) -> &'a str {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
        .unwrap_or_default()
}

/// A request's head, read byte by byte so nothing after it is taken. None
/// once the connection has closed, or the head is too long.
async fn read_head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_HEAD || stream.read(&mut byte).await.ok()? == 0 {
            return None;
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).ok()
}

/// The body after `head`, as long as its `Content-Length` says, up to
/// [`MAX_BODY`].
async fn read_body(stream: &mut TcpStream, head: &str) -> Option<Vec<u8>> {
    let length = header(head, "content-length")?
        .parse::<usize>()
        .ok()
        .filter(|&len| len <= MAX_BODY)?;
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await.ok()?;
    Some(body)
}

/// A header's value, by its lowercase name.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// An answer that leaves the connection open for the next request.
async fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    respond_as(stream, status, "application/json", body).await
}

/// What a route that couldn't do it answers: why, as a server says it.
async fn failed(stream: &mut TcpStream, err: &io::Error) -> io::Result<()> {
    let status = if err.kind() == io::ErrorKind::NotFound {
        "404 Not Found"
    } else {
        "500 Internal Server Error"
    };
    let body = json!(HttpError {
        message: err.to_string()
    });
    respond(stream, status, &body.to_string()).await
}

async fn respond_as(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) -> io::Result<()> {
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await
}
