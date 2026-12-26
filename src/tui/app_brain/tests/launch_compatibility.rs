use super::*;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn d42_manual_launch_error_surfaces_supported_codex_remedy_in_banner() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let err = anyhow::Error::new(AgentError::Frontend(
        "Codex is incompatible: version 0.177.0 is too old for Brain. Update Codex to 0.178.0 or later, or set `brain env set codex_cmd <command>` to a compatible command."
            .to_owned(),
    ));
    app.report_manual_launch_error(&err);
    let banner = app.status.error().expect("error banner populated");
    assert!(
        banner.contains("0.178.0"),
        "banner must surface supported build remedy, got: {banner}"
    );
    assert!(
        banner.contains("0.177.0"),
        "banner must surface observed unsupported version, got: {banner}"
    );
}

#[test]
fn d42_resume_candidate_exists_rejects_unsupported_codex_build() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let script = tmp.path().join("bad-codex.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.177.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex", &script, &[]);

    let recording = fixtures::TransportRecording::default();
    let controller = AgentController::for_workspace_with_command(
        Arc::clone(&app.context.command().workspace),
        AgentKind::Codex,
        bad_bin.display().to_string(),
        app.context.command().actor.clone(),
        recording.transport(),
    );
    let session = AgentSession::new("codex-saved-1").unwrap();
    let err = controller
        .resume_candidate_exists(&session)
        .expect_err("resume_candidate_exists must reject unsupported Codex 0.177.0");
    assert!(
        err.to_string().contains("0.178.0"),
        "expected 0.178.0 in error, got: {err}"
    );
}

#[test]
fn d42_app_manual_launch_rejects_unsupported_codex_with_remedy_and_zero_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("bad-codex-app.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.177.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex-app", &script, &[]);

    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(
        &tmp,
        &cli,
        AgentKind::Codex,
        &bad_bin.display().to_string(),
    );
    let recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    assert!(
        !app.open_or_focus_brain(None),
        "Main launch must fail against unsupported Codex 0.177.0"
    );
    assert!(
        recording.launch_specs().is_empty(),
        "unsupported Codex must never reach transport.spawn()"
    );
    let banner = app
        .status
        .error()
        .expect("error banner must surface unsupported Codex remedy");
    assert!(
        banner.contains("0.178.0"),
        "error banner must name supported codex-cli 0.178.0, got: {banner}"
    );
}

fn set_workspace_env_cmd(tmp_root: &std::path::Path, key: &str, value: &str) {
    let path = tmp_root.join("env.json");
    let raw = std::fs::read_to_string(&path).expect("read env.json");
    let mut doc: serde_json::Value = serde_json::from_str(&raw).expect("parse env.json");
    doc["workspaces"]["family"]["env"][key] = serde_json::Value::String(value.to_owned());
    std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).expect("write env.json");
}

