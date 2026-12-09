//! A client over the frames: connects to a server's WebSocket with a token,
//! makes calls, and hands out the events the server sends it. The server's
//! command line and its tests use it; the app's client builds timeouts and
//! reconnecting on top (SRV-028). [`CallClient`] is the same for a board's
//! call socket (SRV-187).

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll};
use std::time::Instant;

use futures_util::{SinkExt, StreamExt};
use nodus_domain::Event;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot, watch};
use tokio_tungstenite::tungstenite::http::Uri;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, ClientRequestBuilder, Message};

use crate::call_socket::{MAX_CALL_FRAME, UdpOffer};
use crate::{
    CALL_PATH, CallControl, CallError, CallFrame, CallReply, Frame, GITHUB_NONCE_PATH, HELLO_PATH, Hello, HttpError,
    MAX_FRAME, Nonce, NonceRequest, Notice, PAIR_CODE_PATH, PAIR_REDEEM_PATH, PORT, PROVE_PATH, PairCode, PairRedeem,
    PairRedeemed, Platform, Proof, Request, SETUP_CLAIM_PATH, SIGN_IN_PATH, SIGN_IN_POLL_PATH, SOCKET_PATH, SetupClaim,
    SetupClaimed, SignInPoll, SignInPollRequest, SignInStart, SignInStarted,
};

/// What a call waiting when the connection goes fails with.
pub const DISCONNECTED: &str = "The connection to the server closed";

/// Why connecting failed.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("Not a server address: {0}")]
    Address(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The server answered with this HTTP status: 401 for a wrong token,
    /// 403 for a name it doesn't go by.
    #[error("The server refused the connection ({0})")]
    Refused(u16),
    #[error("{0}")]
    Protocol(String),
    /// A route answered this HTTP status, saying why.
    #[error("{message}")]
    Answered { status: u16, message: String },
    /// What answered couldn't prove it's the server the secret is for, so
    /// the secret wasn't sent (SRV-030).
    #[error("{NOT_THE_SERVER}")]
    NotTheServer,
}

/// What a connection says when the server couldn't prove it's the one a
/// secret is for (SRV-030).
pub const NOT_THE_SERVER: &str = "What answered at this address couldn’t prove it’s this server, so nothing secret was sent to it. Check that Tailscale is on, and the address.";

/// How the connection ended: the close frame's code and reason, when the
/// server sent one (1009 for a frame over the cap, 1013 for a client that
/// fell behind).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Closed {
    pub code: Option<u16>,
    pub reason: String,
}

/// The server's events, in the order it sent them, and its notices.
pub struct Events {
    events: mpsc::UnboundedReceiver<Event>,
    notices: mpsc::UnboundedReceiver<Notice>,
}

/// One of the things [`Events`] hands out.
#[derive(Debug, Clone, PartialEq)]
pub enum Received {
    Event(Event),
    Notice(Notice),
}

impl Events {
    /// The next event; none once the connection has closed and every event
    /// before that has been taken.
    pub async fn next(&mut self) -> Option<Event> {
        self.events.recv().await
    }

    /// The next event that has arrived, without waiting. Once a call has
    /// been answered, every event the server sent before the answer is here.
    pub fn try_next(&mut self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    /// The server's next notice for every member (SRV-042); none once the
    /// connection has closed.
    pub async fn next_notice(&mut self) -> Option<Notice> {
        self.notices.recv().await
    }

    /// The next notice that has arrived, without waiting.
    pub fn try_next_notice(&mut self) -> Option<Notice> {
        self.notices.try_recv().ok()
    }

    /// The next event or notice, whichever comes first; none once the
    /// connection has closed and every one has been taken. Events keep
    /// their order, and so do notices.
    pub async fn next_received(&mut self) -> Option<Received> {
        tokio::select! {
            Some(event) = self.events.recv() => Some(Received::Event(event)),
            Some(notice) = self.notices.recv() => Some(Received::Notice(notice)),
            else => None,
        }
    }
}

/// A call's answer to come, from [`Client::begin`]: await it. Fails with
/// [`DISCONNECTED`] when the connection goes first.
pub struct Pending {
    call: String,
    /// None when the call never left.
    answer: Option<oneshot::Receiver<Result<Value, CallError>>>,
}

impl Pending {
    fn failed(call: &str) -> Self {
        Self {
            call: call.to_owned(),
            answer: None,
        }
    }
}

impl Future for Pending {
    type Output = Result<Value, CallError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let Some(answer) = this.answer.as_mut() else {
            return Poll::Ready(Err(CallError::new(this.call.as_str(), DISCONNECTED)));
        };
        Pin::new(answer)
            .poll(cx)
            .map(|answer| answer.unwrap_or_else(|_| Err(CallError::new(this.call.as_str(), DISCONNECTED))))
    }
}

