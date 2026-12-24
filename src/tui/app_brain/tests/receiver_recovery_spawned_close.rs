//! Explicit Close of a visible receiver recovery tab while its durable run is
//! `RecoverySpawned` (D39 spawn-crossed rows).

use super::receiver_durable_cancel::delivery_rows;
use super::receiver_recovery_authority::DueRecoveryFixture;
use super::receiver_recovery_spawn_authority::{
    advance_clock_after, assert_spawned_capability, install_store_failure, restore_store,
};
use super::*;

use crate::state::{CANCELED_NOTICE_BODY, ReceiverJobState};
use crate::tui::app_brain::receiver::ReceiverCloseOutcome;
use crate::tui::receiver::{ReceiverCleanupBoundary, ReceiverLaunchBoundary};

#[test]
fn close_visible_recovery_tab_with_unconfirmed_owner_cancels_job_once() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    let state_path = fixture.app.context.state_db_path().to_path_buf();
    install_store_failure(
        &mut fixture.app,
        ReceiverLaunchBoundary::Allocation,
        &state_path,
    );

    // The tab is inserted, then the post-allocation owner check cannot read the
    // store, so the run stays RecoverySpawned behind a live visible tab.
    fixture.app.tick_receiver();
    assert_spawned_capability(&fixture);
    let handle = fixture.app.brain.projected_handles()[0];

    // While the store is unavailable Close cannot commit, so it must report
    // deferred uncertainty and keep the exact run instead of "already closed".
    assert_eq!(
        fixture.app.close_receiver_tab(handle),
        ReceiverCloseOutcome::DeferredError
    );
    assert_spawned_capability(&fixture);

    restore_store(&state_path);
    assert_eq!(
        fixture.app.close_receiver_tab(handle),
        ReceiverCloseOutcome::Canceled
    );
    assert_eq!(transport.shutdowns(), 1);
    assert!(!fixture.app.brain.projected_handles().contains(&handle));
    assert!(
        fixture
            .app
            .receiver
            .spawned_recovery_durable_run()
            .is_none()
    );
    let job = fixture
        .db
        .receiver_job(fixture.accepted.job_id())
        .expect("load canceled recovery")
        .expect("canceled recovery");
    assert_eq!(job.state(), ReceiverJobState::AnswerReady);
    let rows = delivery_rows(&fixture.app, fixture.accepted.job_id());
    assert_eq!(rows.len(), 1, "exactly one cancellation notice");
    assert_eq!(rows[0].0, "unavailable-notice");
    assert_eq!(rows[0].1, "ready");
    assert!(rows[0].2.contains(CANCELED_NOTICE_BODY));
}

#[test]
fn close_visible_recovery_tab_during_owner_loss_cleanup_retries_fenced_shutdown() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    // Owner loss after allocation moves the live tab into tabbed cleanup, and
    // the first fenced shutdown fails, so the tab stays visible with its child.
    advance_clock_after(
        &mut fixture.app,
        ReceiverLaunchBoundary::Allocation,
        fixture.clock.clone(),
    );
    fixture
        .app
        .receiver
        .inject_cleanup_failure(ReceiverCleanupBoundary::Shutdown);

    fixture.app.tick_receiver();
    let handle = fixture.app.brain.projected_handles()[0];
    assert!(
        fixture
            .app
            .receiver
            .spawned_recovery_durable_run()
            .is_some()
    );
    assert_eq!(transport.shutdowns(), 0);

    // The job is no longer ours, so there is nothing to cancel. Close must
    // retry the fenced shutdown rather than report the live tab as closed.
    let outcome = fixture.app.close_receiver_tab(handle);
    assert_ne!(outcome, ReceiverCloseOutcome::AlreadyClosed);
    assert_eq!(
        transport.shutdowns(),
        1,
        "Close must retry the child shutdown"
    );
}

#[test]
fn close_visible_spawned_tab_after_claim_expired_during_store_outage_defers() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    let state_path = fixture.app.context.state_db_path().to_path_buf();
    install_store_failure(
        &mut fixture.app,
        ReceiverLaunchBoundary::Allocation,
        &state_path,
    );
    fixture.app.tick_receiver();
    assert_spawned_capability(&fixture);
    let handle = fixture.app.brain.projected_handles()[0];

    // The store outage outlasts the claim, so the store now reports the attempt
    // as stale. The tab and child are still alive, so Close must not claim success.
    fixture
        .clock
        .advance(std::time::Duration::from_secs(3 * 60));
    restore_store(&state_path);
    assert_eq!(
        fixture.app.close_receiver_tab(handle),
        ReceiverCloseOutcome::DeferredError,
        "a stale spawned attempt must defer, not report the live tab as closed"
    );
    assert!(fixture.app.brain.projected_handles().contains(&handle));
    assert_spawned_capability(&fixture);
    assert_eq!(transport.shutdowns(), 0);
}

#[test]
fn close_active_recovery_tab_after_claim_expired_defers() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    fixture.app.tick_receiver();
    assert!(fixture.app.receiver.active_durable_run().is_some());
    let handle = fixture.app.brain.projected_handles()[0];

    // The claim lapses before Close reaches the store, so the active attempt is
    // stale. The tab and child are still alive, so Close must not claim success.
    fixture
        .clock
        .advance(std::time::Duration::from_secs(3 * 60));
    assert_eq!(
        fixture.app.close_receiver_tab(handle),
        ReceiverCloseOutcome::DeferredError,
        "a stale active attempt must defer, not report the live tab as closed"
    );
    assert!(fixture.app.receiver.active_durable_run().is_some());
    assert!(fixture.app.brain.projected_handles().contains(&handle));
    assert_eq!(transport.shutdowns(), 0);
}
