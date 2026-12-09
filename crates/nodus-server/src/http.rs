//! A board machine's HTTP side (SRV-021, SRV-022): `/api/hello`, the proof
//! (SRV-030), `/api/ws` upgraded to the WebSocket for a request with a
//! token, `/api/call` to a board's call socket (SRV-188), the files' routes,
//! which `files` answers (SRV-163), and the gate's own routes. A server's
//! own, on port 7420: the setup code's claim, signing in, the GitHub App's
//! manifest flow, and the codes that pair phones (27 MOB-021, MOB-022).

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONNECTION, HOST, HeaderMap, HeaderValue, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use nodus_wire::{
    CALL_PATH, GITHUB_CALLBACK_PATH, GITHUB_NONCE_PATH, GITHUB_START_PATH, HELLO_PATH, HttpError, MAX_FRAME,
    NonceRequest, PAIR_CODE_PATH, PAIR_REDEEM_PATH, PROVE_PATH, PairRedeem, Proof, SETUP_CLAIM_PATH, SIGN_IN_PATH,
    SIGN_IN_POLL_PATH, SOCKET_PATH, SetupClaim, SetupClaimed, SignInPoll, SignInPollRequest, SignInStart,
};
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::auth::SetupUse;
use crate::listener::{Admit, BoardMachine, Door, Gate, Reply};
use crate::manifest;
use crate::net::bearer;
use crate::serve::{Machine, Server};
use crate::setup::{self, Claim};
use crate::store::now_ms;
use crate::{call, files, socket};

/// The largest request body a route reads: a PEM key is a few KB.
const MAX_BODY: usize = 64 * 1024;

/// Serves every connection `listener` accepts, until it's dropped.
pub(crate) async fn accept<G: Gate>(machine: Arc<BoardMachine<G>>, listener: TcpListener) {
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            // Out of file descriptors, most likely: give it a moment.
            tokio::time::sleep(Duration::from_millis(10)).await;
            continue;
        };
        let machine = Arc::clone(&machine);
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req| {
                let machine = Arc::clone(&machine);
                async move { Ok::<_, Infallible>(route(&machine, req, peer).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(stream), service)
                .with_upgrades()
                .await;
        });
    }
}

async fn route<G: Gate>(machine: &Arc<BoardMachine<G>>, req: Request<Incoming>, peer: SocketAddr) -> Reply {
    // SRV-021: only a request that calls the machine by one of its own
    // names, so a page whose name was pointed here (DNS rebinding) can't.
    let host = req.headers().get(HOST).and_then(|host| host.to_str().ok());
    if !machine.hosts.allows(host) {
        return empty(StatusCode::FORBIDDEN);
    }
    // SRV-163: the files' routes are their module's.
    if files::handles(req.uri().path()) {
        return files::route(machine, req, peer).await;
    }
    let gate = &machine.gate;
    match (req.method(), req.uri().path()) {
        (&Method::GET, HELLO_PATH) => json(&gate.hello()),
        // SRV-030: before a secret comes on this connection.
        (&Method::GET, PROVE_PATH) => {
            let query = manifest::query(req.uri());
            let (nonce, hint) = (query.get("nonce"), query.get("hint"));
            match nonce.zip(hint).and_then(|(nonce, hint)| gate.prove(nonce, hint)) {
                Some(proof) => json(&Proof { proof }),
                None => empty(StatusCode::NOT_FOUND),
            }
        }
        (&Method::GET, SOCKET_PATH) => upgrade(machine, req, peer).await,
        (&Method::GET, CALL_PATH) => upgrade_call(machine, req, peer).await,
        _ => G::route(Arc::clone(machine), req, peer).await,
    }
}

/// Who a request's token is at `door`, else the status that turns it
/// away: the token in the Authorization header, and nowhere else (SRV-022).
pub(crate) async fn admit<G: Gate>(
    machine: &BoardMachine<G>,
    headers: &HeaderMap,
    peer: SocketAddr,
    door: Door,
) -> Result<G::Who, StatusCode> {
    let Some(token) = bearer(headers) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    match machine.gate.admit(token, peer, door).await {
        Admit::In(who) => Ok(who),
        Admit::Forbidden => Err(StatusCode::FORBIDDEN),
        Admit::Unknown => Err(StatusCode::UNAUTHORIZED),
    }
}

