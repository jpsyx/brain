//! Terminal cleanup of an ordinary receiver that has already become Active.

use std::time::Duration;

use super::receiver_durable_observation::{rotate_active_session, write_active_snapshot};
use super::receiver_durable_support::ReceiverClock;
use super::receiver_ownership_cleanup::while_record_busy;
use super::*;
use crate::state::{ReceiverJobState, ReceiverRunClaim, ReceiverSessionAttribution};
use crate::tui::model::SessionHandle;
use crate::tui::receiver::DurableReceiverRun;

mod support;
use support::each;

mod reconciliation;

#[test]
fn lost_active_ordinary_owner_keeps_the_next_key_responsive_with_a_writer() {
    responsive_loss(false);
}

#[test]
fn lost_active_ordinary_owner_keeps_the_next_key_responsive_with_the_record_mutex() {
    responsive_loss(true);
}

fn responsive_loss(maintenance: bool) {
    each(|mut f| {
        let clock = f.clock.clone();
        f.app
            .receiver
            .install_after_restart_scan_hook(Box::new(move || {
                clock.advance(Duration::from_secs(31));
            }));
        let retained = while_record_busy(&mut f.app, &f.mine, maintenance, |app| {
            app.tick_receiver();
            app.receiver.active_durable_run().is_some()
        });
        assert!(retained, "pending stop discarded active custody");
        f.assert_retained();
        assert_eq!(f.transport.shutdowns(), 0);
        assert!(!f.lifecycle.join("grant.json").exists());
        f.app.tick_receiver();
        f.assert_stopped();
        assert_eq!(f.transport.shutdowns(), 1);
    });
}

#[test]
fn lost_active_ordinary_owner_without_contention_removes_only_the_stopped_run() {
    each(|mut f| {
        let clock = f.clock.clone();
        f.app
            .receiver
            .install_after_restart_scan_hook(Box::new(move || {
                clock.advance(Duration::from_secs(31));
            }));
        f.app.tick_receiver();
        f.assert_stopped();
        assert_eq!(f.transport.shutdowns(), 1);
    });
}

#[test]
fn failed_active_stop_keeps_exact_custody_and_never_resumes_observation() {
    each(|mut f| {
        let native = rotate_active_session(&f.app, &uuid::Uuid::new_v4().to_string());
        let connection = rusqlite::Connection::open(f.app.context.state_db_path()).unwrap();
        connection
            .execute(
                "UPDATE receiver_jobs SET observation_revision = 1 WHERE job_id = ?1",
                [f.claim.job().id().to_string()],
            )
            .unwrap();
        f.transport
            .fail_next_shutdown("still running after cursor failure");
        f.app.tick_receiver();
        assert_eq!(
            f.transport.shutdowns(),
            1,
            "cursor failure must start cleanup"
        );
        f.assert_retained();
        f.assert_input_blocked();
        connection
            .execute_batch(
                "CREATE TRIGGER reject_active_cancel BEFORE UPDATE ON receiver_jobs
             BEGIN SELECT RAISE(ABORT, 'cancel fixture blocked'); END;",
            )
            .unwrap();
        assert_eq!(
            f.app.close_receiver_tab(f.handle),
            crate::tui::app_brain::receiver::ReceiverCloseOutcome::DeferredError
        );
        f.assert_input_blocked();
        connection
            .execute_batch("DROP TRIGGER reject_active_cancel")
            .unwrap();
        connection
            .execute(
                "UPDATE receiver_jobs SET observation_revision = 0 WHERE job_id = ?1",
                [f.claim.job().id().to_string()],
            )
            .unwrap();
        write_active_snapshot(
            &f.app,
            &native,
            1,
            "accepted",
            Some(f.clock.unix_ms()),
            None,
            None,
        );
        f.transport
            .fail_next_shutdown("still running after cursor repair");

        f.app.tick_receiver();

        assert_eq!(
            f.transport.shutdowns(),
            2,
            "must retry stop, not resume polling"
        );
        assert_eq!(
            f.db.receiver_job(f.claim.job().id())
                .unwrap()
                .unwrap()
                .state(),
            ReceiverJobState::Launched
        );
        f.assert_retained();
        f.app.tick_receiver();
        f.assert_stopped();
        assert_eq!(f.transport.shutdowns(), 3);
    });
}

#[test]
fn mismatched_active_job_or_instance_never_stops_a_newer_tab() {
    for wrong_job in [false, true] {
        each(|mut f| {
            let mut other = support::Fixture::new(
                f.attribution.scope().agent_kind(),
                f.claim.job().inbound().channel,
            );
            let DurableReceiverRun::Active(mut stale) = f.app.receiver.take_durable_run() else {
                panic!("active fixture")
            };
            if wrong_job {
                stale.claim = other.claim.clone();
            } else {
                stale.attribution = other.attribution.clone();
            }
            f.app
                .receiver
                .store_durable_run(DurableReceiverRun::Active(stale));

            f.app.tick_receiver();

            assert_eq!(f.transport.shutdowns(), 0);
            assert_eq!(f.app.brain.projected_handles(), [f.handle]);
            assert_eq!(
                f.app.brain.active_phase(f.handle.tab),
                Some(crate::tui::state::AdmissionPhase::Live)
            );
            assert!(f.lifecycle.exists());
            assert!(f.attachment.exists());
            let DurableReceiverRun::Active(mut retained) = f.app.receiver.take_durable_run() else {
                panic!("stale authority must remain retained")
            };
            retained.claim = f.claim.clone();
            retained.attribution = f.attribution.clone();
            f.app
                .receiver
                .store_durable_run(DurableReceiverRun::Active(retained));
            f.app.shutdown_receiver_runtime();
            other.app.shutdown_receiver_runtime();
            assert!(f.mine.leave().unwrap().is_empty());
            assert!(other.mine.leave().unwrap().is_empty());
        });
    }
}
