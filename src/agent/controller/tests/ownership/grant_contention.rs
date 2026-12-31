//! A hook can hold a grant's lock at either revocation of an interactive stop.

use std::any::Any;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::*;

/// The lock that hooks of a launch share with its revocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GrantLock {
    /// Tracked launches: the workspace's `state.db` writer.
    StateDb,
    /// Untracked skills: `lifecycle/grant.lock`.
    File,
}

impl GrantLock {
    const ALL: [Self; 2] = [Self::StateDb, Self::File];
}

/// A lock some hook holds until this is emptied.
type Held = Arc<Mutex<Option<Box<dyn Any + Send>>>>;

/// Take the lock at `path` the way a hook does.
fn hold(lock: GrantLock, path: &Path) -> Box<dyn Any + Send> {
    if lock == GrantLock::StateDb {
        let writer = rusqlite::Connection::open(path).unwrap();
        writer.execute_batch("BEGIN IMMEDIATE").unwrap();
        return Box::new(writer);
    }
    let file = std::fs::File::open(path).unwrap();
    fs2::FileExt::lock_exclusive(&file).unwrap();
    Box::new(file)
}

/// What another process does while the agent stops.
type StopAction = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// Counts stops, and can take a lock during the first one.
#[derive(Default)]
struct StopTransport {
    stops: Arc<Mutex<usize>>,
    during_first_stop: StopAction,
}

impl AgentTransport for StopTransport {
    fn spawn(&mut self, _: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }
    fn send(&mut self, _: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }
    fn snapshot(&self) -> String {
        String::new()
    }
    fn is_alive(&self) -> bool {
        *self.stops.lock().unwrap() == 0
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        *self.stops.lock().unwrap() += 1;
        let action = self.during_first_stop.lock().unwrap().take();
        if let Some(action) = action {
            action();
        }
        Ok(())
    }
}

struct Fixture {
    home: tempfile::TempDir,
    mine: Ownership,
    controller: Option<AgentController>,
    stops: Arc<Mutex<usize>>,
    held: Held,
    lock: GrantLock,
    lock_path: PathBuf,
    bundle: PathBuf,
    nonce: String,
}

impl Fixture {
    fn new(lock: GrantLock, held_at_second_revocation: bool) -> Self {
        let home = tempfile::tempdir().unwrap();
        let mine = owner(&home, "brain");
        let transport = StopTransport::default();
        let stops = Arc::clone(&transport.stops);
        let during_first_stop = Arc::clone(&transport.during_first_stop);
        let (mut controller, _, workspace, actor) = controller();
        controller.transport = Box::new(transport);
        let mut controller = controller.with_ownership(Some(mine.clone()));
        let mut launch = request(workspace, actor, resume("conversation"))
            .with_session_role(SessionRole::Additional, "Taxes");
        let state_db = home.path().join("state.db");
        if lock == GrantLock::StateDb {
            rusqlite::Connection::open(&state_db)
                .unwrap()
                .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE work (id INTEGER)")
                .unwrap();
            launch = launch.with_hook_metadata(HookMetadata::new(vec![(
                "BRAIN_STATE_DB".to_owned(),
                state_db.display().to_string(),
            )]));
        }
        controller.launch(&launch).unwrap();
        let watched = controller.watched_launch().unwrap();
        let lock_path = match lock {
            GrantLock::StateDb => state_db,
            GrantLock::File => watched.lifecycle_dir.join("grant.lock"),
        };
        let held = Held::default();
        if held_at_second_revocation {
            let (held, path) = (Arc::clone(&held), lock_path.clone());
            *during_first_stop.lock().unwrap() = Some(Box::new(move || {
                *held.lock().unwrap() = Some(hold(lock, &path));
            }));
        }
        Self {
            home,
            mine,
            controller: Some(controller),
            stops,
            held,
            lock,
            lock_path,
            bundle: watched.lifecycle_dir.parent().unwrap().to_path_buf(),
            nonce: watched.nonce,
        }
    }

    fn hold(&self) {
        *self.held.lock().unwrap() = Some(hold(self.lock, &self.lock_path));
    }

    fn release(&self) {
        assert!(self.held.lock().unwrap().take().is_some());
    }

    fn controller(&self) -> &AgentController {
        self.controller.as_ref().unwrap()
    }

    fn stops(&self) -> usize {
        *self.stops.lock().unwrap()
    }

    fn grant_exists(&self) -> bool {
        self.bundle.join("lifecycle/grant.json").exists()
    }

    fn state(&self) -> LaunchState {
        states(&self.home)[0].1
    }

    /// Stop on another thread, so a stop that waits fails its test without hanging it.
    fn stop(&mut self) -> Result<bool, AgentError> {
        let mut controller = self.controller.take().unwrap();
        let worker = std::thread::spawn(move || {
            let stopped = controller.shutdown_interactive();
            (controller, stopped)
        });
        let end = Instant::now() + Duration::from_secs(1);
        while !worker.is_finished() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
        let waited = !worker.is_finished();
        if waited {
            drop(self.held.lock().unwrap().take());
        }
        let (controller, stopped) = worker.join().unwrap();
        self.controller = Some(controller);
        assert!(!waited, "{:?}: an interactive stop waited", self.lock);
        stopped
    }

