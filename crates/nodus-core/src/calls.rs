//! This app's board call (UI-343…UI-347): one at a time, across every
//! server. Joining asks for the microphone (VOICE-009), starts the call's
//! audio on the voice unit (`nodus_voice::call`, muted), then joins on the
//! server's call socket (`nodus_remote::CallLink`, SRV-189). From then on
//! the frames the voice unit encodes go out on the socket, the frames that
//! come in go to its jitter buffers, and senders who left the call's roster
//! (`ev:call`, SRV-192) are forgotten.
//!
//! [`MyCall`] is what the title bar draws, through [`CallsApi::watch`]. A
//! call that ends without Leave says why in [`Event::CallEnded`].

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use nodus_domain::{CallRoster, Event};
use nodus_remote::wire::call_socket::{AudioHeader, SPURT_END, SPURT_START};
use nodus_remote::{CallEnd, CallLink, CallLinkEvent, CallLinkEvents, OFFLINE};
use nodus_voice::call::{Call, CallError, CallStatus, Frame, Stats};
use tokio::sync::{mpsc, oneshot, watch};

use crate::nodus::Inner;
use crate::{CommandError, CommandResult, Nodus};

/// The channel a call's errors are on.
const CHANNEL: &str = nodus_remote::CALL_CHANNEL;

/// VOICE-026's words, when the microphone isn't allowed: the title bar
/// shows them with VOICE-010's settings link.
pub const MICROPHONE_REFUSED: &str = "Nodus isn’t allowed to use the microphone.";

/// Joining a local board's call, which there isn't.
pub const NO_CALL_HERE: &str = "Only a server’s boards have calls.";

/// What a future the call's audio gives back is.
pub type CallFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Where a call's audio comes from: the Mac's voice-processing unit, or a
/// test's stand-in.
pub trait CallAudio: Send + Sync {
    /// VOICE-009: whether the microphone may be used, asking macOS the
    /// first time.
    fn allowed(&self) -> CallFuture<'_, bool>;

    /// Starts the call's audio, joined muted. Takes seconds on the Mac, so
    /// it's called off the async threads.
    fn start(&self) -> Result<Call, CallError>;
}

/// The Mac's voice unit, shared with dictation (VOICE-046).
pub(crate) struct VoiceUnit;

impl CallAudio for VoiceUnit {
    fn allowed(&self) -> CallFuture<'_, bool> {
        Box::pin(nodus_platform::permissions::microphone())
    }

    fn start(&self) -> Result<Call, CallError> {
        Call::start()
    }
}

/// Where this app's call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallPhase {
    /// Asking for the microphone, starting the voice unit (2–4 s) and
    /// joining on the server.
    Joining,
    /// In: sending and hearing.
    In,
    /// The call socket dropped and it's getting back in (the server's
    /// connection is still up).
    Reconnecting,
}

/// This app's call, as the title bar draws it.
#[derive(Debug, Clone, PartialEq)]
pub struct MyCall {
    pub server_id: String,
    /// The project whose board's call it is.
    pub project_id: String,
    pub phase: CallPhase,
    /// The slot it sends and is heard as, once in; kept while reconnecting.
    pub slot: Option<u8>,
    /// Joined muted (VOICE-051).
    pub muted: bool,
    /// A voice prompt is recording, so the call isn't sending (VOICE-047).
    pub prompting: bool,
    /// Talking while muted (VOICE-057); none where it can't tell.
    pub talking_while_muted: Option<bool>,
    /// Your level, 0–1, of what's sent (VOICE-056).
    pub me: f32,
    /// The others' levels, 0–1, by slot.
    pub levels: Vec<(u8, f32)>,
    /// The microphone or speaker went and couldn't be opened again yet
    /// (VOICE-058).
    pub device_error: Option<String>,
}

impl MyCall {
    fn joining(server_id: &str, project_id: &str) -> Self {
        Self {
            server_id: server_id.to_owned(),
            project_id: project_id.to_owned(),
            phase: CallPhase::Joining,
            slot: None,
            muted: true,
            prompting: false,
            talking_while_muted: None,
            me: 0.0,
            levels: Vec::new(),
            device_error: None,
        }
    }

