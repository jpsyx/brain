//! The TUI on a v2 workspace (plan unit M5.4), with a fake engine in
//! `AppServices`: what startup, shutdown, the footer, "Sync brain now" and
//! the conflict review ask of the runner.

use brain_sync::Conflict;
use brain_sync::client::{
    ConflictList, Phase, RequestArgs, RequestId, RequestKind, RequestOutcome, Status,
};

use super::*;
use crate::sync::v2::command::conflicts::fixture::OWN;
use crate::tui::action::GlobalAction;
use crate::tui::modal_state::FlashKind;
use crate::tui::sync_engine::{SyncEngine, SyncHold, SyncMode, SyncModeSource};

#[derive(Default)]
pub(super) struct FakeState {
    /// Every submit fails while set.
    pub(super) failing: bool,
    holds: usize,
    released: usize,
    /// Each stop request (M7.6 B2).
    stops: usize,
    /// Each status read.
    status_reads: usize,
    submitted: Vec<(RequestKind, RequestArgs)>,
    status: Option<Status>,
    pub(super) conflicts: Vec<Conflict>,
    /// How each request ended, by its index in `submitted`; absent while
    /// it waits.
    pub(super) outcomes: std::collections::BTreeMap<i64, RequestOutcome>,
    /// Each protect (`true`) and unprotect (`false`), by path.
    pub(super) leases: Vec<(String, bool)>,
}

#[derive(Clone, Default)]
pub(super) struct FakeEngine(pub(super) Arc<Mutex<FakeState>>);

impl FakeEngine {
    pub(super) fn kinds(&self) -> Vec<RequestKind> {
        let state = self.0.lock().unwrap();
        state.submitted.iter().map(|(kind, _)| *kind).collect()
    }

    pub(super) fn submitted(&self) -> Vec<(RequestKind, RequestArgs)> {
        self.0.lock().unwrap().submitted.clone()
    }

    pub(super) fn set_status(&self, status: Status) {
        self.0.lock().unwrap().status = Some(status);
    }

    /// Every later status read fails.
    pub(super) fn lose_status(&self) {
        self.0.lock().unwrap().status = None;
    }

    pub(super) fn holds(&self) -> usize {
        self.0.lock().unwrap().holds
    }

    pub(super) fn released(&self) -> usize {
        self.0.lock().unwrap().released
    }

    pub(super) fn stops(&self) -> usize {
        self.0.lock().unwrap().stops
    }

    pub(super) fn status_reads(&self) -> usize {
        self.0.lock().unwrap().status_reads
    }
}

/// A binding source a test answers by hand: each answer is read once, as
/// the registry source answers once per change.
#[derive(Clone, Default)]
pub(super) struct FakeModeSource(Arc<Mutex<Option<SyncMode>>>);

impl FakeModeSource {
    pub(super) fn answer(&self, mode: SyncMode) {
        *self.0.lock().unwrap() = Some(mode);
    }
}

impl SyncModeSource for FakeModeSource {
    fn read(
        &mut self,
        _registry: &std::path::Path,
        _workspace: &WorkspaceContext,
    ) -> Option<SyncMode> {
        self.0.lock().unwrap().take()
    }
}

struct FakeHold(Arc<Mutex<FakeState>>);

impl SyncHold for FakeHold {}

impl Drop for FakeHold {
    fn drop(&mut self) {
        self.0.lock().unwrap().released += 1;
    }
}

impl SyncEngine for FakeEngine {
    fn hold(&self, _workspace: &WorkspaceContext) -> anyhow::Result<Box<dyn SyncHold>> {
        self.0.lock().unwrap().holds += 1;
        Ok(Box::new(FakeHold(Arc::clone(&self.0))))
    }

    fn submit(
        &self,
        _workspace: &WorkspaceContext,
        kind: RequestKind,
        args: &RequestArgs,
    ) -> anyhow::Result<RequestId> {
        let mut state = self.0.lock().unwrap();
        anyhow::ensure!(!state.failing, "the ledger is locked");
        state.submitted.push((kind, args.clone()));
        let id = RequestId(i64::try_from(state.submitted.len()).unwrap() - 1);
        drop(state);
        Ok(id)
    }

