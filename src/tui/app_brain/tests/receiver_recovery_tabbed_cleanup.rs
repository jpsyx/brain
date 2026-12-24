//! Owner-lost tabbed cleanup whose later step defers after the tab is removed.

use super::receiver_recovery_authority::DueRecoveryFixture;
use super::receiver_recovery_spawn_authority::advance_clock_after;
use super::*;

use crate::state::ReceiverJobState;
use crate::tui::receiver::{ReceiverCleanupBoundary, ReceiverLaunchBoundary};

#[test]
fn owner_lost_cleanup_deferred_after_tab_removal_still_finishes() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut fixture = DueRecoveryFixture::new(&temporary);
    let transport = TransportRecording::default();
    fixture
        .app
        .brain
        .replace_receiver_transport(transport.transport());
    // Owner loss after allocation moves the live tab into tabbed cleanup.
    advance_clock_after(
        &mut fixture.app,
        ReceiverLaunchBoundary::Allocation,
        fixture.clock.clone(),
    );
    // The child shuts down and its tab is removed, then the artifact step fails.
    fixture
        .app
        .receiver
        .inject_cleanup_failure(ReceiverCleanupBoundary::Artifacts);

    fixture.app.tick_receiver();
    assert_eq!(transport.shutdowns(), 1);
    assert!(fixture.app.brain.projected_handles().is_empty());
    assert!(
        fixture
            .app
            .receiver
            .spawned_recovery_durable_run()
            .is_some()
    );

    // The retry must finish. The tab is already gone, so nothing is left to stop.
    fixture
        .clock
        .advance(std::time::Duration::from_secs(3 * 60));
    fixture.app.tick_receiver();
    fixture.app.tick_receiver();

    assert!(
        fixture
            .app
            .receiver
            .spawned_recovery_durable_run()
            .is_none(),
        "a step deferred after tab removal must not wedge the owner-lost cleanup"
    );
    assert_eq!(transport.shutdowns(), 1);
    let job = fixture
        .db
        .receiver_job(fixture.accepted.job_id())
        .expect("load finished recovery")
        .expect("finished recovery");
    assert_eq!(job.state(), ReceiverJobState::AnswerReady);
}
