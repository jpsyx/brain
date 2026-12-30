use super::super::receiver_durable_cancel::delivery_rows;
use super::super::receiver_ownership_cleanup::while_record_busy;
use super::super::receiver_recovery_spawn_authority::{install_store_failure, restore_store};
use super::*;
use crate::tui::app_brain::receiver::ReceiverCloseOutcome;
use crate::tui::model::SessionHandle;
use crate::tui::receiver::{DurableReceiverRun, ReceiverCleanupBoundary, ReceiverLaunchBoundary};

fn each(mut check: impl FnMut(Fixture<'_>)) {
    for kind in AgentKind::ALL {
        for channel in [Channel::Email, Channel::Sms] {
            with_prepared(kind, channel, TransportRecording::transport, &mut check);
        }
    }
}

impl Fixture<'_> {
    fn unread(&mut self) {
        self.app.tick_receiver();
        self.wait_for_worker();
    }

    fn wait_for_worker(&mut self) {
        let run = self.app.receiver.take_durable_run();
        let DurableReceiverRun::RecoveryIssued(issued) = &run else {
            panic!("missing recovery worker");
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !issued.spawn.is_finished() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        self.app.receiver.store_durable_run(run);
    }

    fn drain(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.app.receiver.has_issued_receiver()
            || self.app.receiver.is_spawned_recovery_pending()
        {
            self.app.tick_receiver();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(self.app.receiver.active_durable_run().is_none());
        assert!(self.app.brain.receiver_run_observations().is_empty());
        assert_eq!(self.registration(), None);
        assert_eq!(
            self.db
                .receiver_job(self.accepted.job_id())
                .unwrap()
                .unwrap()
                .retry_count(),
            0
        );
        assert!(self.mine.leave().unwrap().is_empty());
        assert!(owned_launches(self.temporary).is_empty());
    }

    fn registration(&self) -> Option<String> {
        use rusqlite::OptionalExtension as _;
        rusqlite::Connection::open(self.app.context.state_db_path()).unwrap().query_row(
            "SELECT brain_instance_id FROM receiver_session_registrations WHERE registered_session_id = ?1",
            [self.native.as_str()],
            |row| row.get(0),
        ).optional().unwrap()
    }

    fn assert_fenced(&self) {
        let job = self
            .db
            .receiver_job(self.accepted.job_id())
            .unwrap()
            .unwrap();
        assert_eq!(job.state(), ReceiverJobState::Failed);
        assert!(job.recovery_cleanup_instance().is_some());
        assert_eq!(
            job.recovery_cleanup_instance(),
            self.registration().as_deref()
        );
        assert_eq!(
            job.recovery_cleanup_session_id(),
            Some(self.native.as_str())
        );
        let rows = delivery_rows(&self.app, self.accepted.job_id());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "cleanup-gated");
    }

    fn assert_canceled(&self) {
        let rows = delivery_rows(&self.app, self.accepted.job_id());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].1, "ready");
        assert!(rows[0].2.contains(crate::state::CANCELED_NOTICE_BODY));
    }

    fn defer_at(&mut self, boundary: ReceiverLaunchBoundary) {
        self.unread();
        let state = self.app.context.state_db_path().to_path_buf();
        install_store_failure(&mut self.app, boundary, &state);
        self.app.tick_receiver();
        assert!(self.app.receiver.is_spawned_recovery_pending());
        restore_store(&state);
    }
}