    fn outcome(
        &self,
        _workspace: &WorkspaceContext,
        id: RequestId,
    ) -> anyhow::Result<Option<RequestOutcome>> {
        Ok(self.0.lock().unwrap().outcomes.get(&id.0).cloned())
    }

    fn status(&self, _workspace: &WorkspaceContext) -> anyhow::Result<Status> {
        let mut state = self.0.lock().unwrap();
        state.status_reads += 1;
        state.status.clone().ok_or_else(|| anyhow::anyhow!("no ledger"))
    }

    fn ask_stop(&self, _workspace: &WorkspaceContext) -> anyhow::Result<bool> {
        let mut state = self.0.lock().unwrap();
        state.stops += 1;
        Ok(state.status.as_ref().is_some_and(|status| status.runner.is_some()))
    }

    fn conflicts(&self, _workspace: &WorkspaceContext) -> anyhow::Result<ConflictList> {
        Ok(ConflictList {
            replica: Some(OWN),
            conflicts: self.0.lock().unwrap().conflicts.clone(),
        })
    }

    fn protect(
        &self,
        _workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> anyhow::Result<()> {
        let mut state = self.0.lock().unwrap();
        anyhow::ensure!(!state.failing, "the ledger is locked");
        state.leases.push((path.to_string(), true));
        drop(state);
        Ok(())
    }

    fn unprotect(
        &self,
        _workspace: &WorkspaceContext,
        path: &brain_sync::RelPath,
    ) -> anyhow::Result<usize> {
        let mut state = self.0.lock().unwrap();
        anyhow::ensure!(!state.failing, "the ledger is locked");
        let had = state
            .leases
            .iter()
            .rev()
            .find(|(leased, _)| leased == path.as_str())
            .map_or(0, |(_, on)| usize::from(*on));
        state.leases.push((path.to_string(), false));
        drop(state);
        Ok(had)
    }
}

pub(super) fn v2_app(temporary: &tempfile::TempDir) -> (App, FakeEngine) {
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(temporary, &cli, AgentKind::Claude);
    let engine = FakeEngine::default();
    app.services.replace_sync_engine(Box::new(engine.clone()));
    app.services
        .replace_sync_mode_source(Box::new(FakeModeSource::default()));
    (app, engine)
}

/// [`v2_app`] with the fake source and the injected clock exposed.
pub(super) fn following_app(
    temporary: &tempfile::TempDir,
) -> (
    App,
    FakeEngine,
    FakeModeSource,
    super::receiver_sync::TestReceiverSyncRuntime,
) {
    let (mut app, engine) = v2_app(temporary);
    let source = FakeModeSource::default();
    app.services.replace_sync_mode_source(Box::new(source.clone()));
    let clock = super::receiver_sync::TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    engine.set_status(idle_status());
    (app, engine, source, clock)
}

pub(super) fn idle_status() -> Status {
    let mut status = Status::unprepared(None);
    status.prepared = true;
    status.phase = Phase::Idle;
    status
}

/// An idle status whose runner holds the lock.
pub(super) fn running_status() -> Status {
    let mut status = idle_status();
    status.runner = Some(brain_sync::runner::RunnerInfo {
        pid: 4242,
        started_ms: 1,
        version: "test".to_owned(),
    });
    status
}

#[test]
fn start_takes_a_lease_and_submits_one_discover() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.start_sync_engine();

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.released(), 0);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(
        app.status.triage_gate_is_armed(),
        "the nudge waits for the check or five seconds"
    );
}

#[test]
fn shutdown_starts_no_sync() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();

    app.release_sync_lease();
    app.release_sync_lease();

    assert_eq!(engine.released(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
}

#[test]
fn sync_now_submits_a_sync_request() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();

    app.execute_global_action(GlobalAction::SyncBrainNow);

    assert_eq!(engine.kinds(), [RequestKind::Discover, RequestKind::Sync]);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == "✓ sync requested"
    ));
}

