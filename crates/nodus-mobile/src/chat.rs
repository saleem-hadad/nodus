//! A session's chat, read from its machine (27 MOB-120, MOB-190): the
//! transcript comes in `session:chat` chunks (SRV-166), and
//! `nodus-transcripts`' [`ChatLog`] turns its lines into the Mac's
//! [`ChatEntry`] rows, as the Mac's chat does for a server's card. Swift
//! asks for the newest rows as JSON, as many as it shows.
//!
//! The machine opens a long transcript at its last 16 MiB (CHAT-002) and
//! only reads on from there, so everything the chat has was read when it
//! opened: `Load earlier` (MOB-122) asks for more of the rows already read.

use std::sync::{Arc, Mutex, PoisonError};

use nodus_domain::{ChatChunk, ChatEntry};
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
    /// all: `{ "total", "entries" }`, each entry as the domain writes a
    /// `ChatEntry`.
    pub fn newest(&self, count: u32) -> String {
        let log = self.log();
        let entries = log.entries();
        let from = entries.len().saturating_sub(count as usize);
        let newest = Newest {
            total: entries.len(),
            entries: &entries[from..],
        };
        nodus_domain::json::to_string(&newest).expect("chat entries are always JSON")
    }

    /// How many rows the chat has.
    pub fn total(&self) -> u32 {
        u32::try_from(self.log().entries().len()).unwrap_or(u32::MAX)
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
