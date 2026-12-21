use super::*;

#[test]
fn fresh_session_registration_failure_prevents_agent_launch() {
    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, kind);
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());
        let connection = rusqlite::Connection::open(app.context.state_db_path()).unwrap();
        connection
            .execute_batch(
                "CREATE TRIGGER refuse_manual_registration BEFORE INSERT ON manual_sessions
             BEGIN SELECT RAISE(ABORT, 'authorization store unavailable'); END;",
            )
            .unwrap();

        let logs = crate::logging::capture_logs(|| assert!(!app.open_or_focus_brain(None)));
        assert!(
            logs.iter()
                .any(|line| line.contains("authorization store unavailable"))
        );

        assert!(
            recording.launch_specs().is_empty(),
            "agent launch must follow authorization"
        );
        let rows: u32 = connection
            .query_row("SELECT count(*) FROM brain_sessions", [], |row| row.get(0))
            .unwrap();
        assert_eq!(
            rows, 0,
            "failed mapping authorization rolls back its native row"
        );
        assert!(
            app.status
                .error()
                .is_some_and(|message| message.contains("Show brain logs")
                    && !message.contains("authorization store unavailable"))
        );
    }
}

#[test]
fn app_main_fresh_launch_carries_trusted_policy_and_separate_prompt_for_every_frontend() {
    let cli = Cli::parse_from(["tasks"]);
    let prompt = "-c developer_instructions=untrusted-main-prompt";

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let mut app = test_app(&temporary, &cli, kind);
        let mut config = app.context.config().clone();
        config.access_mode = crate::access::AccessMode::WorkspaceOnly;
        app.context = app.context.replacing_config(config);
        let actor = app.brain.interactive_actor().clone();
        let recording = LaunchRecording::default();
        app.brain
            .replace_brain_transport(Box::new(LaunchRecordingTransport {
                recording: recording.clone(),
                alive: false,
            }));

        assert!(app.open_or_focus_brain(Some(prompt)));

        let spec = {
            let specs = recording.0.lock().unwrap();
            assert_eq!(specs.len(), 1);
            specs[0].clone()
        };
        assert_workspace_only_launch_spec(&app, &spec, kind, &actor, prompt);
        assert_shared_launch_instructions(&spec, kind, "interactive");
        for forbidden in [
            "BRAIN_RECEIVER_JOB_TOKEN",
            "BRAIN_RECEIVER_OBSERVATION_PATH",
        ] {
            assert!(
                spec.environment.iter().all(|(name, _)| name != forbidden),
                "interactive launch gained receiver authority through {forbidden}"
            );
        }
        let response_id = app.brain.interactive_response_id().unwrap();
        let agent_session_id = app.brain.interactive_agent_session_id().unwrap();
        match kind {
            AgentKind::Claude => {
                assert_eq!(response_id, agent_session_id);
                assert!(
                    spec.command
                        .contains(&format!("--session-id '{agent_session_id}'"))
                );
            }
            AgentKind::Codex => {
                assert_ne!(response_id, agent_session_id);
                assert!(!spec.command.contains(" resume "));
            }
            AgentKind::OpenCode => {
                assert_ne!(response_id, agent_session_id);
                assert!(spec.command.contains("--agent brain"));
            }
            AgentKind::Pi => {
                assert_ne!(response_id, agent_session_id);
                assert!(
                    spec.command
                        .contains(&format!("--session-id '{agent_session_id}'"))
                );
            }
        }
    }
}

