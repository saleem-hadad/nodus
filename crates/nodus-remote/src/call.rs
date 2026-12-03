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
//!
//! Where the server offers UDP (SRV-194…SRV-199), the audio goes that way
//! once a probe is answered, so a lost packet is let go rather than holding
//! up the ones behind it. Without an answer it stays on the call socket and
//! tries again later; when UDP goes quiet it goes back there, still in the
//! call. Audio is taken from both ways whichever one it's on.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nodus_domain::ServerState;
use nodus_wire::CallReply;
use nodus_wire::call_socket::{
    Datagram, MAX_DATAGRAM, Probe, ProbeKind, Ticket, UDP_PROBE_EVERY, UDP_RETRY, UDP_SILENCE, UDP_TRY_EVERY,
    UDP_TRY_FOR, UdpOffer, datagram, read_datagram,
};
use nodus_wire::client::{CallClient, CallEvents, CallReceived, ConnectError};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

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
    /// The socket, and UDP beside it, while it's in the call.
    line: Arc<Mutex<Option<Line>>>,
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
    /// to everyone else in the call, over UDP while it's on it and on the
    /// call socket otherwise. False while it isn't in: the frame is dropped,
    /// as a late one would be.
    pub fn send_audio(&self, frame: Vec<u8>) -> bool {
        lock(&self.line).as_ref().is_some_and(|line| line.send_audio(frame))
    }

    /// Whether its audio goes over UDP now (SRV-199), rather than on the
    /// call socket.
    pub fn over_udp(&self) -> bool {
        lock(&self.line)
            .as_ref()
            .and_then(|line| line.udp.as_ref())
            .is_some_and(|udp| udp.is_on())
    }

    /// Tells the server whether a voice prompt is recording, for its roster
    /// (UI-348). False while it isn't in: the core says it again after each
    /// [`CallLinkEvent::Joined`].
    pub fn set_prompting(&self, on: bool) -> bool {
        lock(&self.line).as_ref().is_some_and(|line| line.client.prompting(on))
    }

    /// Out of the call: the server hears at once, and the events end with
    /// [`CallEnd::Left`].
    pub fn leave(&self) {
        if let Some(line) = lock(&self.line).take() {
            line.client.leave();
            line.client.close();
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
    auth: (&str, &str),
    project: &str,
    server: watch::Receiver<Status>,
) -> (CallLink, CallLinkEvents) {
    start_with(runtime, auth, project, server, UdpTimings::WIRE)
}

/// [`start`], probing UDP with `timings`.
fn start_with(
    runtime: &tokio::runtime::Handle,
    (url, token): (&str, &str),
    project: &str,
    server: watch::Receiver<Status>,
    timings: UdpTimings,
) -> (CallLink, CallLinkEvents) {
    let (events, received) = mpsc::unbounded_channel();
    let (leaving, left) = watch::channel(false);
    let line = Arc::new(Mutex::new(None));
    let link = CallLink {
        project: project.to_owned(),
        line: Arc::clone(&line),
        leaving,
    };
    let call = Keep {
        url: url.to_owned(),
        token: token.to_owned(),
        project: project.to_owned(),
        server,
        left,
        line,
        events,
        timings,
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
    line: Arc<Mutex<Option<Line>>>,
    events: mpsc::UnboundedSender<CallLinkEvent>,
    timings: UdpTimings,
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
        if let Some(line) = lock(&self.line).take() {
            line.client.close();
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
        // UDP beside the socket, once `joined` offers it, and the audio it
        // brings, handed out here so nothing comes after the end.
        let mut udp: Option<UdpTask> = None;
        let (hearing, mut heard_over_udp) = mpsc::unbounded_channel();
        let end = loop {
            let received = tokio::select! {
                biased;
                () = left(&mut self.left) => {
                    client.leave();
                    break Some(CallEnd::Left);
                }
                () = gone(&mut self.server) => break Some(CallEnd::ServerGone),
                received = events.next() => received,
                Some(frame) = heard_over_udp.recv() => Some(CallReceived::Audio(frame)),
            };
            match received {
                Some(CallReceived::Audio(frame)) => {
                    let _ = self.events.send(CallLinkEvent::Audio(frame));
                }
                Some(CallReceived::Reply(CallReply::Joined { slot, udp: offer, .. })) => {
                    // Joining again answers the same ticket, which carries on.
                    if udp.as_ref().map(|task| task.offer) != offer {
                        udp = match offer {
                            Some(offer) => UdpTask::start(&client, offer, self.timings, hearing.clone()).await,
                            None => None,
                        };
                    }
                    *lock(&self.line) = Some(Line {
                        client: Arc::clone(&client),
                        udp: udp.as_ref().map(|task| Arc::clone(&task.udp)),
                    });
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
        let mut current = lock(&self.line);
        if current.as_ref().is_some_and(|line| Arc::ptr_eq(&line.client, &client)) {
            *current = None;
        }
        drop(current);
        drop(udp);
        client.close();
        end
    }
}

/// The call socket while it's in the call, and UDP beside it where the
/// server offers it.
#[derive(Clone)]
struct Line {
    client: Arc<CallClient>,
    udp: Option<Arc<Udp>>,
}

impl Line {
    /// Over UDP while it's on it, on the call socket otherwise.
    fn send_audio(&self, frame: Vec<u8>) -> bool {
        match self.udp.as_ref().filter(|udp| udp.is_on()) {
            Some(udp) => {
                // A datagram the socket can't take now is lost, as one on
                // the way would be.
                udp.try_send(&frame);
                true
            }
            None => self.client.send_audio(frame),
        }
    }
}

/// How often and for how long it probes UDP (SRV-199):
/// `nodus_wire::call_socket::UDP_*`, and shorter in tests.
#[derive(Debug, Clone, Copy)]
struct UdpTimings {
    /// Between `try`s.
    try_every: Duration,
    /// How long it waits for an answer before staying on the call socket.
    try_for: Duration,
    /// From staying on the call socket, or going back to it, to trying
    /// UDP again.
    retry: Duration,
    /// Between `on`s, while it's on UDP.
    probe_every: Duration,
    /// How long with no datagram from the server before UDP counts as
    /// gone.
    silence: Duration,
}

impl UdpTimings {
    const WIRE: Self = Self {
        try_every: UDP_TRY_EVERY,
        try_for: UDP_TRY_FOR,
        retry: UDP_RETRY,
        probe_every: UDP_PROBE_EVERY,
        silence: UDP_SILENCE,
    };
}

/// A UDP socket to the server's offer, for one ticket.
struct Udp {
    socket: UdpSocket,
    ticket: Ticket,
    /// Whether its audio goes this way: from the first answer until the
    /// server goes quiet.
    on: AtomicBool,
}

impl Udp {
    /// A socket of the server's address family, bound to any port and
    /// connected to `to`, so only the server's datagrams come in.
    async fn open(to: SocketAddr, ticket: Ticket) -> std::io::Result<Self> {
        let any = match to {
            SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)),
            SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)),
        };
        let socket = UdpSocket::bind(any).await?;
        socket.connect(to).await?;
        Ok(Self {
            socket,
            ticket,
            on: AtomicBool::new(false),
        })
    }

    fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    fn try_send(&self, body: &[u8]) {
        let _ = self.socket.try_send(&datagram(&self.ticket, body));
    }

    /// Sends a probe. One that doesn't go is as good as lost.
    async fn probe(&self, kind: ProbeKind, seq: &mut u32) {
        let probe = Probe {
            kind,
            seq: *seq,
            sent_us: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_micros() as u64),
        };
        *seq = seq.wrapping_add(1);
        let _ = self.socket.send(&datagram(&self.ticket, &probe.body())).await;
    }
}

