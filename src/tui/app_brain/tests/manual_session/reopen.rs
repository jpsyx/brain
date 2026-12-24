use super::*;

#[test]
fn explicit_main_close_retains_reservation_and_reopen_reuses_exact_session() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));

    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main native session");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);

    // Explicit close retires Main into reservation without releasing its lock.
    app.close_main_session();
    assert_eq!(first.shutdowns(), 1);
    assert!(app.brain.main_controller().is_none());
    assert!(!app.brain.any_panel_visible());
    assert_eq!(app.effective_brain_tab(), None);
    assert_eq!(app.shell.focus(), Panel::Tasks);
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound.clone()),
        "closed Main must keep its exact native lock reserved until TUI quit"
    );

    // Reopen reuses the exact reserved session without recency scan.
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    assert!(app.open_or_focus_brain(None));
    assert!(app.brain.main_controller().is_some());
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(app.shell.focus(), Panel::Brain);
    let specs = second.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        specs[0].command.contains(&bound),
        "reopened Main must resume its exact reserved native session: {:?}",
        specs[0]
    );

    // Orderly TUI lock release frees the reserved lock cleanly.
    app.close_main_session();
    app.release_manual_session_locks().unwrap();
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        None
    );
}

#[test]
fn failed_reserved_main_reopen_keeps_reservation_lock_until_quit() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main native session");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();

    // A reserved reopen that fails at spawn reuses the reservation without
    // claiming anything, so it must not release the reservation's native lock.
    let failing = TransportRecording::default();
    failing.fail_next_spawn("simulated spawn error");
    app.brain.replace_brain_transport(failing.transport());
    let _ = app.open_or_focus_brain(None);
    assert!(app.brain.main_controller().is_none());
    assert!(matches!(
        app.brain.main_history(),
        crate::tui::app_manual_session::MainHistoryState::Reserved(_)
    ));
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound.clone()),
        "a failed reserved reopen must keep the reservation lock until TUI quit"
    );

    // A later reopen reuses the surviving reservation and resumes the same session.
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    assert!(app.open_or_focus_brain(None));
    let specs = second.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(specs[0].command.contains(&bound));

    // Quit releases the reserved lock without a checked-release failure.
    app.close_main_session();
    app.release_manual_session_locks()
        .expect("quit must release the reserved lock");
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        None
    );
}

#[test]
fn failed_reopen_after_replacing_missing_reserved_main_releases_cleanly_on_quit() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    assert!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope)
            .is_some(),
        "bound main native session"
    );
    // No transcript exists for the bound session, so the reserved history is missing.
    app.close_main_session();
    assert!(matches!(
        app.brain.main_history(),
        crate::tui::app_manual_session::MainHistoryState::Reserved(_)
    ));

    // The reopen replaces Main's mapping with a fresh session, then the spawn fails.
    let failing = TransportRecording::default();
    failing.fail_next_spawn("simulated spawn error");
    app.brain.replace_brain_transport(failing.transport());
    let _ = app.open_or_focus_brain(None);
    assert!(app.brain.main_controller().is_none());
    assert!(
        !matches!(
            app.brain.main_history(),
            crate::tui::app_manual_session::MainHistoryState::Reserved(_)
        ),
        "a reservation whose mapping was replaced must not survive the failed reopen"
    );

    // Quit must not checked-release the replaced reservation's session.
    app.release_manual_session_locks()
        .expect("quit must not fail after a reserved Main was replaced");
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        None
    );
}

#[test]
fn retained_reserved_reuse_cleanup_drains_without_releasing_the_reservation() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main native session");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), &bound);
    app.close_main_session();

    // The reserved reopen fails at spawn and its child also refuses to stop, so
    // the controller is retained with a ReservedReuse cleanup.
    let stuck = TransportRecording::default();
    stuck.fail_next_spawn("simulated spawn error");
    stuck.fail_next_shutdown("simulated stuck reserved child");
    app.brain.replace_brain_transport(stuck.transport());
    // Real workers leave the launch pending until polled. The deterministic test
    // drain would retire the failed launch and drain its controller in one call.
    app.brain.use_real_async_workers_for_test();
    let _ = app.open_or_focus_brain(None);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !app.brain.has_retained_cleanups()
        && app.brain.has_pending_launches()
        && std::time::Instant::now() < deadline
    {
        app.poll_pending_launches();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert!(
        app.brain.has_retained_cleanups(),
        "the stuck controller must be retained"
    );

    // Once the child exits, the deferred drain shuts the controller down and
    // drops it without touching the store, so the reservation keeps its lock.
    let errors = app.drain_retained_failed_controllers();
    assert!(errors.is_empty(), "drain must settle cleanly: {errors:?}");
    assert!(!app.brain.has_retained_cleanups());
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        Some(bound),
        "a ReservedReuse drain must keep the reservation lock until TUI quit"
    );

    app.release_manual_session_locks()
        .expect("quit must release the reserved lock");
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        None
    );
}

