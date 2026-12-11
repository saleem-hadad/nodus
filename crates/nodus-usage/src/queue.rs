//! The queue on disk (USAGE-010): `<userData>/usage/queue.jsonl`, one event
//! a line, as it will be sent.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The most events the queue holds; the oldest go first.
pub const MAX_QUEUED: usize = 2000;

/// What a full queue is cut down to, so the events after it are appended
/// rather than the whole file written again for each one.
const TRIMMED: usize = MAX_QUEUED - 50;

/// USAGE-010: events waiting to be sent. It outlives a quit and a crash,
/// and holds nothing but events. Not shared: callers keep it behind a lock.
#[derive(Debug)]
pub struct Queue {
    file: PathBuf,
    /// Its lines, once counted.
    lines: Option<usize>,
}

impl Queue {
    /// The queue in the data folder `user_data`. Nothing is made until an
    /// event is pushed.
    pub fn new(user_data: &Path) -> Self {
        Self {
            file: user_data.join("usage").join("queue.jsonl"),
            lines: None,
        }
    }

    /// Where it's kept.
    pub fn file(&self) -> &Path {
        &self.file
    }

    /// How many events wait.
    pub fn len(&mut self) -> usize {
        if let Some(lines) = self.lines {
            return lines;
        }
        let lines = read_lines(&self.file).len();
        self.lines = Some(lines);
        lines
    }

    pub fn is_empty(&mut self) -> bool {
        self.len() == 0
    }

    /// Appends `events`, its folder made as needed. Past [`MAX_QUEUED`],
    /// the oldest are dropped.
    pub fn push(&mut self, events: &[Value]) -> io::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        let before = self.len();
        if let Some(dir) = self.file.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut text = String::new();
        for event in events {
            text.push_str(&nodus_domain::json::to_string(event).map_err(io::Error::other)?);
            text.push('\n');
        }
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.file)?;
        // A line cut short by a crash ends there, not in the next event.
        if !ends_a_line(&mut file)? {
            text.insert(0, '\n');
        }
        file.write_all(text.as_bytes())?;
        drop(file);
        let after = before + events.len();
        self.lines = Some(after);
        if after > MAX_QUEUED {
            let lines = read_lines(&self.file);
            let keep = TRIMMED.min(lines.len());
            self.write(&lines[lines.len() - keep..])?;
        }
        Ok(())
    }

    /// The oldest `n` events, skipping lines that aren't one.
    pub fn oldest(&self, n: usize) -> Vec<Value> {
        read_lines(&self.file)
            .iter()
            .filter_map(|line| event(line))
            .take(n)
            .collect()
    }

    /// Takes the events with these `uuid`s out, and any line that isn't an
    /// event.
    pub fn remove(&mut self, uuids: &[String]) -> io::Result<()> {
        let gone: HashSet<&str> = uuids.iter().map(String::as_str).collect();
        let lines = read_lines(&self.file);
        let kept: Vec<String> = lines
            .into_iter()
            .filter(|line| event(line).is_some_and(|e| !gone.contains(uuid_of(&e).unwrap_or_default())))
            .collect();
        self.write(&kept)
    }

    /// Deletes it (USAGE-009).
    pub fn delete(&mut self) {
        match fs::remove_file(&self.file) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => tracing::warn!("[usage] couldn't delete the queue: {err}"),
        }
        self.lines = Some(0);
    }

    /// Writes `lines` as the whole queue, through a temporary file; none
    /// deletes it.
    fn write(&mut self, lines: &[String]) -> io::Result<()> {
        if lines.is_empty() {
            self.delete();
            return Ok(());
        }
        let mut text = lines.join("\n");
        text.push('\n');
        let temp = self.file.with_extension("jsonl.tmp");
        fs::write(&temp, text)?;
        fs::rename(&temp, &self.file)?;
        self.lines = Some(lines.len());
        Ok(())
    }
}

/// An event's `uuid`.
pub(crate) fn uuid_of(event: &Value) -> Option<&str> {
    event.get("uuid").and_then(Value::as_str)
}

