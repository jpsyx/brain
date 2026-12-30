use super::*;

#[test]
fn orderly_quit_and_startup_teardown_collect_unread_results_before_restart_cleanup() {
    for quit in [false, true] {
        each(|mut f| {
            f.unread();
            let saved = f.registration().unwrap();
            if quit {
                f.app.shutdown_receiver_runtime();
            } else {
                drop(f.app);
            }
            assert_eq!(f.transport.shutdowns(), 1);
            assert_eq!(f.transport.launch_specs().len(), 1);
            assert!(f.mine.leave().unwrap().is_empty());
            let job = f.db.receiver_job(f.accepted.job_id()).unwrap().unwrap();
            assert_eq!(job.state(), ReceiverJobState::Failed);
            assert_eq!(job.recovery_cleanup_instance(), Some(saved.as_str()));
            assert_eq!(job.recovery_cleanup_session_id(), Some(f.native.as_str()));
        });
    }
}

#[test]
fn failed_quit_stop_keeps_the_exact_controller_and_registration_for_retry() {
    each(|mut f| {
        f.unread();
        let saved = f.registration().unwrap();
        f.transport.fail_next_shutdown("still running");
        f.app.shutdown_receiver_runtime();
        assert_eq!(f.transport.shutdowns(), 1);
        assert_eq!(f.registration(), Some(saved));
        assert_eq!(owned_launches(f.temporary).len(), 1);
        assert!(f.app.receiver.is_spawned_recovery_pending());
        f.app.shutdown_receiver_runtime();
        assert_eq!(f.transport.shutdowns(), 2);
        f.assert_fenced();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn quit_revokes_authority_before_waiting_for_the_record_writer() {
    each(|mut f| {
        let writer = rusqlite::Connection::open(&f.mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        f.app.tick_receiver();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !f.mine.record_locked_for_test() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let (finished, receive) = mpsc::channel();
        let release = std::thread::spawn(move || {
            let waiting = receive.recv_timeout(Duration::from_millis(250)).is_err();
            writer.execute_batch("ROLLBACK").unwrap();
            waiting
        });
        f.app.shutdown_receiver_runtime();
        let _ = finished.send(());
        assert!(release.join().unwrap());
        assert!(f.transport.launch_specs().is_empty());
        f.assert_fenced();
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn interrupted_authorization_retains_the_worker_result_for_teardown() {
    for cut in [
        ReceiverLaunchBoundary::Spawn,
        ReceiverLaunchBoundary::RecoveryLaunchCommit,
        ReceiverLaunchBoundary::Allocation,
    ] {
        each(|mut f| {
            f.unread();
            f.app
                .receiver
                .install_launch_boundary_hook(cut, Box::new(|| panic!("interrupted handoff")));
            let interrupted =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.app.tick_receiver()));
            assert!(interrupted.is_err());
            assert!(f.app.receiver.is_spawned_recovery_pending());
            assert!(f.registration().is_some());
            drop(f.app);
            assert_eq!(f.transport.shutdowns(), 1);
            assert!(f.mine.leave().unwrap().is_empty());
            let job = f.db.receiver_job(f.accepted.job_id()).unwrap().unwrap();
            assert_eq!(job.recovery_cleanup_session_id(), Some(f.native.as_str()));
        });
    }
}
