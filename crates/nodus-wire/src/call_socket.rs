//! A server board's call (SRV-187…SRV-193): live audio between the people
//! on a server, on a WebSocket of its own beside the main one, so board
//! traffic never sits in front of audio. The server only forwards; each app
//! mixes and plays what it hears.
//!
//! ```text
//! client → server   text     { "join": { "project": "p1" } }
//!                            { "leave": {} }
//!                            { "prompting": { "on": true } }
//! server → client   text     { "joined": { "project": "p1", "slot": 2, "udp": { "port": 7420, "ticket": "…" } } }
//!                            { "left": { "project": "p1", "otherDevice": false } }
//!                            { "refused": { "project": "p1", "message": "…" } }
//! either way        binary   [version][slot][flags][seq u32][sent µs u64][one 20 ms Opus packet]
//! either way        UDP      [ticket][an audio frame, as above]
//!                            [ticket][0][kind][seq u32][sent µs u64]   a probe, or its answer
//! ```
//!
//! The audio can go over UDP instead (SRV-194…SRV-199), where a lost packet
//! is let go rather than holding up the ones behind it. Joining, leaving and
//! the roster stay on the call socket, and so does the audio of an app that
//! UDP doesn't reach.
//!
//! Who's in each call reaches the main socket as `ev:call`
//! (`nodus_domain::CallRoster`). Who's talking travels only in the audio
//! frames' slot.

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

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
    Joined {
        project: String,
        slot: u8,
        /// UDP for the audio, where the server offers it (SRV-194). A server
        /// from before leaves it out, and an offer this build can't read is
        /// none too: either way the audio stays on the call socket.
        #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "offer_or_none")]
        udp: Option<UdpOffer>,
    },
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

// ---------------------------------------------------------------------------
// Audio over UDP (SRV-194…SRV-199).

/// How long a [`Ticket`] is, in bytes.
pub const TICKET_LEN: usize = 16;

/// The largest datagram: a ticket and the biggest audio frame. The server
/// drops a bigger one.
pub const MAX_DATAGRAM: usize = TICKET_LEN + AUDIO_HEADER + MAX_OPUS;

/// A probe, or its answer, after the ticket, in bytes.
pub const PROBE_LEN: usize = 14;

/// The byte after the ticket that marks a probe: where an audio frame has
/// its version, which starts at 1.
pub const PROBE_MARK: u8 = 0;

/// How often an app trying UDP sends a [`ProbeKind::Try`].
pub const UDP_TRY_EVERY: Duration = Duration::from_millis(250);

/// How long an app trying UDP waits for an answer before it stays on its
/// call socket, at the start and at each retry.
pub const UDP_TRY_FOR: Duration = Duration::from_secs(2);

/// How often an app on its call socket tries UDP again.
pub const UDP_RETRY: Duration = Duration::from_secs(30);

/// How often an app on UDP sends a [`ProbeKind::On`], talking or not, so
/// each side knows the other still gets through.
pub const UDP_PROBE_EVERY: Duration = Duration::from_secs(1);

/// How long without a datagram before UDP counts as gone: an app hearing
/// no answer goes back to its call socket, and the server sends an app it
/// hears nothing from its audio there.
pub const UDP_SILENCE: Duration = Duration::from_secs(3);

/// What one call socket's datagrams start with, both ways, while it's in a
/// call: [`TICKET_LEN`] random bytes from the server's `joined`, which
/// tell the server whose a datagram is. JSON carries it as lowercase hex.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(pub [u8; TICKET_LEN]);

impl Ticket {
    /// As JSON carries it.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// From JSON's hex; none for anything else.
    pub fn from_hex(text: &str) -> Option<Self> {
        if !crate::is_hex(text, TICKET_LEN * 2..=TICKET_LEN * 2) {
            return None;
        }
        let mut bytes = [0; TICKET_LEN];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[at * 2..at * 2 + 2], 16).ok()?;
        }
        Some(Self(bytes))
    }
}

/// Kept out of logs.
impl std::fmt::Debug for Ticket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket(…)")
    }
}

impl Serialize for Ticket {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for Ticket {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_hex(&text).ok_or_else(|| serde::de::Error::custom("not a call ticket"))
    }
}

/// `joined`'s offer of UDP for the call's audio (SRV-194).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UdpOffer {
    /// The server's UDP port, at the address its call socket is on: the
    /// same number as that socket's port.
    pub port: u16,
    /// What this socket's datagrams start with, until it's out of the call.
    pub ticket: Ticket,
}