    /// The level of whoever is in `slot`: yours for your own.
    pub fn level(&self, slot: u8) -> f32 {
        if self.slot == Some(slot) {
            return self.me;
        }
        self.levels
            .iter()
            .find(|(s, _)| *s == slot)
            .map_or(0.0, |(_, level)| *level)
    }
}

/// What a call ending without Leave says (UI-347).
pub fn ended_message(end: &CallEnd) -> Option<String> {
    match end {
        CallEnd::Left => None,
        CallEnd::OtherDevice => Some("You’re in the call on another device now.".into()),
        CallEnd::Refused(message) => Some(format!("You’re out of the call. {message}")),
        CallEnd::ServerGone => Some("You’re out of the call. The server can’t be reached.".into()),
    }
}

/// What the call's task is told.
enum Command {
    Mute(bool),
    Leave,
    Roster(CallRoster),
}

/// The call this app is in, or joining.
struct Active {
    /// Which join it is, so an old call's task changes nothing after it.
    turn: u64,
    project_id: String,
    commands: mpsc::UnboundedSender<Command>,
    /// The call's audio, once started: for the test driver's feed and counts.
    call: Option<Arc<Call>>,
}

/// The core's part: the call, and what it says.
pub(crate) struct Calls {
    audio: Arc<dyn CallAudio>,
    state: watch::Sender<Option<MyCall>>,
    active: Mutex<Option<Active>>,
    turns: Mutex<u64>,
}

impl Calls {
    pub(crate) fn new(audio: Option<Arc<dyn CallAudio>>) -> Self {
        Self {
            audio: audio.unwrap_or_else(|| Arc::new(VoiceUnit)),
            state: watch::channel(None).0,
            active: Mutex::new(None),
            turns: Mutex::new(0),
        }
    }

    /// SRV-192: who's in a board's call now, from a server.
    pub(crate) fn heard(&self, roster: &CallRoster) {
        if let Some(active) = lock(&self.active).as_ref()
            && active.project_id == roster.project
        {
            let _ = active.commands.send(Command::Roster(roster.clone()));
        }
    }

    /// Out of the call, if it's in one, at once.
    pub(crate) fn leave(&self) {
        if let Some(active) = lock(&self.active).take() {
            let _ = active.commands.send(Command::Leave);
            self.state.send_replace(None);
        }
    }

    /// Changes the call's state, while `turn` is still the call.
    fn update(&self, turn: u64, change: impl FnOnce(&mut MyCall) -> bool) {
        let current = lock(&self.active).as_ref().is_some_and(|a| a.turn == turn);
        if current {
            self.state.send_if_modified(|state| state.as_mut().is_some_and(change));
        }
    }

    /// The call `turn` is over: no call now, unless another took its place.
    fn finish(&self, turn: u64) {
        let mut active = lock(&self.active);
        if active.as_ref().is_some_and(|a| a.turn == turn) {
            *active = None;
            self.state.send_replace(None);
        }
    }
}

/// `nodus.calls()`: this app's board call (UI-343…UI-347).
pub struct CallsApi<'a> {
    pub(crate) nodus: &'a Nodus,
}

impl Nodus {
    /// This app's board call: one at a time, across every server.
    pub fn calls(&self) -> CallsApi<'_> {
        CallsApi { nodus: self }
    }
}

