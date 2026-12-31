use super::super::receiver_durable_cancel::delivery_rows;
use super::super::receiver_ownership_cleanup::while_record_busy;
use super::*;
use crate::ownership::handle::Ownership;
use crate::tui::app_brain::receiver::ReceiverCloseOutcome;
use crate::tui::model::SessionHandle;
use crate::tui::receiver::{DurableReceiverRun, ReceiverLaunchBoundary};

fn for_each_receiver(mut check: impl FnMut(&tempfile::TempDir, AgentKind, Channel)) {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            let temporary = tempfile::tempdir().unwrap();
            check(&temporary, kind, channel);
        }
    }
}

struct Fixture {
    app: App,
    mine: Ownership,
    db: Db,
    clock: ReceiverClock,
    job: ReceiverAcceptance,
    handle: SessionHandle,
}

impl Fixture {
    fn prepare(
        temporary: &tempfile::TempDir,
        kind: AgentKind,
        channel: Channel,
        transport: Box<dyn AgentTransport>,
    ) -> Self {
        let (mut app, mine) = test_app_with_ownership(temporary, kind);
        let clock = ReceiverClock::new();
        app.brain.use_real_async_workers_for_test();
        app.receiver.record_intent(true);
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).unwrap();
        let job = match channel {
            Channel::Email => accept_email_job(&app, &db, "issued request", 100),
            Channel::Sms => accept_sms_job(&app, &db, "issued request", 100),
        };
        app.brain.replace_receiver_transport(transport);
        app.tick_receiver();
        join_preparation(&mut app, false, false);
        app.tick_receiver();
        join_preparation(&mut app, true, false);
        let handle = app.brain.projected_handles()[0];
        Self {
            app,
            mine,
            db,
            clock,
            job,
            handle,
        }
    }

    fn issue(&mut self) {
        self.app.tick_receiver();
        assert!(self.app.receiver.has_issued_receiver());
    }

    fn unread(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        let run = self.app.receiver.take_durable_run();
        let DurableReceiverRun::Issued(issued) = &run else {
            panic!("not issued")
        };
        while !issued.spawn.is_finished() {
            assert!(Instant::now() < deadline, "worker did not finish");
            std::thread::yield_now();
        }
        self.app.receiver.store_durable_run(run);
    }

    fn drain(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.app.receiver.has_issued_receiver() || self.app.receiver.is_cleanup_pending() {
            self.app.tick_receiver();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(self.app.receiver.active_durable_run().is_none());
        assert!(self.app.brain.receiver_run_observations().is_empty());
        assert_eq!(registrations(&self.app), Vec::<String>::new());
        assert_eq!(
            self.db
                .receiver_job(self.job.job_id())
                .unwrap()
                .unwrap()
                .retry_count(),
            0
        );
        assert!(self.mine.leave().unwrap().is_empty());
    }

    fn assert_fenced(&self) {
        let job = self.db.receiver_job(self.job.job_id()).unwrap().unwrap();
        assert_eq!(job.state(), ReceiverJobState::Failed);
        assert_eq!(
            registrations(&self.app),
            [job.recovery_cleanup_instance().unwrap()]
        );
        let rows = delivery_rows(&self.app, self.job.job_id());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "cleanup-gated");
    }

    fn assert_canceled(&self) {
        let rows = delivery_rows(&self.app, self.job.job_id());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "ready");
        assert!(rows[0].2.contains(crate::state::CANCELED_NOTICE_BODY));
    }
}

fn registrations(app: &App) -> Vec<String> {
    let connection = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
    let mut query = connection
        .prepare("SELECT brain_instance_id FROM receiver_session_registrations")
        .unwrap();
    query
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn close_during_record_wait_fences_the_job_before_transport_entry() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        let close = while_record_busy(&mut f.app, &f.mine, false, |app| {
            app.tick_receiver();
            let deadline = Instant::now() + Duration::from_secs(3);
            while !f.mine.record_locked_for_test() {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            let outcome = app.close_receiver_tab(f.handle);
            app.tick_receiver();
            outcome
        });
        assert_eq!(close, ReceiverCloseOutcome::CleanupRetrying);
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert!(recording.launch_specs().is_empty());
        assert!(f.app.brain.projected_handles().is_empty());
    });
}