#[test]
fn d42_saved_mapping_additional_and_skill_refuse_unsupported_codex_without_mutating_state() {
    let tmp = tempfile::tempdir().unwrap();
    let probe_log = tmp.path().join("manual-skill-probes.log");
    let script = tmp.path().join("bad-codex-saved.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$1\" >> '{}'\necho 'codex-cli 0.177.0'\n",
            probe_log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex-saved", &script, &[]);
    let bad_cmd = bad_bin.display().to_string();

    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(&tmp, &cli, AgentKind::Codex, &bad_cmd);
    set_workspace_env_cmd(tmp.path(), "codex_cmd", &bad_cmd);

    let scope = SessionScope::new(
        AgentKind::Codex,
        app.context.workspace().id(),
        app.context.command().actor.clone(),
    );
    let saved_uuid = uuid::Uuid::new_v4().to_string();
    let saved_native = AgentSession::new(&saved_uuid).unwrap();
    // Seed a genuine supported Codex rollout file on disk alongside the saved SQLite mapping.
    let rollout_dir = tmp.path().join("codex-home/sessions/2026/12/19");
    std::fs::create_dir_all(&rollout_dir).unwrap();
    let rollout_path = rollout_dir.join(format!("rollout-2026-12-19T00-00-00-{saved_uuid}.jsonl"));
    let rollout_bytes = serde_json::json!({
        "type": "session_meta",
        "payload": {
            "id": saved_uuid,
            "cwd": app.context.workspace().root().display().to_string(),
        }
    })
    .to_string();
    std::fs::write(&rollout_path, &rollout_bytes).unwrap();

    let saved_record = crate::manual_session::ManualSessionRecord::main(
        crate::manual_session::ManualSessionId::new(),
        saved_native.clone(),
    );
    app.services
        .register_fresh_manual_session(&saved_record, 0, &scope)
        .expect("seed saved Main mapping");
    app.services
        .release_manual_session(&saved_record.id, &scope)
        .expect("release saved Main mapping");

    // Wire distinct transports for Main, Additional, and Skill + session_done_url for Skill.
    let main_recording = fixtures::TransportRecording::default();
    let manual_recording = fixtures::TransportRecording::default();
    let skill_recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(main_recording.transport());
    app.brain
        .replace_manual_transport(manual_recording.transport());
    app.brain
        .replace_session_transport(skill_recording.transport());
    app.brain
        .replace_session_done_url("http://127.0.0.1:4773/session/done".to_owned());

    // 1. Saved Main resume refusal preserves the exact saved mapping AND on-disk rollout bytes.
    assert!(!app.open_or_focus_brain(None));
    assert!(main_recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .is_some_and(|msg| msg.contains("0.178.0")),
        "Main refusal must surface 0.178.0 remedy"
    );
    let after = app
        .services
        .manual_sessions(&scope)
        .expect("read saved mappings");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, saved_record.id);
    assert_eq!(after[0].agent_session, saved_native);
    assert_eq!(
        std::fs::read_to_string(&rollout_path).unwrap(),
        rollout_bytes,
        "on-disk rollout file must remain untouched"
    );

    // 2. Additional manual launch refusal clears banner first, leaves zero new mappings/tabs, zero spawns.
    app.status.dismiss_error();
    assert!(app.status.error().is_none());
    let extra_name = crate::manual_session::ManualSessionName::parse("Extra", &[]).unwrap();
    app.start_manual_session(extra_name);
    assert!(
        manual_recording.launch_specs().is_empty(),
        "Additional transport must never spawn"
    );
    assert!(
        app.status
            .error()
            .is_some_and(|msg| msg.contains("0.178.0")),
        "Additional refusal must populate its own fresh 0.178.0 banner"
    );
    let after_add = app
        .services
        .manual_sessions(&scope)
        .expect("read saved mappings after additional");
    assert_eq!(after_add.len(), 1);
    assert_eq!(after_add[0].id, saved_record.id);

    // 3. Skill session launch refusal clears banner first, exercises real Skill tab path (not inline fallback),
    //    leaves zero spawns on skill_recording and zero skill tabs.
    app.status.dismiss_error();
    assert!(app.status.error().is_none());
    app.open_triage_tab();
    app.drain_pending_launches_for_test();
    assert!(
        skill_recording.launch_specs().is_empty(),
        "Skill transport must never spawn"
    );
    assert!(
        main_recording.launch_specs().is_empty(),
        "Skill refusal must not fall back to Main spawn"
    );
    assert!(
        app.brain.skill_session_tab_ids().is_empty(),
        "Skill refusal must not leave an open skill tab"
    );
    assert!(
        matches!(
            app.status.flash(),
            Some(crate::tui::modal_state::FlashKind::Error(msg)) if msg.contains("0.178.0")
        ),
        "Skill refusal must populate its own fresh 0.178.0 flash error"
    );
    let probes = std::fs::read_to_string(&probe_log).unwrap_or_default();
    assert!(
        probes.lines().filter(|l| *l == "--version").count() >= 1,
        "bad_bin must actually be probed"
    );
}

