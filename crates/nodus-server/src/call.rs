//! A board's call (SRV-187…SRV-193): one live audio call per project, on a
//! socket of its own (`/api/call`), which the server only forwards.
//!
//! - A call socket is in one call at a time, named by its token as presence
//!   names connections (SRV-180). It stays in until it leaves or
//!   disconnects, whatever board its main socket is on.
//! - A member is in a call on one device: another of theirs joining takes
//!   the earlier one out. A dev token's connections are each their own.
//! - Audio frames go to everyone else in the call as they came, with the
//!   sender's slot written in, never decoded. Each socket's audio waits in a
//!   queue of its own that drops the oldest frame when it's full, and goes
//!   out through a writer of its own, apart from the main socket's: a slow
//!   listener holds up nobody, and board traffic never sits in front of
//!   audio.
//! - Whenever a project's call changes, everyone watching the project hears
//!   `ev:call` on the main socket, through the core's events. That includes
//!   someone's voice prompt starting or stopping, which their app says on
//!   its call socket.
//! - The audio can go over UDP instead, on the server's port (SRV-194…199).
//!   `joined` gives each socket a ticket its datagrams start with. An app
//!   whose datagrams arrive, and that says it hears over UDP, gets the
//!   call's audio there; any other gets it on its call socket, so a call can
//!   mix the two. The queue that drops the oldest is the same either way.

use std::collections::{HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use indexmap::IndexMap;
use nodus_core::Nodus;
use nodus_domain::{CallPerson, CallRoster, Event};
use nodus_wire::call_socket::{
    CALL_FULL, Datagram, MAX_CALL_FRAME, MAX_DATAGRAM, ProbeKind, SLOT_AT, TICKET_LEN, Ticket, UDP_SILENCE, UdpOffer,
    datagram, read_datagram,
};
use nodus_wire::{CALL_LIMIT, CallControl, CallReply};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpStream, UdpSocket};
use tokio::sync::{Notify, watch};
use tokio::time::Instant;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Bytes, Error as WsError, Message};

use crate::listener::{BoardMachine, Closer, Gate};
use crate::presence::{Identity, Presences};

/// Audio frames that may wait to go out on one socket, about a second of
/// one person talking. Past that the oldest goes.
const AUDIO_QUEUE: usize = 50;
/// Replies that may wait unread. Past that the app has stopped reading,
/// and is let go.
const REPLY_QUEUE: usize = 32;
/// The kernel's send buffer for a call socket: room for a full call's audio
/// over a slow path, and small enough that a stalled listener's backlog
/// waits in the queue that drops the oldest rather than in the kernel. Set
/// through libc, so only on Unix, where servers run.
#[cfg(unix)]
const SEND_BUFFER: usize = 32 * 1024;
/// How long the last frames and the close get once the socket ends.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

/// Every call socket, and the calls they're in.
pub(crate) struct Calls {
    state: Mutex<State>,
    presences: Arc<Presences>,
    /// Puts an `ev:call` on its way to the main sockets.
    emit: Box<dyn Fn(Event) + Send + Sync>,
}

#[derive(Default)]
struct State {
    /// By connection, in a call or not.
    lines: HashMap<u64, Line>,
    /// By project, while anyone's in it.
    calls: HashMap<String, Call>,
    /// The UDP port `joined` offers, once the server listens for UDP
    /// (SRV-194).
    udp_port: Option<u16>,
    /// Whose each ticket is, while that socket is in a call.
    tickets: HashMap<Ticket, u64>,
}

/// One call socket.
struct Line {
    who: Identity,
    /// Its member, so another of their devices takes over from it; none for
    /// a dev token.
    member: Option<u64>,
    out: Arc<Outbox>,
    /// The call it's in, and its slot there.
    call: Option<(String, u8)>,
    /// Its datagrams' ticket, while it's in a call and UDP is offered.
    ticket: Option<Ticket>,
    /// Its app says a voice prompt is recording (`prompting`).
    prompting: bool,
}

#[derive(Default)]
struct Call {
    /// Who's in it, by connection, in the order they joined, with their slots.
    people: IndexMap<u64, u8>,
    /// What everyone watching the project heard last.
    told: Option<CallRoster>,
}

impl Calls {
    /// The registry, telling the calls' watchers whenever someone in a call
    /// moves to another board, for as long as it lives. `emit` sends an
    /// event to every main socket that gets it.
    pub(crate) fn start(presences: Arc<Presences>, emit: impl Fn(Event) + Send + Sync + 'static) -> Arc<Self> {
        let moves = presences.moves();
        let calls = Arc::new(Self {
            state: Mutex::default(),
            presences,
            emit: Box::new(emit),
        });
        tokio::spawn(follow_boards(Arc::downgrade(&calls), moves));
        calls
    }

    /// A call socket, in no call yet.
    fn connect(&self, connection: u64, who: Identity, member: Option<u64>, out: Arc<Outbox>) {
        let line = Line {
            who,
            member,
            out,
            call: None,
            ticket: None,
            prompting: false,
        };
        self.lock().lines.insert(connection, line);
    }

