//! Voice detection for the call's send (VOICE-050): only speech is sent.
//!
//! The spike's −45 dBFS energy gate opened on room noise once the voice
//! unit's automatic gain had lifted it (23–56 % of "silent" frames), so
//! this one listens for a voice rather than a level. A 20 ms frame is
//! speech when it stands well above the noise floor (the quietest frame of
//! the last 3 s) and is voiced: periodic at a pitch a voice has, which
//! steady noise, key clicks and bumps aren't. Two such frames in a row
//! open the gate (one alone is a room sound). Once it's open, any frame
//! well above the floor keeps it open (a word's unvoiced ends: s, t, f),
//! and a 200 ms hangover lets the word finish.

use std::collections::VecDeque;
use std::f32::consts::PI;

use super::FRAME;
use super::level::rms_db;
use crate::resample::RATE;

/// The floor is the quietest frame of the last 3 s.
const FLOOR_FRAMES: usize = 150;
/// Below this a frame never counts, whatever the floor (dBFS).
const MIN_DB: f32 = -50.0;
/// Quieter than any room the voice unit's automatic gain hands over: the
/// unit starting up (dBFS).
const SILENT_DB: f32 = -90.0;
/// After silence (and at first), the unit's gain ramps up from nothing:
/// the floor leaves out the next 500 ms, which are quieter than the room.
const SETTLE_FRAMES: u32 = 25;
/// How far above the floor a frame must be to count (dB).
const ABOVE_FLOOR_DB: f32 = 9.0;
/// The normalised autocorrelation a voiced frame reaches at its pitch period.
const VOICED: f32 = 0.5;
/// Pitch is looked for at 8 kHz, between 400 Hz and 80 Hz.
const DECIMATE: usize = 6;
const MIN_LAG: usize = 20;
const MAX_LAG: usize = 100;
/// The last 40 ms at 8 kHz, so a low voice has a few periods in view.
const HISTORY: usize = 2 * FRAME / DECIMATE;
/// Speech frames in a row that open the gate: one alone is a room sound.
pub const OPEN_AFTER: u32 = 2;
/// The gate stays open this many frames after the last one that counted.
pub const HANGOVER: u32 = 10;

/// What one frame sounds like to the detector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Heard {
    /// Loud enough over the floor, and voiced: opens the gate.
    pub speech: bool,
    /// Loud enough over the floor: keeps an open gate open.
    pub active: bool,
}