#[test]
fn d42_bare_default_codex_vs_custom_codex_cmd_both_refuse_unsupported_0179() {
    let tmp = tempfile::tempdir().unwrap();
    let bin_dir = tmp.path().join("path-bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let script = tmp.path().join("bad-codex-default.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.177.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin = crate::agent::compiled_fixture::wrap_script(&bin_dir, "codex", &script, &[]);
    let custom_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "custom-codex", &script, &[]);

    let cli = Cli::parse_from(["tasks"]);
    let app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let home = tmp.path().join("isolated-home");
    std::fs::create_dir_all(&home).unwrap();

    // 1. Custom codex_cmd fails closed with 0.178.0 remedy.
    let custom_err = crate::agent::registration(AgentKind::Codex)
        .check_compatibility_decision(
            &custom_bin.display().to_string(),
            Some(app.context.workspace()),
            Some(&home),
            crate::agent::LaunchMode::Interactive,
        )
        .expect("Codex decision")
        .expect_err("custom codex_cmd 0.177.0 must fail closed");
    assert!(custom_err.to_string().contains("0.178.0"), "{custom_err}");

    // 2. Bare default "codex" resolved via isolated PATH also fails closed with 0.178.0 remedy.
    let path_override = format!("{}:/usr/bin:/bin", bin_dir.display());
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "tui::app_brain::tests::launch_compatibility::d42_bare_default_codex_child_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("PATH", path_override)
        .env("BRAIN_D42_EXPECTED_CODEX", &bad_bin)
        .output()
        .expect("run bare default codex child");
    assert!(
        output.status.success(),
        "bare default codex check failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "invoked in isolated child process with overridden PATH"]
fn d42_bare_default_codex_child_helper() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(&tmp, &cli, AgentKind::Codex, "codex");
    set_workspace_env_cmd(tmp.path(), "codex_cmd", "codex");
    let recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    assert!(!app.open_or_focus_brain(None));
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .is_some_and(|msg| msg.contains("0.178.0")),
        "bare default codex must fail closed with 0.178.0 remedy, got: {:?}",
        app.status.error()
    );
}

fn settle_receiver_tick(app: &mut App) {
    app.tick_receiver();
    for _ in 0..100 {
        if !app.receiver.durable_run_kind_is_preparing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.tick_receiver();
    }
}

fn accept_sms_receiver_job(
    app: &App,
    db: &Db,
    prompt: &str,
    received_at_unix_ms: u64,
) -> crate::state::ReceiverAcceptance {
    let actor = fixtures::sms_actor();
    let mut inbound = receiver_job(app, actor.clone(), Channel::Sms, prompt);
    inbound.job_id = uuid::Uuid::new_v4();
    inbound.received_at_unix_ms = received_at_unix_ms;
    inbound.provider_id = Some(format!("provider-{}", inbound.job_id));
    let identity = crate::state::ReceiverConversationIdentity::sms(
        app.context.workspace().id(),
        actor.user_id().clone(),
    );
    db.accept_receiver_job(&inbound, &identity)
        .expect("accept SMS receiver job")
}

fn accept_replyable_email_receiver_job(
    app: &App,
    db: &Db,
    prompt: &str,
    received_at_unix_ms: u64,
) -> crate::state::ReceiverAcceptance {
    let mut inbound = receiver_job(app, fixtures::email_actor(), Channel::Email, prompt);
    inbound.job_id = uuid::Uuid::new_v4();
    inbound.received_at_unix_ms = received_at_unix_ms;
    inbound.provider_id = Some(format!("provider-{}", inbound.job_id));
    inbound.authenticated_sender = "member@example.test".to_owned();
    inbound.thread_participants = vec!["member@example.test".to_owned()];
    inbound.response_email = Some("member@example.test".to_owned());
    inbound.allowed_response_recipients = vec!["member@example.test".to_owned()];
    inbound.email_reply = Some(crate::server::receiver::EmailReplyContext {
        provider_email_id: format!("resend-{}", inbound.job_id),
        subject: "Compatibility check".to_owned(),
        message_id: Some(format!("<thread-{received_at_unix_ms}@example.test>")),
    });
    let identity = crate::state::ReceiverConversationIdentity::email(
        app.context.workspace().id(),
        inbound.actor.user_id().clone(),
        crate::state::EmailLineage::verified(format!("thread-{received_at_unix_ms}@example.test"))
            .expect("email lineage"),
    );
    db.accept_receiver_job(&inbound, &identity)
        .expect("accept replyable email receiver job")
}

