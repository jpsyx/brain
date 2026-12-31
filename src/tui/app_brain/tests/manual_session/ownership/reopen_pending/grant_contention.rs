use super::*;

#[test]
fn main_reopens_once_when_the_grant_lock_is_released_after_the_first_revocation_try() {
    reopen_after_grant_contention(false);
}

#[test]
fn main_reopens_once_when_the_grant_lock_is_released_after_the_second_revocation_try() {
    reopen_after_grant_contention(true);
}

fn reopen_after_grant_contention(second_revocation: bool) {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let old = TransportRecording::default();
        let first_stop = FirstStop::default();
        app.brain
            .replace_brain_transport(first_stop.transport(old.transport()));
        assert!(app.open_or_focus_brain(None));
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        app.brain.use_real_async_workers_for_test();
        old.set_alive(false);
        let held = HeldLock::default();
        let path = app.context.state_db_path().to_path_buf();
        if second_revocation {
            let held = held.clone();
            first_stop.run(move || held.hold(workspace_writer(&path)));
        } else {
            held.hold(workspace_writer(&path));
        }

        let accepted = held.while_held(&mut app, |app| {
            let accepted = app.open_or_focus_brain(Some(PROMPT));
            for _ in 0..3 {
                app.poll_pending_launches();
            }
            assert!(app.brain.has_retained_cleanups(), "{kind:?}");
            assert!(app.brain.is_main_closing(), "{kind:?}");
            assert!(replacement.launch_specs().is_empty(), "{kind:?}");
            assert_eq!(old.shutdowns(), usize::from(second_revocation), "{kind:?}");
            assert_eq!(app.status.error(), None, "{kind:?}");
            accepted
        });

        settle(&mut app);
        assert!(accepted, "{kind:?}: contention rejected the reopen");
        assert_eq!(replacement.launch_specs().len(), 1, "{kind:?}");
        assert!(replacement.launch_specs()[0].command.contains(PROMPT));
        assert_eq!(old.shutdowns(), 1, "{kind:?}");
        assert!(old.inputs().is_empty());
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}
