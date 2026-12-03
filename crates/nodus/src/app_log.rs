//! The app's log, `app.log` in the data folder (PLAT-142): the `tracing`
//! lines of Nodus's own crates, info and up, written as `host.log`'s are
//! (HOST-034): the time in UTC with milliseconds, the level, the message.
//! A panic is written too, with where it happened. Each line goes to the
//! file as it's logged, so what a crash cut short is there.
//!
//! It stays small: one place in the code writes at most [`PER_MINUTE`]
//! lines a minute, and past [`MAX_LEN`] the log moves to `app.old.log`
//! and a new one starts.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::fs::{File, OpenOptions};
use std::hash::Hash;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use nodus_host::Logger;
use tracing::callsite::Identifier;
use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::subscriber::Interest;
use tracing::{Event, Level, Metadata, Subscriber, span};

/// The log's name in the data folder, and the one it moves to when full.
pub const LOG: &str = "app.log";
pub const OLD_LOG: &str = "app.old.log";

/// How big the log grows before it moves aside.
const MAX_LEN: u64 = 4 * 1024 * 1024;

/// How many lines one place in the code writes a minute; the rest are
/// counted, and the next line from there says how many were left out.
const PER_MINUTE: u32 = 10;

/// Writes the app's lines and panics to `app.log` in `user_data` from now
/// on, and says which Nodus this is.
pub fn start(user_data: &Path) {
    let log = Arc::new(LogFile::new(user_data, MAX_LEN));
    let logger = Logger::to(move |line| log.write(line));
    log_panics(logger.clone());
    if tracing::subscriber::set_global_default(AppLog::new(logger)).is_ok() {
        tracing::info!(
            "[app] Nodus {} on {} {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        );
    }
}

/// A panic as a line, `PANIC thread '<name>' at <file>:<line>: <message>`,
/// before the usual message on stderr.
fn log_panics(log: Logger) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("");
        let thread = std::thread::current();
        let at = info
            .location()
            .map(|at| format!(" at {}:{}", at.file(), at.line()))
            .unwrap_or_default();
        let text = format!("thread '{}'{at}: {message}", thread.name().unwrap_or("unnamed"));
        log.log(&["PANIC", &one_line(&text)]);
        previous(info);
    }));
}

/// The subscriber: events from Nodus's crates, info and up, as lines.
struct AppLog {
    log: Logger,
    throttle: Mutex<Throttle<Identifier>>,
}

impl AppLog {
    fn new(log: Logger) -> Self {
        Self {
            log,
            throttle: Mutex::default(),
        }
    }
}

impl Subscriber for AppLog {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        if self.enabled(metadata) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && *metadata.level() <= Level::INFO && metadata.target().starts_with("nodus")
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::INFO)
    }

    // No spans are enabled, so none are ever made.
    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}

    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let metadata = event.metadata();
        let Some(left_out) = lock(&self.throttle).admit(metadata.callsite(), Instant::now()) else {
            return;
        };
        let mut text = Text::default();
        event.record(&mut text);
        let mut line = text.line();
        if left_out > 0 {
            let _ = write!(line, " ({left_out} more like it left out)");
        }
        self.log.log(&[metadata.level().as_str(), &line]);
    }

    fn enter(&self, _: &span::Id) {}

    fn exit(&self, _: &span::Id) {}
}

/// An event's message, then its other fields as ` name=value`.
#[derive(Default)]
struct Text {
    message: String,
    fields: String,
}

impl Text {
    fn put(&mut self, field: &Field, value: fmt::Arguments<'_>) {
        if field.name() == "message" {
            let _ = self.message.write_fmt(value);
        } else {
            let _ = write!(self.fields, " {}={value}", field.name());
        }
    }

    fn line(self) -> String {
        one_line(&(self.message + &self.fields))
    }
}

impl Visit for Text {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.put(field, format_args!("{value}"));
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.put(field, format_args!("{value:?}"));
    }
}

/// `text` on one line: an error with line breaks in it would start lines
/// of its own otherwise.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

/// How many lines each place in the code wrote in its current minute.
struct Throttle<Place> {
    places: HashMap<Place, Minute>,
}

