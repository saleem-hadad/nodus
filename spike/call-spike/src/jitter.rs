//! One jitter buffer per sender, and the mixer that pulls 20 ms from each
//! and soft-clips the sum.
//!
//! A sender's talk spurt starts playing when its first frame is due: its
//! send time plus the fastest delay of the last 10 s (which also takes in
//! the two Macs' clock offset) plus the target. From then on it plays one
//! frame per 20 ms, so every frame keeps that schedule. A missing frame is
//! rebuilt from the next one's FEC when that's already here, concealed
//! (PLC) otherwise; past 100 ms of nothing the spurt is over and the
//! buffer waits for the next. A backlog beyond the target (after a stall)
//! is dropped, so playback jumps back to live instead of running late.
//!
//! The target adapts at spurt starts: a high percentile (99th by default)
//! of the last 10 s of arrival delay above its minimum (stall backlogs left
//! out), in frames, plus one.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::mpsc::Sender;

use opus1::{Channels, OpusDecoder, SampleRate};

use crate::proto::{AudioFrame, END};

pub const FRAME: usize = 960;
const FRAME_US: u64 = 20_000;
/// Missing frames concealed before a spurt counts as over.
const MAX_CONCEAL: u32 = 5;
/// Backlog beyond the target that is tolerated before skipping to live:
/// TCP through the tailnet delivers in clumps of several frames, which
/// mustn't count as a stall.
const SLACK: u32 = 10;
const WINDOW: usize = 500;

#[derive(Clone, Copy)]
pub struct JitterConfig {
    pub min_target: u32,
    pub max_target: u32,
    pub adaptive: bool,
    pub percentile: usize,
}

struct Packet {
    data: Vec<u8>,
    flags: u8,
    send_us: u64,
    arrive_us: u64,
}

enum State {
    Idle,
    Buffering,
    Playing,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Counts {
    pub received: u64,
    pub played: u64,
    pub plc: u64,
    pub fec: u64,
    pub skipped: u64,
    pub late: u64,
    pub underruns: u64,
    /// Runs of non-normal frames inside a spurt: what a listener hears as a gap.
    pub gaps: u64,
    pub spurts: u64,
}

pub struct Jitter {
    decoder: OpusDecoder,
    frames: BTreeMap<u32, Packet>,
    state: State,
    next: u32,
    missing_run: u32,
    in_gap: bool,
    pub target: u32,
    config: JitterConfig,
    delays: VecDeque<i64>,
    pub counts: Counts,
    /// Every arrival's delay since sending, and every played frame's delay
    /// from sending to the output callback (µs).
    pub net_all: Vec<i64>,
    pub play_all: Vec<i64>,
}

pub enum Played {
    Silent,
    Normal { send_us: u64, arrive_us: u64, seq: u32 },
    Fec { seq: u32 },
    Plc { seq: u32 },
}

impl Jitter {
    fn new(config: JitterConfig) -> Self {
        Self {
            decoder: OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap(),
            frames: BTreeMap::new(),
            state: State::Idle,
            next: 0,
            missing_run: 0,
            in_gap: false,
            target: config.min_target,
            config,
            delays: VecDeque::new(),
            counts: Counts::default(),
            net_all: Vec::new(),
            play_all: Vec::new(),
        }
    }

    /// Returns false when the frame came too late to play.
    fn push(&mut self, f: &AudioFrame<'_>, arrive_us: u64) -> bool {
        self.counts.received += 1;
        self.net_all.push(arrive_us as i64 - f.send_us as i64);
        self.delays.push_back(arrive_us as i64 - f.send_us as i64);
        if self.delays.len() > WINDOW {
            self.delays.pop_front();
        }
        if f.seq < self.next {
            self.counts.late += 1;
            return false;
        }
        self.frames.insert(
            f.seq,
            Packet {
                data: f.opus.to_vec(),
                flags: f.flags,
                send_us: f.send_us,
                arrive_us,
            },
        );
        true
    }

    fn adapt(&mut self) {
        if !self.config.adaptive || self.delays.len() < 50 {
            return;
        }
        let min = self.delays.iter().copied().min().unwrap_or(0);
        // A stall's backlog (half a second and more) is for skipping, not buffering.
        let mut sorted: Vec<i64> = self.delays.iter().copied().filter(|d| d - min < 500_000).collect();
        sorted.sort_unstable();
        let jitter = sorted[(sorted.len() * self.config.percentile / 100).min(sorted.len() - 1)] - min;
        let frames = (jitter as u64).div_ceil(FRAME_US) as u32 + 1;
        self.target = frames.clamp(self.config.min_target, self.config.max_target);
    }

    /// Drops everything before `start`; returns how many frames that was.
    fn drop_before(&mut self, start: u32) -> u64 {
        if self.frames.keys().next().is_some_and(|k| *k < start) {
            // Skipping to live: what came before says nothing about the
            // network's jitter, so the adaptation starts over.
            self.delays.clear();
            self.target = self.config.min_target;
        }
        let keep = self.frames.split_off(&start);
        let dropped = self.frames.len() as u64;
        self.frames = keep;
        dropped
    }