/// One connection to a server. Calls can be made from many tasks at once.
pub struct Client {
    outbox: mpsc::UnboundedSender<Message>,
    waiting: Arc<Mutex<Waiting>>,
    next_id: AtomicU64,
    closed: watch::Receiver<Option<Closed>>,
}

/// Calls sent and not yet answered, by id, with their names.
struct Waiting {
    calls: HashMap<u64, (String, oneshot::Sender<Result<Value, CallError>>)>,
    open: bool,
}

/// `GET /api/hello` (SRV-022): the server's name, version and protocol.
pub async fn hello(address: &str) -> Result<Hello, ConnectError> {
    let answer = http(address, "GET", HELLO_PATH, None, None).await?;
    if answer.status != 200 {
        return Err(ConnectError::Refused(answer.status));
    }
    nodus_domain::json::from_str(&answer.text()).map_err(|err| ConnectError::Protocol(err.to_string()))
}

/// `POST /api/setup/claim` (SRV-060): the setup code for a setup token.
/// The one secret sent without a proof (SRV-030): a server that proved it
/// keeps the code would answer guesses at it past its 10 tries an hour.
pub async fn claim_setup(address: &str, code: &str) -> Result<SetupClaimed, ConnectError> {
    let claim = SetupClaim { code: code.to_owned() };
    post(address, SETUP_CLAIM_PATH, None, &claim).await
}

/// `POST /api/github/setup/nonce` (SRV-062), with a setup or device token.
pub async fn github_nonce(address: &str, token: &str, request: &NonceRequest) -> Result<Nonce, ConnectError> {
    post(address, GITHUB_NONCE_PATH, Some(token), request).await
}

/// `POST /api/auth/device` (SRV-041). While the server has no members,
/// `setup_token` is what lets this sign-in make the first one.
pub async fn start_sign_in(
    address: &str,
    setup_token: Option<&str>,
    device_name: &str,
) -> Result<SignInStarted, ConnectError> {
    let start = SignInStart {
        device_name: device_name.to_owned(),
    };
    post(address, SIGN_IN_PATH, setup_token, &start).await
}

/// `POST /api/auth/device/poll` (SRV-041): asks once.
pub async fn poll_sign_in(address: &str, handle: &str) -> Result<SignInPoll, ConnectError> {
    let poll = SignInPollRequest {
        handle: handle.to_owned(),
    };
    let body = nodus_domain::json::to_string(&poll).map_err(|err| ConnectError::Protocol(err.to_string()))?;
    let answer = http(address, "POST", SIGN_IN_POLL_PATH, None, Some((JSON, body.as_bytes()))).await?;
    let body = answer.text();
    // Refused, denied and expired come with their own statuses, and say so.
    nodus_domain::json::from_str(&body).map_err(|_| answered(answer.status, &body))
}

/// `POST /api/pair/code` (27 MOB-021): a code that pairs a phone, bound
/// to the member whose device `token` is. A setup token or the dev token
/// gets 403.
pub async fn pair_code(address: &str, token: &str) -> Result<PairCode, ConnectError> {
    post(address, PAIR_CODE_PATH, Some(token), &serde_json::json!({})).await
}

/// `POST /api/pair/redeem` (27 MOB-022): a pairing code for a device token
/// of this phone's own. Like the setup code, the code goes without a proof
/// (MOB-016): a machine that proved it keeps the code would answer guesses
/// at it past its 10 tries an hour. 401 for a code that's unknown, used or
/// expired, 429 past the tries.
pub async fn redeem(
    address: &str,
    code: &str,
    device_name: &str,
    platform: Platform,
) -> Result<PairRedeemed, ConnectError> {
    let redeem = PairRedeem {
        code: code.to_owned(),
        device_name: device_name.to_owned(),
        platform,
    };
    post(address, PAIR_REDEEM_PATH, None, &redeem).await
}

