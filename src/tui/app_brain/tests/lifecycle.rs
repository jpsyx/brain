use super::*;

#[test]
fn controller_drives_interactive_submit_queued_work_and_single_shutdown() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        app.brain.interactive_actor().clone(),
    );
    let session = AgentSession::new("active-turn-session").expect("session");
    SessionStore::register(&app.services, &session, app.brain.instance(), 42, &scope)
        .expect("register session");
    SessionStore::mark_completed(&app.services, &session, &scope).expect("complete session");
    let (controller, recording) = recording_controller(&app, true, "final snapshot");
    app.brain.install_main(controller);
    app.shell.focus_brain();

    let enter =
        crossterm::event::KeyEvent::new(KeyCode::Enter, crossterm::event::KeyModifiers::NONE);
    handle_brain_key(&mut app, &enter, false);
    assert_eq!(
        SessionStore::completion_status(&app.services, &session, &scope),
        Some(crate::agent::CompletionStatus::Active)
    );
    SessionStore::mark_completed(&app.services, &session, &scope).expect("complete session again");
    app.send_brain_prompt("queued inbound work");
    assert_eq!(
        SessionStore::completion_status(&app.services, &session, &scope),
        Some(crate::agent::CompletionStatus::Active)
    );

    assert_eq!(
        recording.events(),
        vec![
            ControllerEvent::SubmitNow,
            ControllerEvent::QueueAfterActiveTurn,
            ControllerEvent::QueueDelivered,
        ]
    );

    assert_eq!(app.shutdown_agent_controllers().len(), 0);
    assert_eq!(app.shutdown_agent_controllers().len(), 0);

    assert_eq!(
        recording.events(),
        vec![
            ControllerEvent::SubmitNow,
            ControllerEvent::QueueAfterActiveTurn,
            ControllerEvent::QueueDelivered,
            ControllerEvent::Shutdown,
        ]
    );
}

#[test]
fn a_resume_the_frontend_refuses_reopens_as_a_fresh_session() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        app.brain.interactive_actor().clone(),
    );
    let refused_id = "refused-resume";
    let session = AgentSession::new(refused_id).expect("candidate session");
    SessionStore::register(&app.services, &session, "prior-shell", 42, &scope)
        .expect("register candidate");
    SessionStore::release(&app.services, "prior-shell").expect("release candidate");
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), refused_id);

    // The panel resumes it, and the agent quits at once — the frontend refused.
    let resumed = TransportRecording::default();
    app.brain.replace_brain_transport(resumed.transport());
    let retried = TransportRecording::default();
    app.brain.replace_brain_transport(retried.transport());
    assert!(app.open_or_focus_brain(None));
    assert_eq!(app.brain.interactive_response_id(), Some(refused_id));
    resumed.set_alive(false);

    assert!(
        app.close_exited_brain_panel(),
        "the dead panel is handled by the lifecycle tick"
    );

    // M2 D37-D38: an early non-zero exit without independent positive refusal
    // proof leaves Main closed (StartupFailed) with explicit retry rather than
    // silently auto-retrying a fresh conversation.
    assert!(
        app.brain.main_controller().is_none(),
        "unproven early exit must leave Main closed rather than auto-retrying fresh"
    );
    assert_eq!(
        retried.launch_specs().len(),
        0,
        "no silent fresh retry should fire without independent refusal proof"
    );
    assert_ne!(
        app.status.alert(),
        None,
        "the user is told startup failed and can retry explicitly"
    );
}

#[test]
fn stopping_main_retains_the_frontend_rotated_session_id() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let recording = LaunchRecording::default();
    app.brain
        .replace_brain_transport(Box::new(LaunchRecordingTransport {
            recording,
            alive: false,
        }));
    assert!(app.open_or_focus_brain(None));
    let placeholder = app
        .brain
        .interactive_agent_session_id()
        .map(str::to_owned)
        .expect("fresh placeholder");
    let rotated = "pi-real-session";
    let connection =
        rusqlite::Connection::open(app.context.state_db_path()).expect("state connection");
    connection
        .execute_batch("BEGIN; PRAGMA defer_foreign_keys = ON;")
        .unwrap();
    connection
        .execute(
            "UPDATE brain_sessions SET agent_session_id = ?1
             WHERE agent_kind = 'pi' AND agent_session_id = ?2
               AND brain_instance_id = ?3 AND locked_pid IS NOT NULL",
            rusqlite::params![rotated, placeholder, app.brain.instance()],
        )
        .expect("simulate lifecycle rotation");
    connection
        .execute(
            "UPDATE manual_sessions SET agent_session_id = ?1 WHERE agent_session_id = ?2",
            rusqlite::params![rotated, placeholder],
        )
        .unwrap();
    connection.execute_batch("COMMIT;").unwrap();
    drop(connection);

    assert!(app.stop_main_controller());

    assert_eq!(app.brain.interactive_agent_session_id(), Some(rotated));
}

