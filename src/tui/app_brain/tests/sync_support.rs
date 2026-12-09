//! What the v2 sync app tests share (M5.4, M5.7, M7.6 B2): a fake engine
//! and a fake binding source in `AppServices`, the injected clock, one sync
//! poll, and a claimed receiver job.

use brain_sync::Conflict;
use brain_sync::client::{
    ConflictList, Phase, RequestArgs, RequestId, RequestKind, RequestOutcome, Status,
};

use super::receiver_durable_support::accept_email_job;
use super::receiver_sync::TestReceiverSyncRuntime;
use super::*;
use crate::state::ReceiverAcceptance;
use crate::sync::v2::command::conflicts::fixture::OWN;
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
        state
            .status
            .clone()
            .ok_or_else(|| anyhow::anyhow!("no ledger"))
    }

    fn ask_stop(&self, _workspace: &WorkspaceContext) -> anyhow::Result<bool> {
        let mut state = self.0.lock().unwrap();
        state.stops += 1;
        Ok(state
            .status
            .as_ref()
            .is_some_and(|status| status.runner.is_some()))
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
) -> (App, FakeEngine, FakeModeSource, TestReceiverSyncRuntime) {
    let (mut app, engine) = v2_app(temporary);
    let source = FakeModeSource::default();
    app.services
        .replace_sync_mode_source(Box::new(source.clone()));
    let clock = TestReceiverSyncRuntime::new();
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

pub(super) fn tick(app: &mut App) {
    app.status.set_sync_poll_deadline(std::time::Instant::now());
    app.tick_sync_status();
}

/// One sync poll: the clock moves by the status poll and the tick runs.
pub(super) fn poll(app: &mut App, clock: &TestReceiverSyncRuntime) {
    clock.advance(crate::tui::sync_engine::STATUS_POLL);
    app.status
        .set_sync_poll_deadline(app.services.monotonic_now());
    app.tick_sync_status();
}

/// One accepted job and a recording transport for its launch.
pub(super) fn accept(app: &mut App, prompt: &str) -> (Db, ReceiverAcceptance, TransportRecording) {
    let db = Db::open(app.context.workspace()).expect("state DB");
    let accepted = accept_email_job(app, &db, prompt, 100);
    let transport = TransportRecording::default();
    app.brain.replace_receiver_transport(transport.transport());
    (db, accepted, transport)
}

pub(super) fn launched(app: &App) -> Vec<crate::state::ReceiverJobId> {
    app.brain
        .receiver_run_observations()
        .iter()
        .map(|observation| observation.job_id)
        .collect()
}