impl<Place> Default for Throttle<Place> {
    fn default() -> Self {
        Self { places: HashMap::new() }
    }
}

struct Minute {
    started: Instant,
    lines: u32,
    left_out: u32,
}

impl<Place: Hash + Eq> Throttle<Place> {
    /// Whether a line from `place` is written at `now`: none when it has
    /// written [`PER_MINUTE`] this minute, otherwise how many were left out
    /// before it.
    fn admit(&mut self, place: Place, now: Instant) -> Option<u32> {
        let minute = self.places.entry(place).or_insert(Minute {
            started: now,
            lines: 0,
            left_out: 0,
        });
        let mut left_out = 0;
        if now.duration_since(minute.started) >= Duration::from_secs(60) {
            left_out = minute.left_out;
            *minute = Minute {
                started: now,
                lines: 0,
                left_out: 0,
            };
        }
        if minute.lines >= PER_MINUTE {
            minute.left_out += 1;
            return None;
        }
        minute.lines += 1;
        Some(left_out)
    }
}

/// `app.log`, opened to add to, and moved to `app.old.log` (over the one
/// before) once it's `max_len` long, at launch or later.
struct LogFile {
    dir: PathBuf,
    max_len: u64,
    open: Mutex<Option<Open>>,
}

struct Open {
    file: File,
    len: u64,
}

impl LogFile {
    fn new(dir: &Path, max_len: u64) -> Self {
        Self {
            dir: dir.to_owned(),
            max_len,
            open: Mutex::new(None),
        }
    }

    /// Adds a line. Nothing is written while the file can't be opened.
    fn write(&self, line: &str) {
        let mut open = lock(&self.open);
        if open.as_ref().is_none_or(|open| open.len >= self.max_len) {
            // Closed first: Windows won't move a file that's open.
            *open = None;
            *open = self.reopen();
        }
        if let Some(open) = open.as_mut() {
            let line = format!("{line}\n");
            if open.file.write_all(line.as_bytes()).is_ok() {
                open.len += line.len() as u64;
            }
        }
    }

    /// The log, moved aside first when it's full.
    fn reopen(&self) -> Option<Open> {
        let log = self.dir.join(LOG);
        if std::fs::metadata(&log).is_ok_and(|kept| kept.len() >= self.max_len) {
            let _ = std::fs::rename(&log, self.dir.join(OLD_LOG));
        }
        let _ = std::fs::create_dir_all(&self.dir);
        let file = OpenOptions::new().create(true).append(true).open(&log).ok()?;
        let len = file.metadata().map_or(0, |kept| kept.len());
        Some(Open { file, len })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A subscriber writing to `app.log` in `dir`, for the length of `f`.
    fn logging_to(dir: &Path, max_len: u64, f: impl FnOnce()) {
        let log = Arc::new(LogFile::new(dir, max_len));
        let logger = Logger::to(move |line| log.write(line));
        tracing::subscriber::with_default(AppLog::new(logger), f);
    }

    fn lines(file: &Path) -> Vec<String> {
        std::fs::read_to_string(file)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// The time, as host.log has it, then the rest.
    fn after_time(line: &str) -> &str {
        assert_eq!(line.as_bytes()[23], b'Z', "{line}");
        &line[25..]
    }

    #[test]
    fn writes_nodus_lines_with_the_time_level_and_fields() {
        let dir = tempfile::tempdir().unwrap();
        logging_to(dir.path(), MAX_LEN, || {
            tracing::info!(target: "nodus_remote", "[remote] http://nodus:7420: hello (4 ms)");
            let err = "no route\nto host";
            tracing::warn!(target: "nodus_core::servers", %err, view = "v1", "[remote] no page");
            tracing::error!(target: "nodus_store", "[store] save failed");
            // Not Nodus's, or below info: left out.
            tracing::warn!(target: "hyper::proto", "a dependency's warning");
            tracing::debug!(target: "nodus_remote", "detail");
        });
        let lines = lines(&dir.path().join(LOG));
        let rest: Vec<&str> = lines.iter().map(|line| after_time(line)).collect();
        assert_eq!(
            rest,
            [
                "INFO [remote] http://nodus:7420: hello (4 ms)",
                "WARN [remote] no page err=no route to host view=v1",
                "ERROR [store] save failed",
            ]
        );
    }

    #[test]
    fn adds_to_the_log_a_launch_before() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(LOG), "a line from before\n").unwrap();
        logging_to(dir.path(), MAX_LEN, || tracing::info!(target: "nodus", "[app] started"));
        let lines = lines(&dir.path().join(LOG));
        assert_eq!(lines[0], "a line from before");
        assert_eq!(after_time(&lines[1]), "INFO [app] started");
    }