#[test]
fn close_while_the_worker_waits_for_the_writer_never_enters_transport() {
    each(|mut f| {
        let close = while_record_busy(&mut f.app, &f.mine, false, |app| {
            app.tick_receiver();
            let deadline = Instant::now() + Duration::from_secs(5);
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
        assert!(f.transport.launch_specs().is_empty());
        assert!(f.app.brain.projected_handles().is_empty());
    });
}

#[test]
fn close_of_unread_success_retains_the_exact_registration_until_shutdown_and_ack() {
    each(|mut f| {
        f.unread();
        let stale = SessionHandle {
            generation: f.handle.generation + 1,
            ..f.handle
        };
        assert_eq!(
            f.app.close_receiver_tab(stale),
            ReceiverCloseOutcome::AlreadyClosed
        );
        assert!(delivery_rows(&f.app, f.accepted.job_id()).is_empty());
        f.transport.fail_next_shutdown("still live");
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            ReceiverCloseOutcome::CleanupRetrying
        );
        assert_eq!(
            f.app.brain.active_phase(f.handle.tab),
            Some(AdmissionPhase::Closing)
        );
        f.app.tick_receiver();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(owned_launches(f.temporary).len(), 1);
        f.assert_fenced();
        f.app
            .receiver
            .inject_cleanup_failure(ReceiverCleanupBoundary::Acknowledgement);
        for _ in 0..3 {
            f.app.tick_receiver();
            if f.transport.shutdowns() == 2 {
                break;
            }
        }
        assert_eq!(f.transport.shutdowns(), 2);
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert_eq!(f.transport.shutdowns(), 2);
        assert_eq!(f.transport.launch_specs().len(), 1);
    });
}

#[test]
fn close_during_ambiguous_commit_keeps_the_original_starting_authority() {
    each(|mut f| {
        f.unread();
        f.app
            .services
            .inject_receiver_recovery_commit_visible_error();
        f.app.tick_receiver();
        let run = f.app.receiver.spawned_recovery_durable_run().unwrap();
        assert!(!run.durable_launch_committed);
        assert_eq!(
            f.db.receiver_job(f.accepted.job_id())
                .unwrap()
                .unwrap()
                .state(),
            ReceiverJobState::Launched
        );
        assert_eq!(f.app.brain.projected_handles(), [f.handle]);
        assert_eq!(
            f.app.brain.active_phase(f.handle.tab),
            Some(AdmissionPhase::Starting)
        );
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            ReceiverCloseOutcome::CleanupRetrying
        );
        f.assert_fenced();
        f.drain();
        f.assert_canceled();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(f.transport.launch_specs().len(), 1);
    });
}

#[test]
fn a_store_error_on_close_preserves_the_unread_launch_for_revalidation() {
    each(|mut f| {
        f.unread();
        let path = f.app.context.state_db_path().to_path_buf();
        let connection = rusqlite::Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE receiver_jobs RENAME TO receiver_jobs_recovery_store_unavailable;",
            )
            .unwrap();
        let result = f.app.close_receiver_tab(f.handle);
        restore_store(&path);
        assert_eq!(result, ReceiverCloseOutcome::DeferredError);
        assert_eq!(
            f.app.brain.active_phase(f.handle.tab),
            Some(AdmissionPhase::Starting)
        );
        assert_eq!(f.transport.shutdowns(), 0);
        f.app.tick_receiver();
        assert!(f.app.receiver.active_durable_run().is_some());
        assert_ne!(f.app.brain.projected_handles(), [f.handle]);
        assert_eq!(f.transport.launch_specs().len(), 1);
        f.app.shutdown_receiver_runtime();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

mod authority;
mod teardown;
mod transport;

#[test]
fn a_committed_answer_wins_close_before_the_recovery_controller_is_attached() {
    each(|mut f| {
        f.unread();
        f.app
            .services
            .inject_receiver_recovery_commit_visible_error();
        f.app.tick_receiver();
        let pending = f.app.receiver.spawned_recovery_durable_run().unwrap();
        let connection = rusqlite::Connection::open(f.app.context.state_db_path()).unwrap();
        assert_eq!(
            connection
                .execute(
                    "UPDATE brain_sessions SET completion_status = 'completed'
             WHERE agent_session_id = ?1 AND brain_instance_id = ?2",
                    [f.native.as_str(), pending.attribution.instance()],
                )
                .unwrap(),
            1
        );
        let request = crate::state::ReceiverCompletionRequest {
            job_id: f.accepted.job_id(),
            token: pending.claimed.claim.job().token(),
            owner: pending.claimed.claim.claim().owner(),
            registration: &pending.attribution,
            completed_session: &f.native,
            answer: "the exact final answer",
            observed_at_unix_ms: f.clock.unix_ms(),
            authorized_at_unix_ms: f.clock.unix_ms(),
        };
        assert!(
            f.db.complete_receiver_job_with_observation(&request, None)
                .unwrap()
                .is_some()
        );
        f.transport.fail_next_shutdown("still running");
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            ReceiverCloseOutcome::AnswerPreserved
        );
        f.app.receiver.record_intent(false);
        for _ in 0..5 {
            f.app.tick_receiver();
            if f.registration().is_none() {
                break;
            }
        }
        let rows = delivery_rows(&f.app, f.accepted.job_id());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "final-answer");
        assert_eq!(f.transport.shutdowns(), 2);
        assert_eq!(f.registration(), None);
        assert!(f.app.receiver.spawned_recovery_durable_run().is_none());
        assert!(f.mine.leave().unwrap().is_empty());
    });
}
