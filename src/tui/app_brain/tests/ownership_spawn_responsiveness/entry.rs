use super::*;
use crate::tui::app_manual_session::MainHistoryState;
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
fn cancel_during_transport_retains_custody_and_closes_fresh_main_without_recency_adoption() {
    for kind in AgentKind::ALL {
        for main in [true, false] {
            let temporary = tempfile::tempdir().unwrap();
            let (mut app, mine) = test_app_with_ownership(&temporary, kind);
            let recording = TransportRecording::default();
            recording.fail_next_shutdown("group still live");
            recording.fail_next_shutdown("group still live on first UI retry");
            let (entered, entry) = mpsc::channel();
            let (release, held) = mpsc::channel();
            let settled = prepare(
                &mut app,
                main,
                Box::new(HeldTransport {
                    inner: recording.transport(),
                    entered,
                    release: held,
                }),
            );
            let target = settled.target.clone();
            let handle = app.brain.projected_handles()[0];
            app.dispatch_authorized_pending_launch(settled);
            entry.recv_timeout(Duration::from_secs(5)).unwrap();
            let bundle = std::fs::read_dir(app.context.workspace().paths().launches_dir())
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .path();

            app.close_session_target(CloseTarget::Tab(handle));
            app.poll_pending_launches();
            app.focus_tasks();
            crate::tui::event_loop::update_application(
                &mut app,
                &crossterm::event::Event::Key(crossterm::event::KeyEvent::new(
                    KeyCode::Char('/'),
                    crossterm::event::KeyModifiers::NONE,
                )),
            );
            let during = (
                app.tasks.is_searching(),
                app.brain.active_phase(handle.tab),
                app.brain.preflight_pending_launch(&target).is_err(),
                recording.shutdowns(),
                bundle.join("lifecycle/grant.json").exists(),
            );
            release.send(()).unwrap();
            custody::wait_until_unread(&app, &target);
            app.poll_pending_launches();
            let owner_lock = std::fs::File::open(bundle.join("owner.lock")).unwrap();
            assert!(owner_lock.try_lock_exclusive().is_err());
            assert!(app.brain.has_retained_failed(&target));
            assert!(!bundle.join("lifecycle/grant.json").exists());
            assert!(app.brain.active_controller(handle.tab).is_none());
            assert_eq!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .len(),
                1
            );

            app.poll_pending_launches();
            assert_eq!(during, (true, Some(AdmissionPhase::Closing), true, 0, true));
            assert_eq!(recording.shutdowns(), 3);
            assert_eq!(recording.launch_specs().len(), 1);
            assert!(app.brain.projected_handles().is_empty());
            assert!(!app.brain.has_retained_cleanups());
            assert!(
                app.services
                    .manual_sessions(&app.manual_session_scope())
                    .unwrap()
                    .is_empty()
            );
            assert!(!bundle.exists());
            assert!(mine.leave().unwrap().is_empty());
            if main {
                assert!(
                    matches!(app.brain.main_history(), MainHistoryState::ClosedUnbound),
                    "{kind:?}: canceled unbound Main can still adopt unrelated recency"
                );
            }
        }
    }
}
