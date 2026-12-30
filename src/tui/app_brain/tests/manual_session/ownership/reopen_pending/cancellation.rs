use super::*;

#[derive(Clone, Copy, Debug)]
enum Change {
    Close,
    BulkClose,
    Quit,
    Supersede,
    ChangedNonce,
    StopError,
    WorkspaceError,
}

#[test]
fn explicit_close_cancels_only_the_pending_main_reopen() {
    cancel_reopen(Change::Close);
}

#[test]
fn bulk_close_cancels_the_pending_main_reopen() {
    cancel_reopen(Change::BulkClose);
}

#[test]
fn quit_cancels_the_pending_main_reopen_before_waiting_shutdown() {
    cancel_reopen(Change::Quit);
}

#[test]
fn superseded_admission_discards_the_pending_main_reopen() {
    cancel_reopen(Change::Supersede);
}

#[test]
fn changed_retirement_nonce_discards_the_pending_main_reopen() {
    cancel_reopen(Change::ChangedNonce);
}

#[test]
fn later_transport_error_aborts_the_pending_main_reopen() {
    cancel_reopen(Change::StopError);
}

#[test]
fn later_workspace_error_aborts_the_pending_main_reopen() {
    cancel_reopen(Change::WorkspaceError);
}

fn cancel_reopen(change: Change) {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let old = TransportRecording::default();
        app.brain.replace_brain_transport(old.transport());
        assert!(app.open_or_focus_brain(None));
        old.set_alive(false);
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        app.brain.use_real_async_workers_for_test();
        let accepted = while_busy(&mine, false, || {
            let accepted = app.open_or_focus_brain(Some(PROMPT));
            assert!(app.brain.is_main_closing());
            next_search_key(&mut app);
            accepted
        });
        let mut newer = None;
        match change {
            Change::Close => {
                assert!(!app.close_main_session());
            }
            Change::BulkClose => app.preserve_all_manual_sessions(),
            Change::Quit => assert!(app.shutdown_agent_controllers().is_empty()),
            Change::Supersede => {
                let handle = app
                    .brain
                    .admissions_mut()
                    .advance_main_generation()
                    .unwrap();
                app.brain.admissions_mut().mark_live(handle).unwrap();
                newer = Some(handle);
            }
            Change::ChangedNonce => {
                let mut retirement = app.brain.take_deferred_main_retire().unwrap();
                retirement.ownership_nonce = Some(uuid::Uuid::new_v4().to_string());
                app.brain.set_deferred_main_retire(retirement);
            }
            Change::StopError => {
                old.fail_next_shutdown("real transport stop failed");
                assert!(!app.drain_retained_failed_controllers().is_empty());
                assert!(app.brain.has_retained_cleanups());
            }
            Change::WorkspaceError => {
                let db = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
                db.execute_batch("ALTER TABLE manual_sessions RENAME TO saved_manual_sessions")
                    .unwrap();
                assert!(!app.drain_retained_failed_controllers().is_empty());
                assert!(app.brain.has_retained_cleanups());
                db.execute_batch("ALTER TABLE saved_manual_sessions RENAME TO manual_sessions")
                    .unwrap();
            }
        }
        settle(&mut app);
        for _ in 0..3 {
            app.poll_pending_launches();
        }
        assert!(
            replacement.launch_specs().is_empty(),
            "{kind:?}, {change:?}"
        );
        if let Some(handle) = newer {
            assert_eq!(
                app.brain.admissions().handle_for_tab(BrainTab::Main),
                Some(handle)
            );
        }
        assert!(old.inputs().is_empty());
        assert!(!app.brain.has_retained_cleanups());
        assert!(
            accepted,
            "{kind:?}, {change:?}: no accepted continuation was exercised"
        );
        assert!(app.shutdown_agent_controllers().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn closing_main_without_an_explicit_reopen_does_not_queue_later_requests() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        app.brain
            .replace_brain_transport(TransportRecording::default().transport());
        assert!(app.open_or_focus_brain(None));
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        while_busy(&mine, false, || {
            assert!(!app.close_main_session());
            assert!(!app.open_or_focus_brain(Some(PROMPT)));
            next_search_key(&mut app);
            false
        });
        settle(&mut app);
        assert!(replacement.launch_specs().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}

#[test]
fn genuine_stop_failure_without_ownership_contention_keeps_earlier_abort_behavior() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().unwrap();
        let (mut app, mine) = test_app_with_ownership(&temporary, kind);
        let old = TransportRecording::default();
        app.brain.replace_brain_transport(old.transport());
        assert!(app.open_or_focus_brain(None));
        old.set_alive(false);
        old.fail_next_shutdown("real transport stop failed");
        let replacement = TransportRecording::default();
        app.brain.replace_brain_transport(replacement.transport());
        assert!(!app.open_or_focus_brain(Some(PROMPT)));
        settle(&mut app);
        assert!(replacement.launch_specs().is_empty());
        assert!(old.inputs().is_empty());
        assert!(mine.leave().unwrap().is_empty());
    }
}
