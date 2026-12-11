//! One app's WebSocket (SRV-023, SRV-026): its calls answered by the core,
//! or by the machine's gate, and the core's events it asked for, in the
//! order the core sent them.
//!
//! Three tasks share a connection. The reader takes frames and starts each
//! call in the order they came, as 0.9.4's handlers started: up to its first
//! wait at once, the rest on a task of its own, so keys typed reach the
//! session in order. The forwarder takes the core's events and passes on
//! what this connection gets; `watch`, `session:open` and `session:close`
//! go through it, so what they change applies from exactly their place in
//! the stream. The writer sends frames out, one queue for all.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use nodus_core::Nodus;
use nodus_domain::{Event, Need};
use nodus_wire::{Answer, CALLS, CallError, CallFrame, Frame, NOT_AVAILABLE, Notice, PresenceFrame, Request};
use serde_json::Value;
use tokio::sync::broadcast::error::{RecvError, TryRecvError};
use tokio::sync::{broadcast, mpsc, watch};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use crate::dispatch;
use crate::listener::{Answering, BoardMachine, Closer, Gate, Identity, Refusal};
use crate::terminals::Size;

pub(crate) type Socket = WebSocketStream<TokioIo<Upgraded>>;

/// How many frames may wait to go out. Past that the forwarder waits for
/// the app, and once the core's events run ahead of it the app is let go.
const OUTBOX: usize = 256;
/// How long the last frames and the close get once the connection ends.
const CLOSE_GRACE: Duration = Duration::from_secs(2);

enum Outgoing {
    Text(String),
    /// The last frame.
    Close(Option<CloseFrame>),
}

/// What the reader asks of the forwarder.
enum Control {
    Watch {
        id: u64,
        projects: Vec<String>,
    },
    Open {
        id: u64,
        project_id: String,
        session_id: String,
        /// None: at the size it has (27 MOB-075).
        size: Option<Size>,
    },
    Close {
        id: u64,
        session_id: String,
    },
    /// A session that didn't start after all: none of its output.
    Forget {
        session_id: String,
    },
}

/// One connection, as its frames are read.
struct Me<W> {
    who: W,
    /// The id the machine keeps it by.
    connection: u64,
    /// Who it is on a board, from its token (SRV-180); none for one on no
    /// board, as a server's setup token is.
    identity: Option<Identity>,
}

/// Serves one connection, made with `who`'s token, until either side
/// closes it, or the gate does: on a server, when its device is revoked or
/// its member removed (SRV-042), or a setup token's setup is over (SRV-060).
pub(crate) async fn serve<G: Gate>(machine: Arc<BoardMachine<G>>, socket: Socket, who: G::Who) {
    let (sink, mut frames) = socket.split();
    let (outbox, outgoing) = mpsc::channel(OUTBOX);
    let writer = tokio::spawn(write(sink, outgoing));
    let (control, controls) = mpsc::unbounded_channel();
    // The forwarder, and the gate, end the connection by sending why here.
    let (stop, mut stopped) = watch::channel(None);
    let connection = machine.connection();
    machine.gate.connected(connection, &who, Closer(stop.clone()));
    let me = Me {
        identity: machine.gate.identity(&who, connection),
        who,
        connection,
    };
    // SRV-042: a server's members hear its notices; a setup token doesn't.
    let notices = machine.gate.notices(&me.who);
    let presence = me.identity.is_some().then(|| machine.presences.connect(connection));
    // MOB-069: who may ask what needs them hears when it changes.
    let needs = machine.gate.refuse(&me.who, NEEDS_LIST).is_none().then(|| {
        let member = machine.gate.login(&me.who);
        NeedsHeard {
            sent: machine.core.by(member.as_deref()).needs(),
            member,
        }
    });
    let forwarder = Forwarder {
        machine: Arc::clone(&machine),
        connection,
        outbox: outbox.clone(),
        stop,
        control: control.downgrade(),
        watched: HashSet::new(),
        open: HashSet::new(),
        needs,
    };
    let events = tokio::spawn(forwarder.run(machine.core.subscribe(), controls, notices, presence));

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
            Some(Ok(Message::Text(text))) => {
                if let Some(why) = receive(&machine, &me, text.as_str(), &outbox, &control).await {
                    close = Some(why);
                    break;
                }
            }
            Some(Ok(Message::Close(_))) | None => break,
            // SRV-023: a frame over 4 MB closes the connection.
            Some(Err(WsError::Capacity(_))) => {
                close = Some(CloseFrame {
                    code: CloseCode::Size,
                    reason: "Frames are at most 4 MB".into(),
                });
                break;
            }
            Some(Err(_)) => break,
            // Text frames only; pings are answered as they're read.
            Some(Ok(_)) => {}
        }
    }

    // SRV-026: what it opened and watched goes with it, and it leaves its
    // board at once (SRV-180).
    machine.gate.disconnected(connection);
    machine.presences.disconnect(connection);
    machine.terminals.disconnected(connection);
    events.abort();
    let _ = outbox.try_send(Outgoing::Close(close));
    drop((outbox, control));
    let writing = writer.abort_handle();
    if tokio::time::timeout(CLOSE_GRACE, writer).await.is_err() {
        writing.abort();
    }
}

