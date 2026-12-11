//! A server board's call, from the phone (27 MOB-240…MOB-252): the Mac's
//! own call audio (`nodus_voice::call`: voice detection, Opus, a jitter
//! buffer per sender and their mix, VOICE-046…) with the app's Swift audio
//! engine as its device, carried over `nodus_remote::CallLink`, which opens
//! the call socket, moves the audio to UDP where the server offers it and
//! back when it goes quiet (SRV-187…SRV-199).
//!
//! Swift hands [`CallLink::input`] what the microphone hears, after voice
//! processing, and plays what [`CallLink::output`] gives. The rest is the
//! Mac's: frames go out only while unmuted and someone talks, those that
//! come in wait in their sender's jitter buffer, and senders who left the
//! roster (`ev:call`, which the [`Machine`] hands on) are forgotten. Swift
//! hears the call's state as it changes, and how it ended.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use nodus_domain::CallRoster;
use nodus_remote::wire::call_socket::{AudioHeader, SPURT_END, SPURT_START};
use nodus_remote::{CallEnd, CallLinkEvent, CallLinkEvents};
use nodus_voice::call::{Call, CallDevice, CallError, CallStatus, CallTap, Frame};
use nodus_voice::resample::Resampler;
use tokio::sync::mpsc;

use crate::machine::{Machine, MachineError};

/// The rate a call's audio is at, both ways: 48 kHz mono, as the Mac's
/// (VOICE-048).
pub const CALL_RATE: u32 = 48_000;

/// What the phone says when its member joined the call on another device
/// (MOB-242).
pub const OTHER_DEVICE: &str = "You joined from another device.";

/// What it says when the server's connection went with the call.
pub const SERVER_GONE: &str = "You’re out of the call. The server can’t be reached.";

/// Where the phone's call is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CallPhase {
    /// On the call socket's way in.
    Joining,
    /// In: sending and hearing.
    In,
    /// The call socket dropped and it's getting back in; the machine's
    /// connection is still up.
    Reconnecting,
}

/// Someone's level, 0–1, by the slot their frames carry.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct CallLevel {
    pub slot: u8,
    pub level: f32,
}

/// The phone's call, as the bar draws it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CallState {
    pub project_id: String,
    pub phase: CallPhase,
    /// The slot it sends and is heard as, once in; kept while reconnecting.
    /// The roster's person with it is this phone.
    pub slot: Option<u8>,
    /// Joined muted (VOICE-051); muted sends nothing (MOB-246).
    pub muted: bool,
    /// A voice prompt is recording, so the call isn't sending (MOB-248).
    pub prompting: bool,
    /// Its own level, 0–1, of what it sends.
    pub me: f32,
    /// The others' levels, by slot.
    pub levels: Vec<CallLevel>,
}

/// What a [`CallLink`] tells the app, from the Rust runtime's threads.
#[uniffi::export(foreign)]
pub trait CallListener: Send + Sync {
    /// The call's state changed: as it gets in, mutes, and as levels move,
    /// about 20 times a second at most.
    fn changed(&self, state: CallState);
    /// Out of the call for good, and why in words to show under the bar
    /// (MOB-242, MOB-243); none after Leave. Nothing comes after it.
    fn ended(&self, message: Option<String>);
}

/// The phone in one board's call, from Join until it ends. Dropping it
/// leaves.
#[derive(uniffi::Object)]
pub struct CallLink {
    project_id: String,
    link: Arc<nodus_remote::CallLink>,
    call: Arc<Call>,
    tap: Arc<CallTap>,
    /// What turns the microphone's rate into the call's, once it isn't
    /// the call's.
    resampler: Mutex<Option<(u32, Resampler)>>,
    state: Arc<Mutex<CallState>>,
}

impl std::fmt::Debug for CallLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallLink")
            .field("project_id", &self.project_id)
            .finish_non_exhaustive()
    }
}

