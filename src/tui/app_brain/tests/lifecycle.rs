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

    assert!(
        app.brain.main_controller().is_some(),
        "the user is left with a live panel, not a closed one"
    );
    assert_ne!(
        app.brain.interactive_response_id(),
        Some(refused_id),
        "the refused id is not offered again"
    );
    assert_eq!(retried.launch_specs().len(), 1, "a second launch happened");
    assert!(
        retried.launch_specs()[0].command.contains("--session-id"),
        "and it is a fresh session, not another resume: {}",
        retried.launch_specs()[0].command
    );
    assert!(
        app.status
            .alert()
            .is_some_and(|message| message.contains("started a new brain chat")),
        "the user is told their conversation didn't carry over"
    );
}

#[test]
fn stopping_main_retains_the_frontend_rotated_session_id() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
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
    let rotated = "opencode-real-session";
    let connection =
        rusqlite::Connection::open(app.context.state_db_path()).expect("state connection");
    connection
        .execute_batch("BEGIN; PRAGMA defer_foreign_keys = ON;")
        .unwrap();
    connection
        .execute(
            "UPDATE brain_sessions SET agent_session_id = ?1
             WHERE agent_kind = 'opencode' AND agent_session_id = ?2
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
fn opencode_new_session_input_and_plugin_event_rotate_the_app_to_the_new_root() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    assert!(app.open_or_focus_brain(None));
    let pending = app
        .brain
        .interactive_agent_session_id()
        .map(str::to_owned)
        .expect("pending frontend session");

    app.start_new_conversation();
    assert_eq!(recording.inputs(), [b"/new\r".to_vec()]);
    run_new_session_plugin_bridge(&app);

    let scope = SessionScope::new(
        AgentKind::OpenCode,
        app.context.workspace().id(),
        app.brain.interactive_actor().clone(),
    );
    let mappings = app.services.manual_sessions(&scope).unwrap();
    assert_eq!(mappings.len(), 1);
    assert_eq!(mappings[0].id(), app.brain.main_manual_session_id());
    assert_eq!(mappings[0].agent_session().as_str(), "root-after-new");

    assert!(app.stop_main_controller());

    assert_eq!(
        app.brain.interactive_agent_session_id(),
        Some("root-after-new")
    );
    let connection =
        rusqlite::Connection::open(app.context.state_db_path()).expect("state connection");
    let prior_lock: Option<i64> = connection
        .query_row(
            "SELECT locked_pid FROM brain_sessions
             WHERE agent_kind = 'opencode' AND agent_session_id = ?1",
            [pending],
            |row| row.get(0),
        )
        .expect("prior session row");
    assert_eq!(prior_lock, None);
    assert_eq!(recording.shutdowns(), 1);
}

