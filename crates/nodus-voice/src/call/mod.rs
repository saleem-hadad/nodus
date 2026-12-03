//! A server board's call, its audio (VOICE-046…VOICE-060): on the Mac and
//! Windows, with no network and no UI here. The app carries [`Frame`]s over
//! the call socket and draws [`CallStatus`].
//!
//! - On the Mac the microphone and speaker are the voice-processing unit
//!   dictation uses: one unit, shared (`capture::mac`), so a voice prompt
//!   and the call hear the same capture and the call plays on its output
//!   side, where Apple's echo cancellation can take it back out of the
//!   microphone. On Windows they're WASAPI clients of the call's own in the
//!   communications category (`capture::windows`), whose echo cancellation
//!   takes what the call plays back out.
//! - [`Sender`]: 20 ms frames through voice detection ([`VoiceDetector`],
//!   [`Gate`]) and Opus, out through a channel the caller reads.
//! - [`Mixer`]: a [`Jitter`] buffer per sender, summed and soft-clipped
//!   into the unit's output side.
//! - [`CallStatus`]: muted, prompting (a voice prompt is recording, so the
//!   call isn't sending), talking while muted, and everyone's level about
//!   20 times a second.
//!
//! The numbers (frame size, bitrate, FEC, the jitter buffer's target and
//! skipping to live) are the spike's (T-93, draft PR "Spike: live audio
//! over the server").

mod jitter;
mod level;
mod mixer;
mod sender;
mod vad;

pub use jitter::{Jitter, MAX_TARGET, MIN_TARGET, Played, Stats};
pub use level::{FULL_DB, Level, QUIET_DB, loudness, rms_db};
pub use mixer::Mixer;
pub use sender::{BITRATE, Sender, encoder};
pub use vad::{Gate, HANGOVER, Heard, OPEN_AFTER, Step, VoiceDetector};

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::watch;

use crate::recorder::OpenError;

/// A frame is 20 ms at 48 kHz.
pub const FRAME: usize = 960;
pub const FRAME_US: u64 = 20_000;
/// Levels go out after this many captured samples: 20 times a second.
const LEVELS_EVERY: usize = 2400;
/// Frames waiting for the caller to send them: a second's worth. When it
/// falls behind, new ones are dropped.
const FRAMES_QUEUE: usize = 50;

/// One 20 ms Opus frame of a talk spurt, sent or heard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The sender's count of the frames it sent, wrapping.
    pub seq: u32,
    /// The first frame of a talk spurt.
    pub start: bool,
    /// The last: the gate's hangover ran out.
    pub end: bool,
    /// When its last sample came in: µs since the Unix epoch, by the
    /// sender's clock.
    pub sent_us: u64,
    pub opus: Vec<u8>,
}

/// What the call's audio is doing, for the avatars and the call chip.
#[derive(Debug, Clone, PartialEq)]
pub struct CallStatus {
    /// Joined muted; muted sends nothing.
    pub muted: bool,
    /// A voice prompt is recording, so the call isn't sending: teammates
    /// don't hear prompts to Claude.
    pub prompting: bool,
    /// Talking while muted, as the voice unit hears it (macOS 14 and
    /// later); `None` where it can't tell.
    pub talking_while_muted: Option<bool>,
    /// Your level, 0–1, of what's sent: nothing while muted, prompting or
    /// between words.
    pub me: f32,
    /// Each sender's level, 0–1, by slot.
    pub others: Vec<(u8, f32)>,
    /// The microphone or speaker went away and couldn't be opened again.
    pub device_error: Option<String>,
}

impl Default for CallStatus {
    fn default() -> Self {
        Self {
            muted: true,
            prompting: false,
            talking_while_muted: None,
            me: 0.0,
            others: Vec::new(),
            device_error: None,
        }
    }
}

/// Why the call's audio couldn't start.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CallError {
    /// Off the Mac and Windows.
    #[error("Calls are on the Mac and Windows for now.")]
    NotOnThisPlatform,
    /// One call at a time: leave it before joining another.
    #[error("Already in a call.")]
    AlreadyInACall,
    #[error("Couldn’t open the microphone: {0}")]
    Microphone(#[from] OpenError),
}

/// Microseconds since the Unix epoch, by this Mac's clock: what frames are
/// stamped with and arrivals timed by. Only differences between one
/// sender's times matter; the jitter buffer takes the two clocks' offset in.
pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

/// The clock a call reads: [`now_us`], or a test's.
pub type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Input {
    /// Captured audio, when its last sample came in, and whether it may be
    /// sent (as things stood then).
    Samples(Vec<f32>, u64, bool),
    Stop,
}

