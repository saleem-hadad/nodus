//! One jitter buffer per sender (VOICE-052…VOICE-054), as the spike (T-93)
//! settled it.
//!
//! A talk spurt starts playing when its first frame is due: its send time,
//! plus the fastest delay of the last 10 s (which takes in the two Macs'
//! clock offset), plus the target. From then on it plays one frame per
//! 20 ms, so every frame keeps that schedule. A missing frame is rebuilt
//! from the next one's in-band FEC when that's here already, concealed
//! otherwise; after 100 ms of nothing the spurt is over and the buffer
//! waits for the next. A backlog more than 200 ms past the target (after a
//! stall: TCP holds everything behind a lost segment, then delivers it at
//! once) is dropped, so playback jumps back to live instead of running late.
//!
//! The target adapts at each spurt's start, within 60–300 ms: the 99th
//! percentile of the last 10 s of delay above its minimum (stall backlogs
//! left out), in frames, plus one.

use std::collections::{BTreeMap, VecDeque};

use opus1::{Channels, OpusDecoder, SampleRate};

use super::{FRAME, FRAME_US, Frame};

/// The target's limits, in frames.
pub const MIN_TARGET: u32 = 3;
pub const MAX_TARGET: u32 = 15;
/// Which percentile of the delay spread the target covers.
const PERCENTILE: usize = 99;
/// Arrival delays remembered for the target and the clock offset: 10 s.
const WINDOW: usize = 500;
/// Frames the spread needs before the target adapts.
const ADAPT_AFTER: usize = 50;
/// Delays this far above the minimum are a stall's backlog, not jitter (µs).
const STALL_US: i64 = 500_000;
/// Missing frames concealed before a spurt counts as over.
const MAX_CONCEAL: u32 = 5;
/// A frame this many before the next to play means the sender counts from
/// the start again (it joined again): TCP never brings one that late.
const RESTART: u32 = 250;
/// Backlog past the target that's put up with before skipping to live:
/// TCP through the tailnet delivers in clumps of several frames, which
/// mustn't count as a stall.
const SLACK: u32 = 10;

struct Packet {
    opus: Vec<u8>,
    end: bool,
    sent_us: u64,
    arrived_us: u64,
}

enum State {
    /// Between spurts.
    Idle,
    /// A spurt's frames are here; waiting until the first is due.
    Buffering,
    Playing,
}

/// What a sender's buffer has done, for tests and diagnostics.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub received: u64,
    pub played: u64,
    /// Rebuilt from the next frame's FEC.
    pub fec: u64,
    /// Concealed.
    pub concealed: u64,
    /// Dropped to get back to live.
    pub skipped: u64,
    /// Came after their turn had passed.
    pub late: u64,
    /// Runs of rebuilt, concealed or skipped frames inside a spurt: what a
    /// listener hears as a gap.
    pub gaps: u64,
    pub spurts: u64,
}

/// What 20 ms of a sender came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Played {
    /// Nothing: between spurts, or not due yet.
    Silent,
    /// The frame with this sequence number.
    Frame(u32),
    /// This frame, rebuilt from the next one's FEC.
    Rebuilt(u32),
    /// This frame, concealed.
    Concealed(u32),
}

/// One sender's frames on their way to the speaker.
pub struct Jitter {
    decoder: OpusDecoder,
    frames: BTreeMap<u32, Packet>,
    state: State,
    next: u32,
    missing: u32,
    in_gap: bool,
    target: u32,
    delays: VecDeque<i64>,
    stats: Stats,
}

impl Default for Jitter {
    fn default() -> Self {
        Self::new()
    }
}

impl Jitter {
    pub fn new() -> Self {
        Self {
            decoder: OpusDecoder::new(SampleRate::Hz48000, Channels::Mono)
                .expect("48 kHz mono is a valid Opus decoder"),
            frames: BTreeMap::new(),
            state: State::Idle,
            next: 0,
            missing: 0,
            in_gap: false,
            target: MIN_TARGET,
            delays: VecDeque::with_capacity(WINDOW + 1),
            stats: Stats::default(),
        }
    }