    #[test]
    fn moves_a_full_log_aside_and_starts_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(OLD_LOG), "the oldest\n").unwrap();
        std::fs::write(dir.path().join(LOG), "x".repeat(140) + "\n").unwrap();
        logging_to(dir.path(), 140, || {
            // Full at launch: aside at the first line, of 111 bytes.
            tracing::info!(target: "nodus", "{}", "a".repeat(80));
            // 111 is under 140: added, to 143.
            tracing::info!(target: "nodus", "b");
            // Full again: aside before this one.
            tracing::info!(target: "nodus", "c");
        });
        let old = lines(&dir.path().join(OLD_LOG));
        let new = lines(&dir.path().join(LOG));
        assert_eq!((old.len(), new.len()), (2, 1), "{old:?} {new:?}");
        assert!(old[0].ends_with(&"a".repeat(80)) && old[1].ends_with("INFO b"));
        assert!(new[0].ends_with("INFO c"));
    }

    #[test]
    fn one_place_writes_ten_lines_a_minute_then_says_how_many_it_left_out() {
        let mut throttle = Throttle::default();
        let start = Instant::now();
        let admitted: Vec<Option<u32>> = (0..13).map(|_| throttle.admit("a", start)).collect();
        assert_eq!(admitted[..10], [Some(0); 10]);
        assert_eq!(admitted[10..], [None; 3]);
        // Another place isn't held back.
        assert_eq!(throttle.admit("b", start), Some(0));
        // A minute on, it writes again, saying three were left out.
        let later = start + Duration::from_secs(60);
        assert_eq!(throttle.admit("a", later), Some(3));
        assert_eq!(throttle.admit("a", later), Some(0));
    }

    #[test]
    fn a_line_logged_in_a_loop_is_written_ten_times_a_minute() {
        let dir = tempfile::tempdir().unwrap();
        logging_to(dir.path(), MAX_LEN, || {
            for n in 0..50 {
                tracing::warn!(target: "nodus_remote", "[remote] keys not sent {n}");
            }
            tracing::info!(target: "nodus_remote", "[remote] connected");
        });
        let lines = lines(&dir.path().join(LOG));
        assert_eq!(lines.len(), 11, "{lines:?}");
        assert!(lines[9].ends_with("keys not sent 9") && lines[10].ends_with("connected"));
    }

    #[test]
    fn logs_a_panic_with_its_thread_and_where_it_happened() {
        let (logger, lines) = Logger::memory();
        log_panics(logger);
        let worker = std::thread::Builder::new().name("worker".into());
        let panicked = worker.spawn(|| panic!("boom\nat once")).unwrap().join();
        // Back to the default hook, for the other tests.
        drop(std::panic::take_hook());
        assert!(panicked.is_err());
        let lines = lines.lock().unwrap();
        let line = lines.iter().find(|line| line.contains("PANIC")).expect("a panic line");
        let rest = after_time(line);
        assert!(rest.starts_with("PANIC thread 'worker' at "), "{rest}");
        assert!(
            rest.contains("app_log.rs:") && rest.ends_with(": boom at once"),
            "{rest}"
        );
    }

    #[test]
    fn writes_nothing_when_the_folder_cant_be_had() {
        let dir = tempfile::tempdir().unwrap();
        // A file where the folder should be.
        let blocked = dir.path().join("data");
        std::fs::write(&blocked, "").unwrap();
        logging_to(&blocked, MAX_LEN, || tracing::info!(target: "nodus", "lost"));
        assert!(!blocked.join(LOG).exists());
    }
}