/// The line as an event: an object with a `uuid`.
fn event(line: &str) -> Option<Value> {
    let value: Value = serde_json::from_str(line).ok()?;
    uuid_of(&value).is_some().then_some(value)
}

/// The file's lines that hold something; none when there's no file.
fn read_lines(file: &Path) -> Vec<String> {
    match fs::read_to_string(file) {
        Ok(text) => text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(str::to_owned)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Whether the file is empty or ends with a line break.
fn ends_a_line(file: &mut fs::File) -> io::Result<bool> {
    if file.metadata()?.len() == 0 {
        return Ok(true);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0u8];
    file.read_exact(&mut last)?;
    Ok(last[0] == b'\n')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn events(range: std::ops::Range<usize>) -> Vec<Value> {
        range
            .map(|i| json!({ "event": "app_daily", "uuid": format!("u{i}") }))
            .collect()
    }

    fn uuids(events: &[Value]) -> Vec<&str> {
        events.iter().map(|e| uuid_of(e).unwrap()).collect()
    }

    #[test]
    fn usage_010_keeps_events_in_order_in_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(dir.path());
        assert!(queue.is_empty());
        assert!(!dir.path().join("usage").exists(), "nothing made before an event");
        queue.push(&events(0..3)).unwrap();
        queue.push(&events(3..5)).unwrap();
        assert_eq!(queue.file(), dir.path().join("usage").join("queue.jsonl"));
        let text = fs::read_to_string(queue.file()).unwrap();
        assert_eq!(text.lines().next(), Some(r#"{"event":"app_daily","uuid":"u0"}"#));
        assert_eq!(text.lines().count(), 5);
        // Another launch reads the same queue.
        let mut again = Queue::new(dir.path());
        assert_eq!(again.len(), 5);
        assert_eq!(uuids(&again.oldest(2)), ["u0", "u1"]);
        again.remove(&["u0".into(), "u3".into()]).unwrap();
        assert_eq!(uuids(&again.oldest(10)), ["u1", "u2", "u4"]);
        assert_eq!(again.len(), 3);
        again.remove(&["u1".into(), "u2".into(), "u4".into()]).unwrap();
        assert!(!again.file().exists());
    }

    #[test]
    fn usage_010_holds_at_most_two_thousand_dropping_the_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(dir.path());
        queue.push(&events(0..MAX_QUEUED)).unwrap();
        assert_eq!(queue.len(), MAX_QUEUED);
        queue.push(&events(MAX_QUEUED..MAX_QUEUED + 1)).unwrap();
        assert!(queue.len() <= MAX_QUEUED);
        let all = queue.oldest(usize::MAX);
        assert_eq!(all.len(), queue.len());
        let newest = format!("u{MAX_QUEUED}");
        assert_eq!(uuids(&all).last().copied(), Some(newest.as_str()));
        assert!(!uuids(&all).contains(&"u0"), "the oldest went first");
        assert_eq!(Queue::new(dir.path()).len(), queue.len());
    }

    #[test]
    fn skips_a_line_a_crash_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(dir.path());
        queue.push(&events(0..1)).unwrap();
        let mut file = OpenOptions::new().append(true).open(queue.file()).unwrap();
        file.write_all(br#"{"event":"app_da"#).unwrap();
        drop(file);
        let mut queue = Queue::new(dir.path());
        queue.push(&events(1..2)).unwrap();
        assert_eq!(uuids(&queue.oldest(10)), ["u0", "u1"]);
        queue.remove(&[]).unwrap();
        assert_eq!(
            queue.len(),
            2,
            "what isn't an event is dropped once the queue is written"
        );
    }

    #[test]
    fn usage_009_delete_takes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut queue = Queue::new(dir.path());
        queue.delete();
        queue.push(&events(0..2)).unwrap();
        queue.delete();
        assert!(!queue.file().exists());
        assert!(queue.is_empty());
        assert!(queue.oldest(5).is_empty());
    }
}