/// One frame from the app: a call, or where it is on a board (SRV-180).
/// Frames only an app reads are ignored. Why to close the connection, when
/// it's to close.
async fn receive<G: Gate>(
    machine: &Arc<BoardMachine<G>>,
    me: &Me<G::Who>,
    text: &str,
    outbox: &mpsc::Sender<Outgoing>,
    control: &mpsc::UnboundedSender<Control>,
) -> Option<CloseFrame> {
    let who = &me.who;
    let (id, call, args) = match Frame::parse(text) {
        Ok(Frame::Call(CallFrame { id, call, args })) => (id, call, args),
        Ok(Frame::Presence(value)) => {
            // Named by its token: a login in the frame is ignored.
            if let (Some(identity), Some(frame)) = (&me.identity, PresenceFrame::read(&value)) {
                machine.presences.frame(me.connection, identity.clone(), frame);
            }
            return None;
        }
        _ => return None,
    };
    // 27 MOB-038: what the gate answers that the wire leaves out.
    if let Some(answering) = G::own_call(machine, who, &call, &args) {
        let outbox = outbox.clone();
        tokio::spawn(async move { answer(&outbox, id, answering.await).await });
        return None;
    }
    // SRV-025: what stays on the app isn't answered here.
    if !CALLS.contains(&call.as_str()) {
        answer(outbox, id, Err(CallError::new(call, NOT_AVAILABLE))).await;
        return None;
    }
    // SRV-060: on a server, a setup token is for the wizard's steps 1 and
    // 2, and only while it holds.
    if let Some(refusal) = machine.gate.refuse(who, &call) {
        return refused(outbox, id, call, refusal).await;
    }
    let request = match Request::from_call(&call, args) {
        Ok(request) => request,
        Err(err) => {
            answer(outbox, id, Err(CallError::new(call, format!("Bad arguments: {err}")))).await;
            return None;
        }
    };
    // 27 MOB-040: on a Mac, a call about one of its server projects.
    if let Some(refusal) = machine.gate.refuse_request(who, &request) {
        return refused(outbox, id, call, refusal).await;
    }
    let _ = match request {
        Request::Watch { projects } => control.send(Control::Watch { id, projects }),
        Request::SessionOpen {
            project_id,
            session_id,
            cols,
            rows,
        } => control.send(Control::Open {
            id,
            project_id,
            session_id,
            size: cols.zip(rows),
        }),
        Request::SessionClose { session_id } => {
            machine.terminals.closed(me.connection, &session_id);
            control.send(Control::Close { id, session_id })
        }
        // SRV-144: the terminal takes this size only from whoever it follows.
        Request::SessionResize { session_id, cols, rows } => {
            if let Some(size) = machine.terminals.resized(me.connection, &session_id, (cols, rows)) {
                resize(&machine.core, &session_id, size);
            }
            answer(outbox, id, Ok(Value::Null)).await;
            Ok(())
        }
        request => {
            // SRV-144: typing from a terminal of another size resizes the
            // session's to it first.
            if let Request::SessionWrite { session_id, .. } | Request::SessionSend { session_id, .. } = &request
                && let Some(size) = machine.terminals.typed(me.connection, session_id)
            {
                resize(&machine.core, session_id, size);
            }
            let mut answering = G::answer(machine, who, request);
            match poll_once(&mut answering) {
                Some(result) => answer(outbox, id, result).await,
                None => {
                    let outbox = outbox.clone();
                    tokio::spawn(async move { answer(&outbox, id, answering.await).await });
                }
            }
            Ok(())
        }
    };
    None
}

