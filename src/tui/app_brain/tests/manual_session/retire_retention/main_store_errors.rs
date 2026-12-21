use super::*;

#[test]
fn group_a_b2_transient_manual_sessions_error_in_grace_window_does_not_reclassify_explicit_close() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);
    let _clock = test_clock(&mut app);

    let main_transport = TransportRecording::default();
    app.brain.replace_brain_transport(main_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main session");

    // Break manual_sessions lookup while still inside the 5s SessionStartup::Starting grace window.
    let conn = rusqlite::Connection::open(&state_db).expect("open db");
    conn.execute_batch("ALTER TABLE manual_sessions RENAME TO manual_sessions_bak;")
        .expect("rename manual_sessions");

    assert!(
        !app.close_main_session(),
        "ExplicitClose must return false when manual_sessions lookup fails"
    );
    assert_eq!(main_transport.shutdowns(), 1);
    assert!(
        app.brain.main_controller().is_none(),
        "stopped Main controller must be detached before finalize_main_retirement so Stage 1 cannot reclassify it"
    );
    assert!(app.brain.is_main_closing());
    assert!(app.brain.has_retained_cleanups());

    // Simulate next tick Stage 1 (tick_manual_sessions -> close_exited_brain_panel) BEFORE
    // poll_pending_launches, while DB is still broken AND after DB recovers:
    // MUST NOT reclassify ExplicitClose into StartupFailed or call shutdown() twice.
    app.tick_manual_sessions();
    assert_eq!(
        main_transport.shutdowns(),
        1,
        "Stage 1 must NOT call shutdown() a second time on the already-stopped controller"
    );
    assert!(app.brain.is_main_closing());

    // Repeat Ctrl+X while still broken must stay Closing (never delete Closing admission).
    assert!(!app.close_main_session());
    assert!(app.brain.is_main_closing());
    assert!(app.brain.main_admitted());

    // Reopen Ctrl+M must remain blocked while Closing.
    app.focus_or_reopen_main_session();
    assert!(
        matches!(
            app.status.flash(),
            Some(FlashKind::Info(msg)) if msg == "Main is still closing. Retry when it finishes."
        ),
        "expected MAIN_STILL_CLOSING flash"
    );
    assert!(
        app.brain
            .preflight_pending_launch(&PendingLaunchTarget::Main)
            .is_err()
    );

    // Unresolved deferred retirement must cause shutdown_agent_controllers to return an error.
    let shutdown_errs = app.shutdown_agent_controllers();
    assert!(
        !shutdown_errs.is_empty(),
        "unresolved deferred Main retirement must report an error on shutdown"
    );
    assert_eq!(main_transport.shutdowns(), 1);

    // Restore manual_sessions and run Stage 1 (tick_manual_sessions) THEN Stage 3 (poll_pending_launches):
    // Stage 1 must NOT release Main's lock as StartupFailed; Stage 3 must reserve Main cleanly.
    conn.execute_batch("ALTER TABLE manual_sessions_bak RENAME TO manual_sessions;")
        .expect("restore manual_sessions");
    app.tick_manual_sessions();
    app.poll_pending_launches();

    assert!(!app.brain.is_main_closing());
    assert!(!app.brain.has_retained_cleanups());
    assert!(!app.brain.main_admitted());
    assert!(
        matches!(app.brain.main_history(), MainHistoryState::Reserved(_)),
        "ExplicitClose must settle into Reserved, NOT StartupFailed or ClosedUnbound: {:?}",
        app.brain.main_history()
    );
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound),
        "ExplicitClose reservation must keep Main's SQLite lock intact"
    );
}

#[test]
fn group_a_b2_transient_locked_session_error_does_not_downgrade_bound_main_to_closed_unbound() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let main_transport = TransportRecording::default();
    app.brain.replace_brain_transport(main_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main session");

    // Break brain_sessions lookup so locked_session_for_instance hits a SQLite error
    // while manual_sessions still succeeds (Path A `.ok()` swallowing bug).
    let conn = rusqlite::Connection::open(&state_db).expect("open db");
    conn.execute_batch("ALTER TABLE brain_sessions RENAME TO brain_sessions_bak;")
        .expect("rename brain_sessions");

    assert!(
        !app.close_main_session(),
        "transient SQLite error in locked_session_for_instance MUST keep Main Closing instead of succeeding"
    );
    assert!(app.brain.is_main_closing());
    assert!(
        !matches!(app.brain.main_history(), MainHistoryState::ClosedUnbound),
        "bound Main MUST NOT downgrade to ClosedUnbound on locked_session_for_instance error"
    );
    assert!(app.brain.has_retained_cleanups());

    // TuiRuntime::shutdown() must fail while brain_sessions lookup remains broken.
    let shutdown_errs = app.shutdown_agent_controllers();
    assert!(!shutdown_errs.is_empty());

    // Restore brain_sessions -> retry settles cleanly into Reserved with exact lock preserved.
    conn.execute_batch("ALTER TABLE brain_sessions_bak RENAME TO brain_sessions;")
        .expect("restore brain_sessions");
    app.poll_pending_launches();

    assert!(!app.brain.is_main_closing());
    assert!(!app.brain.has_retained_cleanups());
    match app.brain.main_history() {
        MainHistoryState::Reserved(reservation) => {
            assert_eq!(reservation.record.agent_session.as_str(), bound);
        }
        other => panic!("expected Reserved after recovery, got {other:?}"),
    }
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound)
    );
}

