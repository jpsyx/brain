use super::*;

/// Advance actual ticks, waiting only in tests for the off-thread cleanup.
pub(in crate::tui::app_brain::tests) fn finish_absent_receiver_cleanup(
    app: &mut App,
    job: crate::state::ReceiverJobId,
) {
    let db = Db::open(app.context.workspace()).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        app.tick_receiver();
        while app.services.poll_receiver_absent_cleanup() {
            assert!(
                std::time::Instant::now() < deadline,
                "absent cleanup worker did not settle"
            );
            std::thread::yield_now();
        }
        if db
            .receiver_job(job)
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .is_none()
        {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "absent cleanup did not acknowledge its fence"
        );
    }
}