    /// `join { project }`: into the project's call, out of any other. Its
    /// member's other device in a call comes out (SRV-189), and a full call
    /// lets nobody else in (SRV-191).
    fn join(&self, connection: u64, project: &str) {
        let mut state = self.lock();
        let Some(line) = state.lines.get(&connection) else {
            return;
        };
        let (member, out) = (line.member, Arc::clone(&line.out));
        if let Some((now, slot)) = &line.call
            && now == project
        {
            out.reply(&CallReply::Joined {
                project: project.to_owned(),
                slot: *slot,
                udp: offer(&state, line.ticket),
            });
            return;
        }
        let others: Vec<u64> = state
            .lines
            .iter()
            .filter(|&(&other, line)| {
                other != connection && member.is_some() && line.member == member && line.call.is_some()
            })
            .map(|(&other, _)| other)
            .collect();
        let full = state
            .calls
            .get(project)
            .is_some_and(|call| call.people.keys().filter(|in_it| !others.contains(in_it)).count() >= CALL_LIMIT);
        if full {
            out.reply(&CallReply::Refused {
                project: project.to_owned(),
                message: CALL_FULL.to_owned(),
            });
            return;
        }
        // The calls that changed, each told once.
        let mut changed: Vec<String> = Vec::new();
        for other in others {
            if let Some(left) = take_out(&mut state, other) {
                state.lines[&other].out.reply(&CallReply::Left {
                    project: left.clone(),
                    other_device: true,
                });
                changed.push(left);
            }
        }
        if let Some(left) = take_out(&mut state, connection) {
            out.reply(&CallReply::Left {
                project: left.clone(),
                other_device: false,
            });
            changed.push(left);
        }
        let call = state.calls.entry(project.to_owned()).or_default();
        let slot = (0..CALL_LIMIT as u8)
            .find(|slot| !call.people.values().any(|taken| taken == slot))
            .expect("a call with room has a free slot");
        call.people.insert(connection, slot);
        // SRV-195: a ticket of its own for this stay in the call.
        let ticket = state.udp_port.map(|_| new_ticket(&state.tickets));
        if let Some(ticket) = ticket {
            state.tickets.insert(ticket, connection);
        }
        if let Some(line) = state.lines.get_mut(&connection) {
            line.call = Some((project.to_owned(), slot));
            line.ticket = ticket;
        }
        out.reply(&CallReply::Joined {
            project: project.to_owned(),
            slot,
            udp: offer(&state, ticket),
        });
        changed.push(project.to_owned());
        for (at, project) in changed.iter().enumerate() {
            if !changed[..at].contains(project) {
                self.tell(&mut state, project);
            }
        }
    }

    /// `leave`: out of the call it's in.
    fn leave(&self, connection: u64) {
        let mut state = self.lock();
        if let Some(left) = take_out(&mut state, connection) {
            state.lines[&connection].out.reply(&CallReply::Left {
                project: left.clone(),
                other_device: false,
            });
            self.tell(&mut state, &left);
        }
    }

    /// `prompting { on }`: its app's voice prompt started or stopped. The
    /// call it's in, if any, tells its watchers.
    fn prompting(&self, connection: u64, on: bool) {
        let mut state = self.lock();
        let Some(line) = state.lines.get_mut(&connection) else {
            return;
        };
        if std::mem::replace(&mut line.prompting, on) == on {
            return;
        }
        if let Some((project, _)) = line.call.clone() {
            self.tell(&mut state, &project);
        }
    }

    /// The socket has gone: out of its call at once.
    fn disconnect(&self, connection: u64) {
        let mut state = self.lock();
        let left = take_out(&mut state, connection);
        state.lines.remove(&connection);
        if let Some(left) = left {
            self.tell(&mut state, &left);
        }
    }

    /// An audio frame on `from`'s call socket: to everyone else in its
    /// call, with its slot written in. Its app sends there, so it hears
    /// there too from now on (SRV-197).
    fn audio(&self, from: u64, frame: &[u8]) {
        let state = self.lock();
        if let Some(line) = state.lines.get(&from) {
            line.out.off_udp();
        }
        forward(&state, from, frame);
    }

    /// Takes the calls' datagrams on `socket` (SRV-194) for as long as the
    /// registry lives. The server listens for UDP at each address it
    /// listens on, on the same port number, so the first socket's port is
    /// the one `joined` offers.
    pub(crate) fn listen_udp(self: &Arc<Self>, socket: UdpSocket) {
        if let Ok(address) = socket.local_addr() {
            self.lock().udp_port.get_or_insert(address.port());
        }
        tokio::spawn(receive(Arc::downgrade(self), Arc::new(socket)));
    }

    /// A datagram from `from`, in on `via` (SRV-195…SRV-197): audio goes on
    /// as the call socket's does, and a probe gets an answer, which this
    /// gives to send back. Either says where the ticket's app takes UDP.
    /// Nothing, for a datagram too big or too short, or whose ticket isn't
    /// a socket's in a call.
    fn datagram(&self, via: &Arc<UdpSocket>, from: SocketAddr, bytes: &[u8]) -> Option<Vec<u8>> {
        let (ticket, carried) = read_datagram(bytes)?;
        let state = self.lock();
        let &connection = state.tickets.get(&ticket)?;
        let line = state.lines.get(&connection)?;
        match carried {
            Datagram::Audio(frame) => {
                line.out.heard_over_udp(ticket, via, from, true);
                forward(&state, connection, frame);
                None
            }
            Datagram::Probe(probe) if probe.kind != ProbeKind::Answer => {
                let on = probe.kind == ProbeKind::On;
                line.out.heard_over_udp(ticket, via, from, on);
                Some(datagram(&ticket, &probe.answer().body()))
            }
            // The server's own kind.
            Datagram::Probe(_) => None,
        }
    }