#[uniffi::export]
impl CallLink {
    /// Joins `project_id`'s call on `machine`, muted (MOB-242), and keeps
    /// it until Leave or its end. It fails at once, in the machine's words,
    /// while the machine isn't connected or has no calls (SRV-187); a
    /// refusal from the server comes as its end. Swift starts its audio
    /// engine beside it, and hands it the microphone from then on.
    #[uniffi::constructor]
    pub fn join(
        machine: &Arc<Machine>,
        project_id: String,
        listener: Arc<dyn CallListener>,
    ) -> Result<Arc<Self>, MachineError> {
        let remote = machine.remote();
        remote.can_call()?;
        let (mut call, tap) = phone_audio().map_err(|err| MachineError::Call {
            channel: nodus_remote::CALL_CHANNEL.to_owned(),
            message: err.to_string(),
        })?;
        let (link, events) = remote.join_call(&project_id)?;
        let link = Arc::new(link);
        let frames = call.take_frames().unwrap_or_else(|| mpsc::channel(1).1);
        let call = Arc::new(call);
        let state = Arc::new(Mutex::new(CallState {
            project_id: project_id.clone(),
            phase: CallPhase::Joining,
            slot: None,
            muted: true,
            prompting: false,
            me: 0.0,
            levels: Vec::new(),
        }));
        let (rosters, heard) = mpsc::unbounded_channel();
        machine.calls().add(&project_id, rosters);
        let carry = Carry {
            link: Arc::clone(&link),
            events,
            call: Arc::clone(&call),
            frames,
            rosters: heard,
            listener,
            state: Arc::clone(&state),
            slot: None,
        };
        crate::runtime().spawn(carry.run());
        Ok(Arc::new(Self {
            project_id,
            link,
            call,
            tap,
            resampler: Mutex::new(None),
            state,
        }))
    }

    /// The project whose call it is.
    pub fn project_id(&self) -> String {
        self.project_id.clone()
    }

    /// The call's state now.
    pub fn state(&self) -> CallState {
        lock(&self.state).clone()
    }

    /// What the microphone heard just now, after voice processing: mono, at
    /// `rate` (turned into 48 kHz here when it isn't).
    #[allow(clippy::needless_pass_by_value, reason = "UniFFI hands Swift's array over as a Vec")]
    pub fn input(&self, samples: Vec<f32>, rate: u32) {
        if rate == CALL_RATE || rate == 0 {
            self.tap.input(&samples);
            return;
        }
        let mut resampler = lock(&self.resampler);
        if resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
            *resampler = Some((rate, Resampler::new(rate, CALL_RATE)));
        }
        if let Some((_, resampler)) = resampler.as_mut() {
            let samples = resampler.process(&samples);
            self.tap.input(&samples);
        }
    }

    /// The call's mix for the speaker: `count` samples, 48 kHz mono.
    pub fn output(&self, count: u32) -> Vec<f32> {
        let mut out = vec![0.0; count as usize];
        self.tap.output(&mut out);
        out
    }

    /// Mutes or unmutes what the phone sends (MOB-246).
    pub fn set_muted(&self, muted: bool) {
        self.call.set_muted(muted);
    }

    /// A voice prompt started or stopped recording on the phone (MOB-248):
    /// while it records, the call sends nothing, and the roster says so.
    pub fn set_prompting(&self, prompting: bool) {
        self.tap.set_prompting(prompting);
    }

    /// Whether its audio goes over UDP now (SRV-199), rather than on the
    /// call socket: for tests and diagnostics, as the bar shows nothing of
    /// it (MOB-245).
    pub fn over_udp(&self) -> bool {
        self.link.over_udp()
    }

    /// Out of the call (MOB-246): the server hears at once, and the
    /// listener hears it ended, with nothing to say.
    pub fn leave(&self) {
        self.link.leave();
    }
}

impl Drop for CallLink {
    fn drop(&mut self) {
        self.link.leave();
    }
}