#[test]
fn reopen_main_with_missing_saved_history_explains_and_starts_fresh_without_alternate() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);

    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    let bound = app
        .services
        .locked_session_for_instance(app.brain.instance(), &scope)
        .expect("bound main native session");
    let main_id_before = app.brain.main_manual_session_id().clone();

    // Seed an unrelated recency candidate AFTER Main has bound to prove reopen
    // NEVER falls back to an alternate when Main's own history is missing.
    let db = Db::open(app.context.workspace()).unwrap();
    let alternate = AgentSession::new("alternate-recency-session").unwrap();
    let _alt_transcript =
        ClaudeTranscript::create(app.context.workspace().root(), alternate.as_str());
    db.register(&alternate, "older-tui", i32::MAX, &scope)
        .unwrap();
    SessionStore::release(&db, "older-tui").unwrap();

    // Close Main with no transcript on disk for `bound` (definitely missing).
    app.close_main_session();
    assert!(app.brain.main_controller().is_none());

    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    assert!(app.open_or_focus_brain(None));

    assert_eq!(app.brain.main_manual_session_id(), &main_id_before);
    assert_eq!(
        app.status.alert(),
        Some("Main’s saved conversation could not be reopened. Starting a new conversation.")
    );
    let specs = second.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        !specs[0].command.contains(alternate.as_str()),
        "reopen with missing saved history must never adopt an alternate recency candidate"
    );
    assert!(
        !specs[0].command.contains(&bound),
        "reopen with missing saved history must start fresh"
    );
}

#[test]
fn close_before_binding_sets_closed_unbound_and_next_open_skips_recency_scan() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);

    // Seed a valid recency candidate that FirstAdoption would normally pick.
    let db = Db::open(app.context.workspace()).unwrap();
    let candidate = AgentSession::new("recency-candidate-unbound").unwrap();
    let _transcript =
        ClaudeTranscript::create(app.context.workspace().root(), candidate.as_str());
    db.register(&candidate, "older-tui", i32::MAX, &scope)
        .unwrap();
    SessionStore::release(&db, "older-tui").unwrap();

    // Admit Main as Starting (no controller attached yet) and close before binding.
    app.admit_manual_launch(
        &crate::tui::app_manual_session::ManualLaunchTarget::Main,
        true,
    )
    .unwrap();
    assert!(app.close_main_session());
    assert!(!app.brain.any_panel_visible());

    // Next explicit open must start fresh with explanation and NO recency scan.
    let fresh = TransportRecording::default();
    app.brain.replace_brain_transport(fresh.transport());
    assert!(app.open_or_focus_brain(None));
    assert_eq!(
        app.status.alert(),
        Some("Main was closed before its conversation started. Starting a new conversation.")
    );
    let specs = fresh.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        !specs[0].command.contains(candidate.as_str()),
        "closed-unbound reopen must skip recency scan"
    );
}

#[test]
fn release_manual_session_locks_releases_only_owned_sessions_not_foreign_locks() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);

    // Seed a foreign-owned saved additional session locked by another PID.
    let db = Db::open(app.context.workspace()).unwrap();
    let foreign_id = crate::manual_session::ManualSessionId::new();
    let foreign_record = crate::manual_session::ManualSessionRecord::additional(
        foreign_id.clone(),
        AgentSession::new("foreign-native-session").unwrap(),
        name("Foreign"),
        9,
    );
    db.register_fresh_manual_session(&foreign_record, 999_999, &scope)
        .unwrap();

    // Open and close Main so this TUI owns a reserved Main lock.
    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    assert!(app.close_main_session());

    // Releasing locks on shutdown frees Main's reserved lock without touching Foreign's lock.
    app.release_manual_session_locks().unwrap();
    assert_eq!(
        app.services
            .locked_session_for_instance(app.brain.instance(), &scope),
        None
    );
    assert_eq!(
        app.services
            .locked_session_for_instance(foreign_id.as_str(), &scope),
        Some("foreign-native-session".to_owned()),
        "shutdown lock release must never release foreign-owned sessions"
    );
}

