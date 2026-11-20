//! Tests of the v2 watcher (plan unit M4.4). Every test makes real file
//! events and waits for a condition, never for a fixed time. The workspace
//! root is reached through a symlink, so the path handed to `spawn` is never
//! canonical (as `/var` versus `/private/var` on macOS).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use brain_sync::RelPath;
use tempfile::TempDir;

use super::{WatchHandle, spawn};

const LIMIT: Duration = Duration::from_secs(30);
const PROBE: &str = "probe.txt";

struct Harness {
    _dir: TempDir,
    root: PathBuf,
    outside: PathBuf,
    handle: Option<WatchHandle>,
    hints: Receiver<Vec<RelPath>>,
    overflowed: Arc<AtomicBool>,
    seen: BTreeSet<String>,
}

impl Harness {
    /// A watcher on a fresh workspace, live once its probe file is hinted.
    fn start(skipped: impl Fn(&RelPath) -> bool + Send + 'static) -> Self {
        let dir = tempfile::tempdir().expect("a temp dir");
        let real = dir.path().join("real");
        fs::create_dir(&real).expect("the workspace");
        let root = dir.path().join("root");
        std::os::unix::fs::symlink(&real, &root).expect("a symlinked root");
        let outside = dir.path().join("outside");
        fs::create_dir(&outside).expect("a sibling outside the root");
        assert_ne!(root, root.canonicalize().expect("canonical root"));

        let (tx, hints) = mpsc::channel();
        let overflowed = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&overflowed);
        let handle = spawn(&root, skipped, tx, move || {
            flag.store(true, Ordering::SeqCst);
        })
        .expect("the watcher starts");
        let mut harness = Self {
            _dir: dir,
            root,
            outside,
            handle: Some(handle),
            hints,
            overflowed,
            seen: BTreeSet::new(),
        };
        harness.wait_until_live();
        harness
    }

    /// FSEvents starts its stream asynchronously: touch a probe file until
    /// its hint arrives, then forget what was seen.
    fn wait_until_live(&mut self) {
        let deadline = Instant::now() + LIMIT;
        let mut round = 0_u32;
        while !self.seen.contains(PROBE) {
            assert!(Instant::now() < deadline, "the watcher never went live");
            round += 1;
            fs::write(self.root.join(PROBE), round.to_string()).expect("the probe");
            self.collect_for(Duration::from_millis(200));
        }
        self.seen.clear();
    }

    fn collect_for(&mut self, wait: Duration) {
        match self.hints.recv_timeout(wait) {
            Ok(batch) => self.seen.extend(batch.iter().map(ToString::to_string)),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("the watcher thread ended"),
        }
    }

    /// Collect hints until `done` holds, failing after the liveness limit.
    fn wait_for(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let deadline = Instant::now() + LIMIT;
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {what}; seen {:?}",
                self.seen
            );
            self.collect_for(Duration::from_millis(100));
        }
    }

    fn wait_for_path(&mut self, path: &str) {
        self.seen.clear();
        self.wait_for(path, |h| h.seen.contains(path));
    }

    /// Whether `path` or one of its ancestors was hinted: the engine walks a
    /// hinted directory, so either covers the path.
    fn covered(&self, path: &str) -> bool {
        let mut current = Some(Path::new(path));
        while let Some(candidate) = current.filter(|p| !p.as_os_str().is_empty()) {
            if self.seen.contains(candidate.to_str().expect("UTF-8")) {
                return true;
            }
            current = candidate.parent();
        }
        false
    }

    fn overflowed(&self) -> bool {
        self.overflowed.load(Ordering::SeqCst)
    }
}

#[test]
fn creating_modifying_and_deleting_a_file_each_send_its_path() {
    let mut h = Harness::start(|_| false);
    let file = h.root.join("note.md");

    fs::write(&file, "one").expect("create");
    h.wait_for_path("note.md");

    fs::write(&file, "two, longer").expect("modify");
    h.wait_for_path("note.md");

    fs::remove_file(&file).expect("delete");
    h.wait_for_path("note.md");
}

#[test]
fn a_rename_sends_both_paths() {
    let mut h = Harness::start(|_| false);
    fs::write(h.root.join("old.md"), "body").expect("create");
    h.wait_for_path("old.md");

    h.seen.clear();
    fs::rename(h.root.join("old.md"), h.root.join("new.md")).expect("rename");
    h.wait_for("both rename paths", |h| {
        h.seen.contains("old.md") && h.seen.contains("new.md")
    });
}