/// The task that probes one ticket's UDP and takes its datagrams, stopped
/// when this is dropped.
struct UdpTask {
    offer: UdpOffer,
    udp: Arc<Udp>,
    task: tokio::task::JoinHandle<()>,
}

impl UdpTask {
    /// UDP to `offer`, at the address `client` reached the server at. None
    /// when no socket opens there: the audio stays on the call socket.
    async fn start(
        client: &CallClient,
        offer: UdpOffer,
        timings: UdpTimings,
        heard: mpsc::UnboundedSender<Vec<u8>>,
    ) -> Option<Self> {
        let to = client.udp_address(&offer);
        let udp = match Udp::open(to, offer.ticket).await {
            Ok(udp) => Arc::new(udp),
            Err(err) => {
                tracing::warn!("[call] no UDP to {to}: {err}");
                return None;
            }
        };
        let task = tokio::spawn(carry_udp(Arc::clone(&udp), timings, heard));
        Some(Self { offer, udp, task })
    }
}

impl Drop for UdpTask {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Which way the audio goes, as the server answers over UDP or doesn't.
#[derive(Debug, Clone, Copy)]
enum Way {
    /// On the call socket, sending `try`s until an answer, or until `until`.
    Trying { until: Instant },
    /// On the call socket until it tries UDP again at `retry`.
    Socket { retry: Instant },
    /// Over UDP, saying `on`, while datagrams from the server keep coming.
    Udp,
}

/// Probes `udp` and takes its datagrams (SRV-199): `try`s until the server
/// answers, then the audio and an `on` every so often over UDP, until it
/// goes quiet. Without an answer it stays on the call socket and tries
/// again later. The audio that comes is handed to `heard` whichever way
/// it's on.
async fn carry_udp(udp: Arc<Udp>, timings: UdpTimings, heard: mpsc::UnboundedSender<Vec<u8>>) {
    let now = Instant::now();
    let mut way = Way::Trying {
        until: now + timings.try_for,
    };
    let mut probe_at = now;
    let mut seq = 0u32;
    let mut last_heard = now;
    // A byte over the most a datagram may be, so a bigger one shows as too
    // big rather than cut to fit.
    let mut buffer = vec![0; MAX_DATAGRAM + 1];
    loop {
        let wake = match way {
            Way::Trying { until } => probe_at.min(until),
            Way::Socket { retry } => retry,
            Way::Udp => probe_at.min(last_heard + timings.silence),
        };
        tokio::select! {
            received = udp.socket.recv(&mut buffer) => {
                let length = match received {
                    Ok(length) => length,
                    // An earlier datagram's ICMP error: nothing listens there,
                    // or not yet.
                    Err(err) if matches!(
                        err.kind(),
                        std::io::ErrorKind::ConnectionRefused | std::io::ErrorKind::ConnectionReset
                    ) => continue,
                    // A datagram too big for the buffer, on Windows, or worse.
                    Err(_) => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        continue;
                    }
                };
                let Some((ticket, carried)) = read_datagram(&buffer[..length]) else { continue };
                // One meant for an earlier ticket is dropped.
                if ticket != udp.ticket {
                    continue;
                }
                match carried {
                    Datagram::Audio(frame) => {
                        last_heard = Instant::now();
                        let _ = heard.send(frame.to_vec());
                    }
                    Datagram::Probe(probe) if probe.kind == ProbeKind::Answer => {
                        last_heard = Instant::now();
                        if matches!(way, Way::Trying { .. }) {
                            tracing::info!("[call] audio over UDP");
                            way = Way::Udp;
                            udp.on.store(true, Ordering::Relaxed);
                            // Says `on` at once, so the server sends this way too.
                            probe_at = last_heard;
                        }
                    }
                    Datagram::Probe(_) => {}
                }
            }
            () = tokio::time::sleep_until(wake) => {
                let now = Instant::now();
                match way {
                    Way::Trying { until } if now >= until => {
                        tracing::info!("[call] no answer over UDP: audio stays on the call socket");
                        way = Way::Socket { retry: now + timings.retry };
                    }
                    Way::Trying { .. } => {
                        udp.probe(ProbeKind::Try, &mut seq).await;
                        probe_at = now + timings.try_every;
                    }
                    Way::Socket { .. } => {
                        way = Way::Trying { until: now + timings.try_for };
                        probe_at = now;
                    }
                    Way::Udp if now >= last_heard + timings.silence => {
                        tracing::info!("[call] UDP went quiet: audio back on the call socket");
                        udp.on.store(false, Ordering::Relaxed);
                        // A server that still hears it sends on the call
                        // socket at once, rather than once it's quiet too.
                        udp.probe(ProbeKind::Try, &mut seq).await;
                        way = Way::Socket { retry: now + timings.retry };
                    }
                    Way::Udp => {
                        udp.probe(ProbeKind::On, &mut seq).await;
                        probe_at = now + timings.probe_every;
                    }
                }
            }
        }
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
    use nodus_wire::call_socket::{AudioHeader, SLOT_AT, TICKET_LEN};
    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::broadcast;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};

