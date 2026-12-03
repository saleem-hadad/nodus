//! A board's call on a server, from the app's side (SRV-187…SRV-193,
//! UI-346): the call socket opened with the device's token on Join, kept
//! open while the app is in the call. It hands out the audio frames the
//! others send and takes this app's; the core carries them to and from the
//! voice unit.
//!
//! When the call socket drops while the server's main connection stays up,
//! it opens it again after 0.25, 0.5, 1, 2, 4 seconds, then every 5, and
//! joins the same call. It ends on Leave, when the server's connection goes
//! (or the remote is closed), when the server refuses it, and when its
//! member joins a call from another device.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use nodus_domain::ServerState;
use nodus_wire::CallReply;
use nodus_wire::client::{CallClient, CallEvents, CallReceived, ConnectError};
use tokio::sync::{mpsc, watch};

use crate::{CONNECT_TIMEOUT, Status, lock};

/// What joining a call fails with on a server whose hello doesn't say
/// `calls` (SRV-187).
pub const NO_CALLS: &str = "This server has no calls. Update it in Settings → Servers.";

/// The channel a call's errors are on.
pub const CALL_CHANNEL: &str = "call:join";

/// The longest wait between two attempts to get back into a call.
const MAX_CALL_BACKOFF: Duration = Duration::from_secs(5);

/// The wait before attempt `attempt + 1` to get back into a call, counting
/// from 0: 0.25, 0.5, 1, 2, 4 seconds, then 5. Shorter than the main
/// socket's, as a call is live.
pub fn call_backoff(attempt: u32) -> Duration {
    Duration::from_millis(250u64 << attempt.min(5)).min(MAX_CALL_BACKOFF)
}

/// Why a call ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallEnd {
    /// Leave.
    Left,
    /// Its member joined a call from another device, which has it now.
    OtherDevice,
    /// The server didn't let it in, in its words: the call is full, or
    /// there's no such project.
    Refused(String),
    /// The server's connection went, its token was turned down, or the
    /// remote was closed.
    ServerGone,
}

/// What a [`CallLink`] hands out, in the order it happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallLinkEvent {
    /// In the call, sending and heard as this slot: at first, and again
    /// after each reconnect.
    Joined(u8),
    /// The call socket dropped, or couldn't be opened: trying again.
    Reconnecting,
    /// An audio frame from someone else in the call, with their slot
    /// written in (`nodus_wire::call_socket::AudioHeader::read`).
    Audio(Vec<u8>),
    /// Out of the call for good. Nothing comes after it.
    Ended(CallEnd),
}

/// A [`CallLink`]'s events.
#[derive(Debug)]
pub struct CallLinkEvents(mpsc::UnboundedReceiver<CallLinkEvent>);

impl CallLinkEvents {
    /// The next one; none after [`CallLinkEvent::Ended`].
    pub async fn next(&mut self) -> Option<CallLinkEvent> {
        self.0.recv().await
    }

    /// The next one that has arrived, without waiting.
    pub fn try_next(&mut self) -> Option<CallLinkEvent> {
        self.0.try_recv().ok()
    }
}

/// This app in one board's call: the call socket, kept open until it
/// leaves. Dropping it leaves.
pub struct CallLink {
    project: String,
    /// The socket, while it's in the call.
    client: Arc<Mutex<Option<Arc<CallClient>>>>,
    leaving: watch::Sender<bool>,
}

impl std::fmt::Debug for CallLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallLink")
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}

impl CallLink {
    /// The project whose call it is.
    pub fn project(&self) -> &str {
        &self.project
    }

    /// Sends an audio frame (`nodus_wire::call_socket::AudioHeader::frame`)
    /// to everyone else in the call. False while it isn't in: the frame is
    /// dropped, as a late one would be.
    pub fn send_audio(&self, frame: Vec<u8>) -> bool {
        lock(&self.client)
            .as_ref()
            .is_some_and(|client| client.send_audio(frame))
    }

    /// Tells the server whether a voice prompt is recording, for its roster
    /// (UI-348). False while it isn't in: the core says it again after each
    /// [`CallLinkEvent::Joined`].
    pub fn set_prompting(&self, on: bool) -> bool {
        lock(&self.client).as_ref().is_some_and(|client| client.prompting(on))
    }