/// `joined`'s `udp`: none when it's missing or this build can't read it,
/// so a newer server's offer never loses the `joined` around it.
fn offer_or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<UdpOffer>, D::Error> {
    let offer = serde_json::Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(offer).ok())
}

/// What a probe is (SRV-196).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeKind {
    /// From an app trying UDP: answered, and nothing else changes.
    Try = 1,
    /// From an app on UDP: answered, and the server sends it the call's
    /// audio this way from now on.
    On = 2,
    /// The server's answer to either, echoing its sequence number and time.
    Answer = 3,
}

/// A probe, or its answer, after the ticket, big-endian: [`PROBE_MARK`],
/// the kind, the sender's count of its probes, and when it was sent, in µs
/// since the Unix epoch by the app's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    pub kind: ProbeKind,
    pub seq: u32,
    pub sent_us: u64,
}

impl Probe {
    /// What follows the ticket.
    pub fn body(&self) -> [u8; PROBE_LEN] {
        let mut body = [0; PROBE_LEN];
        body[0] = PROBE_MARK;
        body[1] = self.kind as u8;
        body[2..6].copy_from_slice(&self.seq.to_be_bytes());
        body[6..14].copy_from_slice(&self.sent_us.to_be_bytes());
        body
    }

    /// The server's answer: the same, as [`ProbeKind::Answer`].
    pub fn answer(self) -> Self {
        Self {
            kind: ProbeKind::Answer,
            ..self
        }
    }

    /// A probe as it came; none for a kind this build doesn't know, or one
    /// too short. A longer one is read by its first [`PROBE_LEN`] bytes.
    pub fn read(body: &[u8]) -> Option<Self> {
        if body.len() < PROBE_LEN || body[0] != PROBE_MARK {
            return None;
        }
        let kind = match body[1] {
            1 => ProbeKind::Try,
            2 => ProbeKind::On,
            3 => ProbeKind::Answer,
            _ => return None,
        };
        Some(Self {
            kind,
            seq: u32::from_be_bytes(body[2..6].try_into().ok()?),
            sent_us: u64::from_be_bytes(body[6..14].try_into().ok()?),
        })
    }
}

/// What a datagram carries after its ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Datagram<'a> {
    /// An audio frame, as the call socket carries one (SRV-190).
    Audio(&'a [u8]),
    Probe(Probe),
}

/// A datagram: `ticket`, then `body`, an audio frame or a
/// [`Probe::body`].
pub fn datagram(ticket: &Ticket, body: &[u8]) -> Vec<u8> {
    let mut datagram = Vec::with_capacity(TICKET_LEN + body.len());
    datagram.extend_from_slice(&ticket.0);
    datagram.extend_from_slice(body);
    datagram
}

