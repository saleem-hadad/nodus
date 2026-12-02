//! Docs' files: read when the board loads, and again when they change on
//! disk (DOC-050, DOC-053, DOC-055). Each file's folder is watched, not
//! recursively, with `notify`, as `nodus-transcripts` watches the
//! transcripts' folder, so a file an editor replaces with an atomic save is
//! still seen. Events are gathered for 100 ms before the files are read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use nodus_domain::{BoardDoc, DOC_BY_EDITOR, DOC_BY_NODUS, DocFile, Event, EventSink, editor_text, file_text};
use notify::{EventKind, RecursiveMode, Watcher as _};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::DocSave;
use crate::nodus::lock;

/// DOC-050: how long events are gathered before the files are read.
pub(crate) const GATHER: Duration = Duration::from_millis(100);

/// Who changed a project's file at this path, for `ev:doc-file`'s `by`
/// (DOC-053): a session's id, or none for the user's editor.
pub(crate) type Who = Arc<dyn Fn(&str, &Path) -> Option<String> + Send + Sync>;

/// A folder that changed, by its project.
type Signal = (String, PathBuf);

/// Something watching a folder while it's held; dropping it stops it.
type Attached = Box<dyn Send>;

/// Starts watching a folder, not recursively, sending its changes.
type Attach = Arc<dyn Fn(&str, &Path, UnboundedSender<Signal>) -> Option<Attached> + Send + Sync>;

/// A doc's file as last read, with its size, so a stat that matches spares
/// reading it again.
struct Known {
    path: String,
    file: DocFile,
    size: u64,
}

struct ProjectFiles {
    folder: PathBuf,
    docs: HashMap<String, Known>,
    watches: HashMap<PathBuf, Attached>,
}

/// Every board's docs' files, as last read, in memory only (DOC-003).
pub(crate) struct DocFiles {
    projects: Arc<Mutex<HashMap<String, ProjectFiles>>>,
    events: Arc<dyn EventSink>,
    who: Who,
    attach: Attach,
    tx: UnboundedSender<Signal>,
}

/// A change read from disk, to be told once the files are let go of.
struct Change {
    project_id: String,
    doc_id: String,
    abs: PathBuf,
    file: DocFile,
    /// Who made it when that's known already; else it's worked out.
    by: Option<String>,
}

impl DocFiles {
    /// Follows files with the operating system's file events, telling
    /// `events` what changed. Its gathering runs on `runtime`.
    pub(crate) fn new(runtime: &tokio::runtime::Handle, events: Arc<dyn EventSink>, who: Who) -> Arc<Self> {
        Self::with_attach(runtime, events, who, Arc::new(attach_notify))
    }

    fn with_attach(
        runtime: &tokio::runtime::Handle,
        events: Arc<dyn EventSink>,
        who: Who,
        attach: Attach,
    ) -> Arc<Self> {
        let (tx, rx) = unbounded_channel();
        let files = Arc::new(Self {
            projects: Arc::new(Mutex::new(HashMap::new())),
            events,
            who,
            attach,
            tx,
        });
        runtime.spawn(gather(Arc::downgrade(&files), rx));
        files
    }

    /// DOC-050: a board's docs, as it loaded. New ones are read; the rest are
    /// read again when their file looks changed, and told of when it is.
    /// Their folders are watched from now on, and docs that went are let go.
    pub(crate) fn follow(&self, project_id: &str, folder: &Path, docs: &[BoardDoc]) {
        let changes = {
            let mut projects = lock(&self.projects);
            let project = projects.entry(project_id.to_owned()).or_insert_with(|| ProjectFiles {
                folder: folder.to_owned(),
                docs: HashMap::new(),
                watches: HashMap::new(),
            });
            if project.folder != folder {
                project.folder = folder.to_owned();
                project.docs.clear();
                project.watches.clear();
            }
            let ids: HashSet<&str> = docs.iter().map(|d| d.id.as_str()).collect();
            project.docs.retain(|id, _| ids.contains(id.as_str()));
            let mut changes = Vec::new();
            for doc in docs {
                let abs = folder.join(&doc.path);
                match project.docs.get_mut(&doc.id) {
                    None => {
                        let (file, size) = read_file(&abs);
                        project.docs.insert(
                            doc.id.clone(),
                            Known {
                                path: doc.path.clone(),
                                file,
                                size,
                            },
                        );
                    }
                    Some(known) => {
                        if let Some(file) = reread(known, &abs) {
                            changes.push(Change {
                                project_id: project_id.to_owned(),
                                doc_id: doc.id.clone(),
                                abs,
                                file,
                                by: None,
                            });
                        }
                    }
                }
            }
            self.watch(project_id, project);
            changes
        };
        self.tell(changes);
    }