    /// Out of the call: the server hears at once, and the events end with
    /// [`CallEnd::Left`].
    pub fn leave(&self) {
        if let Some(client) = lock(&self.client).take() {
            client.leave();
            client.close();
        }
        self.leaving.send_replace(true);
    }
}

impl Drop for CallLink {
    fn drop(&mut self) {
        self.leave();
    }
}

/// Opens the call socket and joins `project`'s call, again after each drop,
/// until it ends: [`crate::Remote::join_call`].
pub(crate) fn start(
    runtime: &tokio::runtime::Handle,
    (url, token): (&str, &str),
    project: &str,
    server: watch::Receiver<Status>,
) -> (CallLink, CallLinkEvents) {
    let (events, received) = mpsc::unbounded_channel();
    let (leaving, left) = watch::channel(false);
    let client = Arc::new(Mutex::new(None));
    let link = CallLink {
        project: project.to_owned(),
        client: Arc::clone(&client),
        leaving,
    };
    let call = Keep {
        url: url.to_owned(),
        token: token.to_owned(),
        project: project.to_owned(),
        server,
        left,
        client,
        events,
    };
    runtime.spawn(call.run());
    (link, CallLinkEvents(received))
}

/// The task behind a [`CallLink`].
struct Keep {
    url: String,
    token: String,
    project: String,
    /// The server's main connection: the call goes when it does.
    server: watch::Receiver<Status>,
    left: watch::Receiver<bool>,
    client: Arc<Mutex<Option<Arc<CallClient>>>>,
    events: mpsc::UnboundedSender<CallLinkEvent>,
}

impl Keep {
    async fn run(mut self) {
        let mut failures = 0u32;
        let end = loop {
            let connect = tokio::time::timeout(CONNECT_TIMEOUT, CallClient::connect(&self.url, &self.token));
            let attempt = tokio::select! {
                biased;
                () = left(&mut self.left) => break CallEnd::Left,
                () = gone(&mut self.server) => break CallEnd::ServerGone,
                attempt = connect => attempt,
            };
            match attempt {
                Ok(Ok((client, events))) => {
                    if let Some(end) = self.in_call(client, events, &mut failures).await {
                        break end;
                    }
                }
                // A revoked device's token: its main socket goes too (SRV-042).
                Ok(Err(ConnectError::Refused(401 | 403))) => break CallEnd::ServerGone,
                Ok(Err(err)) => tracing::warn!("[call] couldn't open the call socket: {err}"),
                Err(_) => tracing::warn!("[call] the call socket didn't open in time"),
            }
            let _ = self.events.send(CallLinkEvent::Reconnecting);
            tokio::select! {
                biased;
                () = left(&mut self.left) => break CallEnd::Left,
                () = gone(&mut self.server) => break CallEnd::ServerGone,
                () = tokio::time::sleep(call_backoff(failures)) => failures = failures.saturating_add(1),
            }
        };
        if let Some(client) = lock(&self.client).take() {
            client.close();
        }
        let _ = self.events.send(CallLinkEvent::Ended(end));
    }

    /// One call socket, from its join to its end: the call's end, or none
    /// when the socket dropped.
    async fn in_call(&mut self, client: CallClient, mut events: CallEvents, failures: &mut u32) -> Option<CallEnd> {
        let client = Arc::new(client);
        if !client.join(&self.project) {
            return None;
        }
        let end = loop {
            let received = tokio::select! {
                biased;
                () = left(&mut self.left) => {
                    client.leave();
                    break Some(CallEnd::Left);
                }
                () = gone(&mut self.server) => break Some(CallEnd::ServerGone),
                received = events.next() => received,
            };
            match received {
                Some(CallReceived::Audio(frame)) => {
                    let _ = self.events.send(CallLinkEvent::Audio(frame));
                }
                Some(CallReceived::Reply(CallReply::Joined { slot, .. })) => {
                    *lock(&self.client) = Some(Arc::clone(&client));
                    *failures = 0;
                    let _ = self.events.send(CallLinkEvent::Joined(slot));
                }
                Some(CallReceived::Reply(CallReply::Left { other_device, .. })) => {
                    break Some(if other_device {
                        CallEnd::OtherDevice
                    } else {
                        CallEnd::Left
                    });
                }
                Some(CallReceived::Reply(CallReply::Refused { message, .. })) => break Some(CallEnd::Refused(message)),
                None => break None,
            }
        };
        let mut current = lock(&self.client);
        if current.as_ref().is_some_and(|c| Arc::ptr_eq(c, &client)) {
            *current = None;
        }
        drop(current);
        client.close();
        end
    }
}