#[test]
fn app_main_refuses_malformed_portable_capability_configuration() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let mut config = app.context.config().clone();
    config.access_mode = crate::access::AccessMode::WorkspaceOnly;
    app.context = app.context.replacing_config(config);
    std::fs::write(
        app.context.workspace().root().join(".config/config.json"),
        r#"{"access_mode":"workspace_only","allowed_skills":"todo"}"#,
    )
    .expect("malformed capability config");
    let recording = LaunchRecording::default();
    app.brain
        .replace_brain_transport(Box::new(LaunchRecordingTransport {
            recording: recording.clone(),
            alive: false,
        }));

    let logs = crate::logging::capture_logs(|| assert!(!app.open_or_focus_brain(None)));
    assert!(
        logs.iter()
            .any(|line| line.contains("agent capabilities are invalid"))
    );

    assert!(recording.0.lock().expect("launch recording").is_empty());
    assert!(
        app.status
            .error()
            .is_some_and(|message| message.contains("Show brain logs")
                && !message.contains("agent capabilities are invalid"))
    );
}

#[test]
fn capability_failure_leaves_a_resumable_session_free_and_clears_response_identity() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let mut config = app.context.config().clone();
    config.access_mode = crate::access::AccessMode::WorkspaceOnly;
    app.context = app.context.replacing_config(config);
    app.brain.record_interactive_session(
        "stale-interactive-response".to_owned(),
        "stale-interactive-agent".to_owned(),
    );
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        app.brain.interactive_actor().clone(),
    );
    let session = AgentSession::new("free-after-prelaunch-failure").unwrap();
    SessionStore::register(&app.services, &session, "prior-shell", 42, &scope).unwrap();
    SessionStore::release(&app.services, "prior-shell").unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), session.as_str());
    std::fs::write(
        app.context.workspace().root().join(".config/config.json"),
        r#"{"access_mode":"workspace_only","allowed_skills":"todo"}"#,
    )
    .expect("malformed capability config");
    let recording = LaunchRecording::default();
    app.brain
        .replace_brain_transport(Box::new(LaunchRecordingTransport {
            recording: recording.clone(),
            alive: false,
        }));

    assert!(!app.open_or_focus_brain(None));

    assert_eq!(
        SessionStore::sessions_by_recency(&app.services, &scope),
        [session.as_str()],
        "fallible prelaunch work must finish before claiming the candidate"
    );
    assert!(app.brain.interactive_response_id().is_none());
    assert!(app.brain.interactive_agent_session_id().is_none());
    assert!(recording.0.lock().expect("launch recording").is_empty());
}

#[test]
fn app_main_unrestricted_launch_does_not_parse_malformed_capability_configuration() {
    let cli = Cli::parse_from(["tasks"]);

    for kind in AgentKind::ALL {
        let temporary = tempfile::tempdir().expect("temporary directory");
        let mut app = test_app(&temporary, &cli, kind);
        let mut config = app.context.config().clone();
        config.access_mode = crate::access::AccessMode::Unrestricted;
        app.context = app.context.replacing_config(config);
        std::fs::write(
            app.context.workspace().root().join(".config/config.json"),
            r#"{"access_mode":"unrestricted","allowed_skills":"malformed"}"#,
        )
        .expect("malformed unused capability config");
        let recording = LaunchRecording::default();
        app.brain
            .replace_brain_transport(Box::new(LaunchRecordingTransport {
                recording: recording.clone(),
                alive: false,
            }));

        assert!(app.open_or_focus_brain(None));

        let specs = recording.0.lock().expect("launch recording");
        assert_eq!(specs.len(), 1);
        assert!(!specs[0].command.contains("--mcp-config"));
        assert_shared_launch_instructions(&specs[0], kind, "interactive");
        assert!(!specs[0].command.contains("Do not read, inspect, modify"));
        drop(specs);
    }
}

