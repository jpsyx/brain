use super::*;
use crate::tui::app_brain::receiver::preparation::PreparationAuthority;
use crate::tui::state::AdmissionKind;

#[test]
fn changed_admission_before_issuance_neither_launches_nor_retires_the_new_phase() {
    each(|mut f| {
        f.app.brain.admissions_mut().mark_live(f.handle).unwrap();
        f.app.tick_receiver();
        assert!(!f.app.receiver.has_issued_receiver());
        assert_eq!(f.app.brain.projected_handles(), [f.handle]);
        assert!(f.transport.launch_specs().is_empty());
        assert_eq!(f.registration(), None);
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn changed_phase_after_issuance_blocks_adoption_and_retirement() {
    each(|mut f| {
        f.unread();
        f.app.brain.admissions_mut().mark_live(f.handle).unwrap();
        f.drain();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(f.app.brain.projected_handles(), [f.handle]);
    });
}

#[test]
fn losing_intent_or_server_even_briefly_prevents_unread_adoption() {
    for intent in [false, true] {
        each(|mut f| {
            f.unread();
            if intent {
                f.app.receiver.record_intent(false);
                f.app.receiver.record_intent(true);
            } else {
                f.app.receiver.set_server_registered(false);
                f.app.receiver.set_server_registered(true);
            }
            f.drain();
            assert_eq!(f.transport.shutdowns(), 1);
            assert_eq!(f.transport.launch_specs().len(), 1);
            assert!(f.app.brain.projected_handles().is_empty());
        });
    }
}

#[test]
fn expired_preparation_budget_or_lost_machine_ownership_cannot_adopt_an_unread_result() {
    for lost_record in [false, true] {
        each(|mut f| {
            f.unread();
            if lost_record {
                let record = f.mine.record_file().path.clone();
                let retained = record.with_extension("held");
                std::fs::rename(&record, &retained).unwrap();
                // Keep the child alive until the original record is available
                // again, so this also proves the retry retains its machine lease.
                f.transport.fail_next_shutdown("still alive");
                f.app.tick_receiver();
                assert!(f.app.receiver.is_spawned_recovery_pending());
                assert_eq!(f.transport.shutdowns(), 1);
                std::fs::rename(&retained, &record).unwrap();
            } else {
                let mut run = f.app.receiver.take_durable_run();
                let DurableReceiverRun::RecoveryIssued(issued) = &mut run else {
                    panic!("worker missing")
                };
                issued.authority = PreparationAuthority::begin(
                    f.handle.generation,
                    Instant::now()
                        .checked_sub(Duration::from_secs(121))
                        .unwrap(),
                );
                f.app.receiver.store_durable_run(run);
            }
            f.drain();
            assert_eq!(f.transport.shutdowns(), if lost_record { 2 } else { 1 });
            assert_eq!(f.transport.launch_specs().len(), 1);
        });
    }
}

#[test]
fn deferred_owner_check_never_adopts_a_replacement_or_removes_its_admission() {
    for boundary in [
        ReceiverLaunchBoundary::Spawn,
        ReceiverLaunchBoundary::Allocation,
    ] {
        each(|mut f| {
            f.defer_at(boundary);
            let handles = f.app.brain.projected_handles();
            assert_eq!(handles.len(), 1, "authorization lost the exact admission");
            let original = handles[0];
            assert_eq!(
                original == f.handle,
                matches!(boundary, ReceiverLaunchBoundary::Spawn)
            );
            let BrainTab::Session(id) = original.tab else {
                unreachable!()
            };
            let later = accept_email_job(&f.app, &f.db, "later", 200);
            let admissions = f.app.brain.admissions_mut();
            admissions.remove(original).unwrap();
            admissions.set_next_tab_id_for_test(id.0);
            let replacement = admissions
                .admit_session(AdmissionKind::Receiver(later.job_id()), "later")
                .unwrap();
            assert_ne!(original, replacement);
            assert_eq!(
                f.app.close_receiver_tab(original),
                ReceiverCloseOutcome::AlreadyClosed
            );
            assert_eq!(
                f.app.close_receiver_tab(replacement),
                ReceiverCloseOutcome::AlreadyClosed
            );
            assert!(delivery_rows(&f.app, f.accepted.job_id()).is_empty());
            f.drain();
            assert_eq!(f.app.brain.projected_handles(), [replacement]);
            assert_eq!(f.transport.shutdowns(), 1);
            assert_eq!(
                f.db.receiver_job(later.job_id()).unwrap().unwrap().state(),
                ReceiverJobState::Queued
            );
        });
    }
}

#[test]
fn stale_close_after_allocation_does_not_cancel_the_new_exact_live_handle() {
    each(|mut f| {
        f.defer_at(ReceiverLaunchBoundary::Allocation);
        let live = f.app.brain.projected_handles()[0];
        assert_ne!(live, f.handle);
        let stale = SessionHandle {
            generation: f.handle.generation,
            ..live
        };
        assert_eq!(
            f.app.close_receiver_tab(stale),
            ReceiverCloseOutcome::AlreadyClosed
        );
        assert!(delivery_rows(&f.app, f.accepted.job_id()).is_empty());
        f.app.tick_receiver();
        assert_eq!(f.app.brain.projected_handles(), [live]);
        assert!(f.app.receiver.active_durable_run().is_some());
        assert_eq!(f.transport.shutdowns(), 0);
        f.app.shutdown_receiver_runtime();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn restored_permissions_cannot_revive_a_deferred_recovery() {
    for boundary in [
        ReceiverLaunchBoundary::Spawn,
        ReceiverLaunchBoundary::Allocation,
    ] {
        each(|mut f| {
            f.defer_at(boundary);
            f.app.receiver.set_server_registered(false);
            f.app.receiver.set_server_registered(true);
            f.drain();
            assert_eq!(f.transport.shutdowns(), 1);
            assert_eq!(f.transport.launch_specs().len(), 1);
            assert!(f.app.brain.projected_handles().is_empty());
        });
    }
}

#[test]
fn changed_locked_pid_cannot_release_a_possibly_committed_registration() {
    each(|mut f| {
        f.unread();
        f.app
            .services
            .inject_receiver_recovery_commit_visible_error();
        f.app.tick_receiver();
        let saved = f.registration().unwrap();
        let conn = rusqlite::Connection::open(f.app.context.state_db_path()).unwrap();
        conn.execute(
            "UPDATE brain_sessions SET locked_pid = 999999 WHERE brain_instance_id = ?1",
            [&saved],
        )
        .unwrap();
        f.app.receiver.record_intent(false);
        f.app.tick_receiver();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(f.registration(), Some(saved.clone()));
        assert!(f.app.receiver.is_spawned_recovery_pending());
        assert!(delivery_rows(&f.app, f.accepted.job_id()).is_empty());
        conn.execute(
            "UPDATE brain_sessions SET locked_pid = ?2 WHERE brain_instance_id = ?1",
            rusqlite::params![saved, std::process::id()],
        )
        .unwrap();
        f.drain();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(delivery_rows(&f.app, f.accepted.job_id()).len(), 1);
    });
}