/// The call as its audio device sees it: the voice unit's callbacks (or a
/// test's stand-in) hand it the capture and take the mix, and say what the
/// unit knows.
pub struct CallTap {
    clock: Clock,
    input: mpsc::Sender<Input>,
    mixer: Mutex<Mixer>,
    muted: AtomicBool,
    prompting: AtomicBool,
    dropped: AtomicU64,
    status: watch::Sender<CallStatus>,
    /// What the microphone hears next instead, from [`Call::feed`].
    fed: Mutex<VecDeque<f32>>,
}

impl std::fmt::Debug for CallTap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallTap").finish_non_exhaustive()
    }
}

impl CallTap {
    /// Captured audio: 48 kHz mono, after voice processing, the last
    /// sample in just now.
    pub fn input(&self, samples: &[f32]) {
        let mut fed = lock(&self.fed);
        let samples = if fed.is_empty() {
            samples.to_vec()
        } else {
            samples.iter().map(|s| fed.pop_front().unwrap_or(*s)).collect()
        };
        drop(fed);
        let _ = self.input.send(Input::Samples(samples, (self.clock)(), self.sending()));
    }

    /// Fills `out` with the call's mix for the speaker.
    pub fn output(&self, out: &mut [f32]) {
        let now = (self.clock)();
        lock(&self.mixer).fill(out, now);
    }

    /// A voice prompt started or stopped recording (VOICE-047).
    pub fn set_prompting(&self, prompting: bool) {
        self.prompting.store(prompting, Ordering::SeqCst);
        self.status
            .send_if_modified(|s| std::mem::replace(&mut s.prompting, prompting) != prompting);
    }

    /// The voice unit heard you start or stop talking while muted, or can't
    /// tell (VOICE-057).
    pub fn set_talking_while_muted(&self, talking: Option<bool>) {
        self.status
            .send_if_modified(|s| std::mem::replace(&mut s.talking_while_muted, talking) != talking);
    }

    /// The device went away and couldn't be opened again, or is back (VOICE-058).
    pub fn set_device_error(&self, error: Option<String>) {
        self.status.send_if_modified(|s| {
            if s.device_error == error {
                return false;
            }
            s.device_error = error;
            true
        });
    }

    fn sending(&self) -> bool {
        !self.muted.load(Ordering::SeqCst) && !self.prompting.load(Ordering::SeqCst)
    }

    fn publish_levels(&self, me: f32) {
        let round = |v: f32| (v * 100.0).round() / 100.0;
        let me = round(me);
        let others: Vec<(u8, f32)> = lock(&self.mixer)
            .levels()
            .into_iter()
            .map(|(slot, v)| (slot, round(v)))
            .collect();
        self.status.send_if_modified(|s| {
            if s.me == me && s.others == others {
                return false;
            }
            s.me = me;
            s.others = others;
            true
        });
    }
}

/// The call's hold on its audio device: the shared voice unit on the Mac,
/// the default microphone and speaker on Windows, or a test's stand-in.
pub trait CallDevice: Send + Sync {
    /// The call was muted or unmuted.
    fn set_muted(&self, muted: bool);
    /// The call is over: lets go of the device.
    fn stop(&mut self);
}

/// A call's audio, from joining until it's dropped (VOICE-046).
pub struct Call {
    tap: Arc<CallTap>,
    device: Box<dyn CallDevice>,
    frames: Option<tokio::sync::mpsc::Receiver<Frame>>,
    sending: Option<thread::JoinHandle<()>>,
    status: watch::Receiver<CallStatus>,
}

impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call").finish_non_exhaustive()
    }
}

impl Call {
    /// Joins, muted, on the voice unit dictation shares (macOS) or the
    /// default microphone and speaker (Windows); elsewhere
    /// [`CallError::NotOnThisPlatform`].
    pub fn start() -> Result<Self, CallError> {
        Self::with_device(crate::capture::open_call, Box::new(now_us))
    }