/// How a call that ended without Leave says so (MOB-242, MOB-243).
pub(crate) fn ended_message(end: &CallEnd) -> Option<String> {
    match end {
        CallEnd::Left => None,
        CallEnd::OtherDevice => Some(OTHER_DEVICE.to_owned()),
        CallEnd::Refused(message) => Some(message.clone()),
        CallEnd::ServerGone => Some(SERVER_GONE.to_owned()),
    }
}

/// The call's audio, with Swift as its device: what it captures comes
/// through [`CallLink::input`], and what it plays through
/// [`CallLink::output`].
fn phone_audio() -> Result<(Call, Arc<CallTap>), CallError> {
    let kept = Arc::new(Mutex::new(None));
    let keeping = Arc::clone(&kept);
    let call = Call::with_device(
        move |tap| {
            *lock(&keeping) = Some(tap);
            Ok(Box::new(Phone))
        },
        Box::new(nodus_voice::call::now_us),
    )?;
    let tap = lock(&kept).take().expect("the call's tap, as it started");
    Ok((call, tap))
}

/// The phone's side of the device: its engine runs in Swift, which starts
/// and stops it, and mutes by sending nothing.
struct Phone;

impl CallDevice for Phone {
    fn set_muted(&self, _muted: bool) {}

    fn stop(&mut self) {}
}

/// The calls on a machine, by project, each with where its roster goes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Calls(Arc<Mutex<Vec<CallOf>>>);

/// A call on a machine: its project, and where its rosters go.
type CallOf = (String, mpsc::UnboundedSender<CallRoster>);

impl Calls {
    fn add(&self, project: &str, rosters: mpsc::UnboundedSender<CallRoster>) {
        let mut calls = lock(&self.0);
        calls.retain(|(_, rosters)| !rosters.is_closed());
        calls.push((project.to_owned(), rosters));
    }

    /// Hands `roster` to the calls of its project, forgetting the ones that
    /// ended.
    pub(crate) fn hand(&self, roster: &CallRoster) {
        lock(&self.0).retain(|(project, rosters)| project != &roster.project || rosters.send(roster.clone()).is_ok());
    }
}

/// The task behind a [`CallLink`]: frames out and in, the call's state,
/// and the rosters, until the call ends.
struct Carry {
    link: Arc<nodus_remote::CallLink>,
    events: CallLinkEvents,
    call: Arc<Call>,
    frames: mpsc::Receiver<Frame>,
    rosters: mpsc::UnboundedReceiver<CallRoster>,
    listener: Arc<dyn CallListener>,
    state: Arc<Mutex<CallState>>,
    slot: Option<u8>,
}

impl Carry {
    async fn run(mut self) {
        let end = self.carry().await;
        // The link goes with its last holder: the server hears it left.
        self.link.leave();
        self.listener.ended(ended_message(&end));
    }

    async fn carry(&mut self) -> CallEnd {
        let mut status = self.call.watch();
        self.status(&status.borrow_and_update());
        // What the server's roster says of a voice prompt here (MOB-248):
        // nothing on each new call socket, until it's told.
        let mut told_prompting = false;
        loop {
            tokio::select! {
                event = self.events.next() => match event {
                    Some(CallLinkEvent::Joined(slot)) => {
                        self.slot = Some(slot);
                        self.update(|state| {
                            let changed = state.phase != CallPhase::In || state.slot != Some(slot);
                            state.phase = CallPhase::In;
                            state.slot = Some(slot);
                            changed
                        });
                        told_prompting = false;
                        tell_prompting(&self.link, self.call.status().prompting, &mut told_prompting);
                    }
                    Some(CallLinkEvent::Reconnecting) => self.update(|state| {
                        // Still joining until it's first in.
                        let changed = state.phase == CallPhase::In;
                        if changed {
                            state.phase = CallPhase::Reconnecting;
                        }
                        changed
                    }),
                    Some(CallLinkEvent::Audio(frame)) => hear(&self.call, &frame, self.slot),
                    Some(CallLinkEvent::Ended(end)) => return end,
                    None => return CallEnd::ServerGone,
                },
                Some(frame) = self.frames.recv() => {
                    let header = AudioHeader {
                        slot: self.slot.unwrap_or(0),
                        flags: if frame.start { SPURT_START } else { 0 } | if frame.end { SPURT_END } else { 0 },
                        seq: frame.seq,
                        sent_us: frame.sent_us,
                    };
                    self.link.send_audio(header.frame(&frame.opus));
                }
                Some(roster) = self.rosters.recv() => forget_who_left(&self.call, &roster, self.slot),
                Ok(()) = status.changed() => {
                    let prompting = {
                        let now = status.borrow_and_update();
                        self.status(&now);
                        now.prompting
                    };
                    tell_prompting(&self.link, prompting, &mut told_prompting);
                }
            }
        }
    }

