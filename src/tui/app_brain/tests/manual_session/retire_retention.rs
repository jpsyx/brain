use super::*;

use crate::tui::app_manual_session::{MainHistoryState, MainRetireReason, ManualSetIntent};
use crate::tui::modal_state::FlashKind;
use crate::tui::runtime::TuiRuntime;
use crate::tui::state::{AdmissionPhase, PendingLaunchTarget};

fn bundle_root_for(app: &App, tab: BrainTab) -> PathBuf {
    app.brain
        .active_controller(tab)
        .expect("live controller")
        .active_lifecycle_dir()
        .expect("launch bundle lifecycle dir")
        .parent()
        .expect("bundle root")
        .to_path_buf()
}

fn lock_pid_for_instance(state_db_path: &Path, instance: &str) -> Option<i64> {
    let conn = rusqlite::Connection::open(state_db_path).expect("open state db");
    conn.query_row(
        "SELECT locked_pid FROM brain_sessions WHERE brain_instance_id = ?1 AND locked_pid IS NOT NULL",
        [instance],
        |row| row.get(0),
    )
    .ok()
}

#[test]
fn group_a_b2_failed_main_shutdown_retains_closing_and_settles_to_reserved_with_neighbor_repair() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);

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
fn group_a_b2_real_sqlite_lock_preserved_across_runtime_shutdown_on_failed_shutdown_and_pending_cleanup()
{
    // Case 1: Main failed shutdown + Additional failed shutdown preserve real SQLite locks
    // and cause TuiRuntime::shutdown() to report Err.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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

    // Case 2: Real has_pending_cleanup() (transport.shutdown() succeeds, bundle cleanup fails
    // due to a stray file in bundle root) preserves real SQLite locks on Main and Additional.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let state_db = app.context.state_db_path().to_path_buf();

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

        // Remove blockers -> drain settles both cleanly!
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
}

#[test]
fn group_a_b2_transient_manual_sessions_error_in_grace_window_does_not_reclassify_explicit_close() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let _clock = test_clock(&mut app);
    let scope = interactive_scope(&app);
    let state_db = app.context.state_db_path().to_path_buf();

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
    // MUST NOT reclassify ExplicitClose into StartupFailed or call shutdown() twice!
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
    // Stage 1 must NOT release Main's lock as StartupFailed; Stage 3 must reserve Main cleanly!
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
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let state_db = app.context.state_db_path().to_path_buf();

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
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = interactive_scope(&app);
    let state_db = app.context.state_db_path().to_path_buf();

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
    // and retained_failed is empty MUST NOT delete the Closing admission or return true!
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
    // Ctrl+M reopens Main cleanly -> subsequent poll MUST NOT clobber the reopened Main!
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

    // Subsequent tick must NOT clobber the reopened Main session!
    app.poll_pending_launches();
    assert!(
        app.brain.main_controller().is_some(),
        "reopened Main must survive subsequent ticks without stale deferred_main_retire clobbering"
    );
    assert_eq!(app.effective_brain_tab(), Some(BrainTab::Main));
    assert_eq!(blocked_reopen.shutdowns(), 0);
}

#[test]
fn group_a_b2_additional_close_preserve_and_startup_failure_retain_closing_and_retry_cleanup() {
    // Subcase 1: Interactive close_manual_session with failing shutdown -> Closing,
    // blocks PTY sends, retains in retained_failed, preserves lock, settles on retry.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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

    // Subcase 2: Interactive close_manual_session where shutdown succeeds but DB delete fails ->
    // stays Closing, blocks sends, retries in drain_retained_failed_controllers(), settles when DB recovers.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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

    // Subcase 3: Bulk preserve_all_manual_sessions with failing Additional shutdown +
    // transient release DB failure -> Closing, retains controller/cleanup, preserves DB row on recovery.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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

    // Subcase 4: retain_failed_manual_startup (early startup failure in tick_manual_sessions)
    // when shutdown fails -> Closing, retained_failed, lock preserved, settles on retry.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        let _clock = test_clock(&mut app);
        let scope = interactive_scope(&app);
        let state_db = app.context.state_db_path().to_path_buf();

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
}
