//! The call socket's frames: a big-endian u32 length, then the payload. The
//! relay reads only the length; the payload is the clients' business.
//!
//! HELLO  [1][sender u32][name, UTF-8]
//! AUDIO  [2][flags u8][sender u32][seq u32][send time µs u64][Opus packet]

use std::io::{self, Read};
use std::time::{SystemTime, UNIX_EPOCH};

pub const HELLO: u8 = 1;
pub const AUDIO: u8 = 2;
/// The first frame of a talk spurt (the gate just opened).
pub const START: u8 = 1;
/// The last frame of a talk spurt (the gate's hangover ran out).
pub const END: u8 = 2;
pub const AUDIO_HEADER: usize = 18;
/// Frames longer than this are refused (an Opus packet is at most 1275 bytes).
pub const MAX_FRAME: usize = 64 * 1024;

/// Wall-clock microseconds: both clients on one Mac share it.
pub fn now_us() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

/// Reads one frame's payload into `buf`.
pub fn read_frame(r: &mut impl Read, buf: &mut Vec<u8>) -> io::Result<()> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too long"));
    }
    buf.resize(len, 0);
    r.read_exact(buf)
}

/// A whole frame, length included, ready to write.
pub fn frame(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn hello(sender: u32, name: &str) -> Vec<u8> {
    let mut p = vec![HELLO];
    p.extend_from_slice(&sender.to_be_bytes());
    p.extend_from_slice(name.as_bytes());
    frame(&p)
}

pub fn audio(flags: u8, sender: u32, seq: u32, send_us: u64, opus: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(AUDIO_HEADER + opus.len());
    p.push(AUDIO);
    p.push(flags);
    p.extend_from_slice(&sender.to_be_bytes());
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(&send_us.to_be_bytes());
    p.extend_from_slice(opus);
    frame(&p)
}

pub enum Payload<'a> {
    Hello { sender: u32, name: &'a str },
    Audio(AudioFrame<'a>),
}

pub struct AudioFrame<'a> {
    pub flags: u8,
    pub sender: u32,
    pub seq: u32,
    pub send_us: u64,
    pub opus: &'a [u8],
}

pub fn parse(p: &[u8]) -> Option<Payload<'_>> {
    let u32_at = |i: usize| p.get(i..i + 4).map(|b| u32::from_be_bytes(b.try_into().unwrap()));
    match *p.first()? {
        HELLO => Some(Payload::Hello {
            sender: u32_at(1)?,
            name: std::str::from_utf8(p.get(5..)?).ok()?,
        }),
        AUDIO if p.len() >= AUDIO_HEADER => Some(Payload::Audio(AudioFrame {
            flags: p[1],
            sender: u32_at(2)?,
            seq: u32_at(6)?,
            send_us: u64::from_be_bytes(p[10..18].try_into().unwrap()),
            opus: &p[AUDIO_HEADER..],
        })),
        _ => None,
    }
}