    const WAIT: Duration = Duration::from_secs(10);

    /// SRV-199's timings, shorter, so a test sees UDP tried, given up on,
    /// lost and tried again in a few seconds.
    const FAST: UdpTimings = UdpTimings {
        try_every: Duration::from_millis(25),
        try_for: Duration::from_millis(500),
        retry: Duration::from_secs(2),
        probe_every: Duration::from_millis(100),
        silence: Duration::from_secs(1),
    };

    /// Slack for a timer firing late on a busy machine.
    const SLACK: Duration = Duration::from_millis(100);

    #[test]
    fn tries_again_soon_and_at_most_every_5_seconds() {
        let waits: Vec<u64> = (0..8).map(|n| call_backoff(n).as_millis() as u64).collect();
        assert_eq!(waits, [250, 500, 1000, 2000, 4000, 5000, 5000, 5000]);
        assert_eq!(call_backoff(u32::MAX), MAX_CALL_BACKOFF);
    }

    /// A server that takes the token `t`: its hello (with `calls` as given),
    /// a main socket that answers every call with `null`, and a call socket
    /// that lets every join in as slot 3, keeps the audio it's sent and
    /// sends each frame back as slot 5's, the way it came. With UDP, each
    /// join gets a new ticket.
    struct Fake {
        url: String,
        /// Closes every call socket.
        drop_calls: broadcast::Sender<()>,
        /// Closes every main socket.
        drop_main: broadcast::Sender<()>,
        /// Sends an audio frame on every call socket.
        say: broadcast::Sender<Vec<u8>>,
        /// The projects joined, in order.
        joins: Arc<Mutex<Vec<String>>>,
        heard: mpsc::UnboundedReceiver<(Came, Vec<u8>)>,
        udp: Option<FakeUdp>,
    }