#[test]
fn d42_ordinary_email_and_sms_receiver_refuse_unsupported_codex_and_exhaust_planning() {
    use super::receiver_durable_support::ReceiverClock;
    use crate::state::ReceiverJobState;

    for channel in [Channel::Email, Channel::Sms] {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("bad-codex-rx.sh");
        std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.177.0'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bad_bin =
            crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex-rx", &script, &[]);

        let cli = Cli::parse_from(["tasks"]);
        let mut app = fixtures::test_app_with_agent_command(
            &tmp,
            &cli,
            AgentKind::Codex,
            &bad_bin.display().to_string(),
        );
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let recording = fixtures::TransportRecording::default();
        app.brain.replace_receiver_transport(recording.transport());

        let db = Db::open(app.context.workspace()).expect("state DB");
        let accepted = match channel {
            Channel::Email => {
                accept_replyable_email_receiver_job(&app, &db, "ordinary email compatibility check", 100)
            }
            Channel::Sms => {
                accept_sms_receiver_job(&app, &db, "ordinary sms compatibility check", 100)
            }
        };

        // Drive bounded retries until exhausted terminal planning failure.
        for _ in 0..8 {
            settle_receiver_tick(&mut app);
            let job = db
                .receiver_job(accepted.job_id())
                .expect("load job")
                .expect("job exists");
            if job.state() == ReceiverJobState::Failed {
                break;
            }
            clock.advance(std::time::Duration::from_secs(10));
        }

        assert!(
            recording.launch_specs().is_empty(),
            "channel {channel:?}: unsupported Codex must never spawn"
        );
        let conn = rusqlite::Connection::open(app.context.state_db_path()).expect("db conn");
        let session_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM brain_sessions", [], |r| r.get(0))
            .expect("count brain_sessions");
        assert_eq!(
            session_count, 0,
            "channel {channel:?}: failed compatibility must not register any brain_sessions row"
        );
        let job = db
            .receiver_job(accepted.job_id())
            .expect("load job")
            .expect("job exists");
        assert_eq!(
            job.state(),
            ReceiverJobState::Failed,
            "channel {channel:?}: exhausted compatibility failures must reach terminal Failed"
        );
        assert_eq!(
            job.retry_count(),
            3,
            "channel {channel:?}: bounded launch planning retries must exhaust at 3"
        );
        assert_eq!(
            job.last_error(),
            Some("launch-planning"),
            "channel {channel:?}: terminal error must record pre-spawn launch-planning refusal"
        );
    }
}