/// `POST path` with a JSON body, read back as `T` when the status is 200.
async fn post<T: DeserializeOwned>(
    address: &str,
    path: &str,
    token: Option<&str>,
    body: &impl serde::Serialize,
) -> Result<T, ConnectError> {
    let body = nodus_domain::json::to_string(body).map_err(|err| ConnectError::Protocol(err.to_string()))?;
    let answer = http(address, "POST", path, token, Some((JSON, body.as_bytes()))).await?;
    let body = answer.text();
    if answer.status != 200 {
        return Err(answered(answer.status, &body));
    }
    nodus_domain::json::from_str(&body).map_err(|err| ConnectError::Protocol(err.to_string()))
}

/// A route's failure, in its own words when it gave some.
fn answered(status: u16, body: &str) -> ConnectError {
    let message = nodus_domain::json::from_str::<HttpError>(body)
        .map_or_else(|_| format!("The server answered {status}"), |err| err.message);
    ConnectError::Answered { status, message }
}

/// What a route answered: its status, headers and body. The files routes'
/// answers are handed out as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBody {
    pub status: u16,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl FileBody {
    /// A header's value, by its name in any case.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The body as text, for the routes that answer JSON.
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// `PUT /api/uploads` (SRV-163): keeps `bytes` on the server under a name
/// it picks; `name` goes along as a label. Fails with the HTTP status the
/// server answered (413 over [`crate::MAX_UPLOAD`], 401 for the token).
pub async fn upload(address: &str, token: &str, name: &str, bytes: &[u8]) -> Result<crate::Upload, ConnectError> {
    let target = format!("{}?name={}", crate::UPLOADS_PATH, crate::files::encode_name(name));
    let answer = http(address, "PUT", &target, Some(token), Some((OCTET_STREAM, bytes))).await?;
    if answer.status != 200 {
        return Err(ConnectError::Refused(answer.status));
    }
    serde_json::from_slice(&answer.body).map_err(|err| ConnectError::Protocol(err.to_string()))
}

/// `PUT /api/attachments` (SRV-251): a message's picture or file kept on
/// the server under its name, made safe, in a folder of its own. Fails with
/// the server's words for why (413 over [`crate::MAX_UPLOAD`]), or the
/// status alone.
pub async fn attach(address: &str, token: &str, name: &str, bytes: &[u8]) -> Result<crate::Upload, ConnectError> {
    let target = format!("{}?name={}", crate::ATTACHMENTS_PATH, crate::files::encode_name(name));
    let answer = http(address, "PUT", &target, Some(token), Some((OCTET_STREAM, bytes))).await?;
    let body = answer.text();
    if answer.status != 200 {
        return Err(answered(answer.status, &body));
    }
    nodus_domain::json::from_str(&body).map_err(|err| ConnectError::Protocol(err.to_string()))
}

/// `GET /api/files/<id>` (SRV-163): an upload, a board picture or a view's
/// page, whatever the status.
pub async fn download(address: &str, token: &str, id: &str) -> Result<FileBody, ConnectError> {
    http(address, "GET", &format!("{}{id}", crate::FILES_PATH), Some(token), None).await
}

/// What a JSON body is sent as, and an upload's bytes.
const JSON: &str = "application/json";
const OCTET_STREAM: &str = "application/octet-stream";

/// One HTTP/1.1 request on its own connection, closed after it: with the
/// token as `Authorization: Bearer` when there is one, sent only once the
/// server has proved it's the token's (SRV-030), and a body of the type
/// it's paired with.
async fn http(
    address: &str,
    method: &str,
    target: &str,
    token: Option<&str>,
    body: Option<(&str, &[u8])>,
) -> Result<FileBody, ConnectError> {
    let authority = authority(address)?;
    let mut stream = TcpStream::connect(&authority).await?;
    if let Some(token) = token {
        prove(&mut stream, &authority, token).await?;
    }
    let mut head = format!("{method} {target} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n");
    if let Some(token) = token {
        head.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    if let Some((content_type, bytes)) = body {
        head.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
            bytes.len()
        ));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if let Some((_, bytes)) = body {
        stream.write_all(bytes).await?;
    }
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).await?;
    let not_http = || ConnectError::Protocol("The server's answer wasn't HTTP".into());
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(not_http)?;
    let head = String::from_utf8_lossy(&answer[..split]).into_owned();
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.get(9..12))
        .and_then(|code| code.parse().ok())
        .ok_or_else(not_http)?;
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    Ok(FileBody {
        status,
        headers,
        body: answer[split + 4..].to_vec(),
    })
}

