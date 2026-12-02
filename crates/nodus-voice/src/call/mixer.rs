//! Everyone else in the call, mixed for the voice unit's output side
//! (VOICE-055): one jitter buffer per sender, each 20 ms summed and
//! soft-clipped (Opus's own `pcm_soft_clip`, which rounds peaks past full
//! scale off instead of cutting them), with each sender's level for the
//! avatar rings.

use std::collections::BTreeMap;

use super::jitter::Jitter;
use super::level::Level;
use super::{FRAME, Frame};

struct Voice {
    jitter: Jitter,
    level: Level,
}

/// The call's playback.
pub struct Mixer {
    voices: BTreeMap<u8, Voice>,
    /// The 20 ms being played, and how much of it has been.
    mix: Vec<f32>,
    played: usize,
    scratch: Vec<f32>,
    declip: [f32; 1],
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    pub fn new() -> Self {
        Self {
            voices: BTreeMap::new(),
            mix: vec![0.0; FRAME],
            played: FRAME,
            scratch: vec![0.0; FRAME],
            declip: [0.0],
        }
    }

    /// A frame from the sender in `slot` came in at `arrived_us` (this
    /// Mac's clock). False when it came too late to play.
    pub fn hear(&mut self, slot: u8, frame: Frame, arrived_us: u64) -> bool {
        self.voices
            .entry(slot)
            .or_insert_with(|| Voice {
                jitter: Jitter::new(),
                level: Level::default(),
            })
            .jitter
            .push(frame, arrived_us)
    }

    /// The sender in `slot` left: its buffer goes.
    pub fn forget(&mut self, slot: u8) {
        self.voices.remove(&slot);
    }

    /// A sender's buffer, for its stats.
    pub fn jitter(&self, slot: u8) -> Option<&Jitter> {
        self.voices.get(&slot).map(|v| &v.jitter)
    }

    /// Each sender's level, 0–1, by slot.
    pub fn levels(&self) -> Vec<(u8, f32)> {
        self.voices.iter().map(|(slot, v)| (*slot, v.level.get())).collect()
    }

    /// Fills `out` (any length) with the call at `now_us`, 20 ms at a time.
    pub fn fill(&mut self, out: &mut [f32], now_us: u64) {
        let mut at = 0;
        while at < out.len() {
            if self.played == FRAME {
                self.next(now_us);
                self.played = 0;
            }
            let n = (out.len() - at).min(FRAME - self.played);
            out[at..at + n].copy_from_slice(&self.mix[self.played..self.played + n]);
            at += n;
            self.played += n;
        }
    }