    fn pop(&mut self, now_us: u64, out: &mut [f32]) -> (Played, u64) {
        let mut skipped = 0;
        loop {
            match self.state {
                State::Idle => {
                    if self.frames.is_empty() {
                        return (Played::Silent, skipped);
                    }
                    self.adapt();
                    self.state = State::Buffering;
                }
                State::Buffering => {
                    let newest = *self.frames.keys().next_back().unwrap();
                    let (&oldest, first) = self.frames.iter().next().unwrap();
                    // A frame is due at its send time plus the fastest
                    // delay seen lately plus the target, wherever in the
                    // delay spread the spurt's first frame happened to land.
                    let offset = self
                        .delays
                        .iter()
                        .copied()
                        .min()
                        .unwrap_or(first.arrive_us as i64 - first.send_us as i64);
                    let lateness = |p: &Packet| {
                        now_us as i64 - (p.send_us as i64 + offset + i64::from(self.target) * FRAME_US as i64)
                    };
                    if lateness(first) < 0 {
                        return (Played::Silent, skipped);
                    }
                    // Only a stale backlog (after a stall) is skipped; a
                    // spurt's own first frames play even when a little late.
                    let slack = i64::from(SLACK) * FRAME_US as i64;
                    let start = self
                        .frames
                        .iter()
                        .find(|(_, p)| lateness(p) <= slack)
                        .map_or(newest, |(seq, _)| *seq);
                    let start = start.max(oldest);
                    skipped += self.drop_before(start);
                    self.next = start;
                    self.missing_run = 0;
                    self.in_gap = skipped > 0;
                    if skipped > 0 {
                        self.counts.gaps += 1;
                    }
                    self.counts.spurts += 1;
                    self.state = State::Playing;
                }
                State::Playing => {
                    if let Some(&newest) = self.frames.keys().next_back()
                        && newest >= self.next
                        && newest - self.next + 1 > self.target + SLACK
                    {
                        let start = newest + 1 - self.target;
                        self.drop_before(start);
                        skipped += u64::from(start - self.next);
                        self.next = start;
                        if !self.in_gap {
                            self.counts.gaps += 1;
                            self.in_gap = true;
                        }
                    }
                    if let Some(p) = self.frames.remove(&self.next) {
                        let _ = self.decoder.decode(&p.data, FRAME, out);
                        let seq = self.next;
                        self.next += 1;
                        self.missing_run = 0;
                        self.in_gap = false;
                        self.counts.played += 1;
                        self.play_all.push(now_us as i64 - p.send_us as i64);
                        if p.flags & END != 0 {
                            self.state = State::Idle;
                        }
                        return (
                            Played::Normal {
                                send_us: p.send_us,
                                arrive_us: p.arrive_us,
                                seq,
                            },
                            skipped,
                        );
                    }
                    if self.frames.is_empty() && self.missing_run >= MAX_CONCEAL {
                        self.counts.underruns += 1;
                        self.state = State::Idle;
                        return (Played::Silent, skipped);
                    }
                    self.missing_run += 1;
                    if !self.in_gap {
                        self.counts.gaps += 1;
                        self.in_gap = true;
                    }
                    let seq = self.next;
                    self.next += 1;
                    if let Some(p) = self.frames.get(&(seq + 1)) {
                        let _ = self.decoder.decode_fec(&p.data, FRAME, out);
                        self.counts.fec += 1;
                        return (Played::Fec { seq }, skipped);
                    }
                    let _ = self.decoder.decode(&[], FRAME, out);
                    self.counts.plc += 1;
                    return (Played::Plc { seq }, skipped);
                }
            }
        }
    }
}

pub struct Mixer {
    config: JitterConfig,
    pub senders: HashMap<u32, Jitter>,
    pub names: HashMap<u32, String>,
    declip: [f32; 1],
    scratch: Vec<f32>,
    log: Option<Sender<String>>,
}

impl Mixer {
    pub fn new(config: JitterConfig, log: Option<Sender<String>>) -> Self {
        Self {
            config,
            senders: HashMap::new(),
            names: HashMap::new(),
            declip: [0.0],
            scratch: vec![0.0; FRAME],
            log,
        }
    }

    fn log(&self, line: String) {
        if let Some(log) = &self.log {
            let _ = log.send(line);
        }
    }

    pub fn push(&mut self, f: &AudioFrame<'_>, arrive_us: u64) {
        let config = self.config;
        let jitter = self.senders.entry(f.sender).or_insert_with(|| Jitter::new(config));
        let on_time = jitter.push(f, arrive_us);
        let net_us = arrive_us as i64 - f.send_us as i64;
        self.log(format!(
            "{arrive_us},recv,{},{},{},{}",
            f.sender,
            f.seq,
            net_us,
            if on_time { "" } else { "late" }
        ));
    }

    /// The next 20 ms of the call, all senders mixed.
    pub fn next(&mut self, now_us: u64, out: &mut [f32]) {
        out.fill(0.0);
        let mut lines = Vec::new();
        for (sender, jitter) in &mut self.senders {
            self.scratch.fill(0.0);
            let (played, skipped) = jitter.pop(now_us, &mut self.scratch);
            if skipped > 0 {
                jitter.counts.skipped += skipped;
                lines.push(format!("{now_us},skip,{sender},{skipped},,"));
            }
            let target = jitter.target;
            match played {
                Played::Silent => continue,
                Played::Normal {
                    send_us,
                    arrive_us,
                    seq,
                } => lines.push(format!(
                    "{now_us},play,{sender},{seq},{},{},{target}",
                    now_us as i64 - send_us as i64,
                    now_us as i64 - arrive_us as i64
                )),
                Played::Fec { seq } => lines.push(format!("{now_us},fec,{sender},{seq},,,{target}")),
                Played::Plc { seq } => lines.push(format!("{now_us},plc,{sender},{seq},,,{target}")),
            }
            for (o, s) in out.iter_mut().zip(&self.scratch) {
                *o += s;
            }
        }
        let _ = opus1::pcm_soft_clip(out, 1, &mut self.declip);
        for line in lines {
            self.log(line);
        }
    }
}
