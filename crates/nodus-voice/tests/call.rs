//! A call's audio end to end, on a stand-in device and a clock the test
//! moves (VOICE-046…VOICE-057): joining muted, what's sent, a voice prompt
//! muting the send, what's heard and played, levels, leaving.

use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use nodus_voice::call::{Call, CallDevice, CallError, CallStatus, CallTap, FRAME, FRAME_US, Frame};

const RATE: usize = 48_000;

struct Device {
    muted: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

impl CallDevice for Device {
    fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::SeqCst);
    }
    fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
    }
}

/// A call on a stand-in device, and what the test needs to drive it.
struct Rig {
    call: Call,
    tap: Arc<CallTap>,
    clock: Arc<AtomicU64>,
    muted: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

impl Rig {
    fn new() -> Self {
        let clock = Arc::new(AtomicU64::new(1_000_000));
        let muted = Arc::new(AtomicBool::new(false));
        let stopped = Arc::new(AtomicBool::new(false));
        let tap = Arc::new(Mutex::new(None));
        let (m, s, t) = (muted.clone(), stopped.clone(), tap.clone());
        let time = clock.clone();
        let call = Call::with_device(
            move |tap| {
                *t.lock().unwrap() = Some(tap);
                Ok(Box::new(Device { muted: m, stopped: s }))
            },
            Box::new(move || time.load(Ordering::SeqCst)),
        )
        .unwrap();
        let tap = tap.lock().unwrap().take().unwrap();
        Self {
            call,
            tap,
            clock,
            muted,
            stopped,
        }
    }

    /// The device captures `signal`, 480 samples (10 ms) at a time.
    fn capture(&self, signal: &[f32]) {
        for chunk in signal.chunks(480) {
            self.clock.fetch_add(10_000, Ordering::SeqCst);
            self.tap.input(chunk);
        }
    }
}

/// A voice saying syllables (180 ms on, 70 ms off), its loudest at `db`
/// dBFS, over quiet room noise.
fn speech(n: usize, db: f32) -> Vec<f32> {
    let gain = 10f32.powf(db / 20.0) / 0.883;
    let mut seed = 99u32;
    (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let syllable = t % 0.25;
            let env = if syllable < 0.18 {
                (PI * syllable / 0.18).sin()
            } else {
                0.0
            };
            let phase = TAU * (130.0 * t - 12.0 / (TAU * 3.0) * (TAU * 3.0 * t).cos());
            let v: f32 = (1..12).map(|h| (phase * h as f32).sin() / h as f32).sum();
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * 0.005;
            gain * env * v + noise
        })
        .collect()
}

/// Room noise alone.
fn room(n: usize) -> Vec<f32> {
    speech(n, -200.0)
}

