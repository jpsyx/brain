use super::*;

#[test]
fn ordered_quit_and_startup_teardown_both_collect_unread_results() {
    for quit in [false, true] {
        for_each_receiver(|temporary, kind, channel| {
            let recording = TransportRecording::default();
            let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
            f.issue();
            f.unread();
            if quit {
                f.app.shutdown_receiver_runtime();
            } else {
                drop(f.app);
            }
            assert_eq!(recording.shutdowns(), 1);
            assert_eq!(recording.launch_specs().len(), 1);
            assert!(f.mine.leave().unwrap().is_empty());
            assert_eq!(
                f.db.receiver_job(f.job.job_id()).unwrap().unwrap().state(),
                ReceiverJobState::AnswerReady
            );
        });
    }
}

#[test]
fn ordered_quit_cancels_before_waiting_on_the_blocked_worker() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        let writer = rusqlite::Connection::open(&f.mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        f.issue();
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
        assert!(recording.launch_specs().is_empty());
        assert!(registrations(&f.app).is_empty());
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn ordered_quit_retains_the_exact_controller_when_the_stop_is_unconfirmed() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        recording.fail_next_shutdown("child alive");
        f.app.shutdown_receiver_runtime();
        assert_eq!(recording.shutdowns(), 1);
        f.assert_fenced();
        assert!(f.app.receiver.is_cleanup_pending());
        f.app.shutdown_receiver_runtime();
        assert_eq!(recording.shutdowns(), 2);
        assert!(registrations(&f.app).is_empty());
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn unwinding_during_validation_hands_the_unadopted_controller_to_app_teardown() {
    for_each_receiver(|temporary, kind, channel| {
        let recording = TransportRecording::default();
        let mut f = Fixture::prepare(temporary, kind, channel, recording.transport());
        f.issue();
        f.unread();
        f.app.receiver.install_launch_boundary_hook(
            ReceiverLaunchBoundary::Allocation,
            Box::new(|| panic!("interrupted handoff")),
        );
        let interrupted =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f.app.tick_receiver()));
        assert!(interrupted.is_err());
        assert!(f.app.receiver.is_cleanup_pending());
        assert_eq!(registrations(&f.app).len(), 1);
        drop(f.app);
        assert_eq!(recording.shutdowns(), 1);
        assert!(f.mine.leave().unwrap().is_empty());
    });
}

#[test]
fn staged_files_survive_close_and_a_failed_stop_until_the_fence_is_acknowledged() {
    use crate::server::receiver::{AttachmentRef, StagedAttachment};
    use crate::state::ReceiverConversationIdentity;
    use crate::tui::app_brain::tests::receiver_attachment_worker_support::ControlledAttachmentWorker;

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain.use_real_async_workers_for_test();
        app.receiver.record_intent(true);
        let db = Db::open(app.context.workspace()).unwrap();
        let mut inbound = receiver_job(&app, sms_actor(), Channel::Sms, "read local attachment");
        inbound.attachments.push(AttachmentRef {
            url: "https://media.example.test/issued".to_owned(),
            provider_id: None,
            content_type: Some("text/plain".to_owned()),
            filename: Some("issued.txt".to_owned()),
        });
        let identity = ReceiverConversationIdentity::sms(
            app.context.workspace().id(),
            inbound.actor.user_id().clone(),
        );
        let job = db.accept_receiver_job(&inbound, &identity).unwrap();
        let recording = TransportRecording::default();
        app.brain.replace_receiver_transport(recording.transport());
        let worker = ControlledAttachmentWorker::default();
        app.services
            .replace_receiver_attachment_runtime(Box::new(worker.clone()));
        app.tick_receiver();
        let inbox = app.context.workspace().paths().inbox_dir();
        std::fs::create_dir_all(&inbox).unwrap();
        let path = inbox.join("issued.txt");
        std::fs::write(&path, b"local fixture").unwrap();
        worker.complete(
            worker.stage(0),
            vec![StagedAttachment {
                source: inbound.attachments[0].url.clone(),
                path: Some(path.clone()),
                error: None,
            }],
        );
        app.tick_receiver();
        join_preparation(&mut app, false, false);
        app.tick_receiver();
        join_preparation(&mut app, true, false);
        let handle = app.brain.projected_handles()[0];
        let mut f = Fixture {
            app,
            mine,
            db,
            job,
            handle,
            clock: ReceiverClock::new(),
        };
        f.issue();
        f.unread();
        assert!(recording.launch_specs()[0].command.contains("issued.txt"));
        recording.fail_next_shutdown("unconfirmed");
        f.app.close_receiver_tab(f.handle);
        f.app.tick_receiver();
        f.assert_fenced();
        assert!(path.exists());
        f.drain();
        assert!(!path.exists());
    }
}