impl CallsApi<'_> {
    fn calls(&self) -> &Calls {
        &self.nodus.inner.calls
    }

    /// The call this app is in, or joining.
    pub fn current(&self) -> Option<MyCall> {
        self.calls().state.borrow().clone()
    }

    /// [`CallsApi::current`] as it changes: on every change of state, and as
    /// the levels move, about 20 times a second.
    pub fn watch(&self) -> watch::Receiver<Option<MyCall>> {
        self.calls().state.subscribe()
    }

    /// Joins a server board's call, muted (UI-344), out of any other first.
    /// Resolves once it's in, or with why not: [`MICROPHONE_REFUSED`], the
    /// voice unit's error (VOICE-046), the server's refusal (SRV-189),
    /// `Not connected to the server`, or a server without calls. A Leave
    /// while it's joining resolves it with nothing to say.
    pub async fn join(&self, project_id: &str) -> CommandResult<()> {
        let nodus = self.nodus.clone();
        let project_id = project_id.to_owned();
        self.nodus
            .on_core(async move {
                let calls = &nodus.inner.calls;
                if calls
                    .state
                    .borrow()
                    .as_ref()
                    .is_some_and(|c| c.project_id == project_id)
                {
                    return Ok(());
                }
                let route = nodus
                    .route_project(&project_id)
                    .ok_or_else(|| CommandError::new(CHANNEL, NO_CALL_HERE))?;
                let server_id = route.server_id().to_owned();
                let remote = nodus
                    .inner
                    .remotes
                    .get(&server_id)
                    .ok_or_else(|| CommandError::new(CHANNEL, OFFLINE))?;
                // Before the microphone and the voice unit's seconds.
                remote
                    .can_call()
                    .map_err(|err| CommandError::new(CHANNEL, err.message))?;
                calls.leave();
                let turn = {
                    let mut turns = lock(&calls.turns);
                    *turns += 1;
                    *turns
                };
                let (commands, received) = mpsc::unbounded_channel();
                *lock(&calls.active) = Some(Active {
                    turn,
                    project_id: project_id.clone(),
                    commands,
                    call: None,
                });
                calls.state.send_replace(Some(MyCall::joining(&server_id, &project_id)));
                let (answer, answered) = oneshot::channel();
                let task = CallTask {
                    core: Arc::downgrade(&nodus.inner),
                    turn,
                    project_id,
                    commands: received,
                    answer: Some(answer),
                };
                nodus.inner.runtime.spawn(task.run(remote));
                answered.await.unwrap_or(Ok(()))
            })
            .await
    }

    /// Mutes or unmutes this app's send (VOICE-051).
    pub fn set_muted(&self, muted: bool) {
        if let Some(active) = lock(&self.calls().active).as_ref() {
            let _ = active.commands.send(Command::Mute(muted));
        }
    }

    /// Out of the call (UI-347).
    pub fn leave(&self) {
        self.calls().leave();
    }

    /// Each sender's jitter buffer counts, by slot (VOICE-059): for the test
    /// driver.
    pub fn stats(&self, slots: &[u8]) -> Vec<(u8, Stats)> {
        let call = lock(&self.calls().active).as_ref().and_then(|a| a.call.clone());
        call.map_or_else(Vec::new, |call| {
            slots
                .iter()
                .filter_map(|&s| call.stats(s).map(|stats| (s, stats)))
                .collect()
        })
    }

    /// For the test driver: what the microphone hears next is `samples`,
    /// 48 kHz mono. False with no call's audio started.
    pub fn feed(&self, samples: &[f32]) -> bool {
        let call = lock(&self.calls().active).as_ref().and_then(|a| a.call.clone());
        call.is_some_and(|call| {
            call.feed(samples);
            true
        })
    }

    /// For the test driver: the voice unit hears you start or stop talking
    /// while muted (VOICE-057). False with no call's audio started.
    pub fn stand_in_muted_talk(&self, talking: bool) -> bool {
        let call = lock(&self.calls().active).as_ref().and_then(|a| a.call.clone());
        call.is_some_and(|call| {
            call.stand_in_muted_talk(talking);
            true
        })
    }
}

/// One join, from asking for the microphone until the call ends.
struct CallTask {
    core: Weak<Inner>,
    turn: u64,
    project_id: String,
    commands: mpsc::UnboundedReceiver<Command>,
    /// Join's answer, until it's in.
    answer: Option<oneshot::Sender<CommandResult<()>>>,
}

impl CallTask {
    async fn run(mut self, remote: Arc<nodus_remote::Remote>) {
        let end = self.call(&remote).await;
        drop(remote);
        let Some(core) = self.core.upgrade() else {
            return;
        };
        core.calls.finish(self.turn);
        match end {
            Err(err) => self.answer(Err(err)),
            Ok(end) => {
                self.answer(Ok(()));
                if let Some(message) = ended_message(&end) {
                    let _ = core.events.send(Event::CallEnded {
                        project_id: self.project_id.clone(),
                        message,
                    });
                }
            }
        }
    }

    fn answer(&mut self, answer: CommandResult<()>) {
        if let Some(answering) = self.answer.take() {
            let _ = answering.send(answer);
        }
    }