/// Frames the call has sent, once the send has gone quiet for 300 ms.
fn sent(frames: &mut tokio::sync::mpsc::Receiver<Frame>) -> Vec<Frame> {
    let mut out = Vec::new();
    let mut quiet_since = Instant::now();
    while quiet_since.elapsed() < Duration::from_millis(300) {
        match frames.try_recv() {
            Ok(frame) => {
                out.push(frame);
                quiet_since = Instant::now();
            }
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    out
}

/// Waits for the status to satisfy `ok`.
fn wait_for(call: &Call, ok: impl Fn(&CallStatus) -> bool) -> CallStatus {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let status = call.status();
        if ok(&status) || Instant::now() > deadline {
            return status;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn joins_muted_and_sends_only_speech_once_unmuted() {
    let mut rig = Rig::new();
    let mut frames = rig.call.take_frames().unwrap();
    assert!(rig.call.take_frames().is_none());
    let status = rig.call.status();
    assert!(status.muted && !status.prompting);
    assert!(rig.muted.load(Ordering::SeqCst), "the device hears it's muted");
    // Muted: talking sends nothing.
    rig.capture(&room(RATE * 2));
    rig.capture(&speech(RATE, -22.0));
    assert!(sent(&mut frames).is_empty());
    assert_eq!(rig.call.status().me, 0.0);
    // Unmuted: room noise still sends nothing; speech does, as one spurt.
    rig.call.set_muted(false);
    assert!(!rig.call.status().muted && !rig.muted.load(Ordering::SeqCst));
    rig.capture(&room(RATE));
    assert!(sent(&mut frames).is_empty());
    // Stopping mid-syllable: your ring is up while you talk.
    rig.capture(&speech(RATE * 9 / 10, -22.0));
    let status = wait_for(&rig.call, |s| s.me > 0.3);
    assert!(status.me > 0.3, "{status:?}");
    rig.capture(&room(RATE / 2));
    let out = sent(&mut frames);
    assert!(out.len() >= 40, "{} frames", out.len());
    assert!(out[0].start && out.last().unwrap().end);
    assert!(out.iter().enumerate().all(|(i, f)| f.seq == i as u32));
}

/// What's fed stands in for what the microphone hears, for as long as it
/// lasts; then the microphone is heard again.
#[test]
fn speech_fed_in_is_sent_as_if_heard() {
    let mut rig = Rig::new();
    let mut frames = rig.call.take_frames().unwrap();
    rig.call.set_muted(false);
    rig.capture(&room(RATE * 2));
    rig.call.feed(&speech(RATE, -22.0));
    // The device captures room noise; the call hears the speech.
    rig.capture(&room(RATE));
    rig.capture(&room(RATE / 2));
    let out = sent(&mut frames);
    assert!(out.len() >= 40, "{} frames", out.len());
    assert!(out[0].start && out.last().unwrap().end);
    // Fed out: room noise sends nothing again.
    rig.capture(&room(RATE));
    assert!(sent(&mut frames).is_empty());
}

#[test]
fn a_voice_prompt_mutes_the_send_and_says_so() {
    let mut rig = Rig::new();
    let mut frames = rig.call.take_frames().unwrap();
    rig.call.set_muted(false);
    rig.capture(&room(RATE * 2));
    // The voice unit says a prompt is recording.
    rig.tap.set_prompting(true);
    let status = rig.call.status();
    assert!(status.prompting && !status.muted);
    rig.capture(&speech(RATE, -22.0));
    rig.capture(&room(RATE / 2));
    assert!(sent(&mut frames).is_empty(), "teammates don't hear prompts to Claude");
    rig.tap.set_prompting(false);
    assert!(!rig.call.status().prompting);
    rig.capture(&speech(RATE, -22.0));
    assert!(!sent(&mut frames).is_empty());
}

#[test]
fn talking_while_muted_is_reported_and_cleared_on_unmute() {
    let rig = Rig::new();
    assert_eq!(rig.call.status().talking_while_muted, None);
    rig.tap.set_talking_while_muted(Some(false));
    rig.tap.set_talking_while_muted(Some(true));
    assert_eq!(rig.call.status().talking_while_muted, Some(true));
    rig.call.set_muted(false);
    assert_eq!(rig.call.status().talking_while_muted, Some(false));
    rig.tap.set_device_error(Some("gone".into()));
    assert_eq!(rig.call.status().device_error.as_deref(), Some("gone"));
    rig.tap.set_device_error(None);
    assert_eq!(rig.call.status().device_error, None);
}

#[test]
fn plays_what_it_hears_and_shows_each_senders_level() {
    // Alice talks; her frames reach Bob 60 ms later, in slot 3.
    let mut alice = Rig::new();
    let mut frames = alice.call.take_frames().unwrap();
    alice.call.set_muted(false);
    alice.capture(&room(RATE * 2));
    alice.capture(&speech(RATE, -22.0));
    alice.capture(&room(RATE / 2));
    let spurt = sent(&mut frames);
    assert!(!spurt.is_empty());
    let first_sent = spurt[0].sent_us;

    let bob = Rig::new();
    let mut arrivals: Vec<Frame> = spurt;
    bob.clock.store(first_sent, Ordering::SeqCst);
    let mut played = Vec::new();
    let mut out = vec![0.0f32; FRAME];
    let mut peak_level = 0.0f32;
    for _ in 0..150 {
        let now = bob.clock.load(Ordering::SeqCst);
        while arrivals.first().is_some_and(|f| f.sent_us + 60_000 <= now) {
            assert!(bob.call.hear(3, arrivals.remove(0)));
        }
        bob.tap.output(&mut out);
        played.extend_from_slice(&out);
        // Bob's own (silent) capture keeps the levels coming.
        bob.tap.input(&[0.0; FRAME]);
        bob.clock.fetch_add(FRAME_US, Ordering::SeqCst);
        // Time for the send's thread to publish them.
        std::thread::sleep(Duration::from_millis(2));
        if let Some((_, level)) = bob.call.status().others.iter().find(|(slot, _)| *slot == 3) {
            peak_level = peak_level.max(*level);
        }
    }
    let stats = bob.call.stats(3).unwrap();
    assert!(stats.played >= 40, "{stats:?}");
    assert_eq!((stats.late, stats.skipped), (0, 0), "{stats:?}");
    let loud = played.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(loud > 0.05, "{loud}");
    assert!(played.iter().all(|s| s.abs() <= 1.0));
    let status = wait_for(&bob.call, |s| s.others.iter().any(|(slot, _)| *slot == 3));
    assert!(status.others.iter().any(|(slot, _)| *slot == 3), "{status:?}");
    assert!(peak_level > 0.3, "{peak_level}");
    // Alice leaves: her buffer and ring go.
    bob.call.forget(3);
    assert!(bob.call.stats(3).is_none());
    assert!(bob.call.status().others.iter().all(|(slot, _)| *slot != 3));
}

#[test]
fn leaving_lets_go_of_the_device() {
    let rig = Rig::new();
    let stopped = rig.stopped.clone();
    assert!(!stopped.load(Ordering::SeqCst));
    drop(rig);
    assert!(stopped.load(Ordering::SeqCst));
    // A device that won't open: no call.
    let err = Call::with_device(
        |_| Err(CallError::Microphone(nodus_voice::OpenError::NotReadable)),
        Box::new(|| 0),
    )
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "Couldn’t open the microphone: Could not start audio source"
    );
}

#[cfg(not(any(target_os = "macos", windows)))]
#[test]
fn calls_are_on_the_mac_and_windows_for_now() {
    let err = Call::start().unwrap_err();
    assert_eq!(err, CallError::NotOnThisPlatform);
    assert_eq!(err.to_string(), "Calls are on the Mac and Windows for now.");
}

/// On Windows a call opens the default microphone and speaker (VOICE-046).
/// Where there are none (CI's runners), it says the microphone couldn't
/// open, never that calls aren't on Windows; `NODUS_CALL_DEVICES=1` says
/// there are. Where there are, both run, checked without a sound: speech
/// fed into the capture goes out at the capture's pace, and someone's
/// frames of silence play on the speaker.
#[cfg(windows)]
#[test]
fn a_call_opens_the_default_devices_on_windows() {
    use nodus_voice::call::{encoder, now_us};
    let mut call = match Call::start() {
        Ok(call) => call,
        Err(err) => {
            assert!(matches!(err, CallError::Microphone(_)), "{err:?}");
            assert!(std::env::var_os("NODUS_CALL_DEVICES").is_none(), "{err}");
            return;
        }
    };
    assert_eq!(Call::start().unwrap_err(), CallError::AlreadyInACall);
    let mut frames = call.take_frames().unwrap();
    call.set_muted(false);
    let start = Instant::now();
    // 3.5 s for the capture to take in: room noise for the detector's
    // floor, then a word.
    call.feed(&room(RATE * 2));
    call.feed(&speech(RATE, -22.0));
    call.feed(&room(RATE / 2));
    // Meanwhile someone's silence comes in as it's made, for 3 s.
    let mut encoder = encoder();
    let mut packet = vec![0u8; 1276];
    let mut out = Vec::new();
    for seq in 0..150u32 {
        let due = start + Duration::from_micros(u64::from(seq) * FRAME_US);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let len = encoder.encode(&[0.0; FRAME], FRAME, &mut packet).unwrap();
        call.hear(
            1,
            Frame {
                seq,
                start: seq == 0,
                end: seq == 149,
                sent_us: now_us(),
                opus: packet[..len].to_vec(),
            },
        );
        out.extend(std::iter::from_fn(|| frames.try_recv().ok()));
    }
    while !out.last().is_some_and(|f| f.end) && start.elapsed() < Duration::from_secs(8) {
        match frames.try_recv() {
            Ok(frame) => out.push(frame),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert!(out.len() >= 40, "{} frames", out.len());
    assert!(out[0].start && out.last().unwrap().end);
    // The word ends 3 s into what was fed: it went out as it was captured.
    assert!(start.elapsed() >= Duration::from_secs(3), "{:?}", start.elapsed());
    let stats = call.stats(1).unwrap();
    assert!(stats.played >= 75, "{stats:?}");
    assert_eq!(call.status().device_error, None);
    // A voice prompt records on a client of its own; the call stops
    // sending while it does (VOICE-047).
    let recording = nodus_voice::Recording::start().unwrap();
    assert!(call.status().prompting);
    recording.cancel();
    assert!(!call.status().prompting);
    // Leaving lets go: another call can join.
    drop(call);
    drop(Call::start().unwrap());
}

/// Two people on a call, only when asked: Alice on a stand-in device, Bob on
/// this machine's default microphone and speaker, with the speaker looped
/// back into the microphone (a virtual cable, as the call-audio workflow
/// installs). Alice talks; Bob's speaker plays her, his microphone hears
/// it and his call sends it, and Alice hears it back from him.
#[cfg(windows)]
#[test]
#[ignore = "needs the default speaker looped back into the default microphone"]
#[allow(clippy::print_stderr)] // A live check says what it found.
fn two_people_hear_each_other_on_windows() {
    use nodus_voice::call::now_us;
    let mut bob = Call::start().expect("the default devices open");
    let mut bob_frames = bob.take_frames().unwrap();
    bob.set_muted(false);
    let tap = Arc::new(Mutex::new(None));
    let t = tap.clone();
    let mut alice = Call::with_device(
        move |tap| {
            *t.lock().unwrap() = Some(tap);
            Ok(Box::new(Device {
                muted: Arc::default(),
                stopped: Arc::default(),
            }))
        },
        Box::new(now_us),
    )
    .unwrap();
    let alice_device = tap.lock().unwrap().take().unwrap();
    let mut alice_frames = alice.take_frames().unwrap();
    alice.set_muted(false);
    // Room noise for her detector's floor, 3 s of talk (Bob's detector
    // finds its floor in the first of it), then time for it to come back.
    let says = [room(RATE * 2), speech(RATE * 3, -22.0), room(RATE * 3)].concat();
    let mut heard = Vec::new();
    let mut out = [0.0f32; 480];
    let (mut alice_sent, mut bob_sent) = (0, 0);
    let start = Instant::now();
    // Alice's device, 10 ms at a time, and the server between them.
    for (i, chunk) in says.chunks(480).enumerate() {
        let due = start + Duration::from_millis(10 * i as u64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        alice_device.input(chunk);
        alice_device.output(&mut out);
        heard.extend_from_slice(&out);
        while let Ok(frame) = alice_frames.try_recv() {
            alice_sent += 1;
            bob.hear(1, frame);
        }
        while let Ok(frame) = bob_frames.try_recv() {
            bob_sent += 1;
            alice.hear(2, frame);
        }
    }
    let bob_played = bob.stats(1).map_or(0, |s| s.played);
    let alice_played = alice.stats(2).map_or(0, |s| s.played);
    let loudest = heard.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    eprintln!(
        "Alice sent {alice_sent} frames and Bob's speaker played {bob_played}; \
         Bob's microphone sent {bob_sent} and Alice played {alice_played}, loudest {loudest}; {:?}",
        bob.status()
    );
    assert!(alice_sent >= 100, "Alice talks");
    assert!(bob_played >= alice_sent * 9 / 10, "Bob's speaker plays her");
    assert!(bob_sent >= 50, "Bob's microphone hears it");
    assert!(alice_played >= 50 && loudest > 0.05, "Alice hears Bob");
}