#[test]
fn close_after_unread_spawn_protects_the_controller_until_stop_succeeds() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let stale = SessionHandle {
            generation: f.handle.generation + 1,
            ..f.handle
        };
        assert_eq!(
            f.app.close_receiver_tab(stale),
            ReceiverCloseOutcome::AlreadyClosed
        );
        assert!(delivery_rows(&f.app, f.job.job_id()).is_empty());
        recording.fail_next_shutdown("unconfirmed group");
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            ReceiverCloseOutcome::CleanupRetrying
        );
        f.app.tick_receiver();
        assert_eq!(recording.shutdowns(), 1);
        assert_eq!(owned_launches(temporary).len(), 1);
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert_eq!(recording.shutdowns(), 2);
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

struct EntryTransport {
    inner: Box<dyn AgentTransport>,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl AgentTransport for EntryTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.inner.spawn(spec)?;
        self.entered.send(()).unwrap();
        self.release.recv_timeout(Duration::from_secs(5)).unwrap();
        Ok(())
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.inner.send(input)
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn snapshot(&self) -> String {
        self.inner.snapshot()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.inner.shutdown()
    }
}

fn hold_entry(
    temporary: &tempfile::TempDir,
    kind: AgentKind,
    channel: Channel,
    recording: &TransportRecording,
) -> (Fixture, mpsc::Sender<()>) {
    let (entered, entry) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let mut f = Fixture::prepare(
        temporary,
        kind,
        channel,
        Box::new(EntryTransport {
            inner: recording.transport(),
            entered,
            release: wait,
        }),
    );
    f.issue();
    entry.recv_timeout(Duration::from_secs(5)).unwrap();
    (f, release)
}

#[test]
fn close_with_the_transport_running_keeps_the_registration_through_cleanup() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let (mut f, release) = hold_entry(temporary, kind, channel, &recording);
        let close = f.app.close_receiver_tab(f.handle);
        f.app.tick_receiver();
        let phase = f.app.brain.active_phase(f.handle.tab);
        let before = recording.shutdowns();
        release.send(()).unwrap();
        assert_eq!(close, ReceiverCloseOutcome::CleanupRetrying);
        assert_eq!(phase, Some(AdmissionPhase::Closing));
        assert_eq!(before, 0);
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert_eq!(recording.launch_specs().len(), 1);
        assert!(recording.shutdowns() >= 1);
    });
}

#[test]
fn panic_after_transport_entry_cannot_be_replayed_as_a_failed_preparation() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let (mut f, release) = hold_entry(temporary, kind, channel, &recording);
        drop(release);
        f.unread();
        f.app.tick_receiver();
        f.assert_fenced();
        f.drain();
        assert_eq!(recording.shutdowns(), 1);
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

#[test]
fn post_allocation_owner_loss_with_an_unconfirmed_stop_preserves_cleanup_custody() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        let clock = f.clock.clone();
        f.app.receiver.install_launch_boundary_hook(
            ReceiverLaunchBoundary::Allocation,
            Box::new(move || clock.advance(Duration::from_secs(31))),
        );
        recording.fail_next_shutdown("still live");
        f.app.tick_receiver();
        assert!(f.app.receiver.is_cleanup_pending());
        assert_eq!(owned_launches(temporary).len(), 1);
        assert_eq!(recording.shutdowns(), 1);
        f.assert_fenced();
        f.drain();
        assert_eq!(recording.shutdowns(), 2);
        assert_eq!(recording.launch_specs().len(), 1);
    });
}

#[test]
fn changed_phase_blocks_adoption_and_does_not_remove_the_new_destination() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        f.app.brain.admissions_mut().mark_live(f.handle).unwrap();
        f.app.tick_receiver();
        assert!(f.app.receiver.active_durable_run().is_none());
        f.drain();
        assert_eq!(recording.shutdowns(), 1);
        assert_eq!(f.app.brain.projected_handles(), [f.handle]);
    });
}

mod authority;
mod grant_contention;
mod teardown;
