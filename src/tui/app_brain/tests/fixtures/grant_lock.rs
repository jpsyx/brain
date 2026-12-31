//! Locks that a launch's hooks share with the revocation of its grant.

use std::any::Any;
use std::sync::mpsc;
use std::time::Duration;

use crossterm::event::{Event, KeyEvent, KeyModifiers};

use super::*;

/// One lock that stays taken until this is emptied.
#[derive(Clone, Default)]
pub(in crate::tui::app_brain::tests) struct HeldLock(Arc<Mutex<Option<Box<dyn Any + Send>>>>);

impl HeldLock {
    pub(in crate::tui::app_brain::tests) fn hold(&self, lock: impl Any + Send) {
        *self.0.lock().unwrap() = Some(Box::new(lock));
    }

    pub(in crate::tui::app_brain::tests) fn release(&self) {
        assert!(
            self.0.lock().unwrap().take().is_some(),
            "the lock was never taken"
        );
    }

    /// Run `action` and the next key with the lock taken, for a second at most.
    pub(in crate::tui::app_brain::tests) fn while_held<T>(
        &self,
        app: &mut App,
        action: impl FnOnce(&mut App) -> T,
    ) -> T {
        let (input, handled) = mpsc::channel();
        let held = self.clone();
        let release = std::thread::spawn(move || {
            let responsive = handled.recv_timeout(Duration::from_secs(1)).is_ok();
            held.release();
            responsive
        });
        let result = action(app);
        next_search_key(app);
        let _ = input.send(());
        assert!(
            release.join().unwrap(),
            "a held grant lock blocked the next key"
        );
        result
    }
}

/// Become the workspace writer, as a tracked launch's hook does.
pub(in crate::tui::app_brain::tests) fn workspace_writer(path: &Path) -> rusqlite::Connection {
    let writer = rusqlite::Connection::open(path).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    writer
}

/// Lock the machine record against readers too, so maintenance also waits.
pub(in crate::tui::app_brain::tests) fn record_writer(
    mine: &crate::ownership::handle::Ownership,
) -> rusqlite::Connection {
    let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    writer
}

/// Take the lock that revoking the grant of `spec` needs, as its hook does.
pub(in crate::tui::app_brain::tests) fn grant_lock(
    app: &App,
    spec: &LaunchSpec,
    role: crate::ownership::model::SessionRole,
) -> Box<dyn FnOnce() -> Box<dyn Any + Send> + Send> {
    if role != crate::ownership::model::SessionRole::Skill {
        let path = app.context.state_db_path().to_path_buf();
        return Box::new(move || Box::new(workspace_writer(&path)));
    }
    let path = Path::new(environment_value(spec, "BRAIN_LIFECYCLE_DIR")).join("grant.lock");
    Box::new(move || {
        let file = std::fs::File::open(path).unwrap();
        fs2::FileExt::lock_exclusive(&file).unwrap();
        Box::new(file)
    })
}

type StopAction = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

/// Runs one action while the wrapped transport stops for the first time.
#[derive(Clone, Default)]
pub(in crate::tui::app_brain::tests) struct FirstStop(StopAction);

impl FirstStop {
    pub(in crate::tui::app_brain::tests) fn run(&self, action: impl FnOnce() + Send + 'static) {
        *self.0.lock().unwrap() = Some(Box::new(action));
    }

    pub(in crate::tui::app_brain::tests) fn transport(
        &self,
        inner: Box<dyn AgentTransport>,
    ) -> Box<dyn AgentTransport> {
        Box::new(FirstStopTransport {
            inner,
            action: self.clone(),
        })
    }
}

struct FirstStopTransport {
    inner: Box<dyn AgentTransport>,
    action: FirstStop,
}

impl AgentTransport for FirstStopTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.inner.spawn(spec)
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.inner.send(input)
    }
    fn snapshot(&self) -> String {
        self.inner.snapshot()
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn exit_observation(&self) -> crate::agent::ChildExitObservation {
        self.inner.exit_observation()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        let stopped = self.inner.shutdown();
        let action = self.action.0.lock().unwrap().take();
        if let Some(action) = action {
            action();
        }
        stopped
    }
}

pub(in crate::tui::app_brain::tests) fn next_search_key(app: &mut App) {
    app.focus_tasks();
    crate::tui::event_loop::update_application(
        app,
        &Event::Key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE)),
    );
    assert!(app.tasks.is_searching());
}