/// The most a proof's answer may be: a short JSON object.
const PROOF_MAX: usize = 16 * 1024;

/// SRV-030: asks the server at the other end of `stream` to prove it keeps
/// `secret`'s hash, before the secret goes on the same connection. The
/// answer is read to its exact length, so the connection carries on with
/// the next request. One that doesn't know the secret (a revoked device's
/// token, a setup token past its hour) is refused as the request itself
/// would have been: 401.
async fn prove(stream: &mut TcpStream, authority: &str, secret: &str) -> Result<(), ConnectError> {
    let hash = crate::secret_hash(secret);
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|err| ConnectError::Protocol(err.to_string()))?;
    let nonce: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let head = format!(
        "GET {PROVE_PATH}?nonce={nonce}&hint={} HTTP/1.1\r\nHost: {authority}\r\n\r\n",
        crate::hint(&hash)
    );
    stream.write_all(head.as_bytes()).await?;
    let mut answer = Vec::new();
    let mut chunk = [0u8; 1024];
    let (split, length) = loop {
        if let Some(split) = answer.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&answer[..split]).to_ascii_lowercase();
            match head.get(9..12).and_then(|code| code.parse::<u16>().ok()) {
                Some(200) => {}
                Some(404) => return Err(ConnectError::Refused(401)),
                Some(403) => return Err(ConnectError::Refused(403)),
                _ => return Err(ConnectError::NotTheServer),
            }
            let length = head
                .split("\r\n")
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|len| len.trim().parse::<usize>().ok())
                .filter(|&len| len <= PROOF_MAX)
                .ok_or(ConnectError::NotTheServer)?;
            break (split + 4, length);
        }
        if answer.len() > PROOF_MAX {
            return Err(ConnectError::NotTheServer);
        }
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Err(ConnectError::NotTheServer);
        }
        answer.extend_from_slice(&chunk[..read]);
    };
    while answer.len() < split + length {
        let read = stream
            .read(&mut chunk[..(split + length - answer.len()).min(1024)])
            .await?;
        if read == 0 {
            return Err(ConnectError::NotTheServer);
        }
        answer.extend_from_slice(&chunk[..read]);
    }
    let proof: Proof =
        serde_json::from_slice(&answer[split..split + length]).map_err(|_| ConnectError::NotTheServer)?;
    if answer.len() != split + length || !crate::proves(&hash, &nonce, &proof.proof) {
        return Err(ConnectError::NotTheServer);
    }
    Ok(())
}

impl Client {
    /// Opens the WebSocket at `address` (`http://host:port`, or `host:port`;
    /// port 7420 when it has none), with `token` as `Authorization: Bearer`,
    /// the only place a token goes (SRV-022), once the server has proved
    /// it's the token's (SRV-030).
    pub async fn connect(address: &str, token: &str) -> Result<(Self, Events), ConnectError> {
        let socket = open(address, token, SOCKET_PATH, MAX_FRAME, false).await?;
        let (mut sink, stream) = socket.split();

        let (outbox, mut sending) = mpsc::unbounded_channel::<Message>();
        tokio::spawn(async move {
            while let Some(message) = sending.recv().await {
                let closing = matches!(message, Message::Close(_));
                if sink.send(message).await.is_err() || closing {
                    break;
                }
            }
        });
        let waiting = Arc::new(Mutex::new(Waiting {
            calls: HashMap::new(),
            open: true,
        }));
        let (events, received) = mpsc::unbounded_channel();
        let (notices, noticed) = mpsc::unbounded_channel();
        let (ended, closed) = watch::channel(None);
        tokio::spawn(read(stream, Arc::clone(&waiting), (events, notices), ended));
        let client = Self {
            outbox,
            waiting,
            next_id: AtomicU64::new(1),
            closed,
        };
        Ok((
            client,
            Events {
                events: received,
                notices: noticed,
            },
        ))
    }

    /// Makes a call and waits for its answer.
    pub async fn call(&self, request: &Request) -> Result<Value, CallError> {
        self.call_named(request.name(), request.args()).await
    }

    /// Makes a call and reads its answer as `T`.
    pub async fn call_as<T: DeserializeOwned>(&self, request: &Request) -> Result<T, CallError> {
        let answer = self.call(request).await?;
        serde_json::from_value(answer)
            .map_err(|err| CallError::new(request.name(), format!("The server's answer didn't fit: {err}")))
    }