#[test]
fn a_new_directory_with_files_is_hinted() {
    let mut h = Harness::start(|_| false);
    let files = ["a.md", "b.md", "deep/c.md"];

    let made = h.root.join("made");
    fs::create_dir_all(made.join("deep")).expect("a directory made in place");
    for file in files {
        fs::write(made.join(file), file).expect("a file in it");
    }
    h.wait_for("the directory made in place", |h| {
        files.iter().all(|f| h.covered(&format!("made/{f}")))
    });

    h.seen.clear();
    let prepared = h.outside.join("moved");
    fs::create_dir_all(prepared.join("deep")).expect("a directory outside");
    for file in files {
        fs::write(prepared.join(file), file).expect("a file in it");
    }
    fs::rename(&prepared, h.root.join("moved")).expect("moved into the root");
    h.wait_for("the directory moved in", |h| {
        files.iter().all(|f| h.covered(&format!("moved/{f}")))
    });
}

#[test]
fn skipped_paths_send_nothing() {
    let mut h = Harness::start(|path| path.as_str().starts_with(".git"));

    fs::create_dir(h.root.join(".git")).expect("a skipped directory");
    fs::write(h.root.join(".git/HEAD"), "ref").expect("a skipped file");
    fs::write(h.root.join(".gitignore"), "x").expect("another skipped file");
    // Events arrive in order, so once the sentinel is hinted every skipped
    // event before it has been through the filter.
    fs::write(h.root.join("sentinel.md"), "after").expect("the sentinel");
    h.wait_for("the sentinel", |h| h.seen.contains("sentinel.md"));

    let leaked: Vec<_> = h.seen.iter().filter(|p| p.starts_with(".git")).collect();
    assert!(leaked.is_empty(), "skipped paths were hinted: {leaked:?}");
}

#[test]
fn a_burst_of_2000_files_is_hinted_or_reports_overflow() {
    let mut h = Harness::start(|_| false);
    fs::create_dir(h.root.join("burst")).expect("the burst directory");
    h.wait_for_path("burst");

    h.seen.clear();
    let paths: Vec<String> = (0..2000).map(|n| format!("burst/f{n:04}.md")).collect();
    for path in &paths {
        fs::write(h.root.join(path), path).expect("a burst file");
    }
    h.wait_for("every burst path or an overflow", |h| {
        h.overflowed() || paths.iter().all(|p| h.seen.contains(p))
    });
}

#[test]
fn dropping_the_handle_stops_the_thread() {
    let mut h = Harness::start(|_| false);
    let handle = h.handle.take().expect("the handle");

    let (dropped_tx, dropped) = mpsc::channel();
    std::thread::spawn(move || {
        drop(handle);
        let _ = dropped_tx.send(());
    });
    dropped
        .recv_timeout(LIMIT)
        .expect("dropping the handle returns");

    // The thread owned the hints sender, so once it has ended the channel
    // is closed. Batches still queued are drained first.
    let deadline = Instant::now() + LIMIT;
    loop {
        match h.hints.recv_timeout(Duration::from_millis(100)) {
            Ok(_) => {}
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                assert!(Instant::now() < deadline, "the hints channel stayed open");
            }
        }
    }
}

#[test]
fn only_events_that_can_change_a_file_are_hinted() {
    use notify::EventKind;
    use notify::event::{AccessKind, AccessMode, CreateKind, ModifyKind, RemoveKind};

    use super::changes_content;

    for kind in [
        EventKind::Create(CreateKind::File),
        EventKind::Modify(ModifyKind::Any),
        EventKind::Remove(RemoveKind::Any),
        EventKind::Access(AccessKind::Close(AccessMode::Write)),
        EventKind::Any,
        EventKind::Other,
    ] {
        assert!(changes_content(kind), "{kind:?} is hinted");
    }
    for kind in [
        EventKind::Access(AccessKind::Open(AccessMode::Any)),
        EventKind::Access(AccessKind::Read),
        EventKind::Access(AccessKind::Close(AccessMode::Read)),
        EventKind::Access(AccessKind::Any),
    ] {
        assert!(!changes_content(kind), "{kind:?} is a read");
    }
}