/// A server's own routes (SRV-041, SRV-060, SRV-062, 27 MOB-021): the
/// setup code's claim, signing in, the GitHub App's manifest flow, and
/// pairing a phone.
pub(crate) async fn server_route(machine: Arc<Machine>, req: Request<Incoming>, peer: SocketAddr) -> Reply {
    let server = &machine.gate;
    let auth = &server.auth;
    let host = req.headers().get(HOST).and_then(|host| host.to_str().ok());
    let host = host.unwrap_or_default().to_owned();
    match (req.method().clone(), req.uri().path()) {
        (Method::POST, SETUP_CLAIM_PATH) => claim(server, req).await,
        (Method::POST, GITHUB_NONCE_PATH) => nonce(server, req).await,
        (Method::POST, PAIR_CODE_PATH) => pair_code(server, req).await,
        (Method::POST, PAIR_REDEEM_PATH) => {
            let asked: PairRedeem = match read_json(req).await {
                Ok(asked) => asked,
                Err(reply) => return *reply,
            };
            match auth.redeem(&asked, peer.ip()).await {
                Ok(redeemed) => json(&redeemed),
                Err((status, message)) => failed(status, &message),
            }
        }
        (Method::GET, GITHUB_START_PATH) => {
            let (status, page) = manifest::start(auth, &manifest::query(req.uri()), &host);
            html(status, page)
        }
        (Method::GET, GITHUB_CALLBACK_PATH) => {
            let (status, page) = manifest::callback(auth, &manifest::query(req.uri())).await;
            html(status, page)
        }
        (Method::POST, SIGN_IN_PATH) => {
            let setup_token = bearer(req.headers()).map(str::to_owned);
            let start: SignInStart = match read_json(req).await {
                Ok(start) => start,
                Err(reply) => return *reply,
            };
            match auth.start_sign_in(setup_token.as_deref(), &start.device_name).await {
                Ok(started) => json(&started),
                Err((status, message)) => failed(status, &message),
            }
        }
        (Method::POST, SIGN_IN_POLL_PATH) => {
            let poll: SignInPollRequest = match read_json(req).await {
                Ok(poll) => poll,
                Err(reply) => return *reply,
            };
            match auth.poll_sign_in(&poll.handle, peer.ip()).await {
                Ok(polled) => {
                    let status = match polled {
                        SignInPoll::Pending { .. } | SignInPoll::SignedIn { .. } => 200,
                        SignInPoll::Refused { .. } | SignInPoll::Denied { .. } => 403,
                        SignInPoll::Expired { .. } => 410,
                    };
                    json_status(status, &polled)
                }
                Err((status, message)) => failed(status, &message),
            }
        }
        _ => empty(StatusCode::NOT_FOUND),
    }
}

/// `POST /api/setup/claim` (SRV-060): the setup code, single-use, 10 tries
/// an hour, for a setup token.
async fn claim(server: &Server, req: Request<Incoming>) -> Reply {
    let auth = &server.auth;
    let claim: SetupClaim = match read_json(req).await {
        Ok(claim) => claim,
        Err(reply) => return *reply,
    };
    if !auth.needs_setup() {
        return failed(409, "This server is set up already: sign in with GitHub");
    }
    match setup::claim(&server.data, &claim.code, now_ms()) {
        Ok(Claim::Token(token)) => {
            auth.audit.record("setup.claimed", None, None, json!({}));
            json(&SetupClaimed { token })
        }
        Ok(Claim::Wrong) => failed(
            401,
            "That code isn't right. Run nodus setup-code on the server for a new one.",
        ),
        Ok(Claim::TooMany) => failed(
            429,
            "Too many tries. Wait an hour, or run nodus setup-code on the server for a new code.",
        ),
        Err(err) => failed(500, &err),
    }
}

/// `POST /api/github/setup/nonce` (SRV-022, SRV-062): with a setup or
/// device token.
async fn nonce(server: &Server, req: Request<Incoming>) -> Reply {
    let Some(who) = bearer(req.headers()).and_then(|token| server.auth.authenticate(token, SetupUse::Take)) else {
        return failed(401, "Sign in, or claim the setup code, first");
    };
    let asked: NonceRequest = match read_json_or_default(req).await {
        Ok(asked) => asked,
        Err(reply) => return *reply,
    };
    json(&server.auth.new_nonce(&who, asked.workflows))
}

/// `POST /api/pair/code` (27 MOB-021): a member's device token. A setup
/// token is turned down without being kept alive (SRV-060).
async fn pair_code(server: &Server, req: Request<Incoming>) -> Reply {
    let auth = &server.auth;
    let who = bearer(req.headers()).and_then(|token| auth.authenticate(token, SetupUse::Refuse));
    // The body says nothing, but it's read, or closing on it unread would
    // cut the answer off.
    if let Err(reply) = read_body(req).await {
        return *reply;
    }
    let Some(who) = who else {
        return failed(401, "Sign in first");
    };
    match auth.pair_code(&who) {
        Ok(made) => json(&made),
        Err((status, message)) => failed(status, &message),
    }
}

/// `GET /api/ws`: the token first, then the WebSocket handshake (RFC 6455).
/// On a server, a device's token, or a setup token for the wizard's first
/// steps.
async fn upgrade<G: Gate>(machine: &Arc<BoardMachine<G>>, mut req: Request<Incoming>, peer: SocketAddr) -> Reply {
    let who = match admit(machine, req.headers(), peer, Door::Socket).await {
        Ok(who) => who,
        Err(status) => return empty(status),
    };
    let Some(key) = websocket_key(req.headers()) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let accept = derive_accept_key(key.as_bytes());
    let upgrading = hyper::upgrade::on(&mut req);
    let machine = Arc::clone(machine);
    tokio::spawn(async move {
        let Ok(upgraded) = upgrading.await else {
            return;
        };
        // SRV-023: a bigger frame is an error, which closes the connection.
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME));
        let socket = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
        socket::serve(machine, socket, who).await;
    });
    switching(&accept)
}