    /// Makes a call by any name, with any arguments, as a client that
    /// doesn't know the server's calls would.
    pub async fn call_named(&self, call: &str, args: Value) -> Result<Value, CallError> {
        self.begin_named(call, args).await
    }

    /// Sends a call now, after every call sent before it and before any
    /// sent after, and gives its answer to come. Keys typed into a session
    /// go this way, so they reach it in order without waiting on each
    /// other. Dropping the answer leaves the call made.
    pub fn begin(&self, request: &Request) -> Pending {
        self.begin_named(request.name(), request.args())
    }

    /// [`Client::begin`] by any name, with any arguments.
    pub fn begin_named(&self, call: &str, args: Value) -> Pending {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (answered, answer) = oneshot::channel();
        {
            let mut waiting = lock(&self.waiting);
            if !waiting.open {
                return Pending::failed(call);
            }
            waiting.calls.insert(id, (call.to_owned(), answered));
        }
        let frame = Frame::Call(CallFrame {
            id,
            call: call.to_owned(),
            args,
        });
        if !self.send_text(frame.to_text()) {
            lock(&self.waiting).calls.remove(&id);
            return Pending::failed(call);
        }
        Pending {
            call: call.to_owned(),
            answer: Some(answer),
        }
    }

    /// Sends a text frame as it is; false once the connection has gone.
    pub fn send_text(&self, text: String) -> bool {
        self.outbox.send(Message::text(text)).is_ok()
    }

    /// Closes the connection. Calls still waiting fail with [`DISCONNECTED`].
    pub fn close(&self) {
        let _ = self.outbox.send(Message::Close(None));
    }

    /// Waits until the connection has closed, from either side.
    pub async fn closed(&self) -> Closed {
        let mut closed = self.closed.clone();
        match closed.wait_for(Option::is_some).await {
            Ok(ended) => ended.clone().unwrap_or_default(),
            Err(_) => Closed::default(),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.close();
    }
}

/// Opens a WebSocket at `path` on `address`, with `token` as `Authorization:
/// Bearer` once the server has proved it's the token's (SRV-030), taking
/// frames of up to `max_frame` bytes. `no_delay` sends each frame at once.
/// Each step is logged with how long it took (SRV-248): connecting,
/// signing in (the proof) and the socket's upgrade.
async fn open(
    address: &str,
    token: &str,
    path: &str,
    max_frame: usize,
    no_delay: bool,
) -> Result<tokio_tungstenite::WebSocketStream<TcpStream>, ConnectError> {
    let authority = authority(address)?;
    let uri: Uri = format!("ws://{authority}{path}")
        .parse()
        .map_err(|_| ConnectError::Address(address.to_owned()))?;
    let request = ClientRequestBuilder::new(uri).with_header("Authorization", format!("Bearer {token}"));
    let step = Step::new(&authority, path);
    let mut stream = step.done("connected", "couldn't connect", TcpStream::connect(&authority).await)?;
    let step = step.next();
    step.done(
        "signed in",
        "sign-in failed",
        prove(&mut stream, &authority, token).await,
    )?;
    if no_delay {
        stream.set_nodelay(true)?;
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(max_frame))
        .max_frame_size(Some(max_frame));
    let step = step.next();
    let upgraded = tokio_tungstenite::client_async_with_config(request, stream, Some(config))
        .await
        .map_err(|err| match err {
            tungstenite::Error::Http(response) => ConnectError::Refused(response.status().as_u16()),
            tungstenite::Error::Io(err) => ConnectError::Io(err),
            err => ConnectError::Protocol(err.to_string()),
        });
    let (socket, _) = step.done("socket open", "socket refused", upgraded)?;
    Ok(socket)
}

/// One step of opening a socket, timed from its start, for its log line.
struct Step<'a> {
    authority: &'a str,
    path: &'a str,
    started: Instant,
}

impl<'a> Step<'a> {
    fn new(authority: &'a str, path: &'a str) -> Self {
        Self {
            authority,
            path,
            started: Instant::now(),
        }
    }

    /// The step after this one, timed from now.
    fn next(self) -> Self {
        Self::new(self.authority, self.path)
    }