#[test]
fn app_main_claude_resume_keeps_trusted_policy_before_the_user_prompt() {
    let cli = Cli::parse_from(["tasks"]);
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let mut config = app.context.config().clone();
    config.access_mode = crate::access::AccessMode::WorkspaceOnly;
    app.context = app.context.replacing_config(config);
    let actor = app.brain.interactive_actor().clone();
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        actor.clone(),
    );
    let session = AgentSession::new("trusted-resume").unwrap();
    SessionStore::register(&app.services, &session, "prior-shell", 42, &scope).unwrap();
    SessionStore::release(&app.services, "prior-shell").unwrap();
    let _transcript = ClaudeTranscript::create(app.context.workspace().root(), session.as_str());
    let recording = LaunchRecording::default();
    app.brain
        .replace_brain_transport(Box::new(LaunchRecordingTransport {
            recording: recording.clone(),
            alive: false,
        }));
    let prompt = "--append-system-prompt untrusted-resume-prompt";

    assert!(app.open_or_focus_brain(Some(prompt)));

    let spec = {
        let specs = recording.0.lock().unwrap();
        assert_eq!(specs.len(), 1);
        specs[0].clone()
    };
    assert_workspace_only_launch_spec(&app, &spec, AgentKind::Claude, &actor, prompt);
    assert!(spec.command.contains("--resume 'trusted-resume'"));
    assert!(!spec.command.contains("--session-id"));
}
#[test]
fn app_session_selection_skips_missing_claude_transcripts_and_claims_valid_resume() {
    let cli = Cli::parse_from(["tasks"]);
    let resume_temporary = tempfile::tempdir().expect("resume temporary directory");
    let mut resume_app = test_app(&resume_temporary, &cli, AgentKind::Claude);
    let resume_recording = TransportRecording::default();
    resume_app
        .brain
        .replace_brain_transport(resume_recording.transport());
    let resume_scope = SessionScope::new(
        AgentKind::Claude,
        resume_app.context.workspace().id(),
        resume_app.brain.interactive_actor().clone(),
    );
    let valid_id = "valid-resume";
    let missing_id = "missing-resume";
    for id in [valid_id, missing_id] {
        let session = AgentSession::new(id).expect("candidate session");
        SessionStore::register(
            &resume_app.services,
            &session,
            "prior-shell",
            42,
            &resume_scope,
        )
        .expect("register candidate");
        SessionStore::release(&resume_app.services, "prior-shell").expect("release candidate");
    }
    let _transcript = ClaudeTranscript::create(resume_app.context.workspace().root(), valid_id);

    assert!(resume_app.open_or_focus_brain(None));

    let resume_specs = resume_recording.launch_specs();
    assert_eq!(resume_specs.len(), 1);
    assert!(resume_specs[0].command.contains("--resume 'valid-resume'"));
    assert_eq!(resume_app.brain.interactive_response_id(), Some(valid_id));
    assert!(resume_app.status.alert().is_none());
    assert_eq!(
        SessionStore::sessions_by_recency(&resume_app.services, &resume_scope),
        [missing_id]
    );

    let fresh_temporary = tempfile::tempdir().expect("fresh temporary directory");
    let mut fresh_app = test_app(&fresh_temporary, &cli, AgentKind::Claude);
    let fresh_recording = TransportRecording::default();
    fresh_app
        .brain
        .replace_brain_transport(fresh_recording.transport());
    let fresh_scope = SessionScope::new(
        AgentKind::Claude,
        fresh_app.context.workspace().id(),
        fresh_app.brain.interactive_actor().clone(),
    );
    let missing_session = AgentSession::new(missing_id).expect("missing session");
    SessionStore::register(
        &fresh_app.services,
        &missing_session,
        "prior-shell",
        42,
        &fresh_scope,
    )
    .expect("register missing candidate");
    SessionStore::release(&fresh_app.services, "prior-shell").expect("release missing candidate");

    assert!(fresh_app.open_or_focus_brain(None));

    let fresh_specs = fresh_recording.launch_specs();
    assert_eq!(fresh_specs.len(), 1);
    assert!(fresh_specs[0].command.contains("--session-id "));
    assert!(!fresh_specs[0].command.contains("--resume "));
    assert_ne!(fresh_app.brain.interactive_response_id(), Some(missing_id));
    assert!(
        fresh_app
            .status
            .alert()
            .is_some_and(|message| message.contains("couldn't find a session to resume"))
    );
    assert_eq!(
        SessionStore::sessions_by_recency(&fresh_app.services, &fresh_scope),
        [missing_id]
    );
}