    /// The target, in ms.
    pub fn target_ms(&self) -> u32 {
        self.target * (FRAME_US / 1000) as u32
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// A frame came in at `arrived_us` (this Mac's clock). False when it
    /// came too late to play.
    pub fn push(&mut self, frame: Frame, arrived_us: u64) -> bool {
        self.stats.received += 1;
        self.delays.push_back(arrived_us as i64 - frame.sent_us as i64);
        if self.delays.len() > WINDOW {
            self.delays.pop_front();
        }
        if frame.seq < self.next {
            if self.next - frame.seq <= RESTART {
                self.stats.late += 1;
                return false;
            }
            self.frames.clear();
            self.delays.clear();
            self.delays.push_back(arrived_us as i64 - frame.sent_us as i64);
            self.target = MIN_TARGET;
            self.state = State::Idle;
            self.next = 0;
        }
        self.frames.insert(
            frame.seq,
            Packet {
                opus: frame.opus,
                end: frame.end,
                sent_us: frame.sent_us,
                arrived_us,
            },
        );
        true
    }

    fn adapt(&mut self) {
        if self.delays.len() < ADAPT_AFTER {
            return;
        }
        let min = self.delays.iter().copied().min().unwrap_or(0);
        let mut spread: Vec<i64> = self.delays.iter().map(|d| d - min).filter(|d| *d < STALL_US).collect();
        spread.sort_unstable();
        let jitter = spread[(spread.len() * PERCENTILE / 100).min(spread.len() - 1)];
        let frames = (jitter as u64).div_ceil(FRAME_US) as u32 + 1;
        self.target = frames.clamp(MIN_TARGET, MAX_TARGET);
    }

    /// Drops every frame before `start`; returns how many that was.
    fn drop_before(&mut self, start: u32) -> u64 {
        if self.frames.keys().next().is_some_and(|k| *k < start) {
            // Skipping to live: what came before says nothing about the
            // network's jitter, so the target starts over.
            self.delays.clear();
            self.target = MIN_TARGET;
        }
        let keep = self.frames.split_off(&start);
        let dropped = self.frames.len() as u64;
        self.frames = keep;
        dropped
    }

    fn gap(&mut self) {
        if !self.in_gap {
            self.stats.gaps += 1;
            self.in_gap = true;
        }
    }

    /// The next 20 ms at `now_us` (this Mac's clock), decoded into `out`
    /// ([`FRAME`] samples), which is left alone when [`Played::Silent`].
    pub fn pop(&mut self, now_us: u64, out: &mut [f32]) -> Played {
        loop {
            match self.state {
                State::Idle => {
                    if self.frames.is_empty() {
                        return Played::Silent;
                    }
                    self.adapt();
                    self.state = State::Buffering;
                }
                State::Buffering => {
                    let Some((&oldest, first)) = self.frames.iter().next() else {
                        self.state = State::Idle;
                        return Played::Silent;
                    };
                    let newest = *self.frames.keys().next_back().unwrap_or(&oldest);
                    // A frame is due at its send time plus the fastest delay
                    // seen lately plus the target, wherever in the delay
                    // spread the spurt's first frame happened to land.
                    let offset = self
                        .delays
                        .iter()
                        .copied()
                        .min()
                        .unwrap_or(first.arrived_us as i64 - first.sent_us as i64);
                    let target_us = i64::from(self.target) * FRAME_US as i64;
                    let lateness = |p: &Packet| now_us as i64 - (p.sent_us as i64 + offset + target_us);
                    if lateness(first) < 0 {
                        return Played::Silent;
                    }
                    // Only a stale backlog is skipped; a spurt's own first
                    // frames play even when a little late.
                    let slack = i64::from(SLACK) * FRAME_US as i64;
                    let start = self
                        .frames
                        .iter()
                        .find(|(_, p)| lateness(p) <= slack)
                        .map_or(newest, |(seq, _)| *seq);
                    let skipped = self.drop_before(start);
                    self.stats.skipped += skipped;
                    self.next = start;
                    self.missing = 0;
                    self.in_gap = false;
                    if skipped > 0 {
                        self.gap();
                    }
                    self.stats.spurts += 1;
                    self.state = State::Playing;
                }
                State::Playing => return self.play(out),
            }
        }
    }

    fn play(&mut self, out: &mut [f32]) -> Played {
        if let Some(&newest) = self.frames.keys().next_back()
            && newest >= self.next
            && newest - self.next + 1 > self.target + SLACK
        {
            // Too far behind: back to live, `target` frames behind the newest.
            let start = newest + 1 - self.target;
            self.drop_before(start);
            self.stats.skipped += u64::from(start - self.next);
            self.next = start;
            self.gap();
        }
        let seq = self.next;
        if let Some(p) = self.frames.remove(&seq) {
            if self.decoder.decode(&p.opus, FRAME, out).is_err() {
                out.fill(0.0);
            }
            self.next += 1;
            self.missing = 0;
            self.in_gap = false;
            self.stats.played += 1;
            if p.end {
                self.state = State::Idle;
            }
            return Played::Frame(seq);
        }
        if self.frames.is_empty() && self.missing >= MAX_CONCEAL {
            // The spurt ended without its last frame.
            self.state = State::Idle;
            return Played::Silent;
        }
        self.missing += 1;
        self.next += 1;
        self.gap();
        if let Some(p) = self.frames.get(&(seq + 1))
            && self.decoder.decode_fec(&p.opus, FRAME, out).is_ok()
        {
            self.stats.fec += 1;
            return Played::Rebuilt(seq);
        }
        if self.decoder.decode(&[], FRAME, out).is_err() {
            out.fill(0.0);
        }
        self.stats.concealed += 1;
        Played::Concealed(seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::sender::tests::{encoded, voice};

    /// A sender's frames, as encoded, 20 ms apart from `sent_us` 1 s on.
    fn spurt(seconds: f32) -> Vec<Frame> {
        let frames = encoded(&voice(0, (48_000.0 * seconds) as usize, -20.0));
        let n = frames.len();
        frames
            .into_iter()
            .enumerate()
            .map(|(i, opus)| Frame {
                seq: i as u32,
                start: i == 0,
                end: i + 1 == n,
                sent_us: 1_000_000 + i as u64 * FRAME_US,
                opus,
            })
            .collect()
    }

    /// Plays every 20 ms from `from_us` to `to_us`, after pushing what has
    /// arrived by then; returns what played, with its time.
    fn run(jitter: &mut Jitter, arrivals: &mut Vec<(u64, Frame)>, from_us: u64, to_us: u64) -> Vec<(u64, Played)> {
        arrivals.sort_by_key(|(at, _)| *at);
        let mut out = vec![0.0; FRAME];
        let mut played = Vec::new();
        let mut now = from_us;
        while now < to_us {
            while arrivals.first().is_some_and(|(at, _)| *at <= now) {
                let (at, frame) = arrivals.remove(0);
                jitter.push(frame, at);
            }
            played.push((now, jitter.pop(now, &mut out)));
            now += FRAME_US;
        }
        played
    }

    fn seqs(played: &[(u64, Played)]) -> Vec<u32> {
        played
            .iter()
            .filter_map(|(_, p)| match p {
                Played::Frame(s) | Played::Rebuilt(s) | Played::Concealed(s) => Some(*s),
                Played::Silent => None,
            })
            .collect()
    }

    /// 50 ms of network delay, plus `extra` for some frames.
    fn arrivals(frames: Vec<Frame>, extra: impl Fn(u32) -> u64) -> Vec<(u64, Frame)> {
        frames
            .into_iter()
            .map(|f| (f.sent_us + 50_000 + extra(f.seq), f))
            .collect()
    }

    #[test]
    fn plays_a_spurt_on_schedule_at_the_target() {
        let frames = spurt(1.0);
        let n = frames.len() as u32;
        let mut jitter = Jitter::new();
        let mut arrivals = arrivals(frames, |_| 0);
        let played = run(&mut jitter, &mut arrivals, 1_010_000, 3_000_000);
        assert_eq!(seqs(&played), (0..n).collect::<Vec<_>>());
        // The first frame plays at send + delay + 60 ms.
        let first = played.iter().find(|(_, p)| *p != Played::Silent).unwrap().0;
        assert_eq!(first, 1_000_000 + 50_000 + 60_000);
        let stats = jitter.stats();
        assert_eq!((stats.played, stats.gaps, stats.spurts), (u64::from(n), 0, 1));
        // After its last frame, nothing.
        assert_eq!(played.last().unwrap().1, Played::Silent);
    }

    #[test]
    fn puts_reordered_frames_back_in_order() {
        let mut frames = spurt(1.0);
        let n = frames.len() as u32;
        // Swap neighbours throughout, and send one frame 20 ms later still
        // (inside the 60 ms target).
        for pair in frames.as_chunks_mut::<2>().0 {
            pair.swap(0, 1);
        }
        let mut jitter = Jitter::new();
        let mut arrivals: Vec<(u64, Frame)> = frames
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let extra = if f.seq == 20 { 20_000 } else { 0 };
                (1_050_000 + i as u64 * FRAME_US + extra, f)
            })
            .collect();
        let played = run(&mut jitter, &mut arrivals, 1_000_000, 3_000_000);
        assert_eq!(seqs(&played), (0..n).collect::<Vec<_>>());
        let stats = jitter.stats();
        assert_eq!((stats.fec, stats.concealed, stats.late, stats.gaps), (0, 0, 0, 0));
    }

    #[test]
    fn rebuilds_lost_frames_from_fec_or_conceals_them() {
        let frames = spurt(1.0);
        let n = frames.len() as u32;
        let lost = [10u32, 20, 21, 30, 31, 32];
        let mut jitter = Jitter::new();
        let mut arrivals = arrivals(frames.into_iter().filter(|f| !lost.contains(&f.seq)).collect(), |_| 0);
        let played = run(&mut jitter, &mut arrivals, 1_000_000, 3_000_000);
        // Every frame has its turn, in order.
        assert_eq!(seqs(&played), (0..n).collect::<Vec<_>>());
        let kind = |seq: u32| played.iter().find(|(_, p)| seqs(&[(0, *p)]) == [seq]).unwrap().1;
        // A lone loss is rebuilt from the next frame's FEC.
        assert_eq!(kind(10), Played::Rebuilt(10));
        // In a run, the last is rebuilt and those before it concealed.
        assert_eq!(kind(20), Played::Concealed(20));
        assert_eq!(kind(21), Played::Rebuilt(21));
        assert_eq!(kind(30), Played::Concealed(30));
        assert_eq!(kind(31), Played::Concealed(31));
        assert_eq!(kind(32), Played::Rebuilt(32));
        let stats = jitter.stats();
        assert_eq!((stats.fec, stats.concealed, stats.gaps), (3, 3, 3));
    }

    #[test]
    fn a_spurt_without_its_last_frame_ends_after_100_ms() {
        let frames = spurt(0.5);
        let n = frames.len() as u32;
        let mut jitter = Jitter::new();
        let mut arrivals = arrivals(frames.into_iter().filter(|f| f.seq + 1 < n).collect(), |_| 0);
        let played = run(&mut jitter, &mut arrivals, 1_000_000, 3_000_000);
        let heard = seqs(&played);
        // Up to the frame before the lost last one, then five concealed.
        assert_eq!(heard, (0..n - 1 + 5).collect::<Vec<_>>());
        assert_eq!(jitter.stats().concealed, 5);
        // Then the buffer waits for the next spurt.
        assert_eq!(played.last().unwrap().1, Played::Silent);
        let next = Frame {
            seq: n + 4 + 50,
            start: true,
            end: true,
            sent_us: 2_900_000,
            opus: encoded(&voice(0, FRAME, -20.0)).remove(0),
        };
        jitter.push(next, 2_950_000);
        let mut out = vec![0.0; FRAME];
        assert_eq!(jitter.pop(3_000_000, &mut out), Played::Silent);
        assert_eq!(jitter.pop(3_020_000, &mut out), Played::Frame(n + 54));
    }

    #[test]
    fn a_stall_skips_to_live() {
        // 6 s of speech. From 2 s to 4 s nothing arrives (the reader
        // stalled); then the 2 s of backlog arrives at once.
        let frames = spurt(6.0);
        let n = frames.len() as u32;
        let mut jitter = Jitter::new();
        let mut arrivals = arrivals(frames, |seq| {
            let sent = 1_000_000 + u64::from(seq) * FRAME_US;
            if (2_000_000..4_000_000).contains(&sent) {
                4_000_000 - sent
            } else {
                0
            }
        });
        let played = run(&mut jitter, &mut arrivals, 1_000_000, 8_000_000);
        // Playback after the stall: within a second it's back at live, the
        // frame playing having been sent no more than 60 ms + 50 ms + a
        // frame or two ago...
        let live = |now: u64, seq: u32| now - (1_000_000 + u64::from(seq) * FRAME_US);
        let after: Vec<(u64, u32)> = played
            .iter()
            .filter(|(now, _)| (4_100_000..7_000_000).contains(now))
            .filter_map(|(now, p)| match p {
                Played::Frame(s) => Some((*now, *s)),
                _ => None,
            })
            .collect();
        assert!(!after.is_empty());
        for (now, seq) in after {
            assert!(
                live(now, seq) <= 50_000 + 60_000 + 2 * FRAME_US,
                "{} ms behind",
                live(now, seq) / 1000
            );
        }
        // ...having skipped the backlog rather than playing it late.
        let stats = jitter.stats();
        assert!(stats.skipped >= 80, "{stats:?}");
        assert!(
            stats.played + stats.skipped + stats.concealed >= u64::from(n),
            "{stats:?}"
        );
        let heard = seqs(&played);
        assert!(heard.windows(2).all(|w| w[1] > w[0]), "in order");
        assert_eq!(*heard.last().unwrap(), n - 1);
    }

    #[test]
    fn the_target_adapts_to_jitter_within_its_limits() {
        // Every fifth frame 90 ms late, for 4 s, then a new spurt.
        let mut jitter = Jitter::new();
        let mut late = arrivals(spurt(4.0), |seq| if seq % 5 == 0 { 90_000 } else { 0 });
        run(&mut jitter, &mut late, 1_000_000, 6_000_000);
        assert_eq!(jitter.target_ms(), 60, "adapts only when a spurt starts");
        let next = Frame {
            seq: 500,
            start: true,
            end: true,
            sent_us: 6_000_000,
            opus: encoded(&voice(0, FRAME, -20.0)).remove(0),
        };
        jitter.push(next, 6_050_000);
        let mut out = vec![0.0; FRAME];
        jitter.pop(6_060_000, &mut out);
        // 90 ms of spread: five frames, plus one.
        assert_eq!(jitter.target_ms(), 120);
        // A huge spread is capped at 300 ms.
        let mut jitter = Jitter::new();
        let mut late = arrivals(spurt(4.0), |seq| if seq % 3 == 0 { 450_000 } else { 0 });
        run(&mut jitter, &mut late, 1_000_000, 7_000_000);
        jitter.push(
            Frame {
                seq: 1000,
                start: true,
                end: true,
                sent_us: 7_000_000,
                opus: encoded(&voice(0, FRAME, -20.0)).remove(0),
            },
            7_050_000,
        );
        jitter.pop(7_060_000, &mut out);
        assert_eq!(jitter.target_ms(), 300);
    }

    #[test]
    fn a_sender_counting_from_the_start_again_is_heard() {
        let mut jitter = Jitter::new();
        let mut arrivals = arrivals(spurt(6.0), |_| 0);
        run(&mut jitter, &mut arrivals, 1_000_000, 8_000_000);
        let again = Frame {
            seq: 0,
            start: true,
            end: true,
            sent_us: 9_000_000,
            opus: encoded(&voice(0, FRAME, -20.0)).remove(0),
        };
        assert!(jitter.push(again, 9_050_000));
        let mut out = vec![0.0; FRAME];
        assert_eq!(jitter.pop(9_110_000, &mut out), Played::Frame(0));
    }

    #[test]
    fn drops_frames_whose_turn_has_passed() {
        let frames = spurt(1.0);
        let mut jitter = Jitter::new();
        // Frame 10 comes 300 ms late, after 11–20 have played.
        let mut arrivals = arrivals(frames, |seq| if seq == 10 { 300_000 } else { 0 });
        let played = run(&mut jitter, &mut arrivals, 1_000_000, 3_000_000);
        assert_eq!(jitter.stats().late, 1);
        let heard = seqs(&played);
        assert!(heard.windows(2).all(|w| w[1] == w[0] + 1), "{heard:?}");
    }
}