    /// Stops following a board's docs (the project removed, the app quitting).
    pub(crate) fn forget(&self, project_id: &str) {
        lock(&self.projects).remove(project_id);
    }

    pub(crate) fn forget_all(&self) {
        lock(&self.projects).clear();
    }

    /// DOC-003: a doc's file as last read, read now if it hasn't been.
    pub(crate) fn file(&self, project_id: &str, folder: &Path, doc: &BoardDoc) -> DocFile {
        if let Some(known) = lock(&self.projects)
            .get(project_id)
            .and_then(|p| p.docs.get(&doc.id))
            .filter(|k| k.path == doc.path)
        {
            return known.file.clone();
        }
        read_file(&folder.join(&doc.path)).0
    }

    /// DOC-050: every doc's file read again (the window gained focus), in
    /// case an event was missed.
    pub(crate) fn refresh(&self, project_id: &str) {
        self.check(project_id, None);
    }

    /// DOC-130, DOC-053: a doc's file that session `by` just wrote with its
    /// board tools, read at once and told of as that session's change, as
    /// its own edits would be. Read before the folder's events are gathered,
    /// it isn't told of again as the editor's.
    pub(crate) fn written_by(&self, project_id: &str, doc_id: &str, by: &str) {
        let change = {
            let mut projects = lock(&self.projects);
            let Some(project) = projects.get_mut(project_id) else {
                return;
            };
            let abs = match project.docs.get(doc_id) {
                Some(known) => project.folder.join(&known.path),
                None => return,
            };
            let file = project.docs.get_mut(doc_id).and_then(|known| take(known, &abs));
            // Its folder may be new.
            self.watch(project_id, project);
            file.map(|file| Change {
                project_id: project_id.to_owned(),
                doc_id: doc_id.to_owned(),
                abs,
                file,
                by: Some(by.to_owned()),
            })
        };
        self.tell(change.into_iter().collect());
    }

    /// DOC-052: the editor's text written into the file in place, keeping
    /// its permissions, line endings and final line break, unless the file
    /// isn't what the edit started from any more (`base`, as the editor
    /// holds it): changed on disk, gone, or no longer text. Then nothing is
    /// written and `ev:doc-file` brings what it is now, for the editor to
    /// merge and save again (DOC-054). What's written is the file as last
    /// read from now on, so the watcher's news of it is none (DOC-055); the
    /// card hears of it, `by: nodus`.
    pub(crate) fn save(
        &self,
        project_id: &str,
        folder: &Path,
        doc: &BoardDoc,
        text: &str,
        base: &str,
    ) -> Result<DocSave, String> {
        let abs = folder.join(&doc.path);
        let (saved, change) = {
            let mut projects = lock(&self.projects);
            let project = projects.entry(project_id.to_owned()).or_insert_with(|| ProjectFiles {
                folder: folder.to_owned(),
                docs: HashMap::new(),
                watches: HashMap::new(),
            });
            let (disk, size) = read_file(&abs);
            let known = |file: DocFile, size: u64| Known {
                path: doc.path.clone(),
                file,
                size,
            };
            if !disk.readable() || editor_text(&disk.text) != base {
                project.docs.insert(doc.id.clone(), known(disk.clone(), size));
                let change = Change {
                    project_id: project_id.to_owned(),
                    doc_id: doc.id.clone(),
                    abs,
                    file: disk,
                    by: None,
                };
                (DocSave::Changed, change)
            } else {
                let out = file_text(text, Some(&disk.text));
                std::fs::write(&abs, &out).map_err(|e| io_why(&e))?;
                let meta = std::fs::metadata(&abs).map_err(|e| io_why(&e))?;
                let file = DocFile {
                    text: out,
                    mtime: mtime(&meta),
                    exists: true,
                    ..DocFile::default()
                };
                project.docs.insert(doc.id.clone(), known(file.clone(), meta.len()));
                let change = Change {
                    project_id: project_id.to_owned(),
                    doc_id: doc.id.clone(),
                    abs,
                    file: file.clone(),
                    by: None,
                };
                (DocSave::Saved { mtime: file.mtime }, change)
            }
        };
        match saved {
            DocSave::Changed => self.tell(vec![change]),
            DocSave::Saved { .. } => self.events.emit(Event::DocFile {
                project_id: change.project_id,
                doc_id: change.doc_id,
                file: change.file,
                by: DOC_BY_NODUS.to_owned(),
            }),
        }
        Ok(saved)
    }

