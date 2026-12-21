use super::*;

#[test]
fn group_a_b2_failed_main_shutdown_retains_closing_and_settles_to_reserved_with_neighbor_repair() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, _) = open_claude_app(&temporary);

    let main_transport = TransportRecording::default();
    main_transport.fail_next_shutdown("simulated stuck main child");
    app.brain.replace_brain_transport(main_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let main_gen = app
        .brain
        .admissions()
        .find_by_tab(BrainTab::Main)
        .expect("main admission")
        .handle
        .generation;
    assert!(main_gen > 0);
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main session");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);

    // Open an Additional tab beside Main and re-select Main so neighbor repair is tested.
    let atlas_transport = TransportRecording::default();
    app.brain
        .replace_manual_transport(atlas_transport.transport());
    app.start_manual_session(name("Atlas"));
    let atlas_tab = active_additional(&app);
    assert!(app.select_brain_tab(BrainTab::Main));
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));

    // Explicit close fails shutdown -> Main stays Closing, ManualSetIntent stays Preserve,
    // Ctrl+M is refused with MAIN_STILL_CLOSING, and preflight rejects relaunch.
    assert!(!app.close_main_session());
    assert!(app.brain.is_main_closing());
    assert!(app.brain.has_retained_failed(&PendingLaunchTarget::Main));
    assert_eq!(app.manual_set_intent(), ManualSetIntent::Preserve);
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
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound.clone())
    );

    // Next drain stops Main cleanly and settles into Reserved with real retired_generation
    // and neighbor tab selection repaired to Atlas.
    let errs = app.drain_retained_failed_controllers();
    assert!(errs.is_empty(), "expected clean settlement, got {errs:?}");
    assert!(!app.brain.is_main_closing());
    assert!(!app.brain.has_retained_cleanups());
    assert!(!app.brain.main_admitted());
    assert_eq!(
        app.effective_brain_tab(),
        Some(BrainTab::Session(atlas_tab)),
        "closing Main must repair selection to its neighbor tab"
    );
    match app.brain.main_history() {
        MainHistoryState::Reserved(reservation) => {
            assert_eq!(reservation.retired_generation, main_gen);
            assert_eq!(reservation.record.agent_session.as_str(), bound);
        }
        other => panic!("expected Reserved main history, got {other:?}"),
    }
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound.clone()),
        "reserved Main must keep its SQLite lock until TUI quit"
    );

    // Reopening Main now succeeds and resumes the exact reserved session.
    let reopen_transport = TransportRecording::default();
    app.brain
        .replace_brain_transport(reopen_transport.transport());
    app.focus_or_reopen_main_session();
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(reopen_transport.launch_specs().len(), 1);
    assert!(reopen_transport.launch_specs()[0].command.contains(&bound));
}

#[test]
fn group_a_b2_runtime_shutdown_preserves_real_sqlite_locks_on_failed_transport_shutdown() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, scope, state_db) = open_claude_app(&temporary);

    let main_transport = TransportRecording::default();
    main_transport.fail_next_shutdown("stuck main on quit");
    app.brain.replace_brain_transport(main_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let main_inst = app.brain.instance().to_owned();
    let main_bound = app
        .services
        .locked_session_for_instance(&main_inst, &scope)
        .expect("main locked session");

    let atlas_transport = TransportRecording::default();
    atlas_transport.fail_next_shutdown("stuck atlas on quit");
    app.brain
        .replace_manual_transport(atlas_transport.transport());
    app.start_manual_session(name("Atlas"));
    let atlas_tab = active_additional(&app);
    let atlas_id = app
        .brain
        .manual_session_id(atlas_tab)
        .expect("atlas id")
        .clone();
    let atlas_bound = app
        .services
        .locked_session_for_instance(atlas_id.as_str(), &scope)
        .expect("atlas locked session");

    let mut runtime = TuiRuntime::for_test(app, temporary.path()).expect("test runtime");
    let shutdown_err = runtime
        .shutdown()
        .expect_err("TuiRuntime::shutdown must fail when controllers fail to stop");
    assert!(
        shutdown_err.to_string().contains("tui shutdown incomplete"),
        "unexpected shutdown error: {shutdown_err:#}"
    );

    let db = Db::open_path_with_legacy_identity(
        &state_db,
        &scope.workspace_id().to_string(),
        scope.actor().user_id().as_str(),
    )
    .expect("reopen state db");
    assert_eq!(
        db.locked_session_for_instance(&main_inst, &scope),
        Some(main_bound),
        "unstopped Main SQLite lock must be preserved across TuiRuntime::shutdown"
    );
    assert_eq!(
        db.locked_session_for_instance(atlas_id.as_str(), &scope),
        Some(atlas_bound),
        "unstopped Additional SQLite lock must be preserved across TuiRuntime::shutdown"
    );
}

