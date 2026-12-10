//! A session's chat, read from its machine (27 MOB-120, MOB-190): the
//! transcript comes in `session:chat` chunks (SRV-166), and
//! `nodus-transcripts`' [`ChatLog`] turns its lines into the Mac's
//! [`ChatEntry`] rows, as the Mac's chat does for a server's card. Swift
//! asks for the newest rows as JSON, as many as it shows.
//!
//! The machine opens a long transcript at its last 16 MiB (CHAT-002) and
//! only reads on from there, so everything the chat has was read when it
//! opened: `Load earlier` (MOB-122) asks for more of the rows already read.
//!
//! What the user's bubble shows is worked out here too, by the domain's
//! own rules, as the Mac's chat draws it: the words without the context a
//! mention or an attachment adds, and what the board told a coordinator.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use nodus_domain::{
    CaptureAttachment, ChatChunk, ChatEntry, parse_coordinator_message, parse_report, shown_ask, shown_message,
    split_mentioned,
};
use nodus_remote::{DISCONNECTED, Remote};
use nodus_transcripts::chat::ChatLog;
use serde::Serialize;
use serde_json::json;

use crate::machine::{Machine, MachineError};

/// The call the chat is read with.
const CHAT_CALL: &str = "session:chat";

/// One session's chat on one machine, kept as it was last read.
#[derive(uniffi::Object)]
pub struct ChatReader {
    remote: Arc<Remote>,
    project_id: String,
    session_id: String,
    log: Mutex<ChatLog>,
    /// One read at a time: two at once would ask from the same offset and
    /// put the same lines in twice.
    reading: tokio::sync::Mutex<()>,
}

/// What [`ChatReader::newest`] gives, as JSON.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Newest<'a> {
    /// How many rows the chat has, shown or not.
    total: usize,
    /// The newest of them, oldest first.
    entries: &'a [ChatEntry],
    /// What each of the user's messages among them shows, by its id: all
    /// but the answers to a form or a page, whose card the entry has.
    shown: BTreeMap<&'a str, Shown>,
    /// What each visual and form among them shows, read by `nodus-visual`
    /// (MOB-140, MOB-141), by its id.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    shows: BTreeMap<&'a str, serde_json::Value>,
}

/// What one of the user's messages shows, as the Mac's chat draws it.
#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Shown {
    /// The words in its bubble: what was typed, without the context a
    /// mention adds (CHAT-062) or an attachment's (CHAT-069), and an ask
    /// from a doc drawn short (DOC-085). Empty when it only carried things.
    words: String,
    /// What it carried, each by name: pictures, files, a tab, copied text
    /// (CHAT-069).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    carried: Vec<Carried>,
    /// What the board told its coordinator, or a coordinator a member: quiet
    /// rows, not a bubble (COORD-052).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    board: Vec<BoardLine>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Carried {
    /// `picture`, `file`, `tab` or `text`.
    kind: &'static str,
    name: String,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct BoardLine {
    /// The session it's about, when it's about one.
    #[serde(skip_serializing_if = "String::is_empty")]
    session_id: String,
    title: String,
    text: String,
}

impl Shown {
    fn of(text: &str) -> Self {
        if let Some(lines) = parse_report(text) {
            let board = lines
                .into_iter()
                .map(|line| BoardLine {
                    session_id: line.session_id,
                    title: line.title,
                    text: line.text,
                })
                .collect();
            return Self::board(board);
        }
        if let Some((title, words)) = parse_coordinator_message(text) {
            return Self::board(vec![BoardLine {
                session_id: String::new(),
                title: format!("From {title}"),
                text: words,
            }]);
        }
        let shown = shown_message(text);
        let words = shown_ask(&shown.words).unwrap_or_else(|| {
            split_mentioned(&shown.words)
                .map_or(shown.words.as_str(), |(_, typed)| typed)
                .to_owned()
        });
        let carried = shown.attachments.iter().map(Carried::of).collect();
        Self {
            words,
            carried,
            board: Vec::new(),
        }
    }

    fn board(board: Vec<BoardLine>) -> Self {
        Self {
            words: String::new(),
            carried: Vec::new(),
            board,
        }
    }
}

