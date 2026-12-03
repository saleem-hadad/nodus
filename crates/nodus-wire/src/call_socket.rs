//! A server board's call (SRV-187…SRV-193): live audio between the people
//! on a server, on a WebSocket of its own beside the main one, so board
//! traffic never sits in front of audio. The server only forwards; each app
//! mixes and plays what it hears.
//!
//! ```text
//! client → server   text     { "join": { "project": "p1" } }
//!                            { "leave": {} }
//!                            { "prompting": { "on": true } }
//! server → client   text     { "joined": { "project": "p1", "slot": 2 } }
//!                            { "left": { "project": "p1", "otherDevice": false } }
//!                            { "refused": { "project": "p1", "message": "…" } }
//! either way        binary   [version][slot][flags][seq u32][sent µs u64][one 20 ms Opus packet]
//! ```
//!
//! Who's in each call reaches the main socket as `ev:call`
//! (`nodus_domain::CallRoster`). Who's talking travels only in the audio
//! frames' slot.

use serde::{Deserialize, Serialize};

/// `GET`, upgraded: the call socket, with a device token as `Authorization:
/// Bearer`, as [`crate::SOCKET_PATH`] takes it. A setup token is refused.
pub const CALL_PATH: &str = "/api/call";

/// The most people in one call.
pub const CALL_LIMIT: usize = 8;

/// The largest frame on the call socket, in bytes: a bigger one closes it.
/// An audio frame is at most [`AUDIO_HEADER`] + [`MAX_OPUS`].
pub const MAX_CALL_FRAME: usize = 4 * 1024;

/// The audio frames' version this build writes and reads.
pub const AUDIO_VERSION: u8 = 1;

/// Where the sender's slot is in every audio frame, whatever its version:
/// right after the version. The server writes it there as it forwards the
/// frame, so it reads nothing else and forwards versions it doesn't know.
pub const SLOT_AT: usize = 1;

/// A version 1 frame's header, in bytes.
pub const AUDIO_HEADER: usize = 15;

/// The longest Opus packet (RFC 6716).
pub const MAX_OPUS: usize = 1275;

// The biggest audio frame fits the socket.
const _: () = assert!(AUDIO_HEADER + MAX_OPUS <= MAX_CALL_FRAME);

/// [`AudioHeader::flags`]: the first frame of a talk spurt.
pub const SPURT_START: u8 = 1;
/// [`AudioHeader::flags`]: the last frame of a talk spurt.
pub const SPURT_END: u8 = 2;

/// What comes before each Opus packet in a version 1 audio frame,
/// big-endian: the version, the slot, the flags, the sequence number and
/// the send time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHeader {
    /// The sender's slot in the call, `0..CALL_LIMIT`. The server writes
    /// it into each frame it forwards, whatever the sender put there.
    pub slot: u8,
    /// [`SPURT_START`] and [`SPURT_END`].
    pub flags: u8,
    /// The sender's count of its frames, wrapping.
    pub seq: u32,
    /// When the frame's last sample was in: microseconds since the Unix
    /// epoch, by the sender's clock.
    pub sent_us: u64,
}

impl AudioHeader {
    /// The frame: this header, then `opus`.
    pub fn frame(&self, opus: &[u8]) -> Vec<u8> {
        let mut frame = Vec::with_capacity(AUDIO_HEADER + opus.len());
        frame.push(AUDIO_VERSION);
        frame.push(self.slot);
        frame.push(self.flags);
        frame.extend_from_slice(&self.seq.to_be_bytes());
        frame.extend_from_slice(&self.sent_us.to_be_bytes());
        frame.extend_from_slice(opus);
        frame
    }

    /// A version 1 frame's header and Opus packet; none for another version,
    /// or a packet that's empty or too long.
    pub fn read(frame: &[u8]) -> Option<(Self, &[u8])> {
        if frame.first() != Some(&AUDIO_VERSION) {
            return None;
        }
        let opus = frame.get(AUDIO_HEADER..)?;
        if opus.is_empty() || opus.len() > MAX_OPUS {
            return None;
        }
        let header = Self {
            slot: frame[SLOT_AT],
            flags: frame[2],
            seq: u32::from_be_bytes(frame[3..7].try_into().ok()?),
            sent_us: u64::from_be_bytes(frame[7..15].try_into().ok()?),
        };
        Some((header, opus))
    }
}

/// A control frame from an app, as JSON text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CallControl {
    /// Into the project's call, out of any other.
    Join { project: String },
    /// Out of the call it's in.
    Leave {},
    /// A voice prompt started or stopped recording: the roster says it
    /// (`nodus_domain::CallPerson::prompting`). A server from before
    /// ignores it.
    Prompting { on: bool },
}