#[test]
fn group_a_b2_transient_release_error_during_startup_failed_and_retry_fresh_stays_closing() {
    for reason in [MainRetireReason::StartupFailed, MainRetireReason::RetryFresh] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, scope, state_db) = open_claude_app(&temporary);

        let main_transport = TransportRecording::default();
        app.brain.replace_brain_transport(main_transport.transport());
        assert!(app.open_or_focus_brain(None));
        let bound = app
            .services
            .locked_session_for_instance(app.brain.instance(), &scope)
            .expect("bound main session");

        let conn = rusqlite::Connection::open(&state_db).expect("open db");
        conn.execute_batch(
            "CREATE TRIGGER fail_main_release BEFORE UPDATE OF locked_pid ON brain_sessions
             BEGIN SELECT RAISE(ABORT, 'injected release failure'); END;",
        )
        .expect("install release failure trigger");

        assert!(
            !app.retire_main_session(reason),
            "{reason:?}: release_manual_session failure must return false"
        );
        assert!(app.brain.is_main_closing());
        assert!(app.brain.main_controller().is_none());
        assert!(app.brain.has_retained_cleanups());
        assert_eq!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope),
            Some(bound.clone())
        );

        // Repeat Ctrl+X while release is still failing must stay Closing and never leak lock.
        assert!(!app.close_main_session());
        assert!(app.brain.is_main_closing());
        assert!(!app.shutdown_agent_controllers().is_empty());

        // Drop trigger -> next poll_pending_launches releases lock and settles Closing admission.
        conn.execute_batch("DROP TRIGGER fail_main_release;")
            .expect("drop trigger");
        app.poll_pending_launches();
        assert!(!app.brain.is_main_closing());
        assert!(!app.brain.has_retained_cleanups());
        assert!(!app.brain.main_admitted());
        assert_eq!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope),
            None,
            "{reason:?}: lock must be released once SQLite recovers"
        );
    }
}

#[test]
fn cross_group_retire_path_b_repeat_ctrl_x_and_ctrl_m_never_clobbers_reopened_main() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let first_transport = TransportRecording::default();
    first_transport.fail_next_shutdown("initial stuck child");
    app.brain
        .replace_brain_transport(first_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main session");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);

    // Step 1: Initial close fails shutdown -> controller detached into retained_failed,
    // deferred_main_retire armed, Main stays Closing.
    assert!(!app.close_main_session());
    assert!(app.brain.is_main_closing());
    assert!(app.brain.has_retained_failed(&PendingLaunchTarget::Main));

    // Step 2: Break manual_sessions BEFORE drain so shutdown succeeds in drain,
    // retained_failed becomes empty, and finalize_main_retirement fails ONCE on SQLite.
    let conn = rusqlite::Connection::open(&state_db).expect("open db");
    conn.execute_batch("ALTER TABLE manual_sessions RENAME TO manual_sessions_bak;")
        .expect("rename manual_sessions");

    let drain_errs = app.drain_retained_failed_controllers();
    assert_eq!(
        drain_errs.len(),
        1,
        "drain_retained_failed_controllers must attempt finalize_main_retirement ONCE per tick, not twice: {drain_errs:?}"
    );
    assert_eq!(first_transport.shutdowns(), 2);
    assert!(!app.brain.has_retained_failed(&PendingLaunchTarget::Main));
    assert!(app.brain.main_controller().is_none());
    assert!(app.brain.is_main_closing());
    assert!(app.brain.has_retained_cleanups());

    // Step 3 (Path B repeat Ctrl+X): pressing Ctrl+X while deferred_main_retire is armed
    // and retained_failed is empty MUST NOT delete the Closing admission or return true.
    assert!(
        !app.close_main_session(),
        "Path B repeat Ctrl+X must retry finalize_main_retirement and remain Closing on DB failure"
    );
    assert!(
        app.brain.is_main_closing(),
        "Path B repeat Ctrl+X must preserve Main's Closing admission"
    );
    assert!(app.brain.main_admitted());

    // Step 4 (Ctrl+M while Closing): must refuse reopen while deferred_main_retire is pending.
    let blocked_reopen = TransportRecording::default();
    app.brain
        .replace_brain_transport(blocked_reopen.transport());
    app.focus_or_reopen_main_session();
    assert_eq!(
        blocked_reopen.launch_specs().len(),
        0,
        "Ctrl+M must NOT launch Main while deferred_main_retire is pending"
    );
    assert!(
        app.brain
            .preflight_pending_launch(&PendingLaunchTarget::Main)
            .is_err(),
        "preflight_pending_launch must block Main while deferred_main_retire is armed"
    );

    // Step 5: Restore SQLite -> next poll settles Main cleanly into Reserved ->
    // Ctrl+M reopens Main cleanly -> subsequent poll MUST NOT clobber the reopened Main.
    conn.execute_batch("ALTER TABLE manual_sessions_bak RENAME TO manual_sessions;")
        .expect("restore manual_sessions");
    app.poll_pending_launches();
    assert!(!app.brain.is_main_closing());
    assert!(!app.brain.has_retained_cleanups());
    assert!(matches!(
        app.brain.main_history(),
        MainHistoryState::Reserved(_)
    ));

    app.focus_or_reopen_main_session();
    assert_eq!(blocked_reopen.launch_specs().len(), 1);
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert!(app.brain.main_controller().is_some());

    // Subsequent tick must NOT clobber the reopened Main session.
    app.poll_pending_launches();
    assert!(
        app.brain.main_controller().is_some(),
        "reopened Main must survive subsequent ticks without stale deferred_main_retire clobbering"
    );
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(blocked_reopen.shutdowns(), 0);
}