/// A biquad (RBJ's cookbook), direct form I.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn new(high: bool, hz: f32) -> Self {
        let w0 = 2.0 * PI * hz / RATE as f32;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let b = if high {
            [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0]
        } else {
            [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0]
        };
        Self {
            b: b.map(|v| v / a0),
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn step(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// Speech or not, frame by frame.
#[derive(Debug, Clone)]
pub struct VoiceDetector {
    /// Rumble and hum below the voice out.
    high: Biquad,
    /// Down to 8 kHz for the pitch: two low-passes at 3 kHz.
    low: [Biquad; 2],
    phase: usize,
    history: VecDeque<f32>,
    /// The last 3 s of frame levels the floor is taken from.
    levels: VecDeque<f32>,
    /// Frames still left out of the floor while the gain settles.
    settling: u32,
    filtered: Vec<f32>,
}

impl Default for VoiceDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceDetector {
    pub fn new() -> Self {
        Self {
            high: Biquad::new(true, 100.0),
            low: [Biquad::new(false, 3000.0); 2],
            phase: 0,
            history: VecDeque::with_capacity(HISTORY + FRAME / DECIMATE),
            levels: VecDeque::with_capacity(FLOOR_FRAMES + 1),
            settling: SETTLE_FRAMES,
            filtered: Vec::with_capacity(FRAME),
        }
    }

    /// Takes the next 20 ms (48 kHz mono).
    pub fn push(&mut self, frame: &[f32]) -> Heard {
        self.filtered.clear();
        for &s in frame {
            let s = self.high.step(s);
            self.filtered.push(s);
            let first = self.low[0].step(s);
            let low = self.low[1].step(first);
            self.phase += 1;
            if self.phase == DECIMATE {
                self.phase = 0;
                self.history.push_back(low);
            }
        }
        while self.history.len() > HISTORY {
            self.history.pop_front();
        }
        let db = rms_db(&self.filtered);
        // Silence (a muted unit's frames, filters' tails and all, or a unit
        // just starting) says nothing about the room, and nor do the frames
        // after it while the unit's gain settles: the floor leaves them out.
        if db <= SILENT_DB || frame.iter().all(|s| *s == 0.0) {
            self.settling = SETTLE_FRAMES;
        } else if self.settling > 0 {
            self.settling -= 1;
        } else {
            self.levels.push_back(db);
            if self.levels.len() > FLOOR_FRAMES {
                self.levels.pop_front();
            }
        }
        let active = db >= MIN_DB && db - self.floor_db().unwrap_or(db) >= ABOVE_FLOOR_DB;
        Heard {
            speech: active && self.voicing() >= VOICED,
            active,
        }
    }

    /// The noise floor in dBFS, once there's been a sound.
    pub fn floor_db(&self) -> Option<f32> {
        self.levels.iter().copied().reduce(f32::min)
    }

    /// How periodic the last 40 ms are at a voice's pitch: the highest
    /// normalised autocorrelation between 80 and 400 Hz, 0–1.
    pub fn voicing(&self) -> f32 {
        let (front, back) = self.history.as_slices();
        let x: Vec<f32> = front.iter().chain(back).copied().collect();
        let mut best = 0.0f32;
        for lag in MIN_LAG..=MAX_LAG.min(x.len().saturating_sub(MIN_LAG)) {
            let (a, b) = (&x[..x.len() - lag], &x[lag..]);
            let mut ab = 0.0f32;
            let mut aa = 0.0f32;
            let mut bb = 0.0f32;
            for (p, q) in a.iter().zip(b) {
                ab += p * q;
                aa += p * p;
                bb += q * q;
            }
            if aa > 0.0 && bb > 0.0 {
                best = best.max(ab / (aa * bb).sqrt());
            }
        }
        best
    }
}

/// The send's gate: opens on [`OPEN_AFTER`] speech frames in a row, held
/// open while frames count, and closed [`HANGOVER`] frames after the last
/// one that did.
#[derive(Debug, Clone, Copy, Default)]
pub struct Gate {
    open: bool,
    hang: u32,
    /// Speech frames in a row while closed.
    run: u32,
}

/// What the gate does with a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Not sent.
    Closed,
    /// Sent: the first of a talk spurt, the last, or one between.
    Open { start: bool, end: bool },
}

impl Gate {
    pub fn step(&mut self, heard: Heard) -> Step {
        if !self.open {
            self.run = if heard.speech { self.run + 1 } else { 0 };
            if self.run < OPEN_AFTER {
                return Step::Closed;
            }
            self.run = 0;
            self.open = true;
            self.hang = HANGOVER;
            return Step::Open {
                start: true,
                end: false,
            };
        }
        if heard.active {
            self.hang = HANGOVER;
        } else {
            self.hang -= 1;
        }
        let end = self.hang == 0;
        self.open = !end;
        Step::Open { start: false, end }
    }

    /// Closed at once (muted): no last frame is sent.
    pub fn close(&mut self) {
        self.open = false;
        self.run = 0;
    }

    pub fn is_open(self) -> bool {
        self.open
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// A deterministic noise source (xorshift), white, −1…1.
    pub(crate) struct Noise(u32);

    impl Noise {
        pub(crate) fn new(seed: u32) -> Self {
            Self(seed.max(1))
        }

        pub(crate) fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
        }
    }

    /// White noise at an RMS of `db` dBFS.
    pub(crate) fn white(noise: &mut Noise, db: f32, n: usize) -> Vec<f32> {
        // A uniform −1…1 source has an RMS of 1/√3.
        let gain = 10f32.powf(db / 20.0) * 3f32.sqrt();
        (0..n).map(|_| noise.next() * gain).collect()
    }

    /// Room-ish noise: white through a one-pole low-pass, louder low down
    /// (falling about 6 dB an octave above 300 Hz), at `db` dBFS.
    fn rumble(noise: &mut Noise, db: f32, n: usize) -> Vec<f32> {
        let a = (-TAU * 300.0 / RATE as f32).exp();
        let mut y = 0.0f32;
        let raw: Vec<f32> = (0..n)
            .map(|_| {
                y = a * y + (1.0 - a) * noise.next();
                y
            })
            .collect();
        let gain = 10f32.powf((db - rms_db(&raw)) / 20.0);
        raw.into_iter().map(|s| s * gain).collect()
    }

    /// A voice saying syllables: a 130 Hz buzz with falling harmonics,
    /// wobbling in pitch, in 180 ms syllables with 70 ms between them, its
    /// loudest at `db` dBFS. `start` is in samples, so pieces join up.
    pub(crate) fn speech(start: usize, n: usize, db: f32) -> Vec<f32> {
        // The harmonics' RMS is 0.883: this makes a syllable's middle `db`.
        let gain = 10f32.powf(db / 20.0) / 0.883;
        (start..start + n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let syllable = t % 0.25;
                let env = if syllable < 0.18 {
                    (PI * syllable / 0.18).sin()
                } else {
                    0.0
                };
                // 130 Hz ± 12 Hz, three times a second.
                let phase = TAU * (130.0 * t - 12.0 / (TAU * 3.0) * (TAU * 3.0 * t).cos());
                let v: f32 = (1..12).map(|h| (phase * h as f32).sin() / h as f32).sum();
                gain * env * v
            })
            .collect()
    }

    fn frames(signal: &[f32]) -> impl Iterator<Item = &[f32]> {
        signal.as_chunks::<FRAME>().0.iter().map(<[f32; FRAME]>::as_slice)
    }

    fn opens(detector: &mut VoiceDetector, gate: &mut Gate, signal: &[f32]) -> Vec<bool> {
        frames(signal)
            .map(|f| matches!(gate.step(detector.push(f)), Step::Open { .. }))
            .collect()
    }

    #[test]
    fn stays_closed_on_silence_and_steady_noise() {
        let mut noise = Noise::new(7);
        for signal in [
            vec![0.0; RATE as usize * 3],
            white(&mut noise, -40.0, RATE as usize * 5),
            rumble(&mut noise, -30.0, RATE as usize * 5),
            // Hum: steady and periodic, so only the floor keeps it out.
            (0..RATE as usize * 5)
                .map(|i| 0.05 * (TAU * 120.0 * i as f32 / RATE as f32).sin())
                .collect(),
        ] {
            let (mut detector, mut gate) = (VoiceDetector::new(), Gate::default());
            let open = opens(&mut detector, &mut gate, &signal);
            assert!(
                open.iter().all(|o| !o),
                "opened {} times",
                open.iter().filter(|o| **o).count()
            );
        }
    }

    #[test]
    fn opens_on_a_voice_over_room_noise_and_lets_words_finish() {
        let mut noise = Noise::new(11);
        let (mut detector, mut gate) = (VoiceDetector::new(), Gate::default());
        // 2 s of room noise at −42 dBFS: the floor settles there.
        let room = rumble(&mut noise, -42.0, RATE as usize * 2);
        assert!(opens(&mut detector, &mut gate, &room).iter().all(|o| !o));
        let floor = detector.floor_db().unwrap();
        assert!((-46.0..-40.0).contains(&floor), "{floor}");
        // Then a second of speech peaking at −22 dBFS, in the same noise.
        let talk: Vec<f32> = speech(0, RATE as usize, -22.0)
            .into_iter()
            .zip(rumble(&mut noise, -42.0, RATE as usize))
            .map(|(a, b)| a + b)
            .collect();
        let open = opens(&mut detector, &mut gate, &talk);
        // It opens within the first syllable's first 60 ms...
        let first = open.iter().position(|o| *o).expect("never opened");
        assert!(first <= 3, "opened at frame {first}");
        // ...and stays open across the 70 ms between syllables.
        assert!(open[first..].iter().all(|o| *o), "{open:?}");
        // After the words, the hangover runs out: 200 ms, then closed.
        let after = rumble(&mut noise, -42.0, RATE as usize);
        let open = opens(&mut detector, &mut gate, &after);
        let last = open.iter().rposition(|o| *o).unwrap();
        assert!(
            (5..=HANGOVER as usize).contains(&last),
            "closed after {last} frames: {open:?}"
        );
        assert!(!gate.is_open());
    }

    #[test]
    fn key_clicks_and_bumps_dont_open_it() {
        let mut noise = Noise::new(3);
        let (mut detector, mut gate) = (VoiceDetector::new(), Gate::default());
        let mut signal = rumble(&mut noise, -45.0, RATE as usize * 4);
        // Typing: a 6 ms broadband click every 150 ms, 30 dB over the room.
        for at in (RATE as usize..signal.len() - 300).step_by(7200) {
            let click = white(&mut noise, -15.0, 288);
            for (s, c) in signal[at..].iter_mut().zip(click) {
                *s += c;
            }
        }
        let open = opens(&mut detector, &mut gate, &signal);
        assert!(open.iter().all(|o| !o), "{open:?}");
    }

    #[test]
    fn hears_voicing_only_in_a_voice() {
        let mut noise = Noise::new(5);
        // 80 ms into a syllable: voiced.
        let mut detector = VoiceDetector::new();
        let voice = speech(0, 4 * FRAME, -20.0);
        for f in frames(&voice) {
            detector.push(f);
        }
        assert!(detector.voicing() > 0.8, "{}", detector.voicing());
        let mut detector = VoiceDetector::new();
        for f in frames(&white(&mut noise, -20.0, 4 * FRAME)) {
            detector.push(f);
        }
        assert!(detector.voicing() < 0.35, "{}", detector.voicing());
        let mut detector = VoiceDetector::new();
        for f in frames(&rumble(&mut noise, -20.0, 4 * FRAME)) {
            detector.push(f);
        }
        assert!(detector.voicing() < VOICED, "{}", detector.voicing());
    }

    #[test]
    fn the_floor_ignores_a_muted_units_silence() {
        let mut noise = Noise::new(9);
        let mut detector = VoiceDetector::new();
        for f in frames(&white(&mut noise, -40.0, RATE as usize)) {
            detector.push(f);
        }
        let floor = detector.floor_db().unwrap();
        for f in frames(&vec![0.0; RATE as usize * 5]) {
            detector.push(f);
        }
        assert_eq!(detector.floor_db(), Some(floor));
    }

    #[test]
    fn closing_sends_no_last_frame() {
        let mut gate = Gate::default();
        let speech = Heard {
            speech: true,
            active: true,
        };
        // One speech frame alone doesn't open it; two in a row do.
        assert_eq!(gate.step(speech), Step::Closed);
        assert_eq!(gate.step(Heard::default()), Step::Closed);
        assert_eq!(gate.step(speech), Step::Closed);
        assert_eq!(
            gate.step(speech),
            Step::Open {
                start: true,
                end: false
            }
        );
        assert_eq!(
            gate.step(Heard::default()),
            Step::Open {
                start: false,
                end: false
            }
        );
        gate.close();
        assert!(!gate.is_open());
        assert_eq!(gate.step(Heard::default()), Step::Closed);
        assert_eq!(gate.step(speech), Step::Closed);
        assert_eq!(
            gate.step(speech),
            Step::Open {
                start: true,
                end: false
            }
        );
        for _ in 1..HANGOVER {
            assert_eq!(
                gate.step(Heard::default()),
                Step::Open {
                    start: false,
                    end: false
                }
            );
        }
        assert_eq!(
            gate.step(Heard::default()),
            Step::Open {
                start: false,
                end: true
            }
        );
        assert_eq!(gate.step(Heard::default()), Step::Closed);
    }
}