#[test]
fn agent_exit_relaunches_main_and_preserves_the_live_skill_tab() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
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
        Some(AgentKind::OpenCode)
    );
    assert_eq!(
        app.active_brain_controller().map(AgentController::kind),
        Some(AgentKind::OpenCode)
    );
    main_recording.set_alive(false);
    app.shell.focus_brain();
    let relaunched = TransportRecording::default();
    app.brain.replace_brain_transport(relaunched.transport());
    let active = app.effective_brain_tab();

    assert!(app.close_exited_brain_panel());

    assert!(app.brain.main_controller().unwrap().is_alive().unwrap());
    assert!(
        app.brain
            .has_skill_session(crate::skill_session::SkillSessionKey::DailyTriage)
    );
    assert_eq!(app.shell.focus(), Panel::Brain);
    assert_eq!(app.effective_brain_tab(), active);
    assert_eq!(relaunched.launch_specs().len(), 1);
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
    let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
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
        Some(AgentKind::OpenCode)
    );
    assert_eq!(
        app.active_brain_controller().map(AgentController::kind),
        Some(AgentKind::OpenCode)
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
    let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
    let controller = AgentController::configured(
        app.context.command(),
        AgentKind::OpenCode,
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

fn run_new_session_plugin_bridge(app: &App) {
    let hook_directory = app.context.workspace().root().join(".brain/hooks");
    std::fs::create_dir_all(&hook_directory).expect("generic hook directory");
    for name in ["agent_session_start_hook.py", "agent_session_stop_hook.py"] {
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("scripts")
                .join(name),
            hook_directory.join(name),
        )
        .expect("copy generic lifecycle hook");
    }
    let runtime = ["bun", "node"]
        .into_iter()
        .find(|candidate| {
            std::process::Command::new(candidate)
                .arg("--version")
                .output()
                .is_ok_and(|output| output.status.success())
        })
        .expect("OpenCode plugin acceptance requires Bun or Node");
    let response_id = app
        .brain
        .interactive_response_id()
        .expect("interactive response id");
    let mut cmd = std::process::Command::new(runtime);
    cmd.arg(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode/plugin_harness.js"),
    )
    .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/opencode_brain_plugin.js"))
    .arg("new_session")
    .env(
        "BRAIN_WORKSPACE_ID",
        app.context.workspace().id().to_string(),
    )
    .env("BRAIN_WORKSPACE", app.context.workspace().name().as_str())
    .env("BRAIN_ROOT", app.context.workspace().root())
    .env(
        "BRAIN_ACTOR_ID",
        app.brain.interactive_actor().user_id().as_str(),
    )
    .env("BRAIN_CHANNEL", "interactive")
    .env("BRAIN_AGENT_KIND", "opencode")
    .env("BRAIN_INSTANCE_ID", app.brain.instance())
    .env("BRAIN_PID", std::process::id().to_string())
    .env("BRAIN_STATE_DB", app.context.state_db_path())
    .env(
        "BRAIN_RESPONSE_DIR",
        app.context.workspace().paths().responses_dir(),
    )
    .env("BRAIN_RESPONSE_ID", response_id);
    #[cfg(unix)]
    let _grant = {
        use fs2::FileExt as _;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let dir = tempfile::TempDir::new().unwrap();
        let bundle = dir.path().join("bundle");
        let lifecycle = bundle.join("lifecycle");
        std::fs::create_dir_all(&lifecycle).unwrap();
        std::fs::set_permissions(&bundle, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&lifecycle, std::fs::Permissions::from_mode(0o700)).unwrap();
        for name in [
            "agent_session_start_hook.py",
            "agent_session_stop_hook.py",
            "receiver_observation_bridge.py",
        ] {
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts").join(name),
                lifecycle.join(name),
            )
            .unwrap();
        }
        let lock_path = bundle.join("owner.lock");
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .unwrap();
        lock.lock_exclusive().unwrap();
        let meta = std::fs::metadata(&lock_path).unwrap();
        let lock_id = format!("{}:{}", meta.dev(), meta.ino());
        let nonce = "test-opencode-new-session-nonce";
        let grant = serde_json::json!({
            "schema_version": 1,
            "launch_nonce": nonce,
            "generation": 1,
            "role": "manual",
            "owner_lock_id": lock_id,
            "workspace_id": app.context.workspace().id().to_string(),
            "actor_id": app.brain.interactive_actor().user_id().as_str(),
            "channel": "interactive",
            "frontend": "opencode",
            "instance_id": app.brain.instance(),
            "pid": std::process::id(),
            "response_id": response_id,
        });
        let grant_path = lifecycle.join("grant.json");
        std::fs::write(&grant_path, serde_json::to_vec(&grant).unwrap()).unwrap();
        std::fs::set_permissions(&grant_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        cmd.env("BRAIN_LIFECYCLE_DIR", &lifecycle)
            .env("BRAIN_LAUNCH_NONCE", nonce);
        (dir, lock)
    };
    let output = cmd
        .output()
        .expect("run OpenCode new-session plugin harness");
    assert!(
        output.status.success(),
        "plugin harness failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
