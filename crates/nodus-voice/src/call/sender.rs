//! The call's send (VOICE-049…VOICE-051): what the voice unit captured
//! (48 kHz mono, after its echo cancellation, noise suppression and
//! automatic gain), cut into 20 ms frames, through voice detection, and
//! encoded with Opus as the spike did it: 32 kbit/s, VoIP, in-band FEC for
//! 10 % loss.
//!
//! When the gate opens, the frame before goes first, so a word's start
//! isn't cut. Each frame carries when its last sample came in, by this
//! Mac's clock, and a sequence number that counts only frames sent.

use std::num::NonZeroU32;

use opus1::{Application, Bitrate, Channels, InbandFec, OpusEncoder, SampleRate};

use super::level::Level;
use super::vad::{Gate, Step, VoiceDetector};
use super::{FRAME, FRAME_US, Frame};
use crate::resample::RATE;

/// Opus's bitrate for the call, in bits per second.
pub const BITRATE: u32 = 32_000;
/// The loss Opus's in-band FEC is sized for, in percent.
const LOSS_PERCENT: u8 = 10;
/// Room for any 20 ms packet, so only the bitrate decides its size.
const MAX_PACKET: usize = 1276;
/// How far apart two frames can be and still be neighbours, for the frame
/// sent ahead of a spurt (µs): a frame and a bit, for the callbacks' jitter.
const NEIGHBOURS_US: u64 = FRAME_US + FRAME_US / 4;

/// The call's Opus encoder.
pub fn encoder() -> OpusEncoder {
    let mut encoder = OpusEncoder::new(SampleRate::Hz48000, Channels::Mono, Application::Voip)
        .expect("48 kHz mono is a valid Opus encoder");
    encoder.set_bitrate(Bitrate::BitsPerSecond(
        NonZeroU32::new(BITRATE).expect("the bitrate isn't zero"),
    ));
    encoder.set_inband_fec(InbandFec::On);
    let _ = encoder.set_packet_loss_perc(LOSS_PERCENT);
    encoder
}

/// Your side of the call, from the microphone to frames to send.
pub struct Sender {
    encoder: OpusEncoder,
    detector: VoiceDetector,
    gate: Gate,
    level: Level,
    /// Samples not yet a whole frame.
    pending: Vec<f32>,
    /// The last frame, when it wasn't sent, and when its last sample came in.
    previous: Vec<f32>,
    previous_at: u64,
    seq: u32,
    packet: Vec<u8>,
}

impl Default for Sender {
    fn default() -> Self {
        Self::new()
    }
}

impl Sender {
    pub fn new() -> Self {
        Self {
            encoder: encoder(),
            detector: VoiceDetector::new(),
            gate: Gate::default(),
            level: Level::default(),
            pending: Vec::with_capacity(FRAME * 2),
            previous: Vec::with_capacity(FRAME),
            previous_at: 0,
            seq: 0,
            packet: vec![0; MAX_PACKET],
        }
    }

    /// Your level, 0–1, of what's being sent: nothing while muted, during a
    /// voice prompt or between words (VOICE-056).
    pub fn level(&self) -> f32 {
        self.level.get()
    }

    /// Takes what was captured, the last sample of which came in at
    /// `captured_us`; each frame that's to go out goes to `send`. Nothing
    /// goes out unless `sending` (muted, or a voice prompt recording).
    pub fn push(&mut self, samples: &[f32], captured_us: u64, sending: bool, send: &mut dyn FnMut(Frame)) {
        let mut pending = std::mem::take(&mut self.pending);
        pending.extend_from_slice(samples);
        let mut at = 0;
        while pending.len() - at >= FRAME {
            // When the frame's last sample came in: those after it in this
            // chunk came later, at the device's rate.
            let after = (pending.len() - at - FRAME) as u64;
            let end_us = captured_us.saturating_sub(after * 1_000_000 / u64::from(RATE));
            self.frame(&pending[at..at + FRAME], end_us, sending, send);
            at += FRAME;
        }
        pending.drain(..at);
        self.pending = pending;
    }