impl Carried {
    fn of(attachment: &CaptureAttachment) -> Self {
        let file_name = |path: &str| {
            Path::new(path)
                .file_name()
                .map_or_else(|| path.to_owned(), |name| name.to_string_lossy().into_owned())
        };
        match attachment {
            CaptureAttachment::Image(image) => Self {
                kind: "picture",
                name: file_name(&image.path),
            },
            CaptureAttachment::File(file) => Self {
                kind: "file",
                name: if file.name.is_empty() {
                    file_name(&file.path)
                } else {
                    file.name.clone()
                },
            },
            CaptureAttachment::Tab(tab) => Self {
                kind: "tab",
                name: if tab.title.is_empty() {
                    tab.url.clone()
                } else {
                    tab.title.clone()
                },
            },
            CaptureAttachment::Text(_) => Self {
                kind: "text",
                name: "Copied text".to_owned(),
            },
        }
    }
}

#[uniffi::export]
impl ChatReader {
    /// The chat of `session_id` in `project_id`, on `machine`. Nothing is
    /// read until [`Self::read`].
    #[uniffi::constructor]
    pub fn new(machine: &Arc<Machine>, project_id: String, session_id: String) -> Arc<Self> {
        Arc::new(Self {
            remote: machine.remote(),
            project_id,
            session_id,
            log: Mutex::new(ChatLog::fed()),
            reading: tokio::sync::Mutex::new(()),
        })
    }

    /// Reads what the transcript gained since the last read, asking again
    /// at once while the machine says there's more, so a long transcript
    /// opens whole rather than moving in. True when the chat changed. A
    /// read that fails keeps what came before it, and the next one goes on
    /// from there.
    pub async fn read(self: Arc<Self>) -> Result<bool, MachineError> {
        let reader = Arc::clone(&self);
        crate::runtime()
            .spawn(async move { reader.read_all().await })
            .await
            .unwrap_or_else(|_| {
                Err(MachineError::Call {
                    channel: CHAT_CALL.to_owned(),
                    message: DISCONNECTED.to_owned(),
                })
            })
    }

    /// The newest `count` rows, oldest first, with how many there are in
    /// all and what the user's messages among them show: `{ "total",
    /// "entries", "shown" }`, each entry as the domain writes a `ChatEntry`.
    pub fn newest(&self, count: u32) -> String {
        let log = self.log();
        let entries = log.entries();
        let from = entries.len().saturating_sub(count as usize);
        let total = entries.len();
        let entries = &entries[from..];
        let shown = entries
            .iter()
            .filter_map(|entry| match entry {
                ChatEntry::User {
                    id,
                    text,
                    answers: None,
                    ..
                } => Some((id.as_str(), Shown::of(text))),
                _ => None,
            })
            .collect();
        let shows = entries
            .iter()
            .filter_map(|entry| crate::shows::show(entry).map(|show| (entry.id(), show)))
            .collect();
        let newest = Newest {
            total,
            entries,
            shown,
            shows,
        };
        nodus_domain::json::to_string(&newest).expect("chat entries are always JSON")
    }

    /// How many rows the chat has.
    pub fn total(&self) -> u32 {
        u32::try_from(self.log().entries().len()).unwrap_or(u32::MAX)
    }
}

/// A queued prompt on one line, as the queue above the composer shows it
/// (27 MOB-127): what was typed, without the context a mention adds
/// (CHAT-062), then what it carries, `Fix it · 1 image, 2 files`
/// (CHAT-071), as the Mac's queue has it.
#[uniffi::export]
pub fn queued_line(message: &str) -> String {
    let (words, attachments) = nodus_domain::split_attached(message);
    let typed = split_mentioned(words).map_or(words, |(_, typed)| typed);
    let words = typed.split_whitespace().collect::<Vec<_>>().join(" ");
    let carried = nodus_domain::carried_words(&attachments);
    match (words.is_empty(), carried.is_empty()) {
        (_, true) => words,
        (true, false) => carried,
        (false, false) => format!("{words} · {carried}"),
    }
}

impl ChatReader {
    async fn read_all(&self) -> Result<bool, MachineError> {
        let _one = self.reading.lock().await;
        let mut changed = false;
        loop {
            let (file, offset) = self.log().at();
            let args = json!({
                "projectId": self.project_id,
                "sessionId": self.session_id,
                "file": file,
                "offset": offset,
            });
            let answer = self.remote.call_named(CHAT_CALL, args).await?;
            let chunk: ChatChunk = serde_json::from_value(answer).map_err(|err| MachineError::Call {
                channel: CHAT_CALL.to_owned(),
                message: format!("The machine's chat came back in a form this app can't read: {err}"),
            })?;
            let more = chunk.more;
            changed |= self.log().feed(chunk);
            if !more {
                return Ok(changed);
            }
        }
    }