/// Answers a call the gate turned down, and says why to close the
/// connection, when it's to close.
async fn refused(outbox: &mpsc::Sender<Outgoing>, id: u64, call: String, refusal: Refusal) -> Option<CloseFrame> {
    answer(outbox, id, Err(CallError::new(call, refusal.message.clone()))).await;
    refusal.close.then(|| CloseFrame {
        code: CloseCode::Policy,
        reason: refusal.message.into(),
    })
}

/// Resizes a session's terminal, and tells everyone with it open (SRV-144).
fn resize(core: &Nodus, session_id: &str, (cols, rows): Size) {
    core.sessions().resize(session_id, cols, rows);
    core.emit(Event::PtySize {
        session_id: session_id.to_owned(),
        cols,
        rows,
    });
}

/// Passes on the core's events this connection gets (SRV-026), and who
/// else is on its board (SRV-180).
struct Forwarder<G: Gate> {
    machine: Arc<BoardMachine<G>>,
    connection: u64,
    outbox: mpsc::Sender<Outgoing>,
    stop: watch::Sender<Option<CloseFrame>>,
    control: mpsc::WeakUnboundedSender<Control>,
    /// The projects whose events it gets, from its last `watch`.
    watched: HashSet<String>,
    /// The sessions whose output it gets: opened, and not closed since.
    open: HashSet<String>,
    /// What needs its member, as it was last told; none for a connection
    /// that may not ask (MOB-069).
    needs: Option<NeedsHeard>,
}

/// The call whose answer `ev:needs` carries again.
const NEEDS_LIST: &str = "needs:list";

/// What needs one connection's member (MOB-067), as it was last told.
struct NeedsHeard {
    member: Option<String>,
    sent: Vec<Need>,
}

impl<G: Gate> Forwarder<G> {
    async fn run(
        mut self,
        mut events: broadcast::Receiver<Event>,
        mut controls: mpsc::UnboundedReceiver<Control>,
        mut notices: Option<broadcast::Receiver<Notice>>,
        mut presence: Option<watch::Receiver<Option<String>>>,
    ) {
        loop {
            let going = tokio::select! {
                biased;
                control = controls.recv() => match control {
                    Some(control) => self.control(control, &mut events).await,
                    None => false,
                },
                event = events.recv() => match event {
                    Ok(event) => self.forward(&event).await,
                    Err(RecvError::Lagged(_)) => self.fell_behind(),
                    Err(RecvError::Closed) => false,
                },
                notice = next_notice(&mut notices) => {
                    let text = Frame::Notice(notice).to_text();
                    self.outbox.send(Outgoing::Text(text)).await.is_ok()
                }
                text = next_presence(&mut presence) => match text {
                    Some(text) => self.outbox.send(Outgoing::Text(text)).await.is_ok(),
                    None => true,
                },
            };
            if !going {
                return;
            }
        }
    }

    /// Sends the event if this connection gets it. False once it has gone.
    async fn forward(&mut self, event: &Event) -> bool {
        if let Event::Needs { .. } = event {
            return self.needs_changed().await;
        }
        if !self.wants(event) {
            return true;
        }
        let text = Frame::Event(event.clone()).to_text();
        self.outbox.send(Outgoing::Text(text)).await.is_ok()
    }

    /// MOB-069: what needs the user here changed. This connection is told
    /// its member's own list, when that changed. False once it has gone.
    async fn needs_changed(&mut self) -> bool {
        let Some(heard) = &mut self.needs else {
            return true;
        };
        let needs = self.machine.core.by(heard.member.as_deref()).needs();
        if needs == heard.sent {
            return true;
        }
        heard.sent.clone_from(&needs);
        let text = Frame::Event(Event::Needs { needs }).to_text();
        self.outbox.send(Outgoing::Text(text)).await.is_ok()
    }