/// A datagram's ticket and what it carries. None for one over
/// [`MAX_DATAGRAM`], one too short to carry a frame's version and slot,
/// and a probe this build can't read.
pub fn read_datagram(datagram: &[u8]) -> Option<(Ticket, Datagram<'_>)> {
    if datagram.len() > MAX_DATAGRAM || datagram.len() <= TICKET_LEN + SLOT_AT {
        return None;
    }
    let (ticket, body) = datagram.split_at(TICKET_LEN);
    let ticket = Ticket(ticket.try_into().ok()?);
    let carried = if body[0] == PROBE_MARK {
        Datagram::Probe(Probe::read(body)?)
    } else {
        Datagram::Audio(body)
    };
    Some((ticket, carried))
}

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
                    udp: None,
                },
                r#"{"joined":{"project":"p1","slot":2}}"#,
            ),
            (
                CallReply::Joined {
                    project: "p1".into(),
                    slot: 2,
                    udp: Some(UdpOffer {
                        port: 7420,
                        ticket: Ticket([0xab; TICKET_LEN]),
                    }),
                },
                r#"{"joined":{"project":"p1","slot":2,"udp":{"port":7420,"ticket":"abababababababababababababababab"}}}"#,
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

    /// SRV-194: an offer this build can't read is no offer, never a lost
    /// `joined`; and an app from before reads a new `joined` as it always
    /// did.
    #[test]
    fn a_joined_without_a_readable_offer_is_still_joined() {
        let no_udp = CallReply::Joined {
            project: "p1".into(),
            slot: 2,
            udp: None,
        };
        for text in [
            // A server from before.
            r#"{"joined":{"project":"p1","slot":2}}"#,
            r#"{"joined":{"project":"p1","slot":2,"udp":null}}"#,
            // A newer server's offer, or a broken one.
            r#"{"joined":{"project":"p1","slot":2,"udp":{"port":7420,"ticket":"abab"}}}"#,
            r#"{"joined":{"project":"p1","slot":2,"udp":{"ticket":"abababababababababababababababab"}}}"#,
            r#"{"joined":{"project":"p1","slot":2,"udp":{"port":7420,"ticket":"ABABABABABABABABABABABABABABABAB"}}}"#,
            r#"{"joined":{"project":"p1","slot":2,"udp":"yes"}}"#,
        ] {
            assert_eq!(CallReply::read(text), Some(no_udp.clone()), "{text}");
        }

        // What an app before SRV-194 reads a joined as.
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum OldReply {
            Joined { project: String, slot: u8 },
        }
        let offered = CallReply::Joined {
            project: "p1".into(),
            slot: 2,
            udp: Some(UdpOffer {
                port: 1,
                ticket: Ticket([7; TICKET_LEN]),
            }),
        };
        assert_eq!(
            serde_json::from_str::<OldReply>(&offered.to_text()).unwrap(),
            OldReply::Joined {
                project: "p1".into(),
                slot: 2
            }
        );
    }

    #[test]
    fn tickets_are_hex_and_kept_out_of_logs() {
        let ticket = Ticket(std::array::from_fn(|i| i as u8 * 17));
        let hex = ticket.hex();
        assert_eq!(hex, "00112233445566778899aabbccddeeff");
        assert_eq!(Ticket::from_hex(&hex), Some(ticket));
        assert_eq!(format!("{ticket:?}"), "Ticket(…)");
        for wrong in ["", "0011", &format!("{hex}00"), "zz112233445566778899aabbccddeeff"] {
            assert_eq!(Ticket::from_hex(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn writes_and_reads_datagrams() {
        let ticket = Ticket([9; TICKET_LEN]);
        let frame = AudioHeader {
            slot: 1,
            flags: 0,
            seq: 5,
            sent_us: 6,
        }
        .frame(&[0xfc; MAX_OPUS]);
        let audio = datagram(&ticket, &frame);
        assert_eq!(audio.len(), MAX_DATAGRAM);
        assert_eq!(read_datagram(&audio), Some((ticket, Datagram::Audio(&frame[..]))));

        let probe = Probe {
            kind: ProbeKind::Try,
            seq: 0x0a0b_0c0d,
            sent_us: 1_764_676_800_000_000,
        };
        let sent = datagram(&ticket, &probe.body());
        assert_eq!(sent.len(), TICKET_LEN + PROBE_LEN);
        assert_eq!(&sent[TICKET_LEN..TICKET_LEN + 6], &[0, 1, 0x0a, 0x0b, 0x0c, 0x0d]);
        assert_eq!(read_datagram(&sent), Some((ticket, Datagram::Probe(probe))));
        let answer = probe.answer();
        assert_eq!(
            (answer.kind, answer.seq, answer.sent_us),
            (ProbeKind::Answer, probe.seq, probe.sent_us)
        );
        assert_eq!(answer.body()[1], 3);
        assert_eq!(Probe::read(&[PROBE_MARK, ProbeKind::On as u8]), None);
        // A longer probe is read by its first bytes.
        let mut longer = sent.clone();
        longer.extend_from_slice(&[1, 2, 3]);
        assert_eq!(read_datagram(&longer), Some((ticket, Datagram::Probe(probe))));

        // Too big, too short, an unknown probe, a probe cut short.
        let mut big = audio.clone();
        big.push(0);
        assert_eq!(read_datagram(&big), None);
        assert_eq!(read_datagram(&ticket.0), None);
        assert_eq!(read_datagram(&datagram(&ticket, &[1])), None);
        assert!(read_datagram(&datagram(&ticket, &[1, 0])).is_some());
        let mut unknown = probe.body();
        unknown[1] = 9;
        assert_eq!(read_datagram(&datagram(&ticket, &unknown)), None);
        assert_eq!(read_datagram(&datagram(&ticket, &probe.body()[..PROBE_LEN - 1])), None);
    }
}