    /// Reads again a project's docs in `dir` (or all of them), and tells of
    /// those that changed.
    fn check(&self, project_id: &str, dir: Option<&Path>) {
        let changes = {
            let mut projects = lock(&self.projects);
            let Some(project) = projects.get_mut(project_id) else {
                return;
            };
            let folder = project.folder.clone();
            let mut changes = Vec::new();
            for (id, known) in &mut project.docs {
                let abs = folder.join(&known.path);
                if dir.is_some_and(|dir| abs.parent() != Some(dir)) {
                    continue;
                }
                if let Some(file) = reread(known, &abs) {
                    changes.push(Change {
                        project_id: project_id.to_owned(),
                        doc_id: id.clone(),
                        abs,
                        file,
                        by: None,
                    });
                }
            }
            // A folder made since is watched from now on.
            self.watch(project_id, project);
            changes
        };
        self.tell(changes);
    }

    /// Watches the folders a project's docs are in, and only those.
    fn watch(&self, project_id: &str, project: &mut ProjectFiles) {
        let dirs: HashSet<PathBuf> = project
            .docs
            .values()
            .filter_map(|k| project.folder.join(&k.path).parent().map(Path::to_path_buf))
            .collect();
        project.watches.retain(|dir, _| dirs.contains(dir));
        for dir in dirs {
            if project.watches.contains_key(&dir) || !dir.is_dir() {
                continue;
            }
            if let Some(attached) = (self.attach)(project_id, &dir, self.tx.clone()) {
                project.watches.insert(dir, attached);
            }
        }
    }

    /// DOC-053: `ev:doc-file` for each change, saying who made it.
    fn tell(&self, changes: Vec<Change>) {
        for change in changes {
            let by = change
                .by
                .or_else(|| (self.who)(&change.project_id, &change.abs))
                .unwrap_or_else(|| DOC_BY_EDITOR.to_owned());
            self.events.emit(Event::DocFile {
                project_id: change.project_id,
                doc_id: change.doc_id,
                file: change.file,
                by,
            });
        }
    }
}

/// Gathers folders' changes for [`GATHER`] after the first, then reads
/// their files.
async fn gather(files: std::sync::Weak<DocFiles>, mut rx: UnboundedReceiver<Signal>) {
    while let Some(first) = rx.recv().await {
        tokio::time::sleep(GATHER).await;
        let mut dirs: HashSet<Signal> = HashSet::from([first]);
        while let Ok(more) = rx.try_recv() {
            dirs.insert(more);
        }
        let Some(files) = files.upgrade() else {
            return;
        };
        for (project_id, dir) in dirs {
            files.check(&project_id, Some(&dir));
        }
    }
}