    /// Changes the state, and tells the listener when it did.
    fn update(&self, change: impl FnOnce(&mut CallState) -> bool) {
        let changed = {
            let mut state = lock(&self.state);
            change(&mut state).then(|| state.clone())
        };
        if let Some(state) = changed {
            self.listener.changed(state);
        }
    }

    /// The call's audio status, into its state.
    fn status(&self, status: &CallStatus) {
        self.update(|state| {
            let before = state.clone();
            state.muted = status.muted;
            state.prompting = status.prompting;
            state.me = status.me;
            state.levels = status
                .others
                .iter()
                .map(|&(slot, level)| CallLevel { slot, level })
                .collect();
            *state != before
        });
    }
}

/// An audio frame from someone else in the call, to its sender's jitter
/// buffer. Frames of a version this build doesn't read, and any with the
/// phone's own slot, are skipped.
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

/// MOB-248: tells the server a voice prompt started or stopped, when its
/// roster says otherwise; nothing while the link isn't in.
fn tell_prompting(link: &nodus_remote::CallLink, prompting: bool, told: &mut bool) {
    if prompting != *told && link.set_prompting(prompting) {
        *told = prompting;
    }
}

/// SRV-192: the senders no longer in the call go: their buffers and levels.
fn forget_who_left(call: &Call, roster: &CallRoster, mine: Option<u8>) {
    for (slot, _) in call.status().others {
        if Some(slot) != mine && !roster.people.iter().any(|p| p.slot == slot) {
            call.forget(slot);
        }
    }
}

/// A login's colour (SRV-181), as the board's presence and the Mac's call
/// draw it: for the call bar's avatars, whose roster has none (MOB-247).
#[uniffi::export]
pub fn login_color(login: &str) -> String {
    nodus_domain::presence_color(login).to_owned()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_why_a_call_ended_in_the_phones_words() {
        assert_eq!(ended_message(&CallEnd::Left), None);
        assert_eq!(ended_message(&CallEnd::OtherDevice).as_deref(), Some(OTHER_DEVICE));
        assert_eq!(
            ended_message(&CallEnd::Refused("This call is full: 8 people are in it".into())).as_deref(),
            Some("This call is full: 8 people are in it")
        );
        assert_eq!(ended_message(&CallEnd::ServerGone).as_deref(), Some(SERVER_GONE));
    }

    #[test]
    fn rosters_reach_their_projects_calls_until_they_end() {
        let calls = Calls::default();
        let (shop, mut shops) = mpsc::unbounded_channel();
        let (kiosk, kiosks) = mpsc::unbounded_channel();
        calls.add("shop", shop);
        calls.add("kiosk", kiosk);
        let roster = CallRoster {
            project: "shop".into(),
            people: Vec::new(),
        };
        calls.hand(&roster);
        assert_eq!(shops.try_recv().unwrap(), roster);

        // One that ended is forgotten as a roster for it comes.
        drop(kiosks);
        calls.hand(&CallRoster {
            project: "kiosk".into(),
            people: Vec::new(),
        });
        assert_eq!(lock(&calls.0).len(), 1);
    }

    #[test]
    fn a_login_has_its_presence_colour() {
        assert_eq!(login_color("octo"), nodus_domain::presence_color("Octo"));
    }
}
