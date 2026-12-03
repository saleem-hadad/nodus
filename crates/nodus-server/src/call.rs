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

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use indexmap::IndexMap;
use nodus_domain::{CallPerson, CallRoster, Event};
use nodus_wire::call_socket::{CALL_FULL, MAX_CALL_FRAME, SLOT_AT};
use nodus_wire::{CALL_LIMIT, CallControl, CallReply};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::{Notify, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Bytes, Error as WsError, Message};

use crate::auth::Who;
use crate::presence::{Identity, Presences};
use crate::serve::Server;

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
        if let Some(line) = state.lines.get_mut(&connection) {
            line.call = Some((project.to_owned(), slot));
        }
        out.reply(&CallReply::Joined {
            project: project.to_owned(),
            slot,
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

    /// An audio frame from `from`: to everyone else in its call, with its
    /// slot written in. Nothing, from a socket in no call, or a frame too
    /// short to have a slot.
    fn audio(&self, from: u64, frame: &[u8]) {
        if frame.len() <= SLOT_AT {
            return;
        }
        let state = self.lock();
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

/// Takes the connection out of its call: that call's project.
fn take_out(state: &mut State, connection: u64) -> Option<String> {
    let (project, _) = state.lines.get_mut(&connection)?.call.take()?;
    if let Some(call) = state.calls.get_mut(&project) {
        call.people.shift_remove(&connection);
    }
    Some(project)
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

/// What goes out on one call socket: replies, which are never dropped, and
/// the newest [`AUDIO_QUEUE`] audio frames.
struct Outbox {
    queue: Mutex<Queue>,
    ready: Notify,
    /// Ends the socket, saying why.
    stop: watch::Sender<Option<CloseFrame>>,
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
    Close(Option<CloseFrame>),
}

impl Outbox {
    fn new(stop: watch::Sender<Option<CloseFrame>>) -> Self {
        Self {
            queue: Mutex::default(),
            ready: Notify::new(),
            stop,
        }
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

    /// Replies first, then audio, then the close; waits while there's none.
    async fn next(&self) -> Next {
        loop {
            {
                let mut queue = self.lock();
                if let Some(reply) = queue.replies.pop_front() {
                    return Next::Frame(Message::text(reply));
                }
                if let Some(frame) = queue.audio.pop_front() {
                    return Next::Frame(Message::Binary(frame));
                }
                if let Some(frame) = queue.close.take() {
                    return Next::Close(frame);
                }
            }
            self.ready.notified().await;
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
pub(crate) async fn serve_upgraded(server: Arc<Server>, upgraded: Upgraded, who: Who) {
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
            serve(server, socket, who).await;
        }
        Err(upgraded) => {
            let socket = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(config)).await;
            serve(server, socket, who).await;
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
/// closes it, or the server does when its device is revoked or its member
/// removed (SRV-042).
async fn serve<S>(server: Arc<Server>, socket: WebSocketStream<S>, who: Who)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (sink, mut frames) = socket.split();
    let (stop, mut stopped) = watch::channel(None);
    let connection = server.auth.connected(who.clone(), stop.clone());
    let Some(identity) = crate::socket::identity(&server, &who, connection) else {
        server.auth.disconnected(connection);
        return;
    };
    let member = match who {
        Who::Device { github_id, .. } => Some(github_id),
        Who::Dev | Who::Setup { .. } => None,
    };
    let out = Arc::new(Outbox::new(stop));
    server.calls.connect(connection, identity, member, Arc::clone(&out));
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
            Some(Ok(Message::Binary(frame))) => server.calls.audio(connection, &frame),
            Some(Ok(Message::Text(text))) => match CallControl::read(text.as_str()) {
                Some(CallControl::Join { project }) => {
                    if has_project(&server, &project).await {
                        server.calls.join(connection, &project);
                    } else {
                        out.reply(&CallReply::Refused {
                            message: format!("Unknown project {project}"),
                            project,
                        });
                    }
                }
                Some(CallControl::Leave {}) => server.calls.leave(connection),
                Some(CallControl::Prompting { on }) => server.calls.prompting(connection, on),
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

    server.auth.disconnected(connection);
    server.calls.disconnect(connection);
    out.close(close);
    let writing = writer.abort_handle();
    if tokio::time::timeout(CLOSE_GRACE, writer).await.is_err() {
        writing.abort();
    }
}

/// Whether the server has the project.
async fn has_project(server: &Server, project: &str) -> bool {
    server.nodus.projects().list().await.iter().any(|p| p.id == project)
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
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let told = loop {
            let told = f.told();
            if !told.is_empty() {
                break told;
            }
            assert!(tokio::time::Instant::now() < deadline, "never told");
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