#[test]
fn agent_exit_relaunches_main_and_preserves_the_live_skill_tab() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let clock = receiver_durable_support::ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let main_recording = TransportRecording::default();
    app.brain
        .replace_brain_transport(main_recording.transport());
    assert!(app.open_or_focus_brain(None));
    clock.advance(std::time::Duration::from_secs(6));
    assert!(!app.close_exited_brain_panel());
    let triage_recording = TransportRecording::default();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain
        .replace_session_transport(triage_recording.transport());
    app.open_triage_tab();
    assert_eq!(
        app.brain.main_controller().map(AgentController::kind),
        Some(AgentKind::Pi)
    );
    assert_eq!(
        app.active_brain_controller().map(AgentController::kind),
        Some(AgentKind::Pi)
    );
    main_recording.set_alive(false);
    app.shell.focus_brain();
    let relaunched = TransportRecording::default();
    app.brain.replace_brain_transport(relaunched.transport());
    let active = app.effective_brain_tab();

    assert!(app.close_exited_brain_panel());

    assert!(app.brain.main_controller().is_none());
    assert!(
        app.brain
            .has_skill_session(crate::skill_session::SkillSessionKey::DailyTriage)
    );
    assert_eq!(app.shell.focus(), Panel::Brain);
    assert_eq!(app.effective_brain_tab(), active);
    assert_eq!(relaunched.launch_specs().len(), 0);
    assert_eq!(main_recording.shutdowns(), 1);
    assert_eq!(triage_recording.shutdowns(), 0);
}

#[test]
fn shell_shutdown_releases_each_frontend_manual_session_for_the_next_shell() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);

    for agent_kind in AgentKind::ALL {
        let mut app = test_app(&temporary, &cli, agent_kind);
        let scope = SessionScope::new(
            agent_kind,
            app.context.workspace().id(),
            app.brain.interactive_actor().clone(),
        );
        let session_id = format!("{agent_kind:?}-session");
        let session = AgentSession::new(&session_id).expect("session");
        let record = crate::manual_session::ManualSessionRecord::main(
            app.brain.main_manual_session_id().clone(),
            session,
        );
        app.services
            .register_fresh_manual_session(&record, 42, &scope)
            .expect("register locked session");
        let live = live_panel(app.context.workspace().root());
        let controller = panel_controller(&app, live);
        app.brain.install_main(controller);
        app.shell.focus_brain();

        assert_eq!(app.shutdown_agent_controllers().len(), 0);
        app.release_manual_session_locks().unwrap();

        assert!(!app.brain.main_controller().unwrap().is_alive().unwrap());
        assert!(app.brain.any_panel_visible());
        assert_eq!(
            SessionStore::sessions_by_recency(&app.services, &scope),
            [session_id]
        );
    }
}

#[test]
fn half_page_scroll_targets_the_visible_skill_session_controller() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let (main, main_recording) = recording_controller(&app, true, "main");
    let (triage, triage_recording) = recording_controller(&app, true, "triage");
    app.brain.install_main(main);
    app.insert_test_skill_session(
        crate::skill_session::SkillSessionKey::DailyTriage,
        "Daily triage",
        "token-scroll-test",
        triage,
    );
    app.shell.focus_brain();

    app.scroll_focused_half_page(true);
    app.scroll_focused_half_page(false);

    assert_eq!(main_recording.events(), Vec::<ControllerEvent>::new());
    assert_eq!(
        triage_recording.events(),
        vec![
            ControllerEvent::ScrollUp(20),
            ControllerEvent::ScrollDown(20)
        ]
    );
}

#[test]
fn whole_shell_shutdown_explicitly_stops_every_agent_controller_once() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let main_recording = TransportRecording::default();
    app.brain
        .replace_brain_transport(main_recording.transport());
    assert!(app.open_or_focus_brain(None));
    let triage_recording = TransportRecording::default();
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());
    app.brain
        .replace_session_transport(triage_recording.transport());
    app.open_triage_tab();
    assert_eq!(
        app.brain.main_controller().map(AgentController::kind),
        Some(AgentKind::Pi)
    );
    assert_eq!(
        app.active_brain_controller().map(AgentController::kind),
        Some(AgentKind::Pi)
    );

    assert_eq!(app.shutdown_agent_controllers().len(), 0);
    assert_eq!(app.shutdown_agent_controllers().len(), 0);

    assert_eq!(main_recording.shutdowns(), 1);
    assert_eq!(triage_recording.shutdowns(), 1);
}

#[test]
fn whole_shell_shutdown_returns_controller_errors_instead_of_swallowing_them() {
    struct FailingShutdownTransport;
    impl crate::agent::AgentTransport for FailingShutdownTransport {
        fn spawn(&mut self, _spec: &crate::agent::LaunchSpec) -> Result<(), crate::agent::AgentError> {
            Ok(())
        }
        fn send(&mut self, _input: crate::agent::InputSequence) -> Result<(), crate::agent::AgentError> {
            Ok(())
        }
        fn snapshot(&self) -> String {
            String::new()
        }
        fn is_alive(&self) -> bool {
            true
        }
        fn shutdown(&mut self) -> Result<(), crate::agent::AgentError> {
            Err(crate::agent::AgentError::Transport(
                "injected shutdown failure".to_owned(),
            ))
        }
    }

    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Pi);
    let controller = AgentController::configured(
        app.context.command(),
        AgentKind::Pi,
        app.brain.interactive_actor().clone(),
        Box::new(FailingShutdownTransport),
    );
    app.brain.install_main(controller);

    let errors = app.shutdown_agent_controllers();

    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].to_string(),
        "transport error: injected shutdown failure"
    );
}