    /// Who's in the project's call, as its watchers last heard; nobody,
    /// for a project whose call is empty. What a socket gets as it starts
    /// watching the project (SRV-192).
    pub(crate) fn roster(&self, project: &str) -> CallRoster {
        let state = self.lock();
        let told = state.calls.get(project).and_then(|call| call.told.clone());
        told.unwrap_or_else(|| CallRoster {
            project: project.to_owned(),
            people: Vec::new(),
        })
    }

    /// Tells the project's watchers who's in its call now. A call nobody's
    /// in is forgotten.
    fn tell(&self, state: &mut State, project: &str) {
        let roster = roster(state, &self.presences, project);
        if roster.people.is_empty() {
            state.calls.remove(project);
        } else if let Some(call) = state.calls.get_mut(project) {
            call.told = Some(roster.clone());
        }
        (self.emit)(Event::Call(roster));
    }

    /// Someone moved between boards: each call whose people are now
    /// somewhere else tells its watchers.
    fn boards_moved(&self) {
        let mut state = self.lock();
        let projects: Vec<String> = state.calls.keys().cloned().collect();
        for project in projects {
            let roster = roster(&state, &self.presences, &project);
            if state.calls.get(&project).and_then(|call| call.told.as_ref()) != Some(&roster) {
                self.tell(&mut state, &project);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Takes the connection out of its call: that call's project. Its ticket
/// ends with it (SRV-195).
fn take_out(state: &mut State, connection: u64) -> Option<String> {
    let line = state.lines.get_mut(&connection)?;
    let (project, _) = line.call.take()?;
    if let Some(ticket) = line.ticket.take() {
        state.tickets.remove(&ticket);
    }
    line.out.end_udp();
    if let Some(call) = state.calls.get_mut(&project) {
        call.people.shift_remove(&connection);
    }
    Some(project)
}

/// A frame from `from`, however it came: to everyone else in its call,
/// with its slot written in, each to be sent the way its app hears.
/// Nothing, from a socket in no call, or a frame too short to have a slot.
fn forward(state: &State, from: u64, frame: &[u8]) {
    if frame.len() <= SLOT_AT {
        return;
    }
    let Some((project, slot)) = state.lines.get(&from).and_then(|line| line.call.as_ref()) else {
        return;
    };
    let Some(call) = state.calls.get(project) else { return };
    let mut stamped = frame.to_vec();
    stamped[SLOT_AT] = *slot;
    let stamped = Bytes::from(stamped);
    for to in call.people.keys().filter(|&&to| to != from) {
        if let Some(line) = state.lines.get(to) {
            line.out.audio(stamped.clone());
        }
    }
}

/// `joined`'s UDP offer for a socket with `ticket`, once the server
/// listens for UDP.
fn offer(state: &State, ticket: Option<Ticket>) -> Option<UdpOffer> {
    Some(UdpOffer {
        port: state.udp_port?,
        ticket: ticket?,
    })
}

/// A random ticket no socket has.
fn new_ticket(taken: &HashMap<Ticket, u64>) -> Ticket {
    loop {
        let mut bytes = [0; TICKET_LEN];
        getrandom::fill(&mut bytes).expect("the system has randomness");
        let ticket = Ticket(bytes);
        if !taken.contains_key(&ticket) {
            return ticket;
        }
    }
}

/// Takes datagrams on `socket` until the calls are gone, answering each
/// probe from the socket it came in on.
async fn receive(calls: Weak<Calls>, socket: Arc<UdpSocket>) {
    // A byte over the most a datagram may be, so a bigger one shows as too
    // big rather than cut to fit.
    let mut buffer = vec![0; MAX_DATAGRAM + 1];
    loop {
        let (length, from) = match socket.recv_from(&mut buffer).await {
            Ok(received) => received,
            // An earlier answer's ICMP error, which Windows hands to the
            // next read.
            Err(err) if matches!(err.kind(), ErrorKind::ConnectionReset | ErrorKind::ConnectionRefused) => continue,
            // A datagram too big for the buffer, on Windows, or worse.
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(10)).await;
                continue;
            }
        };
        let Some(calls) = calls.upgrade() else { return };
        if let Some(answer) = calls.datagram(&socket, from, &buffer[..length]) {
            // An answer lost is as good as late: the app probes again.
            let _ = socket.try_send_to(&answer, from);
        }
    }
}

/// Who's in the project's call, in the order they joined, and the board
/// each one's app is on (SRV-180).
fn roster(state: &State, presences: &Presences, project: &str) -> CallRoster {
    let people = state.calls.get(project).map_or_else(Vec::new, |call| {
        call.people
            .iter()
            .filter_map(|(connection, &slot)| {
                let line = state.lines.get(connection)?;
                let who = &line.who;
                Some(CallPerson {
                    login: who.login.clone(),
                    device: who.device.clone(),
                    slot,
                    board: presences.board_of(who),
                    prompting: line.prompting,
                })
            })
            .collect()
    });
    CallRoster {
        project: project.to_owned(),
        people,
    }
}

async fn follow_boards(calls: Weak<Calls>, mut moves: watch::Receiver<()>) {
    while moves.changed().await.is_ok() {
        let Some(calls) = calls.upgrade() else { return };
        calls.boards_moved();
    }
}

/// What goes out to one call socket's app: replies, which are never
/// dropped, and the newest [`AUDIO_QUEUE`] audio frames, on the socket or
/// over UDP.
struct Outbox {
    queue: Mutex<Queue>,
    ready: Notify,
    /// Ends the socket, saying why.
    stop: watch::Sender<Option<CloseFrame>>,
    /// Where its app takes UDP, once a datagram with its ticket came.
    udp: Mutex<Option<UdpRoute>>,
}

/// Where one app takes the call's audio over UDP (SRV-195, SRV-197).
#[derive(Clone)]
struct UdpRoute {
    ticket: Ticket,
    /// The server's socket its latest datagram came in on, and where from.
    socket: Arc<UdpSocket>,
    to: SocketAddr,
    /// When it last sent audio or said `on`: it hears over UDP until
    /// [`UDP_SILENCE`] after that.
    on: Option<Instant>,
}

impl UdpRoute {
    /// Whether its app hears over UDP now.
    fn is_on(&self) -> bool {
        self.on.is_some_and(|at| at.elapsed() < UDP_SILENCE)
    }
}

#[derive(Default)]
struct Queue {
    replies: VecDeque<String>,
    audio: VecDeque<Bytes>,
    /// The last frame, once the socket ends.
    close: Option<Option<CloseFrame>>,
}

/// The next thing for the writer.
enum Next {
    Frame(Message),
    /// An audio frame, with the app's ticket before it, to send from the
    /// socket to the address.
    Datagram(Arc<UdpSocket>, SocketAddr, Vec<u8>),
    Close(Option<CloseFrame>),
}

impl Outbox {
    fn new(stop: watch::Sender<Option<CloseFrame>>) -> Self {
        Self {
            queue: Mutex::default(),
            ready: Notify::new(),
            stop,
            udp: Mutex::default(),
        }
    }

    /// A datagram with its ticket came in on `via` from `from`: its app
    /// takes UDP there. With `on`, audio or an `on` probe, it hears the call
    /// that way from now on; without, a `try`, it hears on its socket.
    fn heard_over_udp(&self, ticket: Ticket, via: &Arc<UdpSocket>, from: SocketAddr, on: bool) {
        *self.route() = Some(UdpRoute {
            ticket,
            socket: Arc::clone(via),
            to: from,
            on: on.then(Instant::now),
        });
    }

    /// Its app sent audio on its socket: it hears there from now on.
    fn off_udp(&self) {
        if let Some(route) = self.route().as_mut() {
            route.on = None;
        }
    }

    /// Out of the call: its ticket has ended.
    fn end_udp(&self) {
        *self.route() = None;
    }

    /// Where its app hears over UDP now; none while it hears on its socket.
    fn udp_now(&self) -> Option<UdpRoute> {
        self.route().as_ref().filter(|route| route.is_on()).cloned()
    }

    fn route(&self) -> MutexGuard<'_, Option<UdpRoute>> {
        self.udp.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues an audio frame, dropping the oldest when the queue is full.
    fn audio(&self, frame: Bytes) {
        let mut queue = self.lock();
        if queue.audio.len() >= AUDIO_QUEUE {
            queue.audio.pop_front();
        }
        queue.audio.push_back(frame);
        drop(queue);
        self.ready.notify_one();
    }

    /// Queues a reply; an app that has left too many unread is let go.
    fn reply(&self, reply: &CallReply) {
        let mut queue = self.lock();
        if queue.replies.len() >= REPLY_QUEUE {
            drop(queue);
            self.stop.send_replace(Some(CloseFrame {
                code: CloseCode::Again,
                reason: "Fell behind; reconnect".into(),
            }));
            return;
        }
        queue.replies.push_back(reply.to_text());
        drop(queue);
        self.ready.notify_one();
    }

    /// The last frame: what's queued goes first.
    fn close(&self, frame: Option<CloseFrame>) {
        self.lock().close = Some(frame);
        self.ready.notify_one();
    }

    /// Replies first, then audio, each frame the way its app hears now,
    /// then the close; waits while there's none.
    async fn next(&self) -> Next {
        loop {
            let audio = {
                let mut queue = self.lock();
                if let Some(reply) = queue.replies.pop_front() {
                    return Next::Frame(Message::text(reply));
                }
                let audio = queue.audio.pop_front();
                if audio.is_none()
                    && let Some(frame) = queue.close.take()
                {
                    return Next::Close(frame);
                }
                audio
            };
            match audio {
                Some(audio) => {
                    return match self.udp_now() {
                        Some(route) => Next::Datagram(route.socket, route.to, datagram(&route.ticket, &audio)),
                        None => Next::Frame(Message::Binary(audio)),
                    };
                }
                None => self.ready.notified().await,
            }
        }
    }

    fn is_empty(&self) -> bool {
        let queue = self.lock();
        queue.replies.is_empty() && queue.audio.is_empty()
    }

    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `GET /api/call` once upgraded. A plain TCP connection sends each frame
/// at once and keeps a small send buffer (SRV-188).
pub(crate) async fn serve_upgraded<G: Gate>(machine: Arc<BoardMachine<G>>, upgraded: Upgraded, who: G::Who) {
    // SRV-188: a bigger frame is an error, which closes the socket, and a
    // frame goes to the kernel as it's written.
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_CALL_FRAME))
        .max_frame_size(Some(MAX_CALL_FRAME))
        .write_buffer_size(0);
    match upgraded.downcast::<TokioIo<TcpStream>>() {
        Ok(parts) => {
            let stream = parts.io.into_inner();
            tune(&stream);
            let read = parts.read_buf.to_vec();
            let socket = WebSocketStream::from_partially_read(stream, read, Role::Server, Some(config)).await;
            serve(machine, socket, who).await;
        }
        Err(upgraded) => {
            let socket = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
            serve(machine, socket, who).await;
        }
    }
}

/// No waiting to fill a segment, and a send buffer of [`SEND_BUFFER`].
fn tune(stream: &TcpStream) {
    let _ = stream.set_nodelay(true);
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        let size = SEND_BUFFER as libc::c_int;
        // SAFETY: the socket is open for as long as `stream` lives, and the
        // option is an int, passed with its size.
        unsafe {
            libc::setsockopt(
                stream.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_SNDBUF,
                (&raw const size).cast(),
                size_of::<libc::c_int>() as libc::socklen_t,
            );
        }
    }
}