#[test]
fn group_a_b2_pending_bundle_cleanup_preserves_real_sqlite_locks_until_blocker_removed() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, _, state_db) = open_claude_app(&temporary);

    let main_transport = TransportRecording::default();
    app.brain.replace_brain_transport(main_transport.transport());
    assert!(app.open_or_focus_brain(None));
    let main_inst = app.brain.instance().to_owned();
    let main_bundle_blocker = bundle_root_for(&app, BrainTab::Main).join("stray-blocker");
    std::fs::write(&main_bundle_blocker, b"block-remove-dir").expect("write main blocker");

    let atlas_transport = TransportRecording::default();
    app.brain
        .replace_manual_transport(atlas_transport.transport());
    app.start_manual_session(name("Atlas"));
    let atlas_tab = active_additional(&app);
    let atlas_id = app
        .brain
        .manual_session_id(atlas_tab)
        .expect("atlas id")
        .clone();
    let atlas_bundle_blocker =
        bundle_root_for(&app, BrainTab::Session(atlas_tab)).join("stray-blocker");
    std::fs::write(&atlas_bundle_blocker, b"block-remove-dir").expect("write atlas blocker");

    // Close Additional -> bundle cleanup fails -> has_pending_cleanup() is true -> Closing + retained.
    app.close_manual_session(atlas_tab);
    assert_eq!(
        app.brain.active_phase(BrainTab::Session(atlas_tab)),
        Some(AdmissionPhase::Closing),
        "Additional with has_pending_cleanup() must enter AdmissionPhase::Closing"
    );
    assert!(
        app.brain
            .has_retained_failed(&PendingLaunchTarget::Additional(
                atlas_id.as_str().to_owned()
            ))
    );
    assert!(lock_pid_for_instance(&state_db, atlas_id.as_str()).is_some());

    // Retire Main -> bundle cleanup fails -> has_pending_cleanup() is true -> Closing + retained.
    assert!(!app.close_main_session());
    assert!(app.brain.is_main_closing());
    assert!(app.brain.has_retained_failed(&PendingLaunchTarget::Main));
    assert!(lock_pid_for_instance(&state_db, &main_inst).is_some());

    // Shutdown with blockers still present -> fails and preserves BOTH locks.
    let errs = app.shutdown_agent_controllers();
    assert!(
        errs.len() >= 2,
        "both pending-cleanup controllers must fail shutdown: {errs:?}"
    );
    app.release_manual_session_locks()
        .expect("owned locks list excludes unstopped controllers");
    assert!(
        lock_pid_for_instance(&state_db, &main_inst).is_some(),
        "Main SQLite lock must stay held while bundle cleanup is pending"
    );
    assert!(
        lock_pid_for_instance(&state_db, atlas_id.as_str()).is_some(),
        "Additional SQLite lock must stay held while bundle cleanup is pending"
    );

    // Remove blockers -> drain settles both cleanly.
    std::fs::remove_file(&main_bundle_blocker).expect("remove main blocker");
    std::fs::remove_file(&atlas_bundle_blocker).expect("remove atlas blocker");
    let settled_errs = app.drain_retained_failed_controllers();
    assert!(
        settled_errs.is_empty(),
        "drain after blocker removal must succeed: {settled_errs:?}"
    );
    assert!(!app.brain.is_main_closing());
    assert!(!app.brain.has_retained_cleanups());
    assert_eq!(lock_pid_for_instance(&state_db, atlas_id.as_str()), None);
    assert!(
        lock_pid_for_instance(&state_db, &main_inst).is_some(),
        "settled ExplicitClose Main keeps lock reserved until TUI quit"
    );
}
