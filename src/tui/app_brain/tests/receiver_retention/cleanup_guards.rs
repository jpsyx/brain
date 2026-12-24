use super::super::receiver_durable_support::{ReceiverClock, accept_email_job};
use super::super::*;
use super::support::rotate_session_p_to_n;

use crate::state::ReceiverSessionBinding;

#[test]
fn d71_finding3_cleanup_branch2_excludes_fork_sessions() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let app = test_app(&temporary, &cli, AgentKind::Claude);
    let clock = ReceiverClock::new();
    let db = Db::open(app.context.workspace())
        .expect("state DB")
        .with_pid_alive(|_| false);
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        email_actor(),
    );
    let state_db = app.context.state_db_path();

    let job = accept_email_job(&app, &db, "fork exclusion check", 100);
    let claim = db
        .claim_next_receiver_run("fork-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
        .expect("claim")
        .expect("claimed");
    let placeholder = AgentSession::new("fork-placeholder").expect("session");
    let reg = db
        .register_receiver_session(job.conversation_id(), &placeholder, "fork-inst", 42, &scope)
        .expect("register");
    let fenced = db
        .fence_uncertain_ordinary_launch(
            claim.job().id(),
            claim.job().token(),
            "fork-inst",
            &reg,
            clock.unix_ms(),
        )
        .expect("fence")
        .expect("fenced");
    assert_eq!(fenced, "fork-placeholder");

    rusqlite::Connection::open(state_db)
        .expect("db")
        .execute(
            "UPDATE brain_sessions SET source = 'fork', locked_pid = 999999
             WHERE brain_instance_id = 'fork-inst' AND agent_session_id = 'fork-placeholder'",
            [],
        )
        .expect("mark fork");

    let effect = db
        .reconcile_next_receiver_job(clock.unix_ms() + 1)
        .expect("reconcile")
        .expect("pending cleanup effect");
    assert_eq!(effect.cleanup_instance(), Some("fork-inst"));
    assert_eq!(effect.cleanup_session_id(), Some("fork-placeholder"));
    assert!(
        !db.receiver_cleanup_registration_is_stale(&effect)
            .expect("stale check on fork"),
        "Branch 2 MUST reject session.source = 'fork' in receiver_cleanup_registration_is_stale"
    );
    assert!(
        !db.acknowledge_receiver_recovery_cleanup(
            claim.job().id(),
            claim.job().token(),
            "fork-inst",
            "fork-placeholder",
            clock.unix_ms() + 1,
        )
        .expect("ack check on fork"),
        "cleanup MUST reject session.source = 'fork' in release_exact_cleanup_registration"
    );

    // Also test a rotated 'fork' child (different from registered_session_id, exercising Branch 2).
    rotate_session_p_to_n(
        state_db,
        app.context.workspace().id(),
        "fork-inst",
        "fork-placeholder",
        "fork-rotated-child",
        Some("fork"),
        999_999,
    );
    rusqlite::Connection::open(state_db)
        .expect("db")
        .execute(
            "UPDATE receiver_jobs SET recovery_cleanup_session_id = 'fork-rotated-child'
             WHERE job_id = ?1",
            [claim.job().id().to_string()],
        )
        .expect("point fence at rotated fork");
    let fork_branch2_effect = db
        .reconcile_next_receiver_job(clock.unix_ms() + 2)
        .expect("reconcile fork branch2")
        .expect("effect");
    assert!(
        !db.receiver_cleanup_registration_is_stale(&fork_branch2_effect)
            .expect("stale check rotated fork"),
        "Branch 2 MUST reject rotated session.source = 'fork' in receiver_cleanup_registration_is_stale"
    );
    assert!(
        !db.acknowledge_receiver_recovery_cleanup(
            claim.job().id(),
            claim.job().token(),
            "fork-inst",
            "fork-rotated-child",
            clock.unix_ms() + 2,
        )
        .expect("ack check rotated fork"),
        "Branch 2 MUST reject rotated session.source = 'fork' in release_exact_cleanup_registration"
    );
}