/// Serves one call socket, made with `who`'s token, until either side
/// closes it, or the gate does: on a server, when its device is revoked or
/// its member removed (SRV-042).
async fn serve<G, S>(machine: Arc<BoardMachine<G>>, socket: WebSocketStream<S>, who: G::Who)
where
    G: Gate,
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sink, mut frames) = socket.split();
    let (stop, mut stopped) = watch::channel(None);
    let connection = machine.connection();
    machine.gate.connected(connection, &who, Closer(stop.clone()));
    let Some(identity) = machine.gate.identity(&who, connection) else {
        machine.gate.disconnected(connection);
        return;
    };
    let member = machine.gate.member(&who);
    let out = Arc::new(Outbox::new(stop));
    machine.calls.connect(connection, identity, member, Arc::clone(&out));
    let writer = tokio::spawn(write(sink, Arc::clone(&out)));

    let mut close = None;
    loop {
        let message = tokio::select! {
            message = frames.next() => message,
            _ = stopped.changed() => {
                close = stopped.borrow().clone();
                break;
            }
        };
        match message {
            Some(Ok(Message::Binary(frame))) => machine.calls.audio(connection, &frame),
            Some(Ok(Message::Text(text))) => match CallControl::read(text.as_str()) {
                Some(CallControl::Join { project }) => {
                    if has_project(&machine.core, &project).await {
                        machine.calls.join(connection, &project);
                    } else {
                        out.reply(&CallReply::Refused {
                            message: format!("Unknown project {project}"),
                            project,
                        });
                    }
                }
                Some(CallControl::Leave {}) => machine.calls.leave(connection),
                Some(CallControl::Prompting { on }) => machine.calls.prompting(connection, on),
                // A newer app's.
                None => {}
            },
            Some(Ok(Message::Close(_))) | None => break,
            Some(Err(WsError::Capacity(_))) => {
                close = Some(CloseFrame {
                    code: CloseCode::Size,
                    reason: "Frames are at most 4 KB".into(),
                });
                break;
            }
            Some(Err(_)) => break,
            // Pings are answered as they're read.
            Some(Ok(_)) => {}
        }
    }

    machine.gate.disconnected(connection);
    machine.calls.disconnect(connection);
    out.close(close);
    let writing = writer.abort_handle();
    if tokio::time::timeout(CLOSE_GRACE, writer).await.is_err() {
        writing.abort();
    }
}