    /// Logs how the step went, `done` or `failed` with why, and passes
    /// `result` on.
    fn done<T, E: Into<ConnectError>>(
        &self,
        done: &str,
        failed: &str,
        result: Result<T, E>,
    ) -> Result<T, ConnectError> {
        let (authority, path) = (self.authority, self.path);
        let ms = self.started.elapsed().as_millis();
        let result = result.map_err(Into::into);
        match &result {
            Ok(_) => tracing::info!("[wire] {authority}{path}: {done} ({ms} ms)"),
            Err(err) => tracing::warn!("[wire] {authority}{path}: {failed} ({ms} ms): {err}"),
        }
        result
    }
}

/// What a server's call socket brings (SRV-187).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallReceived {
    /// An audio frame from someone else in the call, with their slot written
    /// in; [`crate::call_socket::AudioHeader::read`] reads it.
    Audio(Vec<u8>),
    Reply(CallReply),
}

/// What the call socket brings, in the order it came.
pub struct CallEvents {
    received: mpsc::UnboundedReceiver<CallReceived>,
}

impl CallEvents {
    /// The next frame; none once the socket has closed and every frame
    /// before that has been taken.
    pub async fn next(&mut self) -> Option<CallReceived> {
        self.received.recv().await
    }

    /// The next frame that has arrived, without waiting.
    pub fn try_next(&mut self) -> Option<CallReceived> {
        self.received.try_recv().ok()
    }
}

/// One connection to a server's call socket ([`CALL_PATH`], SRV-187): into
/// a board's call and out, and audio frames out. Sends from any task.
pub struct CallClient {
    outbox: mpsc::UnboundedSender<Message>,
    closed: watch::Receiver<Option<Closed>>,
    /// The server's address, as the socket reached it.
    server: SocketAddr,
}

impl CallClient {
    /// Opens the call socket at `address` with a device's `token`, as
    /// [`Client::connect`] opens the main one. It's in no call until
    /// [`CallClient::join`].
    pub async fn connect(address: &str, token: &str) -> Result<(Self, CallEvents), ConnectError> {
        let socket = open(address, token, CALL_PATH, MAX_CALL_FRAME, true).await?;
        let server = socket.get_ref().peer_addr()?;
        let (mut sink, mut stream) = socket.split();
        let (outbox, mut sending) = mpsc::unbounded_channel::<Message>();
        tokio::spawn(async move {
            while let Some(message) = sending.recv().await {
                let closing = matches!(message, Message::Close(_));
                if sink.send(message).await.is_err() || closing {
                    break;
                }
            }
        });
        let (received, receiving) = mpsc::unbounded_channel();
        let (ended, closed) = watch::channel(None);
        tokio::spawn(async move {
            let mut closed = Closed::default();
            while let Some(message) = stream.next().await {
                let frame = match message {
                    Ok(Message::Binary(audio)) => CallReceived::Audio(audio.to_vec()),
                    Ok(Message::Text(text)) => match CallReply::read(text.as_str()) {
                        Some(reply) => CallReceived::Reply(reply),
                        // A newer server's.
                        None => continue,
                    },
                    Ok(Message::Close(frame)) => {
                        if let Some(frame) = frame {
                            closed = Closed {
                                code: Some(frame.code.into()),
                                reason: frame.reason.to_string(),
                            };
                        }
                        break;
                    }
                    Ok(_) => continue,
                    Err(err) => {
                        closed.reason = err.to_string();
                        break;
                    }
                };
                let _ = received.send(frame);
            }
            ended.send_replace(Some(closed));
        });
        Ok((Self { outbox, closed, server }, CallEvents { received: receiving }))
    }

    /// Where `joined`'s UDP offer is (SRV-194): the address this socket
    /// reached the server at, on the offer's port.
    pub fn udp_address(&self, offer: &UdpOffer) -> SocketAddr {
        SocketAddr::new(self.server.ip(), offer.port)
    }

    /// Into `project`'s call, out of any other; the server answers
    /// [`CallReply::Joined`] or [`CallReply::Refused`]. False once the
    /// socket has gone.
    pub fn join(&self, project: &str) -> bool {
        self.control(&CallControl::Join {
            project: project.to_owned(),
        })
    }

    /// Out of the call; the server answers [`CallReply::Left`].
    pub fn leave(&self) -> bool {
        self.control(&CallControl::Leave {})
    }