/// `GET /api/call` (SRV-188): a board's call socket, with a token as
/// `/api/ws` takes it. A server's setup token gets 403, as the files'
/// routes do.
async fn upgrade_call<G: Gate>(machine: &Arc<BoardMachine<G>>, mut req: Request<Incoming>, peer: SocketAddr) -> Reply {
    let who = match admit(machine, req.headers(), peer, Door::Call).await {
        Ok(who) => who,
        Err(status) => return empty(status),
    };
    let Some(key) = websocket_key(req.headers()) else {
        return empty(StatusCode::BAD_REQUEST);
    };
    let accept = derive_accept_key(key.as_bytes());
    let upgrading = hyper::upgrade::on(&mut req);
    let machine = Arc::clone(machine);
    tokio::spawn(async move {
        if let Ok(upgraded) = upgrading.await {
            call::serve_upgraded(machine, upgraded, who).await;
        }
    });
    switching(&accept)
}

/// `101 Switching Protocols` to a WebSocket, with the client's key's answer.
fn switching(accept: &str) -> Reply {
    let mut reply = empty(StatusCode::SWITCHING_PROTOCOLS);
    let headers = reply.headers_mut();
    headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
    headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
    if let Ok(accept) = HeaderValue::from_str(accept) {
        headers.insert(SEC_WEBSOCKET_ACCEPT, accept);
    }
    reply
}

/// The client's key, when the request is a version 13 WebSocket upgrade.
fn websocket_key(headers: &HeaderMap) -> Option<String> {
    let has = |name, token: &str| {
        headers.get_all(name).iter().any(|value| {
            value
                .to_str()
                .is_ok_and(|value| value.split(',').any(|part| part.trim().eq_ignore_ascii_case(token)))
        })
    };
    let version = headers.get("Sec-WebSocket-Version").and_then(|v| v.to_str().ok());
    if !has(UPGRADE, "websocket") || !has(CONNECTION, "upgrade") || version != Some("13") {
        return None;
    }
    let key = headers.get(SEC_WEBSOCKET_KEY)?.to_str().ok()?;
    Some(key.to_owned())
}

pub(crate) fn empty(status: StatusCode) -> Reply {
    let mut reply = Response::new(Full::new(Bytes::new()));
    *reply.status_mut() = status;
    reply
}

pub(crate) fn json(value: &impl serde::Serialize) -> Reply {
    json_status(200, value)
}

fn json_status(status: u16, value: &impl serde::Serialize) -> Reply {
    let body = nodus_domain::json::to_string(value).expect("a reply is always JSON");
    let mut reply = Response::new(Full::new(Bytes::from(body)));
    *reply.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = reply.headers_mut();
    headers.insert("Content-Type", HeaderValue::from_static("application/json"));
    headers.insert("Cache-Control", HeaderValue::from_static("no-store"));
    reply
}

/// A route that failed, saying why.
pub(crate) fn failed(status: u16, message: &str) -> Reply {
    json_status(
        status,
        &HttpError {
            message: message.to_owned(),
        },
    )
}

/// A page for the browser. It never leaves for another site but by its
/// form, and tells no other site where it came from: the nonce is in its
/// address.
fn html(status: u16, page: String) -> Reply {
    let mut reply = Response::new(Full::new(Bytes::from(page)));
    *reply.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = reply.headers_mut();
    headers.insert("Content-Type", HeaderValue::from_static("text/html; charset=utf-8"));
    headers.insert("Cache-Control", HeaderValue::from_static("no-store"));
    headers.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
    headers.insert("X-Frame-Options", HeaderValue::from_static("DENY"));
    reply
}

/// A JSON body of at most [`MAX_BODY`] bytes, or the reply saying why not.
pub(crate) async fn read_json<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T, Box<Reply>> {
    let bytes = read_body(req).await?;
    nodus_domain::json::from_str(&String::from_utf8_lossy(&bytes))
        .map_err(|err| Box::new(failed(400, &format!("Bad request: {err}"))))
}

/// [`read_json`], with an empty body read as `T`'s default.
async fn read_json_or_default<T: DeserializeOwned + Default>(req: Request<Incoming>) -> Result<T, Box<Reply>> {
    let bytes = read_body(req).await?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(T::default());
    }
    nodus_domain::json::from_str(&String::from_utf8_lossy(&bytes))
        .map_err(|err| Box::new(failed(400, &format!("Bad request: {err}"))))
}

pub(crate) async fn read_body(req: Request<Incoming>) -> Result<Bytes, Box<Reply>> {
    match Limited::new(req.into_body(), MAX_BODY).collect().await {
        Ok(body) => Ok(body.to_bytes()),
        Err(_) => Err(Box::new(failed(413, "The request is too big"))),
    }
}