/// Whether the core has the project.
async fn has_project(core: &Nodus, project: &str) -> bool {
    core.projects().list().await.iter().any(|p| p.id == project)
}

/// Sends what the outbox gives until the last frame, flushing whenever
/// nothing waits.
async fn write<S>(mut sink: SplitSink<WebSocketStream<S>, Message>, out: Arc<Outbox>)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    loop {
        let sent = match out.next().await {
            Next::Frame(message) => sink.feed(message).await,
            Next::Datagram(socket, to, datagram) => {
                // Lost on the way is as good as late: the app's jitter
                // buffer covers it.
                let _ = socket.send_to(&datagram, to).await;
                Ok(())
            }
            Next::Close(frame) => {
                let _ = sink.send(Message::Close(frame)).await;
                break;
            }
        };
        if sent.is_err() || (out.is_empty() && sink.flush().await.is_err()) {
            break;
        }
    }
    let _ = sink.close().await;
}

#[cfg(test)]
mod tests {
    use nodus_wire::PresenceFrame;

    use super::*;

    fn who(login: &str, device: &str) -> Identity {
        Identity {
            login: login.into(),
            device: device.into(),
        }
    }

    struct Fixture {
        calls: Arc<Calls>,
        presences: Arc<Presences>,
        told: Arc<Mutex<Vec<CallRoster>>>,
    }