#[test]
fn release_manual_session_locks_skips_starting_admissions_while_releasing_live_and_reserved_locks() {
    // 1. Live Main + in-flight fresh Starting Additional: orderly quit must
    //    release live Main without failing with MappingNotFound on the
    //    never-registered Starting Additional ID (P15:codex:main exit_code=1).
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Codex);
        let scope = interactive_scope(&app);

        let main_transport = TransportRecording::default();
        app.brain.replace_brain_transport(main_transport.transport());
        assert!(app.open_or_focus_brain(None));
        assert!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope)
                .is_some()
        );

        // Admit a fresh Additional session in AdmissionPhase::Starting (no SQLite row yet).
        let starting_add_id = crate::manual_session::ManualSessionId::new();
        app.brain
            .admissions_mut()
            .admit_session(
                crate::tui::state::AdmissionKind::Manual(starting_add_id.clone()),
                "Starting Additional",
            )
            .expect("admit starting additional");

        assert!(
            !app.brain.owned_manual_session_ids().contains(&starting_add_id),
            "AdmissionPhase::Starting Additional must not be reported as owning a SQLite lock"
        );
        assert_eq!(app.shutdown_agent_controllers().len(), 0);
        app.release_manual_session_locks()
            .expect("orderly shutdown with a Starting Additional must release live Main cleanly");
        assert_eq!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope),
            None
        );
    }

    // 2. Fresh Starting Main with no prior reservation: orderly quit must not
    //    fail trying to release an unregistered Main ID.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Codex);

        app.brain
            .admissions_mut()
            .admit_main("Brain")
            .expect("admit starting main");

        assert!(
            app.brain.owned_manual_session_ids().is_empty(),
            "fresh Starting Main without a reservation must not be reported as owning a SQLite lock"
        );
        app.release_manual_session_locks()
            .expect("orderly shutdown during fresh Starting Main must succeed");
    }

    // 3. Reserved closed Main reopening in AdmissionPhase::Starting: its
    //    existing reservation lock MUST still be released on shutdown.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Codex);
        let scope = interactive_scope(&app);

        let main_transport = TransportRecording::default();
        app.brain.replace_brain_transport(main_transport.transport());
        assert!(app.open_or_focus_brain(None));
        assert!(app.close_main_session());
        assert!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope)
                .is_some(),
            "closed Main keeps its reservation lock"
        );

        // Simulate reopening reserved Main (currently in AdmissionPhase::Starting).
        app.brain
            .admissions_mut()
            .admit_main("Brain")
            .expect("admit reopening main");
        assert!(
            app.brain
                .owned_manual_session_ids()
                .contains(app.brain.main_manual_session_id()),
            "reopening a Reserved Main must still release its reservation lock on shutdown"
        );
        app.release_manual_session_locks()
            .expect("orderly shutdown during reserved Main reopen must release reservation");
        assert_eq!(
            app.services
                .locked_session_for_instance(app.brain.instance(), &scope),
            None
        );
    }

    // 4. Restored saved Additional still in AdmissionPhase::Starting whose DB
    //    row is locked by another PID (or unlocked): orderly quit must not
    //    release or disturb that DB row and must not fail with NativeSessionNotClaimed.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Codex);
        let scope = interactive_scope(&app);

        let db = Db::open(app.context.workspace()).unwrap();
        let saved_add_id = crate::manual_session::ManualSessionId::new();
        let saved_record = crate::manual_session::ManualSessionRecord::additional(
            saved_add_id.clone(),
            AgentSession::new("foreign-saved-additional").unwrap(),
            name("Saved Starting"),
            1,
        );
        db.register_fresh_manual_session(&saved_record, 999_999, &scope)
            .unwrap();

        // Admit the saved Additional as Starting (not yet claimed by this PID).
        app.brain
            .admissions_mut()
            .admit_session(
                crate::tui::state::AdmissionKind::Manual(saved_add_id.clone()),
                "Saved Starting",
            )
            .expect("admit restored starting additional");

        assert!(
            !app.brain.owned_manual_session_ids().contains(&saved_add_id),
            "restored saved Additional in AdmissionPhase::Starting must not be reported as owned"
        );
        app.release_manual_session_locks()
            .expect("orderly shutdown with a restored Starting Additional must succeed");
        assert_eq!(
            app.services
                .locked_session_for_instance(saved_add_id.as_str(), &scope),
            Some("foreign-saved-additional".to_owned()),
            "foreign PID lock on a restored Starting Additional must remain untouched"
        );
    }
}
