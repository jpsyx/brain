use super::*;
use crate::tui::state::PendingLaunchTarget;
use fs2::FileExt as _;

struct PanicAfterTransportEntry(Box<dyn AgentTransport>);

impl AgentTransport for PanicAfterTransportEntry {
    fn spawn(&mut self, spec: &LaunchSpec) -> Result<(), AgentError> {
        self.0.spawn(spec)?;
        panic!("test panic after possible child start");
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
fn panic_after_transport_entry_holds_the_original_bundle_lease_and_registration_until_stop() {
    unadopted_after_entry(true);
}

#[test]
fn close_after_worker_success_rejects_adoption_and_releases_only_after_confirmed_stop() {
    unadopted_after_entry(false);
}

pub(super) fn wait_until_unread(app: &App, target: &PendingLaunchTarget) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app.brain.issued_worker_finished_for_test(target) {
        assert!(Instant::now() < deadline, "issued worker did not finish");
        std::thread::yield_now();
    }
}

fn unadopted_after_entry(panicking: bool) {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            recording.fail_next_shutdown("group still live");
            let transport: Box<dyn AgentTransport> = if panicking {
                Box::new(PanicAfterTransportEntry(recording.transport()))
            } else {
                recording.transport()
            };
            let settled = prepare(&mut app, main, transport);
            let target = settled.target.clone();
            let handle = app.brain.projected_handles()[0];
            let nonce = owned_launches(&temporary)[0].launch_nonce.clone();
            let launches = app.context.workspace().paths().launches_dir();
            let bundle = std::fs::read_dir(launches)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();
            app.dispatch_authorized_pending_launch(settled);
            wait_until_unread(&app, &target);
            assert_eq!(recording.launch_specs().len(), 1);
            assert!(app.brain.active_controller(handle.tab).is_none());
            if !panicking {
                assert!(bundle.join("lifecycle/grant.json").exists());
                app.close_session_target(CloseTarget::Tab(handle));
            }

            app.poll_pending_launches();
            assert!(app.brain.active_controller(handle.tab).is_none());
            assert_eq!(recording.shutdowns(), 1);
            assert!(app.brain.has_retained_failed(&target));
            assert!(app.brain.preflight_pending_launch(&target).is_err());
            let lock =
                std::fs::File::open(bundle.join("owner.lock")).expect("possible child lost bundle");
            assert!(lock.try_lock_exclusive().is_err());
            assert!(!bundle.join("lifecycle/grant.json").exists());
            assert_eq!(owned_launches(&temporary)[0].launch_nonce, nonce);
            assert_eq!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .len(),
                1
            );

            app.poll_pending_launches();
            assert_eq!(recording.shutdowns(), 2);
            assert_eq!(recording.launch_specs().len(), 1);
            assert!(!app.brain.has_retained_failed(&target));
            assert!(!bundle.exists());
            assert!(
                owned_launches(&temporary).is_empty(),
                "unadopted spawn left a reservation or live claim"
            );
            assert!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .is_empty()
            );
            assert!(app.brain.projected_handles().is_empty());
            assert_eq!(app.status.error().is_some(), panicking);
            assert!(mine.leave().unwrap().is_empty());
        }
    }
}

#[test]
fn quit_drains_an_issued_wait_before_releasing_registrations() {
    for main in [true, false] {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, AgentKind::Claude);
        let recording = TransportRecording::default();
        let settled = prepare(&mut app, main, recording.transport());
        let writer = rusqlite::Connection::open(&mine.record_file().path).unwrap();
        writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
        app.dispatch_authorized_pending_launch(settled);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !mine.record_locked_for_test() {
            assert!(Instant::now() < deadline, "spawn never reached ownership");
            std::thread::yield_now();
        }
        let (done, finished) = mpsc::channel();
        let release = std::thread::spawn(move || {
            let waited = finished.recv_timeout(Duration::from_millis(250)).is_err();
            writer.execute_batch("ROLLBACK").unwrap();
            waited
        });
        let errors = app.shutdown_agent_controllers();
        let _ = done.send(());
        assert!(release.join().unwrap());
        assert!(errors.is_empty(), "{errors:?}");
        assert!(recording.launch_specs().is_empty());
        assert!(!app.brain.has_pending_launches());
        assert!(!app.brain.has_retained_cleanups());
        app.release_manual_session_locks().unwrap();
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn quit_collects_unread_success_and_retains_unconfirmed_partial_spawn_without_releasing_the_lock() {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            for failed in [true, false] {
                let temporary = tempfile::tempdir().unwrap();
                let (mut app, mine) = test_app_with_ownership(&temporary, kind);
                let recording = TransportRecording::default();
                if failed {
                    recording.fail_next_spawn("after partial start");
                    recording.fail_next_shutdown("worker stop failed");
                    recording.fail_next_shutdown("final stop failed");
                }
                let settled = prepare(&mut app, main, recording.transport());
                let target = settled.target.clone();
                app.dispatch_authorized_pending_launch(settled);
                wait_until_unread(&app, &target);
                let errors = app.shutdown_agent_controllers();
                assert_eq!(!errors.is_empty(), failed);
                assert_eq!(app.brain.has_retained_failed(&target), failed);
                app.release_manual_session_locks().unwrap();
                if failed {
                    assert_eq!(owned_launches(&temporary).len(), 1);
                    let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
                    let locks: usize = db
                        .query_row(
                            "SELECT COUNT(*) FROM brain_sessions WHERE locked_pid IS NOT NULL",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(locks, 1);
                    assert!(app.shutdown_agent_controllers().is_empty());
                }
                assert_eq!(recording.launch_specs().len(), 1);
                assert_eq!(recording.shutdowns(), if failed { 3 } else { 1 });
                assert!(mine.leave().unwrap().is_empty());
                assert!(owned_launches(&temporary).is_empty());
            }
        }
    }
}
