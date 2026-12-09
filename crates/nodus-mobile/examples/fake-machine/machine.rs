//! The fake machine itself (27 MOB-197), which `main.rs` runs and
//! `tests/machine.rs` starts and stops: a board machine's hello, its proof
//! (SRV-030) and its WebSocket, answering from a fixtures folder.
//!
//! ```text
//! <fixtures>/hello.json                  what GET /api/hello answers (nodus_wire::Hello)
//! <fixtures>/events.json                 events sent as each socket opens (nodus_domain::Event[]), if any
//! <fixtures>/answers/<group>/<name>.json a call's answer: `projects:list` → answers/projects/list.json
//! <fixtures>/chats/<sessionId>.jsonl     a session's transcript, which `session:chat` reads in chunks
//! ```
//!
//! Answers are read on each call, so a test can change one as it runs. `watch`
//! answers null, and a call with no answer fails in the fake machine's words.
//! Every call is appended to the record file, when there is one, as a JSON
//! line `{ "call", "args" }`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use futures_util::{SinkExt as _, StreamExt as _};
use nodus_domain::Event;
use nodus_transcripts::chat::{CHAT_CHUNK_BYTES, read_chunk};
use nodus_wire::{
    Answer, CallError, CallFrame, Frame, HELLO_PATH, Hello, MAX_FRAME, PROVE_PATH, Proof, SOCKET_PATH, hint, proof,
    secret_hash,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::{AbortHandle, JoinSet};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};

/// The token a fake machine takes unless it's told another.
pub const TOKEN: &str = "dev";

/// The longest request head it reads.
const MAX_HEAD: usize = 16 * 1024;

/// What a fake machine answers from, and with which token.
pub struct Fixtures {
    dir: PathBuf,
    token: String,
    hello: Hello,
    events: Vec<Event>,
    record: Option<Mutex<File>>,
}

impl Fixtures {
    /// Reads `dir`'s hello and events, so a fixture that doesn't fit the
    /// wire fails here, not halfway through a test. `record`, when given,
    /// is a file the calls are appended to.
    pub fn load(dir: &Path, token: &str, record: Option<&Path>) -> io::Result<Self> {
        let hello = read_json(&dir.join("hello.json"))?;
        let events_path = dir.join("events.json");
        let events = if events_path.exists() {
            read_json(&events_path)?
        } else {
            Vec::new()
        };
        let record = match record {
            Some(path) => Some(Mutex::new(OpenOptions::new().create(true).append(true).open(path)?)),
            None => None,
        };
        Ok(Self {
            dir: dir.to_owned(),
            token: token.to_owned(),
            hello,
            events,
            record,
        })
    }

    /// The answer to one call.
    fn answer(&self, call: &CallFrame) -> Result<Value, CallError> {
        let name = call.call.as_str();
        match name {
            "watch" => Ok(Value::Null),
            "session:chat" => Ok(self.chat(&call.args)),
            _ => {
                let file = match name.split_once(':') {
                    Some((group, rest)) => self.dir.join("answers").join(group).join(format!("{rest}.json")),
                    None => self.dir.join("answers").join(format!("{name}.json")),
                };
                if !file.exists() {
                    return Err(CallError::new(
                        name,
                        format!("The fake machine has no answer for {name}"),
                    ));
                }
                read_json(&file).map_err(|err| CallError::new(name, format!("{}: {err}", file.display())))
            }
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

    fn record(&self, call: &CallFrame) {
        if let Some(file) = &self.record {
            let line = json!({ "call": call.call, "args": call.args });
            let mut file = file.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = writeln!(file, "{line}");
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let text = fs::read_to_string(path)?;
    nodus_domain::json::from_str(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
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
        let listener = TcpListener::bind(bind).await?;
        let address = listener.local_addr()?;
        let fixtures = Arc::new(fixtures);
        let serving = tokio::spawn(async move {
            // Dropped with the task, which ends every connection with it.
            let mut connections = JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(serve(stream, Arc::clone(&fixtures)));
                while connections.try_join_next().is_some() {}
            }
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
async fn serve(mut stream: TcpStream, fixtures: Arc<Fixtures>) {
    let hash = secret_hash(&fixtures.token);
    let mut proved = false;
    while let Some(head) = read_head(&mut stream).await {
        let target = head.split(' ').nth(1).unwrap_or_default();
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        if path == HELLO_PATH {
            let body = nodus_domain::json::to_string(&fixtures.hello).unwrap_or_default();
            let _ = respond(&mut stream, "200 OK", &body).await;
            return;
        }
        if path == PROVE_PATH {
            let given = |key: &str| {
                query
                    .split('&')
                    .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
                    .unwrap_or_default()
                    .to_owned()
            };
            if given("hint") != hint(&hash) {
                // As a server does for a token it doesn't keep.
                let _ = respond(&mut stream, "404 Not Found", "").await;
                return;
            }
            let body = json!(Proof {
                proof: proof(&hash, &given("nonce"))
            });
            if respond(&mut stream, "200 OK", &body.to_string()).await.is_err() {
                return;
            }
            proved = true;
            continue;
        }
        if path == SOCKET_PATH {
            let bearer = format!("bearer {}", fixtures.token);
            let authorized = header(&head, "authorization").is_some_and(|value| value.eq_ignore_ascii_case(&bearer));
            let Some(key) = header(&head, "sec-websocket-key").filter(|_| proved && authorized) else {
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
            talk(socket, &fixtures).await;
            return;
        }
        let _ = respond(&mut stream, "404 Not Found", "").await;
        return;
    }
}

/// The socket: the fixtures' events first, then an answer to each call.
async fn talk(socket: WebSocketStream<TcpStream>, fixtures: &Fixtures) {
    let (mut sink, mut stream) = socket.split();
    for event in &fixtures.events {
        if sink.send(text(&Frame::Event(event.clone()))).await.is_err() {
            return;
        }
    }
    while let Some(Ok(message)) = stream.next().await {
        let Message::Text(frame) = message else {
            continue;
        };
        if let Ok(Frame::Call(call)) = Frame::parse(frame.as_str()) {
            fixtures.record(&call);
            let answer = Frame::Answer(Answer {
                id: call.id,
                result: fixtures.answer(&call),
            });
            if sink.send(text(&answer)).await.is_err() {
                return;
            }
        }
    }
}

fn text(frame: &Frame) -> Message {
    Message::Text(Utf8Bytes::from(frame.to_text()))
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

/// A header's value, by its lowercase name.
fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

/// An answer that leaves the connection open for the next request.
async fn respond(stream: &mut TcpStream, status: &str, body: &str) -> io::Result<()> {
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(answer.as_bytes()).await
}
