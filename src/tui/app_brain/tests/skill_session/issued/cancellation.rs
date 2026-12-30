use super::*;
use fs2::FileExt as _;

struct HeldTransport {
    inner: Box<dyn AgentTransport>,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl AgentTransport for HeldTransport {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.inner.spawn(spec)?;
        self.entered.send(()).unwrap();
        self.release.recv_timeout(Duration::from_secs(5)).unwrap();
        Ok(())
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.inner.send(input)
    }
    fn snapshot(&self) -> String {
        self.inner.snapshot()
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.inner.shutdown()
    }
}

#[test]
fn cancel_before_transport_entry_keeps_closing_admission_until_worker_settles() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        let settled = prepare(&mut app, recording.transport());
        let token = token(&settled);
        let handle = app.brain.projected_handles()[0];
        let target = settled.target.clone();
        let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        app.dispatch_authorized_pending_launch(settled);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mine.record_locked_for_test() {
            assert!(Instant::now() < deadline, "spawn did not enter ownership");
            std::thread::yield_now();
        }
        app.close_session_target(CloseTarget::Tab(handle));
        assert_retired(&app, &token);
        search(&mut app);
        let phase = app.brain.active_phase(handle.tab);
        let duplicate = app.brain.preflight_pending_launch(&target).is_err();
        writer.execute_batch("ROLLBACK").unwrap();
        app.drain_pending_launches_for_test();
        assert!(recording.launch_specs().is_empty());
        assert!(app.brain.projected_handles().is_empty());
        assert!(
            app.brain
                .take_pending_skill_token(SkillSessionKey::DailyTriage)
                .is_none()
        );
        assert!(
            crate::skill_session::signal::read_signal(app.context.workspace(), &token).is_none()
        );
        assert!(mine.leave().unwrap().is_empty());
        assert_eq!(phase, Some(AdmissionPhase::Closing));
        assert!(duplicate);
    }
}

#[test]
fn cancel_during_transport_entry_retains_exact_bundle_and_blocks_duplicate_until_stop() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        recording.fail_next_shutdown("worker still live");
        recording.fail_next_shutdown("UI retry still live");
        let (entered, entry) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let settled = prepare(
            &mut app,
            Box::new(HeldTransport {
                inner: recording.transport(),
                entered,
                release: held,
            }),
        );
        let token = token(&settled);
        let target = settled.target.clone();
        let handle = app.brain.projected_handles()[0];
        let bundle = bundle(&app);
        app.dispatch_authorized_pending_launch(settled);
        entry.recv_timeout(Duration::from_secs(5)).unwrap();
        app.close_session_target(CloseTarget::Tab(handle));
        assert_retired(&app, &token);
        app.poll_pending_launches();
        search(&mut app);
        let phase = app.brain.active_phase(handle.tab);
        let duplicate = app.brain.preflight_pending_launch(&target).is_err();
        let shutdowns = recording.shutdowns();
        release.send(()).unwrap();
        wait_until_unread(&app, &target);
        app.poll_pending_launches();
        assert!(app.brain.has_retained_failed(&target));
        assert!(app.brain.preflight_pending_launch(&target).is_err());
        assert!(!bundle.join("lifecycle/grant.json").exists());
        let lock = std::fs::File::open(bundle.join("owner.lock")).unwrap();
        assert!(lock.try_lock_exclusive().is_err());
        assert_eq!(owned_launches(&temporary).len(), 1);
        assert!(
            crate::skill_session::signal::read_signal(app.context.workspace(), &token).is_none()
        );
        app.poll_pending_launches();
        assert_eq!(recording.shutdowns(), 3);
        assert_eq!(recording.launch_specs().len(), 1);
        assert!(app.brain.projected_handles().is_empty());
        assert!(!bundle.exists());
        assert!(
            app.brain
                .take_pending_skill_token(SkillSessionKey::DailyTriage)
                .is_none()
        );
        assert!(mine.leave().unwrap().is_empty());
        assert_eq!(phase, Some(AdmissionPhase::Closing));
        assert!(duplicate);
        assert_eq!(shutdowns, 0);
    }
}