    /// Joins on the device `open` starts with the tap it should feed, by
    /// `clock`.
    pub fn with_device(
        open: impl FnOnce(Arc<CallTap>) -> Result<Box<dyn CallDevice>, CallError>,
        clock: Clock,
    ) -> Result<Self, CallError> {
        let (input, samples) = mpsc::channel();
        let (status_tx, status) = watch::channel(CallStatus::default());
        let tap = Arc::new(CallTap {
            clock,
            input,
            mixer: Mutex::new(Mixer::new()),
            muted: AtomicBool::new(true),
            prompting: AtomicBool::new(false),
            dropped: AtomicU64::new(0),
            status: status_tx,
            fed: Mutex::new(VecDeque::new()),
        });
        let (frames_tx, frames) = tokio::sync::mpsc::channel(FRAMES_QUEUE);
        let worker = Arc::clone(&tap);
        let sending = thread::Builder::new()
            .name("nodus-call-send".into())
            .spawn(move || send(&worker, &samples, &frames_tx))
            .map_err(|_| CallError::Microphone(OpenError::NotReadable))?;
        let stop = |sending: thread::JoinHandle<()>| {
            let _ = tap.input.send(Input::Stop);
            let _ = sending.join();
        };
        let device = match open(Arc::clone(&tap)) {
            Ok(device) => device,
            Err(err) => {
                stop(sending);
                return Err(err);
            }
        };
        device.set_muted(true);
        Ok(Self {
            tap,
            device,
            frames: Some(frames),
            sending: Some(sending),
            status,
        })
    }

    /// The frames to send, as they're encoded: taken once.
    pub fn take_frames(&mut self) -> Option<tokio::sync::mpsc::Receiver<Frame>> {
        self.frames.take()
    }

    /// A frame from the sender in `slot`, just in. False when it came too
    /// late to play.
    pub fn hear(&self, slot: u8, frame: Frame) -> bool {
        let now = (self.tap.clock)();
        lock(&self.tap.mixer).hear(slot, frame, now)
    }

    /// The sender in `slot` left: its buffer and level go.
    pub fn forget(&self, slot: u8) {
        lock(&self.tap.mixer).forget(slot);
        self.tap.status.send_if_modified(|s| {
            let before = s.others.len();
            s.others.retain(|(other, _)| *other != slot);
            s.others.len() != before
        });
    }

    /// Mutes or unmutes your send (VOICE-051).
    pub fn set_muted(&self, muted: bool) {
        self.tap.muted.store(muted, Ordering::SeqCst);
        self.device.set_muted(muted);
        self.tap.status.send_if_modified(|s| {
            let mut changed = std::mem::replace(&mut s.muted, muted) != muted;
            if !muted && s.talking_while_muted == Some(true) {
                s.talking_while_muted = Some(false);
                changed = true;
            }
            changed
        });
    }

    /// What the call's audio is doing now.
    pub fn status(&self) -> CallStatus {
        self.status.borrow().clone()
    }

    /// [`Call::status`] as it changes: on every change of state, and as the
    /// levels move, about 20 times a second at most.
    pub fn watch(&self) -> watch::Receiver<CallStatus> {
        self.status.clone()
    }

    /// The jitter buffer's counts for the sender in `slot`.
    pub fn stats(&self, slot: u8) -> Option<Stats> {
        lock(&self.tap.mixer).jitter(slot).map(Jitter::stats)
    }

    /// Frames the caller didn't take in time, so dropped.
    pub fn dropped(&self) -> u64 {
        self.tap.dropped.load(Ordering::Relaxed)
    }

    /// What the microphone hears next, sample for sample, is `samples`
    /// (48 kHz mono) instead, after anything fed before: for the app's test
    /// driver, since echo cancellation takes out anything the speakers play
    /// (a person can't be stood in for by playing them).
    pub fn feed(&self, samples: &[f32]) {
        lock(&self.tap.fed).extend(samples.iter().copied());
    }

    /// The voice unit's muted-speech signal (VOICE-057), as if it heard
    /// someone start or stop talking: for the app's test driver, for the
    /// same reason as [`Call::feed`].
    pub fn stand_in_muted_talk(&self, talking: bool) {
        self.tap.set_talking_while_muted(Some(talking));
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        self.device.stop();
        let _ = self.tap.input.send(Input::Stop);
        if let Some(sending) = self.sending.take() {
            let _ = sending.join();
        }
    }
}

/// The send's thread: captured audio in, frames out, levels published.
fn send(tap: &CallTap, samples: &mpsc::Receiver<Input>, frames: &tokio::sync::mpsc::Sender<Frame>) {
    let mut sender = Sender::new();
    let mut since_levels = 0;
    while let Ok(Input::Samples(chunk, captured_us, sending)) = samples.recv() {
        sender.push(&chunk, captured_us, sending, &mut |frame| {
            if let Err(tokio::sync::mpsc::error::TrySendError::Full(_)) = frames.try_send(frame)
                && tap.dropped.fetch_add(1, Ordering::Relaxed) == 0
            {
                tracing::warn!("[call] frames aren't being sent fast enough; dropping some");
            }
        });
        since_levels += chunk.len();
        if since_levels >= LEVELS_EVERY {
            since_levels %= LEVELS_EVERY;
            tap.publish_levels(sender.level());
        }
    }
}
