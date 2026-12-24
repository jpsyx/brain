use super::*;

#[test]
fn group_a_b2_additional_close_failing_shutdown_retains_closing_blocks_input_and_retries() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let atlas = TransportRecording::default();
    atlas.fail_next_shutdown("stuck additional child");
    app.brain.replace_manual_transport(atlas.transport());
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);
    let manual_id = app.brain.manual_session_id(tab).expect("id").clone();

    app.close_manual_session(tab);
    assert_eq!(
        app.brain.active_phase(BrainTab::Session(tab)),
        Some(AdmissionPhase::Closing),
        "failed shutdown in close_manual_session must mark tab Closing"
    );
    assert!(
        app.brain
            .has_retained_failed(&PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned()
            ))
    );
    // PTY input is blocked while Closing.
    crate::tui::handlers::handle_session_tab_key(
        &mut app,
        &KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        false,
    );
    assert!(
        atlas.inputs().is_empty(),
        "Closing Additional tab must block PTY sends"
    );
    assert!(lock_pid_for_instance(&state_db, manual_id.as_str()).is_some());

    // Drain retries shutdown -> succeeds -> deletes DB row & removes tab.
    let errs = app.drain_retained_failed_controllers();
    assert!(errs.is_empty(), "expected clean settlement, got {errs:?}");
    assert_eq!(atlas.shutdowns(), 2);
    assert!(!app.brain.any_panel_visible());
    assert!(app.services.manual_sessions(&scope).unwrap().is_empty());
    assert_eq!(lock_pid_for_instance(&state_db, manual_id.as_str()), None);
}

#[test]
fn group_a_b2_additional_close_db_delete_error_retains_closing_and_retries() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let atlas = TransportRecording::default();
    app.brain.replace_manual_transport(atlas.transport());
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);

    let conn = rusqlite::Connection::open(&state_db).expect("open db");
    conn.execute_batch(
        "CREATE TRIGGER fail_close_del BEFORE DELETE ON manual_sessions
         BEGIN SELECT RAISE(ABORT, 'transient close delete error'); END;",
    )
    .expect("install trigger");

    app.close_manual_session(tab);
    assert_eq!(
        app.brain.active_phase(BrainTab::Session(tab)),
        Some(AdmissionPhase::Closing)
    );
    assert!(app.brain.has_retained_cleanups());
    assert!(!app.shutdown_agent_controllers().is_empty());

    conn.execute_batch("DROP TRIGGER fail_close_del;")
        .expect("drop trigger");
    app.poll_pending_launches();
    assert!(!app.brain.has_retained_cleanups());
    assert!(!app.brain.any_panel_visible());
    assert!(app.services.manual_sessions(&scope).unwrap().is_empty());
}

#[test]
fn group_a_b2_bulk_preserve_additional_shutdown_and_db_release_errors_retain_closing_and_preserve_row()
{
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let atlas = TransportRecording::default();
    atlas.fail_next_shutdown("stuck preserve child");
    app.brain.replace_manual_transport(atlas.transport());
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);
    let manual_id = app.brain.manual_session_id(tab).expect("id").clone();

    app.preserve_all_manual_sessions();
    assert_eq!(
        app.brain.active_phase(BrainTab::Session(tab)),
        Some(AdmissionPhase::Closing),
        "preserve_all_manual_sessions failed shutdown must mark tab Closing"
    );
    assert!(
        app.brain
            .has_retained_failed(&PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned()
            ))
    );
    assert_eq!(app.manual_set_intent(), ManualSetIntent::Preserve);
    assert!(lock_pid_for_instance(&state_db, manual_id.as_str()).is_some());

    // Inject DB release failure for next tick so shutdown succeeds while DB release retries.
    let conn = rusqlite::Connection::open(&state_db).expect("open db");
    conn.execute_batch(
        "CREATE TRIGGER fail_preserve_rel BEFORE UPDATE OF locked_pid ON brain_sessions
         BEGIN SELECT RAISE(ABORT, 'transient preserve release error'); END;",
    )
    .expect("install trigger");

    let errs = app.drain_retained_failed_controllers();
    assert_eq!(errs.len(), 1);
    assert_eq!(
        app.brain.active_phase(BrainTab::Session(tab)),
        Some(AdmissionPhase::Closing)
    );
    assert!(app.brain.has_retained_cleanups());

    conn.execute_batch("DROP TRIGGER fail_preserve_rel;")
        .expect("drop trigger");
    app.poll_pending_launches();
    assert!(!app.brain.has_retained_cleanups());
    assert!(!app.brain.any_panel_visible());
    assert_eq!(
        app.services.manual_sessions(&scope).unwrap().len(),
        1,
        "preserve_all_manual_sessions must preserve the saved DB record"
    );
    assert_eq!(
        lock_pid_for_instance(&state_db, manual_id.as_str()),
        None,
        "preserve_all_manual_sessions settlement must unlock the preserved session"
    );
}

#[test]
fn group_a_b2_failed_additional_startup_shutdown_error_retains_closing_and_retries() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);
    let _clock = test_clock(&mut app);

    let atlas = TransportRecording::default();
    atlas.fail_next_shutdown("stuck early-exit child");
    app.brain.replace_manual_transport(atlas.transport());
    app.start_manual_session(name("Atlas"));
    let tab = active_additional(&app);
    let manual_id = app.brain.manual_session_id(tab).expect("id").clone();

    // Trigger early exit during startup grace window.
    atlas.set_alive(false);
    app.tick_manual_sessions();

    assert_eq!(
        app.brain.active_phase(BrainTab::Session(tab)),
        Some(AdmissionPhase::Closing),
        "retain_failed_manual_startup failed shutdown must mark tab Closing"
    );
    assert!(
        app.brain
            .has_retained_failed(&PendingLaunchTarget::Additional(
                manual_id.as_str().to_owned()
            ))
    );
    assert!(lock_pid_for_instance(&state_db, manual_id.as_str()).is_some());

    // Next drain confirms shutdown, releases lock, keeps saved record intact.
    let errs = app.drain_retained_failed_controllers();
    assert!(errs.is_empty(), "expected clean settlement, got {errs:?}");
    assert!(!app.brain.has_retained_cleanups());
    assert_eq!(lock_pid_for_instance(&state_db, manual_id.as_str()), None);
    assert_eq!(app.services.manual_sessions(&scope).unwrap().len(), 1);
}