    /// Joins and carries the call until it ends: how it ended, or why it
    /// never got in.
    async fn call(&mut self, remote: &nodus_remote::Remote) -> CommandResult<CallEnd> {
        let Some(core) = self.core.upgrade() else {
            return Ok(CallEnd::Left);
        };
        let audio = Arc::clone(&core.calls.audio);
        drop(core);
        if !audio.allowed().await {
            return Err(CommandError::new(CHANNEL, MICROPHONE_REFUSED));
        }
        let started = tokio::task::spawn_blocking(move || audio.start()).await;
        let mut call = match started {
            Ok(Ok(call)) => call,
            Ok(Err(err)) => return Err(CommandError::new(CHANNEL, err.to_string())),
            Err(err) => return Err(CommandError::new(CHANNEL, err.to_string())),
        };
        let frames = call.take_frames();
        let call = Arc::new(call);
        let end = self.with_audio(remote, &call, frames).await;
        if let Some(core) = self.core.upgrade() {
            let mut active = lock(&core.calls.active);
            if let Some(active) = active.as_mut().filter(|a| a.turn == self.turn) {
                active.call = None;
            }
        }
        // Stopping the voice unit and the send's thread blocks.
        tokio::task::spawn_blocking(move || drop(call));
        end
    }

    /// The call, once its audio is up.
    async fn with_audio(
        &mut self,
        remote: &nodus_remote::Remote,
        call: &Arc<Call>,
        frames: Option<mpsc::Receiver<Frame>>,
    ) -> CommandResult<CallEnd> {
        // Left while the voice unit started.
        let mut muted = true;
        while let Ok(command) = self.commands.try_recv() {
            match command {
                Command::Leave => return Ok(CallEnd::Left),
                Command::Mute(to) => muted = to,
                Command::Roster(_) => {}
            }
        }
        {
            let Some(core) = self.core.upgrade() else {
                return Ok(CallEnd::Left);
            };
            let mut active = lock(&core.calls.active);
            match active.as_mut().filter(|a| a.turn == self.turn) {
                Some(active) => active.call = Some(Arc::clone(call)),
                None => return Ok(CallEnd::Left),
            }
        }
        call.set_muted(muted);
        let (link, events) = remote
            .join_call(&self.project_id)
            .map_err(|err| CommandError::new(CHANNEL, err.message))?;
        self.carry(&link, events, call, frames).await
    }

    /// Frames out and in, the call's status, and what it's told, until the
    /// call ends.
    async fn carry(
        &mut self,
        link: &CallLink,
        mut events: CallLinkEvents,
        call: &Arc<Call>,
        frames: Option<mpsc::Receiver<Frame>>,
    ) -> CommandResult<CallEnd> {
        let mut frames = frames.unwrap_or_else(|| mpsc::channel(1).1);
        let mut status = call.watch();
        self.status(&status.borrow_and_update());
        let mut slot = None;
        // What the server's roster says of a voice prompt here (UI-348):
        // nothing on each new call socket, until it's told.
        let mut told_prompting = false;
        loop {
            tokio::select! {
                command = self.commands.recv() => match command {
                    Some(Command::Mute(muted)) => call.set_muted(muted),
                    Some(Command::Roster(roster)) => forget_who_left(call, &roster, slot),
                    Some(Command::Leave) | None => {
                        link.leave();
                        return Ok(CallEnd::Left);
                    }
                },
                event = events.next() => match event {
                    Some(CallLinkEvent::Joined(joined)) => {
                        slot = Some(joined);
                        self.joined(joined);
                        told_prompting = false;
                        tell_prompting(link, call.status().prompting, &mut told_prompting);
                    }
                    Some(CallLinkEvent::Reconnecting) => self.reconnecting(),
                    Some(CallLinkEvent::Audio(frame)) => hear(call, &frame, slot),
                    Some(CallLinkEvent::Ended(end)) => {
                        // Refused before it was ever in: Join's own failure.
                        if let (CallEnd::Refused(message), Some(_)) = (&end, &self.answer) {
                            return Err(CommandError::new(CHANNEL, message.clone()));
                        }
                        return Ok(end);
                    }
                    None => return Ok(CallEnd::ServerGone),
                },
                Some(frame) = frames.recv() => {
                    let header = AudioHeader {
                        slot: slot.unwrap_or(0),
                        flags: if frame.start { SPURT_START } else { 0 } | if frame.end { SPURT_END } else { 0 },
                        seq: frame.seq,
                        sent_us: frame.sent_us,
                    };
                    link.send_audio(header.frame(&frame.opus));
                }
                Ok(()) = status.changed() => {
                    let prompting = {
                        let now = status.borrow_and_update();
                        self.status(&now);
                        now.prompting
                    };
                    tell_prompting(link, prompting, &mut told_prompting);
                }
            }
        }
    }