    /// SRV-026: a session's output only while it's open here; its status,
    /// agents, usage and exit, a board's changes, a view's events and a
    /// run's end only while its project is watched; the projects and the
    /// Claude accounts changing always. The rest is the app's own (SRV-025).
    fn wants(&self, event: &Event) -> bool {
        match event {
            Event::PtyData { session_id, .. } | Event::PtySize { session_id, .. } => self.open.contains(session_id),
            Event::PtyExit { session_id, .. } => self.open.contains(session_id) || self.watches_session(session_id),
            Event::Status { session_id, .. }
            | Event::AgentStatus { session_id, .. }
            | Event::Usage { session_id, .. }
            | Event::Queue { session_id, .. }
            | Event::Continuing { session_id, .. } => self.watches_session(session_id),
            Event::SummarizeProgress(progress) => self.watches_session(&progress.session_id),
            Event::BoardChanged { project_id }
            | Event::BoardToolChange { project_id, .. }
            | Event::RailSetupFixed { project_id, .. }
            | Event::View { project_id, .. } => self.watched.contains(project_id),
            Event::RunFinished(run) => self.watched.contains(&run.project_id),
            // SRV-192: who's in the project's call.
            Event::Call(roster) => self.watched.contains(&roster.project),
            // SRV-105: the pool is the whole server's, so every member's.
            // SRV-200: so is an update.
            Event::ProjectsChanged | Event::AccountsChanged { .. } | Event::ServerUpdate { .. } => true,
            Event::Menu(_)
            | Event::UpdateStatus(_)
            | Event::EdgeStatus(_)
            | Event::OpenCard(_)
            | Event::CaptureShown(_)
            | Event::CaptureContext(_)
            | Event::ServerStatus { .. }
            | Event::ServerNotice { .. }
            | Event::CallEnded { .. }
            // Docs aren't on server boards yet (DOC-006).
            | Event::DocFile { .. }
            | Event::DocShown { .. }
            // Each connection's own, sent apart (SRV-180, `needs_changed`).
            | Event::Presence(_)
            | Event::Needs { .. } => false,
        }
    }

    fn watches_session(&self, session_id: &str) -> bool {
        !self.watched.is_empty()
            && self
                .machine
                .session_project(session_id)
                .is_some_and(|project_id| self.watched.contains(&project_id))
    }

    /// False once the connection has gone.
    async fn control(&mut self, control: Control, events: &mut broadcast::Receiver<Event>) -> bool {
        match control {
            Control::Watch { id, projects } => {
                let watched: HashSet<String> = projects.into_iter().collect();
                let started: Vec<String> = watched.difference(&self.watched).cloned().collect();
                self.watched = watched;
                // SRV-192: who's in the call of each project it starts
                // watching, before the answer.
                for project in started {
                    let text = Frame::Event(Event::Call(self.machine.calls.roster(&project))).to_text();
                    if self.outbox.send(Outgoing::Text(text)).await.is_err() {
                        return false;
                    }
                }
                self.answer(id, Ok(Value::Null)).await
            }
            Control::Open {
                id,
                project_id,
                session_id,
                size,
            } => self.open(id, project_id, session_id, size, events).await,
            Control::Close { id, session_id } => {
                self.open.remove(&session_id);
                self.answer(id, Ok(Value::Null)).await
            }
            Control::Forget { session_id } => {
                self.open.remove(&session_id);
                true
            }
        }
    }