/// What the server says on the call socket, as JSON text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum CallReply {
    /// In the call, sending and hearing as `slot`.
    Joined { project: String, slot: u8 },
    /// Out of the call: it left, joined another, or, with `other_device`,
    /// its member joined from another device, which has it now.
    Left {
        project: String,
        #[serde(default)]
        other_device: bool,
    },
    /// Not let in: the call is full, or there's no such project.
    Refused { project: String, message: String },
}

impl CallControl {
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("a call control is always JSON")
    }

    /// A control frame as it came; none for one this build doesn't know,
    /// or a project id that's empty or too long.
    pub fn read(text: &str) -> Option<Self> {
        let control: Self = serde_json::from_str(text).ok()?;
        match &control {
            Self::Join { project } if project.is_empty() || project.len() > MAX_PROJECT => None,
            _ => Some(control),
        }
    }
}

impl CallReply {
    pub fn to_text(&self) -> String {
        serde_json::to_string(self).expect("a call reply is always JSON")
    }

    /// A reply as it came; none for one this build doesn't know.
    pub fn read(text: &str) -> Option<Self> {
        serde_json::from_str(text).ok()
    }
}

/// The longest project id a join may name, as a presence frame (SRV-180).
const MAX_PROJECT: usize = 128;

/// What a join is refused with while [`CALL_LIMIT`] people are in the call.
pub const CALL_FULL: &str = "This call is full: 8 people are in it";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_an_audio_frame() {
        let header = AudioHeader {
            slot: 3,
            flags: SPURT_START,
            seq: 0x0102_0304,
            sent_us: 1_764_676_800_000_000,
        };
        let frame = header.frame(&[0xfc, 0xff, 0xfe]);
        assert_eq!(frame.len(), AUDIO_HEADER + 3);
        assert_eq!(&frame[..7], &[1, 3, 1, 1, 2, 3, 4]);
        assert_eq!(&frame[7..15], &1_764_676_800_000_000u64.to_be_bytes());
        assert_eq!(AudioHeader::read(&frame), Some((header, &[0xfc, 0xff, 0xfe][..])));
    }

    #[test]
    fn reads_no_frame_it_cant_play() {
        let header = AudioHeader {
            slot: 0,
            flags: 0,
            seq: 1,
            sent_us: 2,
        };
        // No packet, one too long, another version, and too short.
        assert_eq!(AudioHeader::read(&header.frame(&[])), None);
        assert_eq!(AudioHeader::read(&header.frame(&[0; MAX_OPUS + 1])), None);
        assert!(AudioHeader::read(&header.frame(&[0; MAX_OPUS])).is_some());
        let mut newer = header.frame(&[1]);
        newer[0] = 2;
        assert_eq!(AudioHeader::read(&newer), None);
        assert_eq!(AudioHeader::read(&[1, 0, 0]), None);
        assert_eq!(AudioHeader::read(&[]), None);
    }

    #[test]
    fn writes_and_reads_the_control_frames() {
        let join = CallControl::Join { project: "p1".into() };
        assert_eq!(join.to_text(), r#"{"join":{"project":"p1"}}"#);
        assert_eq!(CallControl::read(&join.to_text()), Some(join));
        assert_eq!(CallControl::Leave {}.to_text(), r#"{"leave":{}}"#);
        assert_eq!(CallControl::read(r#"{"leave":{}}"#), Some(CallControl::Leave {}));
        let prompting = CallControl::Prompting { on: true };
        assert_eq!(prompting.to_text(), r#"{"prompting":{"on":true}}"#);
        assert_eq!(CallControl::read(&prompting.to_text()), Some(prompting));
        for wrong in [
            r#"{"join":{"project":""}}"#,
            r#"{"join":{}}"#,
            r#"{"mute":{}}"#,
            r#"{"prompting":{}}"#,
            "[1]",
            "",
        ] {
            assert_eq!(CallControl::read(wrong), None, "{wrong}");
        }
        let long = format!(r#"{{"join":{{"project":"{}"}}}}"#, "p".repeat(MAX_PROJECT + 1));
        assert_eq!(CallControl::read(&long), None);

        for (reply, text) in [
            (
                CallReply::Joined {
                    project: "p1".into(),
                    slot: 2,
                },
                r#"{"joined":{"project":"p1","slot":2}}"#,
            ),
            (
                CallReply::Left {
                    project: "p1".into(),
                    other_device: true,
                },
                r#"{"left":{"project":"p1","otherDevice":true}}"#,
            ),
            (
                CallReply::Refused {
                    project: "p1".into(),
                    message: CALL_FULL.into(),
                },
                r#"{"refused":{"project":"p1","message":"This call is full: 8 people are in it"}}"#,
            ),
        ] {
            assert_eq!(reply.to_text(), text);
            assert_eq!(CallReply::read(text), Some(reply));
        }
        assert_eq!(CallReply::read(r#"{"muted":{}}"#), None);
    }
}