    fn assert_custody(&self) {
        assert_eq!(self.controller().lease_nonce(), Some(self.nonce.as_str()));
        assert!(self.controller().has_pending_cleanup());
        assert!(self.controller().active_bundle.is_some());
        assert!(self.bundle.exists());
        assert_eq!(states(&self.home).len(), 1);
    }

    fn assert_stopped_once(self) {
        assert_eq!(self.stops(), 1, "{:?}", self.lock);
        assert!(!self.controller().has_pending_cleanup());
        assert!(!self.bundle.exists());
        assert!(states(&self.home).is_empty());
        assert!(self.mine.leave().unwrap().is_empty());
    }
}

#[test]
fn a_lock_held_at_the_first_revocation_stops_nothing_and_keeps_custody() {
    for lock in GrantLock::ALL {
        let mut fixture = Fixture::new(lock, false);
        let before = fixture.state();
        fixture.hold();

        for _ in 0..2 {
            assert_eq!(fixture.stop(), Ok(false), "{lock:?}");

            assert_eq!(fixture.stops(), 0, "{lock:?}: stopped before revocation");
            assert!(fixture.grant_exists());
            assert_eq!(fixture.state(), before);
            fixture.assert_custody();
        }

        fixture.release();
        assert_eq!(fixture.stop(), Ok(true), "{lock:?}");
        fixture.assert_stopped_once();
    }
}

#[test]
fn a_lock_held_at_the_second_revocation_keeps_custody_without_stopping_again() {
    for lock in GrantLock::ALL {
        let mut fixture = Fixture::new(lock, true);

        for _ in 0..2 {
            assert_eq!(fixture.stop(), Ok(false), "{lock:?}");

            assert_eq!(fixture.stops(), 1, "{lock:?}");
            assert!(!fixture.grant_exists());
            assert_eq!(fixture.state(), LaunchState::Stopping);
            fixture.assert_custody();
        }

        fixture.release();
        assert_eq!(fixture.stop(), Ok(true), "{lock:?}");
        fixture.assert_stopped_once();
    }
}

#[test]
fn a_launch_refused_during_cleanup_does_not_repeat_the_stop() {
    let mut fixture = Fixture::new(GrantLock::StateDb, true);
    assert_eq!(fixture.stop(), Ok(false));
    let (_, _, workspace, actor) = controller();
    let next = request(workspace, actor, resume("next"))
        .with_session_role(SessionRole::Additional, "Next");

    fixture
        .controller
        .as_mut()
        .unwrap()
        .launch(&next)
        .unwrap_err();

    fixture.release();
    assert_eq!(fixture.stop(), Ok(true));
    assert_eq!(fixture.stops(), 1);
}

#[test]
fn a_broken_state_db_is_reported_and_never_called_contention() {
    for corrupt in [false, true] {
        let mut fixture = Fixture::new(GrantLock::StateDb, false);
        let saved = fixture.home.path().join("saved.db");
        std::fs::rename(&fixture.lock_path, &saved).unwrap();
        if corrupt {
            std::fs::write(&fixture.lock_path, [b'x'; 8192]).unwrap();
        } else {
            std::fs::create_dir(&fixture.lock_path).unwrap();
        }

        for _ in 0..2 {
            let error = fixture.stop().unwrap_err().to_string();
            assert!(
                error.contains("grant"),
                "corrupt={corrupt}: the workspace error was hidden: {error}"
            );
            assert_eq!(fixture.stops(), 1, "corrupt={corrupt}");
            fixture.assert_custody();
        }

        if corrupt {
            std::fs::remove_file(&fixture.lock_path).unwrap();
        } else {
            std::fs::remove_dir(&fixture.lock_path).unwrap();
        }
        std::fs::rename(&saved, &fixture.lock_path).unwrap();
        assert_eq!(fixture.stop(), Ok(true));
        fixture.assert_stopped_once();
    }
}

#[test]
fn an_ordered_quit_still_waits_for_a_held_lock() {
    for lock in GrantLock::ALL {
        let mut fixture = Fixture::new(lock, false);
        fixture.hold();
        let mut controller = fixture.controller.take().unwrap();
        let quit = std::thread::spawn(move || {
            let stopped = controller.shutdown();
            (controller, stopped)
        });
        std::thread::sleep(Duration::from_millis(150));
        assert!(!quit.is_finished(), "{lock:?}");
        assert_eq!(fixture.stops(), 0);

        fixture.release();
        let (controller, stopped) = quit.join().unwrap();
        stopped.unwrap();
        fixture.controller = Some(controller);
        fixture.assert_stopped_once();
    }
}