    /// Mixes the next 20 ms.
    pub fn next(&mut self, now_us: u64) -> &[f32] {
        self.mix.fill(0.0);
        for voice in self.voices.values_mut() {
            if voice.jitter.pop(now_us, &mut self.scratch) == super::Played::Silent {
                voice.level.silent();
                continue;
            }
            voice.level.frame(&self.scratch);
            for (m, s) in self.mix.iter_mut().zip(&self.scratch) {
                *m += s;
            }
        }
        // Only fails for a bad channel count.
        let _ = opus1::pcm_soft_clip(&mut self.mix, 1, &mut self.declip);
        &self.mix
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::FRAME_US;
    use crate::call::sender::tests::{encoded, voice};
    use opus1::{Channels, OpusDecoder, SampleRate};

    fn frames(pcm: &[f32], start_us: u64) -> Vec<Frame> {
        let packets = encoded(pcm);
        let n = packets.len();
        packets
            .into_iter()
            .enumerate()
            .map(|(i, opus)| Frame {
                seq: i as u32,
                start: i == 0,
                end: i + 1 == n,
                sent_us: start_us + i as u64 * FRAME_US,
                opus,
            })
            .collect()
    }

    fn decoded(pcm: &[f32]) -> Vec<f32> {
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        encoded(pcm)
            .iter()
            .flat_map(|p| {
                let mut out = vec![0.0; FRAME];
                decoder.decode(p, FRAME, &mut out).unwrap();
                out
            })
            .collect()
    }

    /// Each sender's level after a pull.
    type Levels = Vec<(u8, f32)>;

    /// Hears `senders` (slot, pcm) all starting at 1 s with 50 ms of delay,
    /// and plays 2 s in 20 ms pulls.
    fn play(senders: &[(u8, Vec<f32>)]) -> (Mixer, Vec<f32>, Vec<Levels>) {
        let mut mixer = Mixer::new();
        let mut arrivals: Vec<(u64, u8, Frame)> = senders
            .iter()
            .flat_map(|(slot, pcm)| {
                frames(pcm, 1_000_000)
                    .into_iter()
                    .map(|f| (f.sent_us + 50_000, *slot, f))
            })
            .collect();
        arrivals.sort_by_key(|(at, slot, _)| (*at, *slot));
        let mut out = Vec::new();
        let mut levels = Vec::new();
        let mut now = 1_010_000;
        while now < 3_010_000 {
            while arrivals.first().is_some_and(|(at, _, _)| *at <= now) {
                let (at, slot, frame) = arrivals.remove(0);
                assert!(mixer.hear(slot, frame, at));
            }
            out.extend_from_slice(mixer.next(now));
            levels.push(mixer.levels());
            now += FRAME_US;
        }
        (mixer, out, levels)
    }

    /// Where the call starts playing: send + 50 ms delay + 60 ms target,
    /// as 20 ms pulls from 1.01 s.
    const START: usize = 5 * FRAME;

    #[test]
    fn plays_one_sender_as_decoded() {
        let pcm = voice(0, 48_000, -20.0);
        let (_, out, _) = play(&[(3, pcm.clone())]);
        assert!(out[..START].iter().all(|s| *s == 0.0));
        let expected = decoded(&pcm);
        assert_eq!(&out[START..START + expected.len()], &expected[..]);
        assert!(out[START + expected.len()..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn sums_senders_and_soft_clips_the_peaks() {
        // Two loud voices whose sum goes well past full scale.
        let a = voice(0, 48_000, -8.0);
        let b = voice(0, 48_000, -8.0).iter().map(|s| s * 0.9).collect::<Vec<_>>();
        let (da, db) = (decoded(&a), decoded(&b));
        let sum: Vec<f32> = da.iter().zip(&db).map(|(x, y)| x + y).collect();
        assert!(
            sum.iter().any(|s| s.abs() > 1.2),
            "the test needs a sum past full scale"
        );
        let (_, out, _) = play(&[(0, a), (5, b)]);
        let out = &out[START..START + sum.len()];
        // Nothing past full scale, and only peaks reach it, where a hard
        // clip would have flattened whole stretches.
        assert!(out.iter().all(|s| s.abs() <= 1.0));
        let at_full = out.iter().filter(|s| s.abs() >= 0.9999).count();
        let hard = sum.iter().filter(|s| s.abs() >= 1.0).count();
        assert!(at_full * 10 < hard, "{at_full} at full scale, {hard} past it");
        // Exactly Opus's soft clip of the sum, carried across frames.
        let mut expected = sum.clone();
        let mut declip = [0.0f32];
        for frame in expected.chunks_mut(FRAME) {
            opus1::pcm_soft_clip(frame, 1, &mut declip).unwrap();
        }
        assert_eq!(out, &expected[..]);
        // Where the sum stays inside full scale, it's left alone.
        let quiet = voice(0, 48_000, -30.0);
        let (_, out, _) = play(&[(1, quiet.clone()), (2, quiet.clone())]);
        let dq = decoded(&quiet);
        let sum: Vec<f32> = dq.iter().zip(&dq).map(|(x, y)| x + y).collect();
        assert_eq!(&out[START..START + sum.len()], &sum[..]);
    }

    #[test]
    fn fills_any_buffer_size_from_20ms_mixes() {
        let pcm = voice(0, 48_000, -20.0);
        let (_, pulled, _) = play(&[(0, pcm.clone())]);
        // The same, filled 512 samples at a time (the clock stepping 20 ms
        // at each new mix, as the pulls above did).
        let mut mixer = Mixer::new();
        let mut arrivals: Vec<(u64, Frame)> = frames(&pcm, 1_000_000)
            .into_iter()
            .map(|f| (f.sent_us + 50_000, f))
            .collect();
        let mut out = Vec::new();
        let mut buffer = vec![0.0; 512];
        while out.len() < pulled.len() {
            // A mix that starts in this buffer is the one its last sample is in.
            let now = 1_010_000 + ((out.len() + buffer.len() - 1) / FRAME) as u64 * FRAME_US;
            while arrivals.first().is_some_and(|(at, _)| *at <= now) {
                let (at, frame) = arrivals.remove(0);
                mixer.hear(0, frame, at);
            }
            mixer.fill(&mut buffer, now);
            out.extend_from_slice(&buffer);
        }
        assert_eq!(&out[..pulled.len()], &pulled[..]);
    }

    #[test]
    fn gives_each_senders_level_and_forgets_those_who_leave() {
        let loud = voice(0, 24_000, -20.0);
        let quiet = voice(0, 24_000, -45.0);
        let (mut mixer, _, levels) = play(&[(1, loud), (4, quiet)]);
        let peak = |slot: u8| {
            levels
                .iter()
                .flat_map(|l| l.iter().filter(|(s, _)| *s == slot).map(|(_, v)| *v))
                .fold(0.0f32, f32::max)
        };
        assert!(peak(1) > 0.7, "{}", peak(1));
        assert!((0.1..0.5).contains(&peak(4)), "{}", peak(4));
        // Half a second of voice, then quiet: both rings fall to nothing.
        assert_eq!(levels.last().unwrap(), &vec![(1, 0.0), (4, 0.0)]);
        mixer.forget(1);
        assert_eq!(mixer.levels(), vec![(4, 0.0)]);
        assert!(mixer.jitter(1).is_none());
        assert_eq!(mixer.jitter(4).unwrap().stats().played, 25);
    }
}