/// The file read again when it looks changed (it's there or not, its size
/// or its time), and given back when what it holds did change. The time is
/// kept either way.
fn reread(known: &mut Known, abs: &Path) -> Option<DocFile> {
    let meta = std::fs::metadata(abs).ok().filter(std::fs::Metadata::is_file);
    let looks_same = match &meta {
        Some(meta) => known.file.exists && meta.len() == known.size && mtime(meta) == known.file.mtime,
        None => !known.file.exists,
    };
    if looks_same {
        return None;
    }
    take(known, abs)
}

/// The file read again, and given back when what it holds changed.
fn take(known: &mut Known, abs: &Path) -> Option<DocFile> {
    let (file, size) = read_file(abs);
    let changed = file.text != known.file.text
        || file.exists != known.file.exists
        || file.too_large != known.file.too_large
        || file.not_text != known.file.not_text;
    known.file = file.clone();
    known.size = size;
    changed.then_some(file)
}

/// Why a write failed, in words: the system's, without its error number.
fn io_why(e: &std::io::Error) -> String {
    let text = e.to_string();
    match text.rfind(" (os error ") {
        Some(at) => text[..at].to_owned(),
        None => text,
    }
}

fn mtime(meta: &std::fs::Metadata) -> f64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_millis() as f64)
}

/// DOC-003, DOC-049: a file as a doc holds it, with its size.
pub(crate) fn read_file(abs: &Path) -> (DocFile, u64) {
    let Some(meta) = std::fs::metadata(abs).ok().filter(std::fs::Metadata::is_file) else {
        return (DocFile::missing(), 0);
    };
    let (size, mtime) = (meta.len(), mtime(&meta));
    if size > DocFile::MAX_BYTES {
        let file = DocFile {
            mtime,
            exists: true,
            too_large: true,
            ..DocFile::default()
        };
        return (file, size);
    }
    let Ok(bytes) = std::fs::read(abs) else {
        return (DocFile::missing(), 0);
    };
    let size = bytes.len() as u64;
    let file = match String::from_utf8(bytes) {
        Ok(text) => DocFile {
            text,
            mtime,
            exists: true,
            ..DocFile::default()
        },
        Err(_) => DocFile {
            mtime,
            exists: true,
            not_text: true,
            ..DocFile::default()
        },
    };
    (file, size)
}