    /// `session:open`, with its output from exactly after what it replays,
    /// at the size the session's terminal follows (SRV-144), which this
    /// connection is told first. Opened with no size, the terminal keeps
    /// the size it has and this connection has none of its own, so its
    /// typing never resizes it (27 MOB-075).
    async fn open(
        &mut self,
        id: u64,
        project_id: String,
        session_id: String,
        size: Option<Size>,
        events: &mut broadcast::Receiver<Event>,
    ) -> bool {
        let size = match size {
            Some(size) => {
                let opened = self.machine.terminals.opened(self.connection, &session_id, size);
                if opened.resized {
                    let (cols, rows) = opened.size;
                    self.machine.core.emit(Event::PtySize {
                        session_id: session_id.clone(),
                        cols,
                        rows,
                    });
                }
                Some(opened.size)
            }
            None => {
                self.machine.terminals.opened_as_it_is(self.connection, &session_id);
                None
            }
        };
        // One that isn't running has no size to tell until it starts.
        if let Some((cols, rows)) = size.or_else(|| self.machine.core.sessions().size(&session_id)) {
            let sized = Frame::Event(Event::PtySize {
                session_id: session_id.clone(),
                cols,
                rows,
            })
            .to_text();
            if self.outbox.send(Outgoing::Text(sized)).await.is_err() {
                return false;
            }
        }
        let request = Request::SessionOpen {
            project_id,
            session_id: session_id.clone(),
            cols: size.map(|(cols, _)| cols),
            rows: size.map(|(_, rows)| rows),
        };
        let mut opening: Answering = Box::pin(dispatch::answer(self.machine.core.clone(), None, request));
        match poll_once(&mut opening) {
            // A live session answers at once, and its replay holds all it
            // sent before (HOST-119): its output already waiting here was
            // in it, so it isn't sent again.
            Some(result) => {
                for _ in 0..events.len() {
                    let event = match events.try_recv() {
                        Ok(event) => event,
                        Err(TryRecvError::Lagged(_)) => return self.fell_behind(),
                        Err(_) => break,
                    };
                    let replayed = matches!(&event, Event::PtyData { session_id: of, .. } if *of == session_id);
                    if !replayed && !self.forward(&event).await {
                        return false;
                    }
                }
                if result.is_ok() {
                    self.open.insert(session_id);
                }
                self.answer(id, result).await
            }
            // One that starts now has nothing to replay: all its output is new.
            None => {
                self.open.insert(session_id.clone());
                let outbox = self.outbox.clone();
                let control = self.control.clone();
                tokio::spawn(async move {
                    let result = opening.await;
                    if result.is_err()
                        && let Some(control) = control.upgrade()
                    {
                        let _ = control.send(Control::Forget { session_id });
                    }
                    answer(&outbox, id, result).await;
                });
                true
            }
        }
    }

    /// The app fell so far behind that the core's events ran past it. A
    /// fresh start beats a terminal with a hole in it: the app reconnects,
    /// reloads its boards and replays its terminals (SRV-028).
    fn fell_behind(&self) -> bool {
        self.stop.send_replace(Some(CloseFrame {
            code: CloseCode::Again,
            reason: "Fell behind; reconnect".into(),
        }));
        false
    }

    async fn answer(&self, id: u64, result: Result<Value, CallError>) -> bool {
        answer(&self.outbox, id, result).await;
        !self.outbox.is_closed()
    }
}

async fn answer(outbox: &mpsc::Sender<Outgoing>, id: u64, result: Result<Value, CallError>) {
    let text = Frame::Answer(Answer { id, result }).to_text();
    let _ = outbox.send(Outgoing::Text(text)).await;
}

/// The server's next notice for members; never, for a socket that doesn't
/// get them. One that fell behind skips what it missed: notices aren't
/// state.
async fn next_notice(notices: &mut Option<broadcast::Receiver<Notice>>) -> Notice {
    if let Some(notices) = notices {
        loop {
            match notices.recv().await {
                Ok(notice) => return notice,
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => break,
            }
        }
    }
    std::future::pending().await
}

/// The newest `ev:presence` frame for this connection, when there's a new
/// one; never, for a connection on no board.
async fn next_presence(slot: &mut Option<watch::Receiver<Option<String>>>) -> Option<String> {
    if let Some(slot) = slot
        && slot.changed().await.is_ok()
    {
        return slot.borrow_and_update().clone();
    }
    std::future::pending().await
}

/// Sends frames until the last one, flushing whenever none are waiting.
async fn write(mut sink: SplitSink<Socket, Message>, mut outgoing: mpsc::Receiver<Outgoing>) {
    while let Some(next) = outgoing.recv().await {
        let sent = match next {
            Outgoing::Text(text) => sink.feed(Message::text(text)).await,
            Outgoing::Close(frame) => {
                let _ = sink.send(Message::Close(frame)).await;
                break;
            }
        };
        if sent.is_err() || (outgoing.is_empty() && sink.flush().await.is_err()) {
            break;
        }
    }
    let _ = sink.close().await;
}

/// Polls a future once, without a waker: its result if it's ready at once.
/// The future carries on from where it stopped when it's polled again.
fn poll_once<T>(future: &mut Pin<Box<dyn Future<Output = T> + Send>>) -> Option<T> {
    match future.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => Some(value),
        Poll::Pending => None,
    }
}