#[test]
fn the_footer_shows_a_running_pass_and_standing_warnings() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut status = idle_status();
    status.phase = Phase::Discovering;
    status.conflicts = 2;
    engine.set_status(status);

    app.status.set_sync_poll_deadline(std::time::Instant::now());
    app.tick_sync_status();

    assert_eq!(
        app.status.sync_status(),
        Some("↻ syncing: checking the remote")
    );
    assert!(
        app.status
            .persistent_warning()
            .is_some_and(|warning| warning.starts_with("⚠ 2 sync conflicts"))
    );
    assert_eq!(
        engine.kinds(),
        [RequestKind::Discover],
        "reading starts nothing"
    );
}

pub(super) fn tick(app: &mut App) {
    app.status.set_sync_poll_deadline(std::time::Instant::now());
    app.tick_sync_status();
}

#[test]
fn a_stopped_runner_with_revisions_waiting_is_asked_for_once_and_warned_about() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut stopped = idle_status();
    stopped.phase = Phase::Stopped;
    stopped.outbox = 2;
    engine.set_status(stopped);

    tick(&mut app);
    tick(&mut app);

    assert_eq!(engine.kinds(), [RequestKind::Discover, RequestKind::Sync]);
    assert!(
        app.status
            .persistent_warning()
            .is_some_and(|warning| warning.starts_with("⚠ sync stopped with 2 changes waiting")),
        "{:?}",
        app.status.persistent_warning()
    );
}

#[test]
fn a_task_edit_while_no_runner_is_alive_asks_for_one_naming_the_tables() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let mut stopped = idle_status();
    stopped.phase = Phase::Stopped;
    engine.set_status(stopped);
    tick(&mut app);
    assert_eq!(engine.kinds(), [RequestKind::Discover], "nothing waits yet");

    let tasks = app.context.workspace().root().join("tasks/tasks.csv");
    std::fs::File::options()
        .write(true)
        .open(&tasks)
        .and_then(|file| {
            file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60))
        })
        .unwrap();
    tick(&mut app);

    let submitted = engine.submitted();
    assert_eq!(submitted.len(), 2);
    let (kind, args) = &submitted[1];
    assert_eq!(*kind, RequestKind::Sync);
    let paths: Vec<&str> = args.paths.iter().map(brain_sync::RelPath::as_str).collect();
    assert_eq!(paths, ["tasks/tasks.csv", "tasks/habits.csv"]);
}

#[test]
fn the_task_tables_reload_once_per_rise_of_the_apply_generation() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    app.start_sync_engine();
    let tick = |app: &mut App| {
        app.status.set_sync_poll_deadline(std::time::Instant::now());
        app.tick_sync_status();
    };
    engine.set_status(idle_status());
    tick(&mut app);
    let before = app.tasks.snapshot_revision();

    tick(&mut app);
    assert_eq!(
        app.tasks.snapshot_revision(),
        before,
        "no install, no reload"
    );

    let mut applied = idle_status();
    applied.apply_generation = 1;
    engine.set_status(applied);
    tick(&mut app);
    let after = app.tasks.snapshot_revision();
    assert_ne!(after, before, "an install reloads the tables");

    tick(&mut app);
    assert_eq!(app.tasks.snapshot_revision(), after);
}

#[test]
fn the_triage_gate_waits_for_a_fresh_check_then_refreshes() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    let clock = super::receiver_sync::TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    engine.set_status(idle_status());
    app.start_sync_engine();

    app.tick_triage_gate();
    assert!(app.status.triage_gate_is_armed(), "no check yet");

    let mut checked = idle_status();
    checked.last_check_ms = Some(i64::try_from(clock.unix_ms()).unwrap() + 100);
    engine.set_status(checked);
    clock.advance(std::time::Duration::from_millis(600));
    app.tick_triage_gate();

    assert!(
        !app.status.triage_gate_is_armed(),
        "a fresh check with nothing to apply opens the gate"
    );
    assert!(
        !matches!(app.status.flash(), Some(FlashKind::Error(_))),
        "the post-sync refresh ran cleanly"
    );
}