#[test]
fn d71_finding3_cleanup_branch2_isolates_fresh_conflict_from_bystander_locks() {
    let temporary_fc = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let clock = ReceiverClock::new();
    let app_fc = test_app(&temporary_fc, &cli, AgentKind::Claude);
    let db_fc = Db::open(app_fc.context.workspace())
        .expect("state DB")
        .with_pid_alive(|_| false);
    let scope_fc = SessionScope::new(
        AgentKind::Claude,
        app_fc.context.workspace().id(),
        email_actor(),
    );
    let fc_db_path = app_fc.context.state_db_path();
    let job = accept_email_job(&app_fc, &db_fc, "fresh conflict isolation", 100);
    let prior = AgentSession::new("fc-prior-bound").expect("prior");
    SessionStore::register(&db_fc, &prior, "prior-inst", 41, &scope_fc).expect("reg prior");
    SessionStore::release(&db_fc, "prior-inst").expect("rel prior");
    let binding = ReceiverSessionBinding::new(AgentKind::Claude, prior.as_str()).unwrap();
    db_fc
        .update_receiver_conversation(
            job.conversation_id(),
            "summary",
            Some(&binding),
            clock.unix_ms(),
        )
        .expect("bind");
    let claim = db_fc
        .claim_next_receiver_run("fc-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
        .expect("claim")
        .expect("claimed");
    let placeholder = AgentSession::new("fc-placeholder").expect("placeholder");
    db_fc
        .register_receiver_session(
            job.conversation_id(),
            &placeholder,
            "fc-inst",
            42,
            &scope_fc,
        )
        .expect("register placeholder");
    let native = AgentSession::new("fc-native").expect("native");
    SessionStore::register(&db_fc, &native, "fc-inst", 999_999, &scope_fc).expect("reg native");
    // Seed an unrelated locked row on the same instance to prove fresh_conflict::release
    // unlocks ONLY fc-native instead of support::release_registration unlocking every row.
    let bystander = AgentSession::new("fc-bystander").expect("bystander");
    SessionStore::register(&db_fc, &bystander, "fc-inst", 555_555, &scope_fc)
        .expect("reg bystander");

    let conn = rusqlite::Connection::open(fc_db_path).expect("db");
    conn.execute(
        "UPDATE brain_sessions SET locked_pid = NULL WHERE agent_session_id = 'fc-placeholder'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE brain_sessions SET source = 'startup' WHERE agent_session_id = 'fc-native'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE receiver_jobs
         SET state = 'failed', attempt_kind = 'ordinary',
             claim_owner = NULL, claim_expires_at_unix_ms = NULL,
             last_error = 'recovery-native-session-unavailable',
             recovery_cleanup_instance = 'fc-inst',
             recovery_cleanup_session_id = 'fc-native'
         WHERE job_id = ?1",
        [claim.job().id().to_string()],
    )
    .unwrap();

    let effect = db_fc
        .reconcile_next_receiver_job(clock.unix_ms() + 1)
        .expect("reconcile")
        .expect("pending cleanup effect");
    assert_eq!(effect.cleanup_instance(), Some("fc-inst"));
    assert_eq!(effect.cleanup_session_id(), Some("fc-native"));
    assert!(
        !db_fc
            .receiver_cleanup_registration_is_stale(&effect)
            .expect("stale check"),
        "fresh_conflict with actual_session_id IS NULL must NOT bypass fresh_conflict::registration via Branch 2"
    );
    assert!(
        !db_fc
            .acknowledge_receiver_recovery_cleanup(
                claim.job().id(),
                claim.job().token(),
                "fc-inst",
                "fc-native",
                clock.unix_ms() + 1,
            )
            .expect("ack check"),
        "fresh_conflict with actual_session_id IS NULL must NOT bypass fresh_conflict::release via Branch 2"
    );

    // Restore source = 'fresh': fresh_conflict::release succeeds and unlocks ONLY fc-native.
    conn.execute(
        "UPDATE brain_sessions SET source = 'fresh' WHERE agent_session_id = 'fc-native'",
        [],
    )
    .unwrap();
    assert!(
        db_fc
            .receiver_cleanup_registration_is_stale(&effect)
            .expect("stale check fresh")
    );
    assert!(
        db_fc
            .acknowledge_receiver_recovery_cleanup(
                claim.job().id(),
                claim.job().token(),
                "fc-inst",
                "fc-native",
                clock.unix_ms() + 2,
            )
            .expect("ack fresh")
    );
    let bystander_pid: Option<i64> = conn
        .query_row(
            "SELECT locked_pid FROM brain_sessions WHERE agent_session_id = 'fc-bystander'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        bystander_pid,
        Some(555_555),
        "fresh_conflict::release must NOT unlock unrelated rows via support::release_registration"
    );
}

#[test]
fn d71_finding3_fence_uncertain_ordinary_launch_propagates_sqlite_error() {
    let temporary_err = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let clock = ReceiverClock::new();
    let app_err = test_app(&temporary_err, &cli, AgentKind::Claude);
    let db_err = Db::open(app_err.context.workspace()).expect("state DB");
    let scope_err = SessionScope::new(
        AgentKind::Claude,
        app_err.context.workspace().id(),
        email_actor(),
    );
    let job = accept_email_job(&app_err, &db_err, "cancel 357 error prop", 100);
    let claim = db_err
        .claim_next_receiver_run("err-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
        .expect("claim")
        .expect("claimed");
    let placeholder = AgentSession::new("err-placeholder").expect("placeholder");
    let reg = db_err
        .register_receiver_session(
            job.conversation_id(),
            &placeholder,
            "err-inst",
            42,
            &scope_err,
        )
        .expect("register");

    let conn = rusqlite::Connection::open(app_err.context.state_db_path()).expect("db");
    conn.execute_batch("ALTER TABLE brain_sessions RENAME TO brain_sessions_bak;")
        .expect("rename brain_sessions");

    let result = db_err.fence_uncertain_ordinary_launch(
        claim.job().id(),
        claim.job().token(),
        "err-inst",
        &reg,
        clock.unix_ms(),
    );
    assert!(
        result.is_err(),
        "fence_uncertain_ordinary_launch must propagate SQLite error from brain_sessions query instead of falling back to placeholder P"
    );
    conn.execute_batch("ALTER TABLE brain_sessions_bak RENAME TO brain_sessions;")
        .expect("restore");
}