    fn frame(&mut self, frame: &[f32], at: u64, sending: bool, send: &mut dyn FnMut(Frame)) {
        // The detector hears every frame, so its noise floor stays current.
        let heard = self.detector.push(frame);
        if !sending {
            // Muted sends nothing, not even a last frame.
            self.gate.close();
            self.level.silent();
            self.previous.clear();
            return;
        }
        match self.gate.step(heard) {
            Step::Closed => {
                self.level.silent();
                self.previous.clear();
                self.previous.extend_from_slice(frame);
                self.previous_at = at;
            }
            Step::Open { mut start, end } => {
                if start && !self.previous.is_empty() && at.saturating_sub(self.previous_at) <= NEIGHBOURS_US {
                    let previous = std::mem::take(&mut self.previous);
                    self.encode(&previous, self.previous_at, true, false, send);
                    self.previous = previous;
                    start = false;
                }
                self.previous.clear();
                self.level.frame(frame);
                self.encode(frame, at, start, end, send);
            }
        }
    }

    fn encode(&mut self, pcm: &[f32], sent_us: u64, start: bool, end: bool, send: &mut dyn FnMut(Frame)) {
        match self.encoder.encode(pcm, FRAME, &mut self.packet) {
            Ok(len) => {
                send(Frame {
                    seq: self.seq,
                    start,
                    end,
                    sent_us,
                    opus: self.packet[..len].to_vec(),
                });
                self.seq = self.seq.wrapping_add(1);
            }
            Err(err) => tracing::error!("[call] could not encode a frame: {err}"),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) use crate::call::vad::tests::speech as voice;
    use crate::call::vad::tests::{Noise, white};
    use opus1::OpusDecoder;

    /// 20 ms Opus packets of `pcm`, as the call encodes them.
    pub(crate) fn encoded(pcm: &[f32]) -> Vec<Vec<u8>> {
        let mut encoder = encoder();
        let mut packet = vec![0; MAX_PACKET];
        pcm.as_chunks::<FRAME>()
            .0
            .iter()
            .map(|frame| {
                let len = encoder.encode(frame, FRAME, &mut packet).unwrap();
                packet[..len].to_vec()
            })
            .collect()
    }

    fn energy(s: &[f32]) -> f64 {
        s.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>() / s.len() as f64
    }

    #[test]
    fn round_trips_20ms_frames_through_opus() {
        let pcm = voice(0, RATE as usize, -20.0);
        let packets = encoded(&pcm);
        assert_eq!(packets.len(), 50);
        // 32 kbit/s is 80 bytes a frame, give or take.
        let mean = packets.iter().map(Vec::len).sum::<usize>() / packets.len();
        assert!((40..=120).contains(&mean), "{mean} bytes");
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let mut decoded = Vec::new();
        for packet in &packets {
            let mut out = vec![0.0; FRAME];
            assert_eq!(decoder.decode(packet, FRAME, &mut out).unwrap(), FRAME);
            decoded.extend(out);
        }
        // Back as loud as it went in, and the same sound: the best match
        // within the codec's few ms of delay correlates strongly.
        let ratio = energy(&decoded[4800..43_200]) / energy(&pcm[4800..43_200]);
        assert!((0.6..1.6).contains(&ratio), "{ratio}");
        let corr = (0..480)
            .map(|lag| {
                let (a, b) = (&pcm[4800..43_200], &decoded[4800 + lag..43_200 + lag]);
                let ab: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
                ab / (energy(a) * energy(b)).sqrt() / a.len() as f64
            })
            .fold(0.0, f64::max);
        assert!(corr > 0.8, "{corr}");
        // A lost frame comes back from the next one's FEC, close to it.
        let mut fec = vec![0.0; FRAME];
        let mut decoder = OpusDecoder::new(SampleRate::Hz48000, Channels::Mono).unwrap();
        let mut out = vec![0.0; FRAME];
        for packet in &packets[..15] {
            decoder.decode(packet, FRAME, &mut out).unwrap();
        }
        assert_eq!(decoder.decode_fec(&packets[16], FRAME, &mut fec).unwrap(), FRAME);
        let ratio = energy(&fec) / energy(&pcm[15 * FRAME..16 * FRAME]);
        assert!((0.3..3.0).contains(&ratio), "{ratio}");
    }

    fn sent(sender: &mut Sender, signal: &[f32], start_us: u64, sending: bool, chunk: usize) -> Vec<Frame> {
        let mut frames = Vec::new();
        let mut total = 0u64;
        for piece in signal.chunks(chunk) {
            total += piece.len() as u64;
            let at = start_us + total * 1_000_000 / u64::from(RATE);
            sender.push(piece, at, sending, &mut |f| frames.push(f));
        }
        frames
    }

    /// Room noise, then speech in it, then room noise.
    fn talk() -> Vec<f32> {
        let mut noise = Noise::new(21);
        let mut signal = white(&mut noise, -50.0, RATE as usize * 2);
        let speech = voice(0, RATE as usize, -22.0);
        let room = white(&mut noise, -50.0, RATE as usize);
        signal.extend(speech.iter().zip(&room).map(|(a, b)| a + b));
        signal.extend(white(&mut noise, -50.0, RATE as usize));
        signal
    }

    #[test]
    fn sends_only_speech_with_a_frame_ahead_and_a_hangover() {
        let mut sender = Sender::new();
        // The device hands over 512 samples at a time.
        let frames = sent(&mut sender, &talk(), 1_000_000, true, 512);
        assert!(!frames.is_empty());
        // One spurt: first marked start, last marked end, numbered 0, 1, 2…
        assert!(frames[0].start && !frames[0].end);
        assert!(frames.last().unwrap().end);
        assert_eq!(frames.iter().filter(|f| f.start).count(), 1);
        assert_eq!(frames.iter().filter(|f| f.end).count(), 1);
        assert!(frames.iter().enumerate().all(|(i, f)| f.seq == i as u32));
        // Each 20 ms after the one before (to the µs), stamped when its
        // last sample came in.
        assert!(
            frames
                .windows(2)
                .all(|w| w[1].sent_us.abs_diff(w[0].sent_us + FRAME_US) <= 1)
        );
        // Speech ran from 3.0 s to 3.93 s (the clock started at 1 s): the
        // first frame sent is the one before the gate opened, early in the
        // first syllable; the last, a hangover after the last.
        let first_end = frames[0].sent_us;
        assert!((3_000_000..=3_080_000).contains(&first_end), "{first_end}");
        let last_end = frames.last().unwrap().sent_us;
        assert!((3_930_000..=4_250_000).contains(&last_end), "{last_end}");
        // Not a frame of the room before or after.
        assert!(frames.len() <= 63, "{} frames", frames.len());
    }

    #[test]
    fn sends_nothing_while_muted_and_its_level_shows_it() {
        let mut sender = Sender::new();
        assert!(sent(&mut sender, &talk(), 1_000_000, false, 480).is_empty());
        assert_eq!(sender.level(), 0.0);
        // Unmuted mid-word: it opens on the next voiced frame, as a new spurt.
        let signal = talk();
        let mut frames = Vec::new();
        let mut level = 0.0f32;
        for (i, piece) in signal.chunks(FRAME).enumerate() {
            let at = 10_000_000 + (i as u64 + 1) * FRAME_US;
            // The second syllable starts at 2.25 s.
            let sending = i >= 110;
            sender.push(piece, at, sending, &mut |f| frames.push(f));
            level = level.max(sender.level());
        }
        assert!(frames[0].start);
        assert!(frames[0].sent_us > 10_000_000 + 111 * FRAME_US);
        assert!(level > 0.5, "{level}");
        // Muted mid-word: the spurt stops there, with no last frame.
        let mut sender = Sender::new();
        let mut frames = Vec::new();
        for (i, piece) in signal.chunks(FRAME).enumerate() {
            let at = 20_000_000 + (i as u64 + 1) * FRAME_US;
            sender.push(piece, at, i < 120, &mut |f| frames.push(f));
        }
        assert!(frames[0].start);
        assert!(frames.iter().all(|f| !f.end));
        assert_eq!(frames.last().unwrap().sent_us, 20_000_000 + 120 * FRAME_US);
        for _ in 0..40 {
            sender.push(&[0.0; FRAME], 30_000_000, false, &mut |_| {});
        }
        assert_eq!(sender.level(), 0.0);
    }
}