    fn log(&self) -> std::sync::MutexGuard<'_, ChatLog> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use nodus_domain::{
        FileAttachment, ImageAttachment, MENTIONED, attached_message, coordinator_message, report_line,
    };

    use super::*;

    fn said(words: &str) -> Shown {
        Shown {
            words: words.to_owned(),
            carried: Vec::new(),
            board: Vec::new(),
        }
    }

    /// CHAT-005: what was typed shows as it is.
    #[test]
    fn typed_words_show_as_typed() {
        assert_eq!(Shown::of("Round once, at the end"), said("Round once, at the end"));
    }

    /// CHAT-062: a message with mentions shows what was typed, not the
    /// context the mentions added.
    #[test]
    fn chat_062_a_mention_shows_what_was_typed() {
        let message = format!("{MENTIONED}\n\n- @Building (rail r-build)\n\n---\n\nPut this on @Building");
        assert_eq!(Shown::of(&message), said("Put this on @Building"));
    }

    /// CHAT-069: what a message carried shows by name, beside its words.
    #[test]
    fn chat_069_what_it_carried_shows_by_name() {
        let message = attached_message(
            "Why is this a cent off?",
            &[
                CaptureAttachment::Image(ImageAttachment {
                    path: "/Users/example/Library/Nodus/attachments/basket.png".into(),
                    thumb: String::new(),
                    copied: None,
                }),
                CaptureAttachment::File(FileAttachment {
                    path: "/Users/example/receipt.pdf".into(),
                    name: "receipt.pdf".into(),
                    size: 1024,
                }),
            ],
        );
        let shown = Shown::of(&message);
        assert_eq!(shown.words, "Why is this a cent off?");
        assert_eq!(
            shown.carried,
            [
                Carried {
                    kind: "picture",
                    name: "basket.png".into(),
                },
                Carried {
                    kind: "file",
                    name: "receipt.pdf".into(),
                },
            ]
        );
    }

    /// CHAT-062, CHAT-071: a queued prompt on one line shows what was typed
    /// and what it carries, as the Mac's queue does.
    #[test]
    fn chat_071_a_queued_prompt_on_one_line() {
        assert_eq!(queued_line("Round once,\nat the end\n"), "Round once, at the end");
        let mentioned = format!("{MENTIONED}\n\n- @Building (rail r-build)\n\n---\n\nPut this on @Building");
        assert_eq!(queued_line(&mentioned), "Put this on @Building");
        let picture = CaptureAttachment::Image(ImageAttachment {
            path: "/Users/example/basket.png".into(),
            thumb: String::new(),
            copied: None,
        });
        let file = CaptureAttachment::File(FileAttachment {
            path: "/Users/example/receipt.pdf".into(),
            name: "receipt.pdf".into(),
            size: 1024,
        });
        let both = attached_message("Fix it", &[picture.clone(), file.clone(), file]);
        assert_eq!(queued_line(&both), "Fix it · 1 image, 2 files");
        assert_eq!(queued_line(&attached_message("", &[picture])), "1 image");
    }

    /// COORD-052: what the board tells a coordinator, and what a coordinator
    /// tells a member, are rows, not words in a bubble.
    #[test]
    fn coord_052_board_reports_are_rows() {
        let report = format!(
            "[Nodus] Board report\n{}\n{}",
            report_line("9:40", "s-3", "Move the totals", "finished"),
            report_line("9:41", "s-1", "Fix the checkout total", "needs you")
        );
        let shown = Shown::of(&report);
        assert_eq!(shown.words, "");
        assert_eq!(
            shown.board,
            [
                BoardLine {
                    session_id: "s-3".into(),
                    title: "Move the totals".into(),
                    text: "finished".into(),
                },
                BoardLine {
                    session_id: "s-1".into(),
                    title: "Fix the checkout total".into(),
                    text: "needs you".into(),
                },
            ]
        );
        let told = Shown::of(&coordinator_message("Checkout", "Take the rounding next."));
        assert_eq!(
            told.board,
            [BoardLine {
                session_id: String::new(),
                title: "From Checkout".into(),
                text: "Take the rounding next.".into(),
            }]
        );
    }
}