/// Watches one folder with notify, not recursively. Reads aren't changes.
fn attach_notify(project_id: &str, dir: &Path, tx: UnboundedSender<Signal>) -> Option<Attached> {
    let signal: Signal = (project_id.to_owned(), dir.to_owned());
    let handler = move |event: notify::Result<notify::Event>| {
        if matches!(&event, Ok(e) if matches!(e.kind, EventKind::Access(_))) {
            return;
        }
        let _ = tx.send(signal.clone());
    };
    let mut watcher = notify::recommended_watcher(handler).ok()?;
    watcher.watch(dir, RecursiveMode::NonRecursive).ok()?;
    Some(Box::new(watcher))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;
    use std::fs;

    fn doc(id: &str, path: &str) -> BoardDoc {
        BoardDoc {
            id: id.into(),
            path: path.into(),
            x: 0.0,
            y: 0.0,
            expanded: None,
            w: None,
            h: None,
            session_id: None,
            from: None,
            comments: Vec::new(),
            created_at: 1.0,
            extra: Map::new(),
        }
    }

    type Told = Arc<Mutex<Vec<Event>>>;

    fn files(who: Who) -> (Arc<DocFiles>, Told) {
        let told: Told = Arc::default();
        let sink = {
            let told = Arc::clone(&told);
            Arc::new(move |e: Event| told.lock().unwrap().push(e)) as Arc<dyn EventSink>
        };
        (DocFiles::new(&tokio::runtime::Handle::current(), sink, who), told)
    }

    fn nobody() -> Who {
        Arc::new(|_, _| None)
    }

    #[test]
    fn doc_003_doc_049_reads_a_file_as_a_doc_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.md");
        assert_eq!(read_file(&path).0, DocFile::missing());
        fs::write(&path, "# Hi\n").unwrap();
        let (file, size) = read_file(&path);
        assert!(file.exists && file.mtime > 0.0 && !file.too_large && !file.not_text);
        assert_eq!((file.text.as_str(), size), ("# Hi\n", 5));
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let (file, _) = read_file(&path);
        assert!(file.exists && file.not_text && file.text.is_empty());
        fs::write(&path, vec![b'a'; (DocFile::MAX_BYTES + 1) as usize]).unwrap();
        let (file, _) = read_file(&path);
        assert!(file.exists && file.too_large && file.text.is_empty());
        // A folder of that name isn't the file.
        assert!(!read_file(dir.path()).0.exists);
    }

    async fn told_within(told: &Told, n: usize) -> Vec<Event> {
        for _ in 0..200 {
            if told.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        told.lock().unwrap().clone()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn doc_050_doc_053_follows_a_file_changed_in_an_editor() {
        let dir = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir(folder.join("docs")).unwrap();
        fs::write(folder.join("docs/a.md"), "# One\n").unwrap();
        let (files, told) = files(nobody());
        let docs = [doc("d1", "docs/a.md")];
        files.follow("p1", &folder, &docs);
        assert_eq!(files.file("p1", &folder, &docs[0]).text, "# One\n");
        // An editor's atomic save: a new file moved over the old one.
        fs::write(folder.join("docs/.a.md.tmp"), "# Two, longer\n").unwrap();
        fs::rename(folder.join("docs/.a.md.tmp"), folder.join("docs/a.md")).unwrap();
        let events = told_within(&told, 1).await;
        let Some(Event::DocFile {
            project_id,
            doc_id,
            file,
            by,
        }) = events.first()
        else {
            panic!("told {events:?}");
        };
        assert_eq!(
            (project_id.as_str(), doc_id.as_str(), by.as_str()),
            ("p1", "d1", "editor")
        );
        assert_eq!((file.text.as_str(), file.exists), ("# Two, longer\n", true));
        assert_eq!(files.file("p1", &folder, &docs[0]).text, "# Two, longer\n");
        // DOC-056: gone, then back.
        fs::remove_file(folder.join("docs/a.md")).unwrap();
        let events = told_within(&told, 2).await;
        assert!(matches!(&events[1], Event::DocFile { file, .. } if !file.exists && file.text.is_empty()));
        fs::write(folder.join("docs/a.md"), "# Back\n").unwrap();
        let events = told_within(&told, 3).await;
        assert!(matches!(&events[2], Event::DocFile { file, .. } if file.exists && file.text == "# Back\n"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn doc_052_doc_055_saves_in_place_and_its_own_save_is_no_news() {
        let dir = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(dir.path()).unwrap();
        fs::write(folder.join("a.md"), "# One\r\nold\r\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(folder.join("a.md"), fs::Permissions::from_mode(0o640)).unwrap();
        }
        let (files, told) = files(nobody());
        let docs = [doc("d1", "a.md")];
        files.follow("p1", &folder, &docs);
        let saved = files.save("p1", &folder, &docs[0], "# One\nnew", "# One\nold").unwrap();
        assert!(matches!(saved, DocSave::Saved { mtime } if mtime > 0.0));
        // Its line endings and final break, in place.
        assert_eq!(fs::read_to_string(folder.join("a.md")).unwrap(), "# One\r\nnew\r\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(folder.join("a.md")).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o640, "its permissions stay");
        }
        // The card hears of it as Nodus's, and the watcher says nothing more.
        let events = told_within(&told, 1).await;
        assert!(
            matches!(&events[..], [Event::DocFile { by, file, .. }] if by == "nodus" && file.text == "# One\r\nnew\r\n")
        );
        tokio::time::sleep(GATHER * 4).await;
        assert_eq!(told.lock().unwrap().len(), 1, "its own save is no news (DOC-055)");
        assert_eq!(files.file("p1", &folder, &docs[0]).text, "# One\r\nnew\r\n");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn doc_054_a_save_over_a_change_on_disk_writes_nothing_and_brings_the_change() {
        let dir = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(dir.path()).unwrap();
        fs::write(folder.join("a.md"), "a\nb\n").unwrap();
        let told: Told = Arc::default();
        let sink = {
            let told = Arc::clone(&told);
            Arc::new(move |e: Event| told.lock().unwrap().push(e)) as Arc<dyn EventSink>
        };
        let files = DocFiles::with_attach(
            &tokio::runtime::Handle::current(),
            sink,
            nobody(),
            Arc::new(|_, _, _| None),
        );
        let docs = [doc("d1", "a.md")];
        files.follow("p1", &folder, &docs);
        // Changed in an editor before the watcher said so.
        fs::write(folder.join("a.md"), "a\nB\n").unwrap();
        let saved = files.save("p1", &folder, &docs[0], "A\nb", "a\nb").unwrap();
        assert_eq!(saved, DocSave::Changed);
        assert_eq!(
            fs::read_to_string(folder.join("a.md")).unwrap(),
            "a\nB\n",
            "nothing written"
        );
        let events = told.lock().unwrap().clone();
        assert!(matches!(&events[..], [Event::DocFile { by, file, .. }] if by == "editor" && file.text == "a\nB\n"));
        // Gone: nothing comes back to life.
        fs::remove_file(folder.join("a.md")).unwrap();
        assert_eq!(
            files.save("p1", &folder, &docs[0], "x", "a\nB").unwrap(),
            DocSave::Changed
        );
        assert!(!folder.join("a.md").exists());
        // A write that fails says why, without the error's number.
        #[cfg(unix)]
        assert_eq!(io_why(&std::io::Error::from_raw_os_error(13)), "Permission denied");
        assert_eq!(io_why(&std::io::Error::other("disk full")), "disk full");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn doc_053_says_which_session_changed_it_and_a_reload_catches_what_was_missed() {
        let dir = tempfile::tempdir().unwrap();
        let folder = fs::canonicalize(dir.path()).unwrap();
        fs::write(folder.join("plan.md"), "1. a\n").unwrap();
        let who: Who =
            Arc::new(|project, abs: &Path| (project == "p1" && abs.ends_with("plan.md")).then(|| "s1".to_owned()));
        // Nothing watches here: only reloads and refreshes read it again.
        let told: Told = Arc::default();
        let sink = {
            let told = Arc::clone(&told);
            Arc::new(move |e: Event| told.lock().unwrap().push(e)) as Arc<dyn EventSink>
        };
        let files = DocFiles::with_attach(&tokio::runtime::Handle::current(), sink, who, Arc::new(|_, _, _| None));
        let docs = [doc("d1", "plan.md")];
        files.follow("p1", &folder, &docs);
        files.follow("p1", &folder, &docs);
        assert!(told.lock().unwrap().is_empty(), "an unchanged file isn't news");
        fs::write(folder.join("plan.md"), "1. a\n2. b\n").unwrap();
        files.follow("p1", &folder, &docs);
        let events = told.lock().unwrap().clone();
        assert!(matches!(&events[..], [Event::DocFile { by, .. }] if by == "s1"));
        fs::write(folder.join("plan.md"), "1. a\n2. b\n3. c\n").unwrap();
        files.refresh("p1");
        assert_eq!(told.lock().unwrap().len(), 2);
        // DOC-130: a file a session wrote with create_doc is theirs, told
        // once, and a reload after that finds nothing new.
        fs::write(folder.join("plan.md"), "# Plan\n").unwrap();
        files.written_by("p1", "d1", "s2");
        files.written_by("p1", "d1", "s2");
        files.refresh("p1");
        let events = told.lock().unwrap().clone();
        assert!(
            matches!(&events[2..], [Event::DocFile { by, file, .. }] if by == "s2" && file.text == "# Plan\n"),
            "{events:?}"
        );
        files.written_by("p1", "nope", "s2");
        files.written_by("p9", "d1", "s2");
        assert_eq!(told.lock().unwrap().len(), 3);
        // A doc taken off the board is let go.
        files.follow("p1", &folder, &[]);
        fs::write(folder.join("plan.md"), "changed").unwrap();
        files.refresh("p1");
        files.written_by("p1", "d1", "s2");
        assert_eq!(told.lock().unwrap().len(), 3);
    }
}