#[test]
fn d42_recovery_email_and_sms_receiver_refuse_unsupported_codex_and_opencode_without_mini() {
    use super::receiver_durable_support::{ReceiverClock, accept_email_job};
    use crate::state::{ReceiverJobState, ReceiverSessionBinding};

    let cases = [
        (
            "codex-email-recovery",
            Channel::Email,
            AgentKind::Codex,
            "codex_cmd",
            "echo 'codex-cli 0.177.0'",
        ),
        (
            "codex-sms-recovery",
            Channel::Sms,
            AgentKind::Codex,
            "codex_cmd",
            "echo 'codex-cli 0.177.0'",
        ),
        (
            "opencode-no-mini-email-recovery",
            Channel::Email,
            AgentKind::OpenCode,
            "opencode_cmd",
            "if [ \"$1\" = \"--version\" ]; then echo '1.19.5'; exit 0; fi\nif [ \"$1\" = \"--help\" ]; then echo 'Usage: opencode --agent --prompt --session'; exit 0; fi\nif [ \"$1\" = \"session\" ] && [ \"$2\" = \"list\" ]; then echo 'session list --format json --pure'; exit 0; fi\nif [ \"$1\" = \"debug\" ] && [ \"$2\" = \"config\" ] && [ \"$3\" = \"--help\" ]; then echo 'debug config --pure'; exit 0; fi\nif [ \"$1\" = \"debug\" ] && [ \"$2\" = \"config\" ]; then echo '{}'; exit 0; fi",
        ),
        (
            "opencode-no-mini-sms-recovery",
            Channel::Sms,
            AgentKind::OpenCode,
            "opencode_cmd",
            "if [ \"$1\" = \"--version\" ]; then echo '1.19.5'; exit 0; fi\nif [ \"$1\" = \"--help\" ]; then echo 'Usage: opencode --agent --prompt --session'; exit 0; fi\nif [ \"$1\" = \"session\" ] && [ \"$2\" = \"list\" ]; then echo 'session list --format json --pure'; exit 0; fi\nif [ \"$1\" = \"debug\" ] && [ \"$2\" = \"config\" ] && [ \"$3\" = \"--help\" ]; then echo 'debug config --pure'; exit 0; fi\nif [ \"$1\" = \"debug\" ] && [ \"$2\" = \"config\" ]; then echo '{}'; exit 0; fi",
        ),
    ];

    for (label, channel, kind, env_key, body) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let probe_log = tmp.path().join(format!("{label}-probes.log"));
        let bad_bin = if kind == AgentKind::Codex {
            let version_file = tmp.path().join(format!("{label}-version.txt"));
            std::fs::write(&version_file, "codex-cli 0.177.0\n").unwrap();
            let cfg = format!(
                "VERSION_FILE={}\nTOUCH_FLAG=--version|{}\nTOUCH_FLAG=app-server|{}\n",
                version_file.display(),
                probe_log.display(),
                probe_log.display(),
            );
            crate::agent::compiled_fixture::install_fixture(tmp.path(), label, &cfg)
        } else {
            let script = tmp.path().join(format!("{label}.sh"));
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\necho \"$1\" >> '{}'\n{body}\nexit 0\n",
                    probe_log.display()
                ),
            )
            .unwrap();
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
            crate::agent::compiled_fixture::wrap_script(tmp.path(), label, &script, &[])
        };
        let bad_cmd = bad_bin.display().to_string();

        let cli = Cli::parse_from(["tasks"]);
        let mut app = fixtures::test_app_with_agent_command(&tmp, &cli, kind, &bad_cmd);
        // Recovery resolves the configured command from env.json, so write bad_cmd there!
        set_workspace_env_cmd(tmp.path(), env_key, &bad_cmd);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let recording = fixtures::TransportRecording::default();
        app.brain.replace_receiver_transport(recording.transport());

        let db = Db::open(app.context.workspace()).expect("state DB");
        let (accepted, actor) = match channel {
            Channel::Email => (
                accept_email_job(&app, &db, "recovery compatibility check", 100),
                fixtures::email_actor(),
            ),
            Channel::Sms => (
                accept_sms_receiver_job(&app, &db, "recovery compatibility check", 100),
                fixtures::sms_actor(),
            ),
        };

        let session = AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("session id");
        let scope = SessionScope::new(kind, app.context.workspace().id(), actor);
        SessionStore::register(&db, &session, "prior-recovery-owner", 41, &scope)
            .expect("register prior session");
        SessionStore::release(&db, "prior-recovery-owner").expect("release prior session");
        let binding = ReceiverSessionBinding::new(kind, session.as_str()).expect("binding");
        db.update_receiver_conversation(
            accepted.conversation_id(),
            "portable transcript",
            Some(&binding),
            clock.unix_ms(),
        )
        .expect("bind conversation");
        let conn = rusqlite::Connection::open(app.context.state_db_path()).expect("db conn");
        conn.execute(
            "UPDATE receiver_jobs
             SET state = 'retrying', attempt_kind = 'recovery', recovery_count = 1,
                 retry_at_unix_ms = ?1, retry_from_state = 'processing',
                 recovery_expires_at_unix_ms = ?2,
                 absolute_work_expires_at_unix_ms = ?3,
                 claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                 observation_instance = NULL, observation_session_id = NULL,
                 observation_revision = 0
             WHERE workspace_id = ?4 AND job_id = ?5",
            rusqlite::params![
                clock.unix_ms(),
                clock.unix_ms() + 300_000,
                clock.unix_ms() + 1_800_000,
                app.context.workspace().id().to_string(),
                accepted.job_id().to_string(),
            ],
        )
        .expect("persist due recovery job");

        settle_receiver_tick(&mut app);

        let logged = std::fs::read_to_string(&probe_log).unwrap_or_default();
        assert!(
            logged.lines().any(|l| l == "--version"),
            "{label}: recovery MUST actually invoke bad_bin compatibility probe (log={logged:?})"
        );
        assert!(
            !logged.lines().any(|l| l == "app-server" || l == "--agent"),
            "{label}: incompatible frontend must fail before app-server/spawn (log={logged:?})"
        );
        assert!(
            recording.launch_specs().is_empty(),
            "{label}: incompatible frontend must never spawn recovery"
        );
        let new_sessions: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM brain_sessions WHERE brain_instance_id != 'prior-recovery-owner'",
                [],
                |r| r.get(0),
            )
            .expect("count new brain_sessions");
        assert_eq!(
            new_sessions, 0,
            "{label}: refused recovery must not register a new brain_sessions row"
        );
        let job = db
            .receiver_job(accepted.job_id())
            .expect("load recovery job")
            .expect("recovery job exists");
        assert_ne!(
            job.state(),
            ReceiverJobState::Launched,
            "{label}: refused recovery must never transition to Launched"
        );
        assert_ne!(
            job.last_error(),
            Some("resume-unavailable"),
            "{label}: recovery must fail at compatibility planning, NOT resume-unavailable"
        );
        assert!(
            matches!(
                job.last_error(),
                Some("recovery-planning-failed" | "recovery-launch-planning-failed" | "launch-planning" | "recovery-exhausted")
            ),
            "{label}: expected planning-refusal error, got {:?}",
            job.last_error()
        );
    }
}