/// Once Leave was pressed, or the link dropped.
async fn left(left: &mut watch::Receiver<bool>) {
    let _ = left.wait_for(|left| *left).await;
}

/// Once the server's main connection isn't up, or its remote has gone.
async fn gone(server: &mut watch::Receiver<Status>) {
    let _ = server.wait_for(|s| s.state != ServerState::Connected).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Remote, RemoteEvent};
    use futures_util::{SinkExt as _, StreamExt as _};
    use nodus_wire::call_socket::{AudioHeader, SLOT_AT};
    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::broadcast;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    const WAIT: Duration = Duration::from_secs(10);

    #[test]
    fn tries_again_soon_and_at_most_every_5_seconds() {
        let waits: Vec<u64> = (0..8).map(|n| call_backoff(n).as_millis() as u64).collect();
        assert_eq!(waits, [250, 500, 1000, 2000, 4000, 5000, 5000, 5000]);
        assert_eq!(call_backoff(u32::MAX), MAX_CALL_BACKOFF);
    }

    /// A server that takes the token `t`: its hello (with `calls` as given),
    /// a main socket that answers every call with `null`, and a call socket
    /// that lets every join in as slot 3, keeps the audio it's sent and
    /// sends each frame back as slot 5's.
    struct Fake {
        url: String,
        /// Closes every call socket.
        drop_calls: broadcast::Sender<()>,
        /// Closes every main socket.
        drop_main: broadcast::Sender<()>,
        /// The projects joined, in order.
        joins: Arc<Mutex<Vec<String>>>,
        heard: mpsc::UnboundedReceiver<Vec<u8>>,
    }

    async fn fake(calls: bool) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (drop_calls, _) = broadcast::channel(4);
        let (drop_main, _) = broadcast::channel(4);
        let joins = Arc::new(Mutex::new(Vec::new()));
        let (heard_tx, heard) = mpsc::unbounded_channel();
        let (calls_out, main_out, joined) = (drop_calls.clone(), drop_main.clone(), Arc::clone(&joins));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serve = Serve {
                    calls,
                    drop_calls: calls_out.subscribe(),
                    drop_main: main_out.subscribe(),
                    joins: Arc::clone(&joined),
                    heard: heard_tx.clone(),
                };
                tokio::spawn(serve.run(stream));
            }
        });
        Fake {
            url,
            drop_calls,
            drop_main,
            joins,
            heard,
        }
    }

    struct Serve {
        calls: bool,
        drop_calls: broadcast::Receiver<()>,
        drop_main: broadcast::Receiver<()>,
        joins: Arc<Mutex<Vec<String>>>,
        heard: mpsc::UnboundedSender<Vec<u8>>,
    }

    impl Serve {
        // The upgrade's callback has tungstenite's error response type.
        #[allow(clippy::result_large_err)]
        async fn run(mut self, mut stream: TcpStream) {
            // The request's head, byte by byte, so nothing after it is read.
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && stream.read(&mut byte).await.unwrap_or(0) == 1 {
                head.push(byte[0]);
            }
            let head = String::from_utf8_lossy(&head).into_owned();
            let Some(query) = head.strip_prefix("GET /api/prove?") else {
                let body = format!(
                    r#"{{"name":"fake","version":"9.0.0","protocol":{},"needsSetup":false,"calls":{}}}"#,
                    crate::PROTOCOL,
                    self.calls
                );
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes()).await;
                return;
            };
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
            // The upgrade comes next on the same connection.
            let path = Arc::new(Mutex::new(String::new()));
            let seen = Arc::clone(&path);
            let upgrade = tokio_tungstenite::accept_hdr_async(stream, move |request: &Request, response: Response| {
                *seen.lock().unwrap() = request.uri().path().to_owned();
                Ok(response)
            });
            let Ok(mut socket) = upgrade.await else {
                return;
            };
            let on_call = path.lock().unwrap().as_str() == nodus_wire::CALL_PATH;
            loop {
                let message = tokio::select! {
                    _ = self.drop_calls.recv(), if on_call => return,
                    _ = self.drop_main.recv(), if !on_call => return,
                    message = socket.next() => message,
                };
                let Some(Ok(message)) = message else {
                    return;
                };
                let reply = match message {
                    Message::Text(text) if on_call => match nodus_wire::CallControl::read(text.as_str()) {
                        Some(nodus_wire::CallControl::Join { project }) => {
                            self.joins.lock().unwrap().push(project.clone());
                            Message::text(
                                CallReply::Joined {
                                    project,
                                    slot: 3,
                                    udp: None,
                                }
                                .to_text(),
                            )
                        }
                        Some(nodus_wire::CallControl::Prompting { on }) => {
                            self.joins.lock().unwrap().push(format!("prompting {on}"));
                            continue;
                        }
                        _ => continue,
                    },
                    Message::Text(text) => {
                        let call: Value = serde_json::from_str(text.as_str()).unwrap();
                        Message::text(format!(r#"{{"id":{},"ok":null}}"#, call["id"]))
                    }
                    Message::Binary(audio) => {
                        let mut back = audio.to_vec();
                        let _ = self.heard.send(back.clone());
                        back[SLOT_AT] = 5;
                        Message::binary(back)
                    }
                    _ => continue,
                };
                if socket.send(reply).await.is_err() {
                    return;
                }
            }
        }
    }

    /// A remote to `url`, once it's connected.
    async fn connected(url: &str) -> (Remote, crate::RemoteEvents) {
        let (remote, mut events) = Remote::start(&tokio::runtime::Handle::current(), url, "t");
        remote.watch(vec!["p1".into()]);
        loop {
            let next = tokio::time::timeout(WAIT, events.next()).await.unwrap().unwrap();
            if matches!(&next, RemoteEvent::Status(s) if s.state == ServerState::Connected) {
                return (remote, events);
            }
        }
    }

    async fn next(events: &mut CallLinkEvents) -> CallLinkEvent {
        tokio::time::timeout(WAIT, events.next())
            .await
            .expect("an event in time")
            .expect("the link to say how it ended")
    }

    fn frame(seq: u32) -> Vec<u8> {
        AudioHeader {
            slot: 0,
            flags: 0,
            seq,
            sent_us: 1,
        }
        .frame(&[0xfc, 1, 2])
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn joins_sends_hears_and_gets_back_in_after_a_drop() {
        let mut server = fake(true).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = remote.join_call("p1").unwrap();
        assert_eq!(link.project(), "p1");
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));

        assert!(link.send_audio(frame(1)));
        let heard = tokio::time::timeout(WAIT, server.heard.recv()).await.unwrap().unwrap();
        assert_eq!(heard, frame(1));
        let CallLinkEvent::Audio(back) = next(&mut events).await else {
            panic!("the frame back");
        };
        assert_eq!(back[SLOT_AT], 5);

        // The call socket drops while the server stays connected: back in
        // the same call.
        server.drop_calls.send(()).unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Reconnecting);
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        assert_eq!(*server.joins.lock().unwrap(), ["p1", "p1"]);
        assert!(link.send_audio(frame(2)));

        link.leave();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::Left));
        assert!(!link.send_audio(frame(3)));
        assert!(events.next().await.is_none());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn says_when_a_voice_prompt_records_once_its_in() {
        let server = fake(true).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = remote.join_call("p1").unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        assert!(link.set_prompting(true));
        assert!(link.set_prompting(false));
        let deadline = tokio::time::Instant::now() + WAIT;
        while server.joins.lock().unwrap().len() < 3 && tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            *server.joins.lock().unwrap(),
            ["p1", "prompting true", "prompting false"]
        );

        // Not in: nothing to tell. (Checked after leaving, not before the
        // join answers: the fake answers at once, so that would race.)
        link.leave();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::Left));
        assert!(!link.set_prompting(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn ends_when_the_server_goes_or_the_remote_closes() {
        let server = fake(true).await;
        let (remote, _events) = connected(&server.url).await;
        let (_link, mut events) = remote.join_call("p1").unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        server.drop_main.send(()).unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::ServerGone));

        let (remote, _events) = connected(&server.url).await;
        let (_link, mut events) = remote.join_call("p1").unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        remote.close();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::ServerGone));
        let err = remote.join_call("p1").unwrap_err();
        assert_eq!(err.message, crate::OFFLINE);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wont_join_on_a_server_without_calls() {
        let server = fake(false).await;
        let (remote, _events) = connected(&server.url).await;
        let err = remote.join_call("p1").unwrap_err();
        assert_eq!((err.channel.as_str(), err.message.as_str()), (CALL_CHANNEL, NO_CALLS));
    }
}
