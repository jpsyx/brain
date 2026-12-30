use super::*;
use fs2::FileExt as _;

struct PanicAfterEntry(Box<dyn AgentTransport>);
impl AgentTransport for PanicAfterEntry {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.0.spawn(spec)?;
        panic!("synthetic unwind after possible child start");
    }
    fn send(&mut self, input: InputSequence) -> Result<(), AgentError> {
        self.0.send(input)
    }
    fn snapshot(&self) -> String {
        self.0.snapshot()
    }
    fn is_alive(&self) -> bool {
        self.0.is_alive()
    }
    fn shutdown(&mut self) -> Result<(), AgentError> {
        self.0.shutdown()
    }
}

#[test]
fn failed_panicked_and_unread_canceled_spawns_keep_exact_custody_until_confirmed_stop() {
    for kind in AgentKind::ALL {
        for disposition in ["failure", "panic", "cancel"] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            if disposition == "failure" {
                recording.fail_next_spawn("synthetic partial spawn");
                recording.fail_next_shutdown("worker still live");
            }
            recording.fail_next_shutdown("UI retry still live");
            let transport = if disposition == "panic" {
                Box::new(PanicAfterEntry(recording.transport())) as Box<dyn AgentTransport>
            } else {
                recording.transport()
            };
            let settled = prepare(&mut app, transport);
            let token = token(&settled);
            let target = settled.target.clone();
            let handle = app.brain.projected_handles()[0];
            let bundle = bundle(&app);
            let nonce = owned_launches(&temporary)[0].launch_nonce.clone();
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);
            if disposition == "cancel" {
                app.close_session_target(CloseTarget::Tab(handle));
            }
            app.poll_pending_launches();
            assert!(app.brain.has_retained_failed(&target));
            assert!(app.brain.preflight_pending_launch(&target).is_err());
            assert_eq!(
                app.brain.active_phase(handle.tab),
                Some(AdmissionPhase::Closing)
            );
            assert!(!bundle.join("lifecycle/grant.json").exists());
            assert!(
                std::fs::File::open(bundle.join("owner.lock"))
                    .unwrap()
                    .try_lock_exclusive()
                    .is_err()
            );
            assert_eq!(owned_launches(&temporary)[0].launch_nonce, nonce);
            assert_retired(&app, &token);
            app.poll_pending_launches();
            assert!(app.brain.projected_handles().is_empty());
            assert!(!app.brain.has_retained_cleanups());
            assert!(!bundle.exists());
            assert!(owned_launches(&temporary).is_empty());
            assert!(
                app.brain
                    .take_pending_skill_token(SkillSessionKey::DailyTriage)
                    .is_none()
            );
            assert_eq!(recording.launch_specs().len(), 1);
            assert_eq!(
                recording.shutdowns(),
                if disposition == "failure" { 3 } else { 2 }
            );
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn abandoned_ready_handoff_returns_to_retained_cleanup_even_when_unwinding() {
    for kind in AgentKind::ALL {
        for panic in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            recording.fail_next_shutdown("still live");
            let settled = prepare(&mut app, recording.transport());
            let target = settled.target.clone();
            let token = token(&settled);
            let bundle = bundle(&app);
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let ready = app.next_skill_spawn(false).unwrap();
                assert!(!panic, "interrupted handoff");
                drop(ready);
            }));
            assert_eq!(result.is_err(), panic);
            app.poll_pending_launches();
            assert!(app.brain.has_retained_failed(&target));
            assert!(
                std::fs::File::open(bundle.join("owner.lock"))
                    .unwrap()
                    .try_lock_exclusive()
                    .is_err()
            );
            assert_retired(&app, &token);
            app.poll_pending_launches();
            assert_eq!(recording.shutdowns(), 2);
            assert!(!recording.transport().is_alive());
            assert!(!bundle.exists());
            assert!(app.brain.projected_handles().is_empty());
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn ordered_quit_retires_the_issued_slot_before_waiting_for_the_ownership_writer() {
    use crate::skill_session::signal::{PublishOutcome, done_path, record_done_authorized};

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let recording = TransportRecording::default();
        let settled = prepare(&mut app, recording.transport());
        let token = token(&settled);
        let workspace = Arc::clone(&app.context.command().workspace);
        let slot = done_path(&workspace, &token)
            .unwrap()
            .with_extension("slot");
        assert!(slot.exists());
        let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        app.dispatch_authorized_pending_launch(settled);
        let deadline = Instant::now() + Duration::from_secs(5);
        while !mine.record_locked_for_test() {
            assert!(Instant::now() < deadline, "spawn never reached ownership");
            std::thread::yield_now();
        }

        let (done, finished) = mpsc::channel();
        let release = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(1);
            while slot.exists() && Instant::now() < deadline {
                std::thread::yield_now();
            }
            let retired = !slot.exists();
            let late = record_done_authorized(&workspace, &token, None, &[]);
            let waited = finished.recv_timeout(Duration::from_millis(100));
            writer.execute_batch("ROLLBACK").unwrap();
            (retired, late, waited)
        });
        let errors = app.shutdown_agent_controllers();
        let _ = done.send(());
        let (retired, late, waited) = release.join().unwrap();

        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(waited, Err(mpsc::RecvTimeoutError::Timeout));
        assert!(recording.launch_specs().is_empty());
        assert!(!app.brain.has_pending_launches());
        assert!(!app.brain.has_retained_cleanups());
        assert!(app.brain.projected_handles().is_empty());
        assert!(mine.leave().unwrap().is_empty());
        assert_eq!(late.unwrap(), PublishOutcome::Ignored, "{kind:?}");
        assert!(
            retired,
            "{kind:?}: slot stayed live until the join returned"
        );
    }
}

#[test]
fn ordered_quit_joins_unread_workers_and_keeps_failed_stop_custody() {
    for kind in AgentKind::ALL {
        for failed in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            if failed {
                recording.fail_next_spawn("partial spawn");
                recording.fail_next_shutdown("worker still live");
                recording.fail_next_shutdown("quit still live");
            }
            let settled = prepare(&mut app, recording.transport());
            let target = settled.target.clone();
            let token = token(&settled);
            let bundle = bundle(&app);
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);
            let errors = app.shutdown_agent_controllers();
            assert_eq!(!errors.is_empty(), failed);
            assert_eq!(app.brain.has_retained_failed(&target), failed);
            assert_retired(&app, &token);
            if failed {
                assert!(
                    std::fs::File::open(bundle.join("owner.lock"))
                        .unwrap()
                        .try_lock_exclusive()
                        .is_err()
                );
                assert!(app.shutdown_agent_controllers().is_empty());
            }
            assert!(!bundle.exists());
            assert!(!app.brain.has_pending_launches());
            assert!(!app.brain.has_retained_cleanups());
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn teardown_before_runtime_assembly_drains_issued_or_abandoned_skill() {
    for kind in AgentKind::ALL {
        for abandoned in [false, true] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            let settled = prepare(&mut app, recording.transport());
            let target = settled.target.clone();
            let bundle = bundle(&app);
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);
            if abandoned {
                drop(app.next_skill_spawn(false).unwrap());
            }
            drop(app);
            assert_eq!(recording.shutdowns(), 1);
            assert!(!recording.transport().is_alive());
            assert!(!bundle.exists());
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}