    impl Fixture {
        fn new() -> Self {
            let presences = Presences::start();
            let told = Arc::new(Mutex::new(Vec::new()));
            let kept = Arc::clone(&told);
            let calls = Calls::start(Arc::clone(&presences), move |event| {
                if let Event::Call(roster) = event {
                    kept.lock().unwrap().push(roster);
                }
            });
            Self { calls, presences, told }
        }

        /// A call socket for `login` on `device`, as member `member`.
        fn line(&self, connection: u64, login: &str, device: &str, member: Option<u64>) -> Arc<Outbox> {
            let out = Arc::new(Outbox::new(watch::channel(None).0));
            self.calls
                .connect(connection, who(login, device), member, Arc::clone(&out));
            out
        }

        /// The rosters told since the last look.
        fn told(&self) -> Vec<CallRoster> {
            std::mem::take(&mut *self.told.lock().unwrap())
        }
    }

    /// Who's in a roster, as `login@slot`.
    fn people(roster: &CallRoster) -> Vec<String> {
        roster
            .people
            .iter()
            .map(|p| format!("{}@{}", p.login, p.slot))
            .collect()
    }

    /// Everything queued, without waiting.
    fn queued(out: &Outbox) -> Vec<Message> {
        let mut frames = Vec::new();
        let mut queue = out.lock();
        frames.extend(queue.replies.drain(..).map(Message::text));
        frames.extend(queue.audio.drain(..).map(Message::Binary));
        frames
    }

