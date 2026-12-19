use super::*;
use std::os::unix::fs::PermissionsExt as _;

#[test]
fn d42_manual_launch_error_surfaces_supported_codex_remedy_in_banner() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let err = anyhow::Error::new(AgentError::Frontend(
        "Codex is incompatible: version 0.179.0 is not supported; expected codex-cli 0.178.0."
            .to_owned(),
    ));
    app.report_manual_launch_error(&err);
    let banner = app.status.error().expect("error banner populated");
    assert!(
        banner.contains("0.178.0"),
        "banner must surface supported build remedy, got: {banner}"
    );
    assert!(
        banner.contains("0.179.0"),
        "banner must surface observed unsupported version, got: {banner}"
    );
}

#[test]
fn d42_resume_candidate_exists_rejects_unsupported_codex_build() {
    let tmp = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let app = fixtures::test_app(&tmp, &cli, AgentKind::Codex);
    let script = tmp.path().join("bad-codex.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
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
        .expect_err("resume_candidate_exists must reject unsupported Codex 0.179.0");
    assert!(
        err.to_string().contains("0.178.0"),
        "expected 0.178.0 in error, got: {err}"
    );
}

#[test]
fn d42_app_manual_launch_rejects_unsupported_codex_with_remedy_and_zero_spawn() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("bad-codex-app.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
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
        "Main launch must fail against unsupported Codex 0.179.0"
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

#[test]
fn d42_saved_mapping_additional_and_skill_refuse_unsupported_codex_without_mutating_state() {
    let tmp = tempfile::tempdir().unwrap();
    let script = tmp.path().join("bad-codex-saved.sh");
    std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let bad_bin =
        crate::agent::compiled_fixture::wrap_script(tmp.path(), "bad-codex-saved", &script, &[]);

    let cli = Cli::parse_from(["tasks"]);
    let mut app = fixtures::test_app_with_agent_command(
        &tmp,
        &cli,
        AgentKind::Codex,
        &bad_bin.display().to_string(),
    );
    let scope = SessionScope::new(
        AgentKind::Codex,
        app.context.workspace().id(),
        app.context.command().actor.clone(),
    );
    let saved_native = AgentSession::new("codex-saved-mapping-preserved").unwrap();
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

    let recording = fixtures::TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    // 1. Saved Main resume refusal preserves the exact saved mapping and native ID.
    assert!(!app.open_or_focus_brain(None));
    assert!(recording.launch_specs().is_empty());
    let after = app
        .services
        .manual_sessions(&scope)
        .expect("read saved mappings");
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].id, saved_record.id);
    assert_eq!(after[0].agent_session, saved_native);

    // 2. Additional manual launch refusal leaves zero new mappings and zero spawns.
    let extra_name = crate::manual_session::ManualSessionName::parse("Extra", &[]).unwrap();
    app.start_manual_session(extra_name);
    assert!(recording.launch_specs().is_empty());
    let after_add = app
        .services
        .manual_sessions(&scope)
        .expect("read saved mappings after additional");
    assert_eq!(after_add.len(), 1);
    assert_eq!(after_add[0].id, saved_record.id);

    // 3. Skill session launch refusal leaves zero spawns and surfaces remedy.
    app.run_skill_session(crate::skill_session::SkillSessionKey::DailyTriage);
    assert!(recording.launch_specs().is_empty());
    assert!(
        app.status
            .error()
            .is_some_and(|msg| msg.contains("0.178.0"))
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
        std::fs::write(&script, "#!/bin/sh\necho 'codex-cli 0.179.0'\n").unwrap();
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
            "#!/bin/sh\necho 'codex-cli 0.179.0'\n",
        ),
        (
            "codex-sms-recovery",
            Channel::Sms,
            AgentKind::Codex,
            "#!/bin/sh\necho 'codex-cli 0.179.0'\n",
        ),
        (
            "opencode-no-mini-email-recovery",
            Channel::Email,
            AgentKind::OpenCode,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '1.19.5'; exit 0; fi\nif [ \"$1\" = \"--help\" ]; then echo 'Usage: opencode [options]'; exit 0; fi\nexit 0\n",
        ),
    ];

    for (label, channel, kind, body) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join(format!("{label}.sh"));
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let bad_bin = crate::agent::compiled_fixture::wrap_script(tmp.path(), label, &script, &[]);

        let cli = Cli::parse_from(["tasks"]);
        let mut app = fixtures::test_app_with_agent_command(
            &tmp,
            &cli,
            kind,
            &bad_bin.display().to_string(),
        );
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
    }
}