    /// Whether a voice prompt is recording, for the call's roster; the
    /// server doesn't answer.
    pub fn prompting(&self, on: bool) -> bool {
        self.control(&CallControl::Prompting { on })
    }

    fn control(&self, control: &CallControl) -> bool {
        self.outbox.send(Message::text(control.to_text())).is_ok()
    }

    /// Sends an audio frame ([`crate::call_socket::AudioHeader::frame`]) to
    /// everyone else in the call. False once the socket has gone.
    pub fn send_audio(&self, frame: Vec<u8>) -> bool {
        self.outbox.send(Message::binary(frame)).is_ok()
    }

    /// Closes the socket, which takes it out of its call.
    pub fn close(&self) {
        let _ = self.outbox.send(Message::Close(None));
    }

    /// Waits until the socket has closed, from either side.
    pub async fn closed(&self) -> Closed {
        let mut closed = self.closed.clone();
        match closed.wait_for(Option::is_some).await {
            Ok(ended) => ended.clone().unwrap_or_default(),
            Err(_) => Closed::default(),
        }
    }
}

impl Drop for CallClient {
    fn drop(&mut self) {
        self.close();
    }
}

/// Reads frames until the connection closes: answers to the calls waiting
/// for them, events to [`Events`]. Then every call still waiting fails.
async fn read(
    mut stream: futures_util::stream::SplitStream<tokio_tungstenite::WebSocketStream<TcpStream>>,
    waiting: Arc<Mutex<Waiting>>,
    (events, notices): (mpsc::UnboundedSender<Event>, mpsc::UnboundedSender<Notice>),
    ended: watch::Sender<Option<Closed>>,
) {
    let mut closed = Closed::default();
    while let Some(message) = stream.next().await {
        match message {
            Ok(Message::Text(text)) => match Frame::parse(text.as_str()) {
                Ok(Frame::Answer(answer)) => {
                    let waiter = lock(&waiting).calls.remove(&answer.id);
                    if let Some((_, answered)) = waiter {
                        let _ = answered.send(answer.result);
                    }
                }
                Ok(Frame::Event(event)) => {
                    let _ = events.send(event);
                }
                Ok(Frame::Notice(notice)) => {
                    let _ = notices.send(notice);
                }
                // A newer server's events, and frames only a server reads.
                _ => {}
            },
            Ok(Message::Close(frame)) => {
                if let Some(frame) = frame {
                    closed = Closed {
                        code: Some(frame.code.into()),
                        reason: frame.reason.to_string(),
                    };
                }
                break;
            }
            Ok(_) => {}
            Err(err) => {
                closed.reason = err.to_string();
                break;
            }
        }
    }
    let calls = {
        let mut waiting = lock(&waiting);
        waiting.open = false;
        std::mem::take(&mut waiting.calls)
    };
    for (_, (call, answered)) in calls {
        let _ = answered.send(Err(CallError::new(call, DISCONNECTED)));
    }
    ended.send_replace(Some(closed));
}

/// `host:port` from `http://host:port/`, `host:port` or `host`.
fn authority(address: &str) -> Result<String, ConnectError> {
    let rest = address.strip_prefix("http://").unwrap_or(address);
    let rest = rest.trim_end_matches('/');
    if rest.is_empty() || rest.contains("://") || rest.contains('/') {
        return Err(ConnectError::Address(address.to_owned()));
    }
    // A port, unless the colon belongs to an IPv6 address in brackets.
    let has_port = rest.rsplit_once(':').is_some_and(|(_, port)| !port.contains(']'));
    Ok(if has_port {
        rest.to_owned()
    } else {
        format!("{rest}:{PORT}")
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_host_and_port_in_an_address() {
        assert_eq!(authority("http://nodus:7420").unwrap(), "nodus:7420");
        assert_eq!(authority("http://100.64.1.2:8000/").unwrap(), "100.64.1.2:8000");
        assert_eq!(authority("127.0.0.1:1234").unwrap(), "127.0.0.1:1234");
        assert_eq!(authority("nodus").unwrap(), "nodus:7420");
        assert_eq!(authority("[::1]").unwrap(), "[::1]:7420");
        assert_eq!(authority("[::1]:80").unwrap(), "[::1]:80");
        // No TLS in v1 (SRV-021), and only the server's root.
        for wrong in ["", "https://nodus", "http://nodus/api"] {
            assert!(authority(wrong).is_err(), "{wrong:?}");
        }
    }
}