    /// In: the state says so first, so whoever Join answers reads it.
    fn joined(&mut self, slot: u8) {
        if let Some(core) = self.core.upgrade() {
            core.calls.update(self.turn, |state| {
                let changed = state.phase != CallPhase::In || state.slot != Some(slot);
                state.phase = CallPhase::In;
                state.slot = Some(slot);
                changed
            });
        }
        self.answer(Ok(()));
    }

    fn reconnecting(&self) {
        if let Some(core) = self.core.upgrade() {
            core.calls.update(self.turn, |state| {
                // Still joining until it's first in.
                let changed = state.phase == CallPhase::In;
                if changed {
                    state.phase = CallPhase::Reconnecting;
                }
                changed
            });
        }
    }

    /// The call's audio status, into the call's state.
    fn status(&self, status: &CallStatus) {
        if let Some(core) = self.core.upgrade() {
            core.calls.update(self.turn, |state| {
                let before = state.clone();
                state.muted = status.muted;
                state.prompting = status.prompting;
                state.talking_while_muted = status.talking_while_muted;
                state.me = status.me;
                state.levels.clone_from(&status.others);
                state.device_error.clone_from(&status.device_error);
                *state != before
            });
        }
    }
}

/// An audio frame from someone else in the call, to its sender's jitter
/// buffer. Frames of a version this build doesn't read, and any with this
/// app's own slot, are skipped.
fn hear(call: &Call, frame: &[u8], mine: Option<u8>) {
    let Some((header, opus)) = AudioHeader::read(frame) else {
        return;
    };
    if Some(header.slot) == mine {
        return;
    }
    call.hear(
        header.slot,
        Frame {
            seq: header.seq,
            start: header.flags & SPURT_START != 0,
            end: header.flags & SPURT_END != 0,
            sent_us: header.sent_us,
            opus: opus.to_vec(),
        },
    );
}

/// UI-348: tells the server a voice prompt started or stopped, when its
/// roster says otherwise; nothing while the link isn't in.
fn tell_prompting(link: &CallLink, prompting: bool, told: &mut bool) {
    if prompting != *told && link.set_prompting(prompting) {
        *told = prompting;
    }
}

/// SRV-192: the senders no longer in the call go: their buffers and levels.
fn forget_who_left(call: &Call, roster: &CallRoster, mine: Option<u8>) {
    let status = call.status();
    for (slot, _) in status.others {
        if Some(slot) != mine && !roster.people.iter().any(|p| p.slot == slot) {
            call.forget(slot);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_a_call_ended_without_leave() {
        assert_eq!(ended_message(&CallEnd::Left), None);
        assert_eq!(
            ended_message(&CallEnd::OtherDevice).as_deref(),
            Some("You’re in the call on another device now.")
        );
        assert_eq!(
            ended_message(&CallEnd::Refused("This call is full: 8 people are in it".into())).as_deref(),
            Some("You’re out of the call. This call is full: 8 people are in it")
        );
        assert_eq!(
            ended_message(&CallEnd::ServerGone).as_deref(),
            Some("You’re out of the call. The server can’t be reached.")
        );
    }

    #[test]
    fn reads_each_persons_level() {
        let mut call = MyCall::joining("s", "p");
        call.slot = Some(2);
        call.me = 0.4;
        call.levels = vec![(0, 0.7), (5, 0.1)];
        assert_eq!(call.level(2), 0.4);
        assert_eq!(call.level(0), 0.7);
        assert_eq!(call.level(5), 0.1);
        assert_eq!(call.level(7), 0.0);
    }
}