    fn replies(out: &Outbox) -> Vec<CallReply> {
        queued(out)
            .into_iter()
            .filter_map(|m| match m {
                Message::Text(text) => CallReply::read(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn audio(out: &Outbox) -> Vec<Vec<u8>> {
        queued(out)
            .into_iter()
            .filter_map(|m| match m {
                Message::Binary(frame) => Some(frame.to_vec()),
                _ => None,
            })
            .collect()
    }

    fn joined(project: &str, slot: u8) -> CallReply {
        CallReply::Joined {
            project: project.into(),
            slot,
            udp: None,
        }
    }

    #[tokio::test]
    async fn the_outbox_keeps_the_newest_frames_and_every_reply() {
        let out = Outbox::new(watch::channel(None).0);
        for i in 0..AUDIO_QUEUE + 10 {
            out.audio(Bytes::from(vec![1, 0, i as u8]));
        }
        out.reply(&joined("p1", 0));
        out.close(None);
        let mut frames = Vec::new();
        while let Next::Frame(frame) = out.next().await {
            frames.push(frame);
        }
        // The reply jumps the audio, and the ten oldest frames are gone.
        assert_eq!(frames.len(), 1 + AUDIO_QUEUE);
        assert!(matches!(&frames[0], Message::Text(_)));
        assert_eq!(frames[1], Message::Binary(Bytes::from(vec![1, 0, 10])));
        assert_eq!(
            frames[AUDIO_QUEUE],
            Message::Binary(Bytes::from(vec![1, 0, (AUDIO_QUEUE + 9) as u8]))
        );
    }

    #[tokio::test]
    async fn an_app_that_reads_no_replies_is_let_go() {
        let (stop, stopped) = watch::channel(None);
        let out = Outbox::new(stop);
        for _ in 0..REPLY_QUEUE {
            out.reply(&joined("p1", 0));
        }
        assert!(stopped.borrow().is_none());
        out.reply(&joined("p1", 0));
        assert_eq!(stopped.borrow().as_ref().map(|f| f.code), Some(CloseCode::Again));
    }

    #[tokio::test]
    async fn frames_go_to_the_others_in_the_call_with_the_senders_slot() {
        let f = Fixture::new();
        let octo = f.line(1, "octo", "d-octo", Some(1));
        let alice = f.line(2, "alice", "d-alice", Some(2));
        let bob = f.line(3, "bob", "d-bob", Some(3));
        f.calls.join(1, "p1");
        f.calls.join(2, "p1");
        f.calls.join(3, "p2");
        assert_eq!(replies(&octo), [joined("p1", 0)]);
        assert_eq!(replies(&alice), [joined("p1", 1)]);
        assert_eq!(replies(&bob), [joined("p2", 0)]);
        let told = f.told();
        assert_eq!(
            told.iter().map(people).collect::<Vec<_>>(),
            [vec!["octo@0"], vec!["octo@0", "alice@1"], vec!["bob@0"]]
        );

        // Whatever slot the sender says, the frame carries its own.
        f.calls.audio(2, &[1, 7, 0, 42]);
        assert_eq!(audio(&octo), [vec![1, 1, 0, 42]]);
        assert!(audio(&alice).is_empty());
        assert!(audio(&bob).is_empty());
        // Too short to have a slot, and from no call: nowhere.
        f.calls.audio(1, &[1]);
        f.calls.audio(9, &[1, 0, 1]);
        assert!(audio(&alice).is_empty());
    }

    #[tokio::test]
    async fn a_call_holds_eight() {
        let f = Fixture::new();
        let lines: Vec<_> = (0..=CALL_LIMIT as u64)
            .map(|n| f.line(n, "dev", &format!("dev-{n}"), None))
            .collect();
        for n in 0..=CALL_LIMIT as u64 {
            f.calls.join(n, "p1");
        }
        assert_eq!(replies(&lines[7]), [joined("p1", 7)]);
        assert_eq!(
            replies(&lines[8]),
            [CallReply::Refused {
                project: "p1".into(),
                message: CALL_FULL.into()
            }]
        );
        // A slot that's freed is the next one taken.
        f.calls.leave(3);
        f.calls.join(8, "p1");
        assert_eq!(replies(&lines[8]), [joined("p1", 3)]);
        assert_eq!(f.told().last().unwrap().people.len(), CALL_LIMIT);
    }

    #[tokio::test]
    async fn leaving_moving_and_another_device() {
        let f = Fixture::new();
        let octo = f.line(1, "octo", "d-octo", Some(1));
        let alice = f.line(2, "alice", "d-alice", Some(2));
        let octo_phone = f.line(3, "octo", "d-octo-2", Some(1));
        f.calls.join(1, "p1");
        f.calls.join(2, "p1");
        f.told();
        replies(&octo);
        replies(&alice);

        // Octo's other device takes over, at the slot that was freed.
        f.calls.join(3, "p1");
        assert_eq!(
            replies(&octo),
            [CallReply::Left {
                project: "p1".into(),
                other_device: true
            }]
        );
        assert_eq!(replies(&octo_phone), [joined("p1", 0)]);
        let told = f.told();
        assert_eq!(told.len(), 1, "one change, told once");
        assert_eq!(people(&told[0]), ["alice@1", "octo@0"]);
        assert_eq!(told[0].people[1].device, "d-octo-2");
        f.calls.audio(1, &[1, 0, 9]);
        assert!(audio(&alice).is_empty(), "the old device is out");

        // Joining another call leaves this one first.
        f.calls.join(2, "p2");
        assert_eq!(
            replies(&alice),
            [
                CallReply::Left {
                    project: "p1".into(),
                    other_device: false
                },
                joined("p2", 0)
            ]
        );
        assert_eq!(
            f.told().iter().map(people).collect::<Vec<_>>(),
            [vec!["octo@0"], vec!["alice@0"]]
        );
        // Joining the call it's in changes nothing.
        f.calls.join(2, "p2");
        assert_eq!(replies(&alice), [joined("p2", 0)]);
        assert!(f.told().is_empty());

        // Leaving, then going: each call that empties is told so, and gone.
        f.calls.leave(2);
        f.calls.disconnect(3);
        let told = f.told();
        assert_eq!(
            told.iter()
                .map(|r| (r.project.as_str(), r.people.len()))
                .collect::<Vec<_>>(),
            [("p2", 0), ("p1", 0)]
        );
        assert!(f.calls.lock().calls.is_empty());
        assert_eq!(f.calls.roster("p1").people, []);
    }

    #[tokio::test]
    async fn the_roster_says_which_board_each_one_is_on() {
        let f = Fixture::new();
        let _octo = f.line(1, "octo", "d-octo", Some(1));
        f.calls.join(1, "p1");
        assert_eq!(f.told()[0].people[0].board, None);
        // Octo's main socket (another connection, the same device) opens p2.
        f.presences.connect(10);
        f.presences.frame(
            10,
            who("octo", "d-octo"),
            PresenceFrame {
                project: Some("p2".into()),
                cursor: None,
                viewport: None,
            },
        );
        let deadline = Instant::now() + Duration::from_secs(5);
        let told = loop {
            let told = f.told();
            if !told.is_empty() {
                break told;
            }
            assert!(Instant::now() < deadline, "never told");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].people[0].board.as_deref(), Some("p2"));
        assert_eq!(f.calls.roster("p1"), told[0]);
        // Another device of Octo's on a board isn't where this one is.
        f.presences.connect(11);
        f.presences.frame(
            11,
            who("octo", "d-octo-2"),
            PresenceFrame {
                project: Some("p3".into()),
                cursor: None,
                viewport: None,
            },
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(f.told().is_empty());
    }

    /// What goes out to an app next: a frame on its socket, or a datagram
    /// and where to.
    async fn sent(out: &Outbox) -> Result<Vec<u8>, (SocketAddr, Vec<u8>)> {
        match out.next().await {
            Next::Frame(Message::Binary(frame)) => Ok(frame.to_vec()),
            Next::Datagram(_, to, datagram) => Err((to, datagram)),
            Next::Frame(_) | Next::Close(_) => panic!("not audio"),
        }
    }

    fn probe(kind: ProbeKind) -> [u8; nodus_wire::call_socket::PROBE_LEN] {
        nodus_wire::call_socket::Probe {
            kind,
            seq: 1,
            sent_us: 2,
        }
        .body()
    }

    /// SRV-195…SRV-197, on the test's own clock: an app hears over UDP from
    /// its first audio or `on`, until it's quiet for [`UDP_SILENCE`], says
    /// `try` or sends on its socket; and its ticket ends as it leaves.
    #[tokio::test(start_paused = true)]
    async fn an_app_hears_over_udp_until_it_goes_quiet() {
        let f = Fixture::new();
        f.calls.lock().udp_port = Some(7420);
        let via = Arc::new(UdpSocket::bind("127.0.0.1:0").await.unwrap());
        let app: SocketAddr = "127.0.0.1:9".parse().unwrap();
        let octo = f.line(1, "octo", "d-octo", Some(1));
        let alice = f.line(2, "alice", "d-alice", Some(2));
        f.calls.join(1, "p1");
        f.calls.join(2, "p1");
        assert!(matches!(replies(&octo)[..], [CallReply::Joined { udp: Some(_), .. }]));
        let [CallReply::Joined { udp: Some(offer), .. }] = replies(&alice)[..] else {
            panic!("no offer")
        };
        assert_eq!(offer.port, 7420);
        let over_udp = |frame: &[u8]| Err((app, datagram(&offer.ticket, frame)));

        // Not yet: a try is answered, and leaves her on her socket.
        let answer = f
            .calls
            .datagram(&via, app, &datagram(&offer.ticket, &probe(ProbeKind::Try)));
        assert_eq!(answer, Some(datagram(&offer.ticket, &probe(ProbeKind::Answer))));
        f.calls.audio(1, &[1, 7, 0, 1]);
        assert_eq!(sent(&alice).await, Ok(vec![1, 0, 0, 1]));

        // On, until she's quiet for UDP_SILENCE.
        assert!(
            f.calls
                .datagram(&via, app, &datagram(&offer.ticket, &probe(ProbeKind::On)))
                .is_some()
        );
        f.calls.audio(1, &[1, 7, 0, 2]);
        assert_eq!(sent(&alice).await, over_udp(&[1, 0, 0, 2]));
        tokio::time::advance(UDP_SILENCE - Duration::from_millis(1)).await;
        f.calls.audio(1, &[1, 7, 0, 3]);
        assert_eq!(sent(&alice).await, over_udp(&[1, 0, 0, 3]));
        tokio::time::advance(Duration::from_millis(1)).await;
        f.calls.audio(1, &[1, 7, 0, 4]);
        assert_eq!(sent(&alice).await, Ok(vec![1, 0, 0, 4]));

        // Her audio over UDP counts as on, and reaches Octo on his socket.
        assert_eq!(
            f.calls.datagram(&via, app, &datagram(&offer.ticket, &[1, 7, 0, 5])),
            None
        );
        assert_eq!(sent(&octo).await, Ok(vec![1, 1, 0, 5]));
        f.calls.audio(1, &[1, 7, 0, 6]);
        assert_eq!(sent(&alice).await, over_udp(&[1, 0, 0, 6]));
        // Her audio on her socket takes her back there at once.
        f.calls.audio(2, &[1, 7, 0, 7]);
        assert_eq!(sent(&octo).await, Ok(vec![1, 1, 0, 7]));
        f.calls.audio(1, &[1, 7, 0, 8]);
        assert_eq!(sent(&alice).await, Ok(vec![1, 0, 0, 8]));

        // Answers, and tickets nobody has, are dropped.
        let answer = datagram(&offer.ticket, &probe(ProbeKind::Answer));
        assert_eq!(f.calls.datagram(&via, app, &answer), None);
        let stranger = Ticket([0; TICKET_LEN]);
        assert_eq!(
            f.calls.datagram(&via, app, &datagram(&stranger, &probe(ProbeKind::On))),
            None
        );

        // Out of the call: the ticket's gone, and so is the way to her.
        f.calls.leave(2);
        assert_eq!(
            f.calls
                .datagram(&via, app, &datagram(&offer.ticket, &probe(ProbeKind::On))),
            None
        );
        assert!(alice.route().is_none());
        assert!(f.calls.lock().tickets.values().all(|&whose| whose == 1));
    }

    #[tokio::test]
    async fn no_udp_offered_until_the_server_listens_for_it() {
        let f = Fixture::new();
        let octo = f.line(1, "octo", "d-octo", Some(1));
        f.calls.join(1, "p1");
        assert_eq!(replies(&octo), [joined("p1", 0)]);
        assert!(f.calls.lock().tickets.is_empty());
    }

    #[tokio::test]
    async fn the_roster_says_who_is_talking_to_claude() {
        let f = Fixture::new();
        let _octo = f.line(1, "octo", "d-octo", Some(1));
        let _alice = f.line(2, "alice", "d-alice", Some(2));
        // Said before it's in a call: kept for when it joins.
        f.calls.prompting(2, true);
        assert!(f.told().is_empty());
        f.calls.join(1, "p1");
        f.calls.join(2, "p1");
        let prompting = |roster: &CallRoster| roster.people.iter().map(|p| p.prompting).collect::<Vec<_>>();
        assert_eq!(prompting(f.told().last().unwrap()), [false, true]);

        f.calls.prompting(1, true);
        assert_eq!(f.told().iter().map(prompting).collect::<Vec<_>>(), [vec![true, true]]);
        // The same again tells nobody.
        f.calls.prompting(1, true);
        assert!(f.told().is_empty());
        f.calls.prompting(2, false);
        assert_eq!(f.told().iter().map(prompting).collect::<Vec<_>>(), [vec![true, false]]);
        assert_eq!(prompting(&f.calls.roster("p1")), [true, false]);
    }
}
