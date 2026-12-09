//! The legacy services never build their watcher on the calling thread
//! (M7.6 review I1): on macOS that build scans the whole root, and the
//! caller is the TUI's tick.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use super::{LegacyServices, LegacyStarts};
use crate::sync::config::SyncConfig;
use crate::sync::periodic::{PeriodicPullHandle, spawn_periodic_puller_with};
use crate::sync::watch::{WatcherHandle, spawn_watcher_with};
use crate::workspace::{WorkspaceContext, WorkspaceId, WorkspaceName};

const LIVENESS: Duration = Duration::from_secs(30);
const NEVER: Duration = Duration::from_secs(3600);

/// Starts whose watcher build waits until the test releases it, as a
/// `PollWatcher`'s first scan of a large root does.
struct HeldStarts {
    root: PathBuf,
    release: Mutex<Receiver<()>>,
    /// Moved into the built watcher's callback, so it disconnects once that
    /// watcher is dropped.
    alive: Mutex<Option<Sender<()>>>,
    built_on: Mutex<Option<ThreadId>>,
    pulls: AtomicUsize,
}

impl HeldStarts {
    fn built_on(&self) -> Option<ThreadId> {
        *self.built_on.lock().unwrap()
    }
}

impl LegacyStarts for HeldStarts {
    fn pull(&self, _workspace: &WorkspaceContext) {
        self.pulls.fetch_add(1, Ordering::SeqCst);
    }

    fn watcher(
        &self,
        _workspace: Arc<WorkspaceContext>,
        _config: &SyncConfig,
    ) -> anyhow::Result<WatcherHandle> {
        *self.built_on.lock().unwrap() = Some(thread::current().id());
        self.release.lock().unwrap().recv_timeout(LIVENESS)?;
        let alive = self.alive.lock().unwrap().take();
        spawn_watcher_with(&self.root, NEVER, move || {
            if let Some(alive) = &alive {
                let _ = alive.send(());
            }
        })
    }

    fn puller(&self, _workspace: Arc<WorkspaceContext>) -> PeriodicPullHandle {
        spawn_periodic_puller_with(NEVER, || {})
    }
}

/// Held starts over `root`, the sender that releases the build, and the
/// receiver that disconnects once the built watcher is dropped.
fn held(root: &Path) -> (Arc<HeldStarts>, Sender<()>, Receiver<()>) {
    let (release, released) = mpsc::channel();
    let (alive, watched) = mpsc::channel();
    let starts = Arc::new(HeldStarts {
        root: root.to_path_buf(),
        release: Mutex::new(released),
        alive: Mutex::new(Some(alive)),
        built_on: Mutex::new(None),
        pulls: AtomicUsize::new(0),
    });
    (starts, release, watched)
}

fn workspace(home: &Path) -> Arc<WorkspaceContext> {
    let root = home.join("family");
    std::fs::create_dir_all(&root).unwrap();
    Arc::new(
        WorkspaceContext::new(
            home,
            WorkspaceId::new(),
            WorkspaceName::parse("family").unwrap(),
            &root,
            "pablo",
            home,
        )
        .unwrap(),
    )
}

fn configured() -> SyncConfig {
    SyncConfig {
        enabled: true,
        b2_bucket: "test-bucket".to_owned(),
        watch: true,
        ..SyncConfig::default()
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + LIVENESS;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting until {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_start_returns_while_its_watcher_builds() {
    let home = tempfile::tempdir().unwrap();
    let (starts, release, watched) = held(home.path());
    let mut legacy = LegacyServices::with_starts(Arc::clone(&starts) as Arc<dyn LegacyStarts>);

    legacy.start(workspace(home.path()), &configured());

    assert_ne!(
        starts.built_on(),
        Some(thread::current().id()),
        "the watcher was built on the calling thread"
    );
    assert!(!legacy.watching(), "the watcher is still building");
    assert_eq!(
        starts.pulls.load(Ordering::SeqCst),
        1,
        "the pull starts at once"
    );

    release.send(()).unwrap();
    wait_until("the built watcher is installed", || {
        legacy.settle();
        legacy.watching()
    });
    assert_ne!(starts.built_on(), Some(thread::current().id()));

    drop(legacy);
    assert_eq!(
        watched.recv_timeout(LIVENESS),
        Err(RecvTimeoutError::Disconnected),
        "dropping the services stops the watcher"
    );
}

#[test]
fn a_stop_while_the_watcher_builds_stops_it_once_built() {
    let home = tempfile::tempdir().unwrap();
    let (starts, release, watched) = held(home.path());
    let mut legacy = LegacyServices::with_starts(Arc::clone(&starts) as Arc<dyn LegacyStarts>);
    legacy.start(workspace(home.path()), &configured());

    legacy.stop();
    release.send(()).unwrap();

    assert_eq!(
        watched.recv_timeout(LIVENESS),
        Err(RecvTimeoutError::Disconnected),
        "a watcher built after the stop is stopped"
    );
    legacy.settle();
    assert!(!legacy.watching());
}