    /// Which way a frame came to the fake.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Came {
        Socket,
        /// Over UDP, with this ticket.
        Udp(Ticket),
    }

    /// What the fake does with datagrams.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum UdpMode {
        /// Answers each probe and sends each audio frame back as slot 5's.
        Answer,
        /// Loses every datagram, both ways, as a firewall that blocks UDP
        /// would.
        Blocked,
    }

    /// A probe as it came, answered or not.
    #[derive(Debug, Clone, Copy)]
    struct Probed {
        at: Instant,
        kind: ProbeKind,
        ticket: Ticket,
    }

    /// The fake's UDP, offered on every join.
    #[derive(Clone)]
    struct FakeUdp {
        socket: Arc<UdpSocket>,
        mode: Arc<Mutex<UdpMode>>,
        /// The tickets given out, in order.
        tickets: Arc<Mutex<Vec<Ticket>>>,
        probes: Arc<Mutex<Vec<Probed>>>,
        /// Where the app's latest datagram came from.
        app: Arc<Mutex<Option<SocketAddr>>>,
    }

    impl FakeUdp {
        async fn serve(self, heard: mpsc::UnboundedSender<(Came, Vec<u8>)>) {
            let mut buffer = vec![0; MAX_DATAGRAM + 1];
            loop {
                let Ok((length, from)) = self.socket.recv_from(&mut buffer).await else {
                    continue;
                };
                let Some((ticket, carried)) = read_datagram(&buffer[..length]) else {
                    continue;
                };
                if !self.tickets.lock().unwrap().contains(&ticket) {
                    continue;
                }
                if let Datagram::Probe(probe) = carried {
                    self.probes.lock().unwrap().push(Probed {
                        at: Instant::now(),
                        kind: probe.kind,
                        ticket,
                    });
                }
                if *self.mode.lock().unwrap() == UdpMode::Blocked {
                    continue;
                }
                *self.app.lock().unwrap() = Some(from);
                let back = match carried {
                    Datagram::Probe(probe) => probe.answer().body().to_vec(),
                    Datagram::Audio(frame) => {
                        let _ = heard.send((Came::Udp(ticket), frame.to_vec()));
                        let mut back = frame.to_vec();
                        back[SLOT_AT] = 5;
                        back
                    }
                };
                let _ = self.socket.send_to(&datagram(&ticket, &back), from).await;
            }
        }
    }

    async fn fake(calls: bool) -> Fake {
        fake_with(calls, None).await
    }

    /// A fake that offers UDP, doing `udp` with it, or none.
    async fn fake_with(calls: bool, udp: Option<UdpMode>) -> Fake {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (drop_calls, _) = broadcast::channel(4);
        let (drop_main, _) = broadcast::channel(4);
        let (say, _) = broadcast::channel(16);
        let joins = Arc::new(Mutex::new(Vec::new()));
        let (heard_tx, heard) = mpsc::unbounded_channel();
        let udp = match udp {
            Some(mode) => {
                let udp = FakeUdp {
                    socket: Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap()),
                    mode: Arc::new(Mutex::new(mode)),
                    tickets: Arc::default(),
                    probes: Arc::default(),
                    app: Arc::default(),
                };
                tokio::spawn(udp.clone().serve(heard_tx.clone()));
                Some(udp)
            }
            None => None,
        };
        let (calls_out, main_out, said, joined, offered) = (
            drop_calls.clone(),
            drop_main.clone(),
            say.clone(),
            Arc::clone(&joins),
            udp.clone(),
        );
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let serve = Serve {
                    calls,
                    drop_calls: calls_out.subscribe(),
                    drop_main: main_out.subscribe(),
                    say: said.subscribe(),
                    joins: Arc::clone(&joined),
                    heard: heard_tx.clone(),
                    udp: offered.clone(),
                };
                tokio::spawn(serve.run(stream));
            }
        });
        Fake {
            url,
            drop_calls,
            drop_main,
            say,
            joins,
            heard,
            udp,
        }
    }

    impl Fake {
        fn udp(&self) -> &FakeUdp {
            self.udp.as_ref().expect("a fake with UDP")
        }

        fn set_udp(&self, mode: UdpMode) {
            *self.udp().mode.lock().unwrap() = mode;
        }

        fn tickets(&self) -> Vec<Ticket> {
            self.udp().tickets.lock().unwrap().clone()
        }

        fn probes(&self) -> Vec<Probed> {
            self.udp().probes.lock().unwrap().clone()
        }

        /// Sends `bytes` as a datagram to where the app's latest one came
        /// from.
        async fn send_udp(&self, bytes: &[u8]) {
            let to = self.udp().app.lock().unwrap().expect("a datagram from the app");
            self.udp().socket.send_to(bytes, to).await.unwrap();
        }

        async fn heard(&mut self) -> (Came, Vec<u8>) {
            tokio::time::timeout(WAIT, self.heard.recv())
                .await
                .expect("a frame in time")
                .unwrap()
        }

        /// A link into p1's call, probing UDP with `timings`.
        fn join(&self, remote: &Remote, timings: UdpTimings) -> (CallLink, CallLinkEvents) {
            start_with(
                &tokio::runtime::Handle::current(),
                (&self.url, "t"),
                "p1",
                remote.subscribe(),
                timings,
            )
        }
    }

    struct Serve {
        calls: bool,
        drop_calls: broadcast::Receiver<()>,
        drop_main: broadcast::Receiver<()>,
        say: broadcast::Receiver<Vec<u8>>,
        joins: Arc<Mutex<Vec<String>>>,
        heard: mpsc::UnboundedSender<(Came, Vec<u8>)>,
        udp: Option<FakeUdp>,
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
                    Ok(said) = self.say.recv(), if on_call => {
                        if socket.send(Message::binary(said)).await.is_err() {
                            return;
                        }
                        continue;
                    }
                    message = socket.next() => message,
                };
                let Some(Ok(message)) = message else {
                    return;
                };
                let reply = match message {
                    Message::Text(text) if on_call => match nodus_wire::CallControl::read(text.as_str()) {
                        Some(nodus_wire::CallControl::Join { project }) => {
                            self.joins.lock().unwrap().push(project.clone());
                            let udp = self.udp.as_ref().map(|udp| {
                                let mut tickets = udp.tickets.lock().unwrap();
                                let ticket = Ticket([tickets.len() as u8 + 1; TICKET_LEN]);
                                tickets.push(ticket);
                                UdpOffer {
                                    port: udp.socket.local_addr().unwrap().port(),
                                    ticket,
                                }
                            });
                            Message::text(CallReply::Joined { project, slot: 3, udp }.to_text())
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
                        let _ = self.heard.send((Came::Socket, back.clone()));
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
        from(0, seq)
    }

    /// An audio frame as the server forwards it from `slot`.
    fn from(slot: u8, seq: u32) -> Vec<u8> {
        AudioHeader {
            slot,
            flags: 0,
            seq,
            sent_us: 1,
        }
        .frame(&[0xfc, 1, 2])
    }

    /// The next audio frame the link hands out, as the slot and sequence
    /// number in it.
    async fn hears(events: &mut CallLinkEvents) -> (u8, u32) {
        match next(events).await {
            CallLinkEvent::Audio(frame) => {
                let (header, _) = AudioHeader::read(&frame).expect("an audio frame");
                (header.slot, header.seq)
            }
            other => panic!("audio, not {other:?}"),
        }
    }

    /// Waits until `what` is true, and says how long that took.
    async fn until(what: impl Fn() -> bool) -> Duration {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < WAIT, "waited too long");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        start.elapsed()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn joins_sends_hears_and_gets_back_in_after_a_drop() {
        let mut server = fake(true).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = remote.join_call("p1").unwrap();
        assert_eq!(link.project(), "p1");
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));

        // A server that offers no UDP gets the audio on the call socket.
        assert!(link.send_audio(frame(1)));
        assert_eq!(server.heard().await, (Came::Socket, frame(1)));
        assert!(!link.over_udp());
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
        let deadline = Instant::now() + WAIT;
        while server.joins.lock().unwrap().len() < 3 && Instant::now() < deadline {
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

    /// SRV-199: `try`s until the server answers, then the audio and `on`s
    /// over UDP, taking audio both ways; datagrams for another ticket
    /// dropped; and after a reconnect the new ticket tried the same way.
    #[tokio::test(flavor = "multi_thread")]
    async fn moves_its_audio_to_udp_once_the_server_answers() {
        let mut server = fake_with(true, Some(UdpMode::Answer)).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = server.join(&remote, FAST);
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        until(|| link.over_udp()).await;
        let ticket = server.tickets()[0];
        let probes = server.probes();
        assert_eq!(probes[0].kind, ProbeKind::Try);
        assert!(probes.iter().all(|probe| probe.ticket == ticket));

        assert!(link.send_audio(frame(1)));
        assert_eq!(server.heard().await, (Came::Udp(ticket), frame(1)));
        assert_eq!(hears(&mut events).await, (5, 1));

        // Audio on the call socket still plays.
        server.say.send(from(6, 7)).unwrap();
        assert_eq!(hears(&mut events).await, (6, 7));

        // It says `on` every so often, talking or not.
        let ons = |server: &Fake| server.probes().iter().filter(|p| p.kind == ProbeKind::On).count();
        let before = ons(&server);
        tokio::time::sleep(FAST.probe_every * 4).await;
        assert!(ons(&server) >= before + 2, "{} `on`s after {before}", ons(&server));
        assert!(link.over_udp());

        // Another ticket's datagram goes nowhere; the next one with its own
        // plays.
        server
            .send_udp(&datagram(&Ticket([0x42; TICKET_LEN]), &from(6, 8)))
            .await;
        server.send_udp(&datagram(&ticket, &from(6, 9))).await;
        assert_eq!(hears(&mut events).await, (6, 9));

        // Back in after the call socket drops, with a new ticket, which is
        // tried and then carries the audio; the old one's datagrams go
        // nowhere.
        server.drop_calls.send(()).unwrap();
        assert_eq!(next(&mut events).await, CallLinkEvent::Reconnecting);
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        until(|| link.over_udp()).await;
        let renewed = server.tickets()[1];
        assert_ne!(renewed, ticket);
        assert!(link.send_audio(frame(2)));
        assert_eq!(server.heard().await, (Came::Udp(renewed), frame(2)));
        assert_eq!(hears(&mut events).await, (5, 2));
        server.send_udp(&datagram(&ticket, &from(6, 10))).await;
        server.send_udp(&datagram(&renewed, &from(6, 11))).await;
        assert_eq!(hears(&mut events).await, (6, 11));

        link.leave();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::Left));
        assert!(!link.over_udp());
        assert!(events.next().await.is_none());
    }

    /// SRV-199: offered UDP that never answers, as behind a firewall, leaves
    /// the audio on the call socket. It tries for 2 s, waits 30, and tries
    /// again, and a later try that's answered moves it.
    #[tokio::test(flavor = "multi_thread")]
    async fn stays_on_the_call_socket_while_udp_is_blocked() {
        let mut server = fake_with(true, Some(UdpMode::Blocked)).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = server.join(&remote, FAST);
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        let joined = Instant::now();

        // On the call socket while it tries, and after.
        assert!(link.send_audio(frame(1)));
        assert_eq!(server.heard().await, (Came::Socket, frame(1)));
        tokio::time::sleep_until(joined + FAST.try_for + SLACK).await;
        assert!(!link.over_udp());
        assert!(link.send_audio(frame(2)));
        assert_eq!(server.heard().await, (Came::Socket, frame(2)));
        assert_eq!(hears(&mut events).await, (5, 1));
        assert_eq!(hears(&mut events).await, (5, 2));

        let first = server.probes();
        assert!(first.len() >= 5, "{} tries", first.len());
        assert!(first.iter().all(|probe| probe.kind == ProbeKind::Try));
        let last = first.last().unwrap().at;
        until(|| server.probes().len() > first.len()).await;
        let again = server.probes()[first.len()];
        assert_eq!(again.kind, ProbeKind::Try);
        let waited = again.at - last;
        assert!(
            waited >= FAST.retry - SLACK && waited <= FAST.retry + FAST.try_for + SLACK * 5,
            "tried again after {waited:?}"
        );
        assert!(!link.over_udp());

        // Answered at last: the audio moves.
        server.set_udp(UdpMode::Answer);
        until(|| link.over_udp()).await;
        assert!(link.send_audio(frame(3)));
        assert_eq!(server.heard().await, (Came::Udp(server.tickets()[0]), frame(3)));
        assert_eq!(*server.joins.lock().unwrap(), ["p1"]);
    }

    /// SRV-199: on UDP, 3 s with nothing from the server takes the audio
    /// back to the call socket, still in the call, saying `try` so the
    /// server sends there too; 30 s later it tries UDP again.
    #[tokio::test(flavor = "multi_thread")]
    async fn goes_back_to_the_call_socket_when_udp_goes_quiet_and_tries_again_later() {
        let mut server = fake_with(true, Some(UdpMode::Answer)).await;
        let (remote, _events) = connected(&server.url).await;
        let (link, mut events) = server.join(&remote, FAST);
        assert_eq!(next(&mut events).await, CallLinkEvent::Joined(3));
        until(|| link.over_udp()).await;
        let ticket = server.tickets()[0];
        assert!(link.send_audio(frame(1)));
        assert_eq!(server.heard().await, (Came::Udp(ticket), frame(1)));
        assert_eq!(hears(&mut events).await, (5, 1));

        server.set_udp(UdpMode::Blocked);
        let quiet = Instant::now();
        let took = until(|| !link.over_udp()).await;
        // Its last answer came at most one `on` before.
        assert!(took >= FAST.silence - FAST.probe_every - SLACK, "back after {took:?}");
        let back = Instant::now();
        until(|| {
            server
                .probes()
                .iter()
                .any(|probe| probe.at > quiet && probe.kind == ProbeKind::Try)
        })
        .await;

        // Still in the call, its audio on the call socket.
        assert!(link.send_audio(frame(2)));
        assert_eq!(server.heard().await, (Came::Socket, frame(2)));
        assert_eq!(hears(&mut events).await, (5, 2));
        assert_eq!(*server.joins.lock().unwrap(), ["p1"]);

        // UDP comes back, and it moves there again, but only once it's time
        // to try.
        server.set_udp(UdpMode::Answer);
        until(|| link.over_udp()).await;
        let after = back.elapsed();
        assert!(after >= FAST.retry - SLACK, "on UDP again after {after:?}");
        assert!(link.send_audio(frame(3)));
        assert_eq!(server.heard().await, (Came::Udp(ticket), frame(3)));
        assert_eq!(hears(&mut events).await, (5, 3));

        // Never out of the call all along.
        assert_eq!(*server.joins.lock().unwrap(), ["p1"]);
        assert_eq!(events.try_next(), None);
        link.leave();
        assert_eq!(next(&mut events).await, CallLinkEvent::Ended(CallEnd::Left));
    }
}
