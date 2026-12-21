use super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::*;

use crate::server::receiver::Channel;
use crate::state::{
    CancelOutcome, CancelRequest, ReceiverAttemptKind, ReceiverConversationIdentity,
    ReceiverJobState, ReceiverSessionBinding,
};

fn accept_channel_job(
    app: &App,
    db: &Db,
    channel: Channel,
    prompt: &str,
    received_at_unix_ms: u64,
) -> crate::state::ReceiverAcceptance {
    match channel {
        Channel::Email => accept_email_job(app, db, prompt, received_at_unix_ms),
        Channel::Sms => accept_sms_job(app, db, prompt, received_at_unix_ms),
    }
}

fn count_registrations(state_db_path: &Path) -> i64 {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .query_row(
            "SELECT COUNT(*) FROM receiver_session_registrations",
            [],
            |row| row.get(0),
        )
        .expect("count registrations")
}

fn count_ready_notices(state_db_path: &Path, job_id: crate::state::ReceiverJobId) -> i64 {
    rusqlite::Connection::open(state_db_path)
        .expect("open db")
        .query_row(
            "SELECT COUNT(*) FROM receiver_deliveries
             WHERE job_id = ?1 AND response_kind = 'unavailable-notice' AND state = 'ready'",
            [job_id.to_string()],
            |row| row.get(0),
        )
        .expect("count ready notices")
}

/// Simulate `agent_session_start_hook.py` rotating placeholder `P` to native session `N != P`
/// with the given `source` and `pid`, clearing `P.locked_pid = NULL`.
fn rotate_session_p_to_n(
    state_db_path: &Path,
    workspace_id: WorkspaceId,
    instance: &str,
    placeholder_p: &str,
    native_n: &str,
    source: Option<&str>,
    pid: i32,
) {
    let conn = rusqlite::Connection::open(state_db_path).expect("open db");
    let (agent_kind, actor_id, channel): (String, String, String) = conn
        .query_row(
            "SELECT agent_kind, actor_id, channel FROM brain_sessions
             WHERE workspace_id = ?1 AND brain_instance_id = ?2 AND agent_session_id = ?3",
            rusqlite::params![workspace_id.to_string(), instance, placeholder_p],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("load placeholder row");
    conn.execute(
        "INSERT INTO brain_sessions
           (agent_kind, agent_session_id, brain_instance_id, locked_pid, source,
            workspace_id, actor_id, channel, created_at, last_active_at, completion_status)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 2000, 2000, 'active')",
        rusqlite::params![
            agent_kind,
            native_n,
            instance,
            pid,
            source,
            workspace_id.to_string(),
            actor_id,
            channel,
        ],
    )
    .expect("insert rotated session N");
    conn.execute(
        "UPDATE brain_sessions SET locked_pid = NULL
         WHERE workspace_id = ?1 AND brain_instance_id = ?2 AND agent_session_id = ?3",
        rusqlite::params![workspace_id.to_string(), instance, placeholder_p],
    )
    .expect("clear placeholder P locked_pid");
}

#[test]
fn d71_finding2_cancel_spawned_active_fences_rotated_session_in_tx_and_handles_post_fence_dead_pid_restart()
{
    for channel in [Channel::Email, Channel::Sms] {
        // Subcase A: P -> N rotation happens AFTER caller sampled P outside the transaction
        // (window (a) in cancel_spawned_active_receiver) -> cancel_receiver_run MUST read
        // the live locked session N inside its BEGIN IMMEDIATE transaction instead of fencing stale P.
        {
            let temporary = tempfile::tempdir().expect("tempdir");
            let cli = Cli::parse_from(["tasks"]);
            let mut app = test_app(&temporary, &cli, AgentKind::Claude);
            app.receiver.record_intent(true);
            let clock = ReceiverClock::new();
            app.services
                .replace_receiver_sync_runtime(Box::new(clock.clone()));
            let db = Db::open(app.context.workspace()).expect("state DB");
            let first = accept_channel_job(&app, &db, channel, "cancel rotation in-tx", 100);

            let transport = TransportRecording::default();
            app.brain.replace_receiver_transport(transport.transport());
            app.tick_receiver();
            assert_eq!(transport.launch_specs().len(), 1);

            let conn = rusqlite::Connection::open(app.context.state_db_path()).expect("db");
            let (inst, placeholder_p): (String, String) = conn
                .query_row(
                    "SELECT brain_instance_id, registered_session_id
                     FROM receiver_session_registrations LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .expect("load active registration");
            let native_n = format!("rotated-in-tx-{}", uuid::Uuid::new_v4());
            let pid = i32::try_from(std::process::id()).unwrap();
            rotate_session_p_to_n(
                app.context.state_db_path(),
                app.context.workspace().id(),
                &inst,
                &placeholder_p,
                &native_n,
                Some("startup"),
                pid,
            );

            // Simulate caller passing stale actual_session_id = Some(P) sampled before rotation.
            let loaded = db
                .receiver_job(first.job_id())
                .expect("load")
                .expect("exists");
            let actor = match channel {
                Channel::Email => email_actor(),
                Channel::Sms => sms_actor(),
            };
            let request = CancelRequest {
                workspace_id: app.context.workspace().id(),
                job_id: loaded.id(),
                token: loaded.token(),
                conversation_id: loaded.conversation_id(),
                actor,
                channel,
                agent_kind: AgentKind::Claude,
                attempt_kind: ReceiverAttemptKind::Ordinary,
                claim_owner: inst.clone(),
                instance: Some(inst.clone()),
                pid,
                handle_generation: 1,
                registered_session_id: Some(placeholder_p.clone()),
                actual_session_id: Some(placeholder_p.clone()),
                observation_revision: None,
                spawned_locally: true,
                now_unix_ms: clock.unix_ms(),
            };
            let outcome = db.cancel_receiver_run(&request).expect("cancel");
            let CancelOutcome::Canceled {
                cleanup: Some(effect),
            } = outcome
            else {
                panic!("{channel:?}: expected Canceled with cleanup effect");
            };
            assert_eq!(
                effect.cleanup_session_id(),
                Some(native_n.as_str()),
                "{channel:?}: cancel_receiver_run must fence live locked N inside BEGIN IMMEDIATE, not stale P"
            );
            let after = db.receiver_job(first.job_id()).unwrap().unwrap();
            assert_eq!(
                after.recovery_cleanup_session_id(),
                Some(native_n.as_str())
            );
        }

        // Subcase B: Post-fence / pre-revoke_grant P -> N rotation after cancel_receiver_run
        // committed recovery_cleanup_session_id = 'P' + child shutdown failed + TUI exited.
        // On dead-PID restart, P.locked_pid IS NULL and N.locked_pid = dead_pid.
        // MUST NOT wedge forever: live PID returns Ok(false), dead PID returns Ok(true),
        // restart cleanup unlocks BOTH P and N, promotes 1 ready notice, settles to AnswerReady,
        // and unblocks later FIFO work!
        {
            let temporary = tempfile::tempdir().expect("tempdir");
            let cli = Cli::parse_from(["tasks"]);
            let mut app = test_app(&temporary, &cli, AgentKind::Claude);
            app.receiver.record_intent(true);
            let clock = ReceiverClock::new();
            app.services
                .replace_receiver_sync_runtime(Box::new(clock.clone()));
            let db = Db::open(app.context.workspace()).expect("state DB");
            let first = accept_channel_job(&app, &db, channel, "post-fence cancel rotation", 100);
            let later = accept_channel_job(&app, &db, channel, "later fifo follower", 200);

            let transport = TransportRecording::default();
            transport.fail_next_shutdown("stuck child on cancel");
            app.brain.replace_receiver_transport(transport.transport());
            app.tick_receiver();
            let handle = app.brain.projected_handles()[0];

            let outcome = app.close_receiver_tab(handle);
            assert_eq!(
                outcome,
                crate::tui::app_brain::receiver::ReceiverCloseOutcome::CleanupRetrying
            );

            let fenced = db.receiver_job(first.job_id()).unwrap().unwrap();
            let inst = fenced
                .recovery_cleanup_instance()
                .expect("fenced instance")
                .to_owned();
            let fenced_p = fenced
                .recovery_cleanup_session_id()
                .expect("fenced P")
                .to_owned();

            // Simulate post-fence pre-revoke_grant hook rotation P -> N while child PID is live.
            let rotated_n = format!("post-fence-rotated-{}", uuid::Uuid::new_v4());
            let live_pid = i32::try_from(std::process::id()).unwrap();
            rotate_session_p_to_n(
                app.context.state_db_path(),
                app.context.workspace().id(),
                &inst,
                &fenced_p,
                &rotated_n,
                Some("startup"),
                live_pid,
            );

            let effect = db
                .reconcile_next_receiver_job(clock.unix_ms())
                .expect("reconcile")
                .expect("pending cleanup effect");
            assert_eq!(effect.cleanup_instance(), Some(inst.as_str()));
            assert_eq!(effect.cleanup_session_id(), Some(fenced_p.as_str()));
            assert!(
                !db.receiver_cleanup_registration_is_stale(&effect)
                    .expect("stale check with live rotated PID"),
                "{channel:?}: live rotated PID must NOT be considered stale"
            );

            // Now simulate process death: mark rotated N's PID dead.
            rusqlite::Connection::open(app.context.state_db_path())
                .expect("db")
                .execute(
                    "UPDATE brain_sessions SET locked_pid = 999999
                     WHERE brain_instance_id = ?1 AND agent_session_id = ?2",
                    rusqlite::params![&inst, &rotated_n],
                )
                .expect("mark rotated N dead");
            assert!(
                db.receiver_cleanup_registration_is_stale(&effect)
                    .expect("stale check with dead rotated PID"),
                "{channel:?}: dead rotated N with P.locked_pid = NULL must be detected as stale (no permanent wedge!)"
            );

            // Restart a fresh TUI and tick: must settle first job to AnswerReady,
            // unlock BOTH P and N, delete registration, and allow later FIFO job to proceed.
            let mut restarted = test_app(&temporary, &cli, AgentKind::Claude);
            restarted.receiver.record_intent(true);
            restarted
                .services
                .replace_receiver_sync_runtime(Box::new(clock.clone()));
            let restarted_transport = TransportRecording::default();
            restarted
                .brain
                .replace_receiver_transport(restarted_transport.transport());

            clock.advance(std::time::Duration::from_secs(10));
            restarted.tick_receiver();

            let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
            assert_eq!(
                settled.state(),
                ReceiverJobState::AnswerReady,
                "{channel:?}: post-fence P->N dead-PID restart must settle to AnswerReady"
            );
            assert_eq!(settled.recovery_cleanup_instance(), None);
            assert_eq!(settled.recovery_cleanup_session_id(), None);
            assert_eq!(count_ready_notices(app.context.state_db_path(), first.job_id()), 1);

            let locked_for_inst: i64 = rusqlite::Connection::open(app.context.state_db_path())
                .expect("db")
                .query_row(
                    "SELECT COUNT(*) FROM brain_sessions
                     WHERE brain_instance_id = ?1 AND locked_pid IS NOT NULL",
                    [&inst],
                    |row| row.get(0),
                )
                .expect("count locked");
            assert_eq!(
                locked_for_inst, 0,
                "{channel:?}: both P and rotated N must be unlocked"
            );
            assert_eq!(
                restarted_transport.launch_specs().len(),
                1,
                "{channel:?}: later FIFO job must advance once post-fence rotated job settles"
            );
            assert_ne!(
                db.receiver_job(later.job_id()).unwrap().unwrap().state(),
                ReceiverJobState::Queued
            );
        }

        // Subcase C: Active Ctrl+X close (`close_receiver_tab`) AFTER P -> N rotation settles live
        // cleanly to AnswerReady with 1 ready notice, 0 registrations, and unlocked N.
        {
            let temporary = tempfile::tempdir().expect("tempdir");
            let cli = Cli::parse_from(["tasks"]);
            let mut app = test_app(&temporary, &cli, AgentKind::Claude);
            app.receiver.record_intent(true);
            let clock = ReceiverClock::new();
            app.services
                .replace_receiver_sync_runtime(Box::new(clock));
            let db = Db::open(app.context.workspace()).expect("state DB");
            let first = accept_channel_job(&app, &db, channel, "live cancel after rotation", 100);

            let transport = TransportRecording::default();
            app.brain.replace_receiver_transport(transport.transport());
            app.tick_receiver();
            let handle = app.brain.projected_handles()[0];

            let conn = rusqlite::Connection::open(app.context.state_db_path()).expect("db");
            let (inst, placeholder_p): (String, String) = conn
                .query_row(
                    "SELECT brain_instance_id, registered_session_id
                     FROM receiver_session_registrations LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .expect("load active reg");
            let native_n = format!("live-cancel-rotated-{}", uuid::Uuid::new_v4());
            let pid = i32::try_from(std::process::id()).unwrap();
            rotate_session_p_to_n(
                app.context.state_db_path(),
                app.context.workspace().id(),
                &inst,
                &placeholder_p,
                &native_n,
                Some("startup"),
                pid,
            );

            let outcome = app.close_receiver_tab(handle);
            assert_eq!(
                outcome,
                crate::tui::app_brain::receiver::ReceiverCloseOutcome::Canceled,
                "{channel:?}: live Ctrl+X close after P->N rotation must settle as Canceled"
            );
            let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
            assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
            assert_eq!(settled.recovery_cleanup_instance(), None);
            assert_eq!(count_registrations(app.context.state_db_path()), 0);
            assert_eq!(
                count_ready_notices(app.context.state_db_path(), first.job_id()),
                1
            );
        }
    }
}

struct OrderProbingTransport {
    state_db: PathBuf,
    workspace_id: WorkspaceId,
    events: Arc<Mutex<Vec<&'static str>>>,
    shutdown_calls: Arc<Mutex<usize>>,
    rotated_n: String,
}

impl AgentTransport for OrderProbingTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        rusqlite::Connection::open(&self.state_db)
            .expect("db")
            .execute_batch(
                "CREATE TRIGGER block_fence_until_shutdown
                 BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                 BEGIN SELECT RAISE(ABORT, 'fence called before shutdown'); END;",
            )
            .expect("install trigger");
        Err(AgentError::Transport("injected spawn error".to_owned()))
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        false
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        let call_num = {
            let mut calls = self.shutdown_calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        if call_num == 1 {
            return Err(AgentError::Transport("initial stuck child".to_owned()));
        }
        self.events.lock().unwrap().push("shutdown");
        let conn = rusqlite::Connection::open(&self.state_db).expect("db");
        let (inst, placeholder_p): (String, String) = conn
            .query_row(
                "SELECT brain_instance_id, registered_session_id
                 FROM receiver_session_registrations LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("load reg");
        let pid = i32::try_from(std::process::id()).unwrap();
        rotate_session_p_to_n(
            &self.state_db,
            self.workspace_id,
            &inst,
            &placeholder_p,
            &self.rotated_n,
            Some("startup"),
            pid,
        );
        conn.execute_batch("DROP TRIGGER block_fence_until_shutdown;")
            .expect("drop trigger");
        Ok(())
    }
}

#[test]
fn d71_finding2_shutdown_launch_cleanup_runs_controller_shutdown_before_retry_fence() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.receiver.record_intent(true);
    let clock = ReceiverClock::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let db = Db::open(app.context.workspace()).expect("state DB");
    let first = accept_email_job(&app, &db, "shutdown ordering before fence", 100);

    let state_db = app.context.state_db_path().to_path_buf();
    let workspace_id = app.context.workspace().id();
    let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));

    let rotated_n = format!("shutdown-rotated-{}", uuid::Uuid::new_v4());
    let shutdown_calls = Arc::new(Mutex::new(0));
    app.brain
        .replace_receiver_transport(Box::new(OrderProbingTransport {
            state_db: state_db.clone(),
            workspace_id,
            events: Arc::clone(&events),
            shutdown_calls: Arc::clone(&shutdown_calls),
            rotated_n: rotated_n.clone(),
        }));

    app.tick_receiver();
    assert_eq!(*shutdown_calls.lock().unwrap(), 1);
    // Initial fence failed because trigger was active -> job is NOT yet fenced.
    assert_eq!(
        db.receiver_job(first.job_id())
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance(),
        None
    );

    // Block artifact cleanup so shutdown_receiver_runtime stops right after shutdown + retry-fence:
    // - If shutdown.rs erroneously fences BEFORE controller.shutdown(), the trigger blocks fencing
    //   and recovery_cleanup_session_id stays None!
    // - Once shutdown.rs runs controller.shutdown() BEFORE fencing, shutdown() drops the trigger
    //   and rotates P->N, so the subsequent fence SUCCEEDS and records rotated_n!
    let inst: String = rusqlite::Connection::open(&state_db)
        .expect("db")
        .query_row(
            "SELECT brain_instance_id FROM receiver_session_registrations LIMIT 1",
            [],
            |row| row.get(0),
        )
        .expect("inst");
    let blocker = app
        .context
        .workspace()
        .paths()
        .cache_dir()
        .join(format!("responses/{inst}.json"));
    std::fs::create_dir_all(&blocker).expect("create artifact blocker dir");

    app.shutdown_receiver_runtime();

    assert_eq!(*shutdown_calls.lock().unwrap(), 2);
    assert_eq!(*events.lock().unwrap(), vec!["shutdown"]);
    let fenced_after = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(
        fenced_after.recovery_cleanup_instance(),
        Some(inst.as_str()),
        "shutdown_receiver_runtime must call controller.shutdown() before retrying fence so retry-fence succeeds"
    );
    assert_eq!(
        fenced_after.recovery_cleanup_session_id(),
        Some(rotated_n.as_str()),
        "retry-fence after controller.shutdown() must capture the post-shutdown rotated session N"
    );

    // Remove artifact blocker and verify dead-PID restart settles the fenced rotated_n cleanly!
    std::fs::remove_dir(&blocker).expect("remove artifact blocker dir");
    rusqlite::Connection::open(&state_db)
        .expect("db")
        .execute(
            "UPDATE brain_sessions SET locked_pid = 999999 WHERE locked_pid IS NOT NULL",
            [],
        )
        .expect("mark dead pid");
    let mut restarted = test_app(&temporary, &cli, AgentKind::Claude);
    restarted.receiver.record_intent(true);
    restarted
        .services
        .replace_receiver_sync_runtime(Box::new(clock));
    restarted.tick_receiver();
    let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
    assert_eq!(settled.recovery_cleanup_instance(), None);
    assert_eq!(count_registrations(&state_db), 0);
    assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
}

#[test]
fn d71_finding3_cleanup_branch2_excludes_fork_isolates_fresh_conflict_and_propagates_fence_db_error()
{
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

    // Subcase A: session.source = 'fork' MUST be rejected by BOTH
    // receiver_cleanup_registration_is_stale and acknowledge_receiver_recovery_cleanup.
    {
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

        // Also test a rotated 'fork' child (different from registered_session_id, specifically exercising Branch 2).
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

    // Subcase B: fresh_conflict (last_error = 'recovery-native-session-unavailable') with
    // actual_session_id IS NULL MUST NOT match Branch 2; it must stay isolated in
    // fresh_conflict::registration / fresh_conflict::release (which requires source = 'fresh'
    // AND unlocks/deletes ONLY the exact conflicting row, NOT unrelated sessions on the same
    // workspace/conversation/instance).
    {
        let temporary_fc = tempfile::tempdir().expect("tempdir");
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
        // Seed a second unrelated locked row on the same instance so we can prove
        // fresh_conflict::release runs (unlocking ONLY fc-native) instead of support::release_registration
        // (which would unlock every row for fc-inst!).
        let bystander = AgentSession::new("fc-bystander").expect("bystander");
        SessionStore::register(&db_fc, &bystander, "fc-inst", 555_555, &scope_fc)
            .expect("reg bystander");

        // Mark job as failed with last_error = 'recovery-native-session-unavailable',
        // fenced to fc-native, and set fc-native.source = 'startup' (which fresh_conflict
        // MUST reject because fresh_conflict requires source = 'fresh'!).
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
        // Because fc-native.source = 'startup' (not 'fresh'), fresh_conflict::registration
        // MUST return None -> stale check MUST return Ok(false) (Branch 2 MUST NOT bypass it!).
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

        // Now restore source = 'fresh': fresh_conflict::release succeeds and unlocks ONLY fc-native,
        // leaving bystander's locked_pid = 555_555 untouched! (support::release_registration would
        // have wiped bystander's lock!)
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

    // Subcase C: cancel.rs:357 must propagate SQLite errors on brain_sessions lookup
    // instead of swallowing them with `.ok()` and falling back to placeholder P!
    {
        let temporary_err = tempfile::tempdir().expect("tempdir");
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
}

#[test]
fn d71_b4_store_guards_final_answer_and_notice_no_authorized_destination() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let cli = Cli::parse_from(["tasks"]);
    let app = test_app(&temporary, &cli, AgentKind::Claude);
    let clock = ReceiverClock::new();
    let db = Db::open(app.context.workspace()).expect("state DB");
    let scope = SessionScope::new(
        AgentKind::Claude,
        app.context.workspace().id(),
        email_actor(),
    );

    // 1. ExistingTerminalIntent::FinalAnswer MUST be rejected by BOTH
    //    fence_uncertain_ordinary_launch (Ok(None)) and terminalize_uncertain_receiver_launch (Ok(false)).
    {
        let accepted = accept_email_job(&app, &db, "final answer guard", 100);
        let claim = db
            .claim_next_receiver_run("fa-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
            .expect("claim")
            .expect("claimed");
        let session = AgentSession::new("fa-sess").expect("sess");
        let reg = db
            .register_receiver_session(
                accepted.conversation_id(),
                &session,
                "fa-inst",
                42,
                &scope,
            )
            .expect("register");
        rusqlite::Connection::open(app.context.state_db_path())
            .expect("db")
            .execute(
                "INSERT INTO receiver_deliveries
                   (delivery_id, job_id, job_token, response_kind, envelope_json,
                    state, attempt_count, created_at_unix_ms, updated_at_unix_ms)
                 VALUES (?1, ?2, ?3, 'final-answer', '{}', 'ready', 0, ?4, ?4)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    claim.job().id().to_string(),
                    claim.job().token().to_string(),
                    clock.unix_ms(),
                ],
            )
            .expect("insert final-answer delivery");

        assert_eq!(
            db.fence_uncertain_ordinary_launch(
                claim.job().id(),
                claim.job().token(),
                "fa-inst",
                &reg,
                clock.unix_ms(),
            )
            .expect("fence guard"),
            None,
            "fence_uncertain_ordinary_launch must reject ExistingTerminalIntent::FinalAnswer"
        );
        assert!(
            !db.terminalize_uncertain_receiver_launch(
                claim.job().id(),
                claim.job().token(),
                "fa-inst",
                Some(&reg),
                clock.unix_ms(),
            )
            .expect("terminalize guard"),
            "terminalize_uncertain_receiver_launch must reject ExistingTerminalIntent::FinalAnswer"
        );
    }

    // 2. NoticeNoAuthorizedDestination: unreplyable inbound job -> BOTH fence and terminalize
    //    record state = 'failed', last_error = 'notice-no-authorized-destination', 0 deliveries.
    for use_fence in [true, false] {
        let temporary_un = tempfile::tempdir().expect("tempdir");
        let app_un = test_app(&temporary_un, &cli, AgentKind::Claude);
        let db_un = Db::open(app_un.context.workspace()).expect("state DB");
        let scope_un = SessionScope::new(
            AgentKind::Claude,
            app_un.context.workspace().id(),
            sms_actor(),
        );
        let mut inbound = receiver_job(&app_un, sms_actor(), Channel::Sms, "unreplyable sms");
        inbound.job_id = uuid::Uuid::new_v4();
        inbound.received_at_unix_ms = 100;
        inbound.provider_id = Some(format!("provider-{}", inbound.job_id));
        inbound.response_sender = String::new(); // triggers ReceiverDeliveryRenderError
        let identity = ReceiverConversationIdentity::sms(
            app_un.context.workspace().id(),
            sms_actor().user_id().clone(),
        );
        let accepted = db_un
            .accept_receiver_job(&inbound, &identity)
            .expect("accept unreplyable");
        let claim = db_un
            .claim_next_receiver_run("un-inst", clock.unix_ms(), clock.unix_ms() + 30_000)
            .expect("claim")
            .expect("claimed");
        let session = AgentSession::new("un-sess").expect("sess");
        let reg = db_un
            .register_receiver_session(
                accepted.conversation_id(),
                &session,
                "un-inst",
                42,
                &scope_un,
            )
            .expect("register");

        if use_fence {
            let fenced = db_un
                .fence_uncertain_ordinary_launch(
                    claim.job().id(),
                    claim.job().token(),
                    "un-inst",
                    &reg,
                    clock.unix_ms(),
                )
                .expect("fence unreplyable");
            assert!(
                fenced.as_deref() == Some("un-sess"),
                "use_fence={use_fence}: expected fenced session id"
            );
        } else {
            assert!(
                db_un
                    .terminalize_uncertain_receiver_launch(
                        claim.job().id(),
                        claim.job().token(),
                        "un-inst",
                        Some(&reg),
                        clock.unix_ms(),
                    )
                    .expect("terminalize unreplyable")
            );
        }

        let loaded = db_un
            .receiver_job(accepted.job_id())
            .expect("load")
            .expect("job");
        assert!(
            loaded.state() == ReceiverJobState::Failed,
            "use_fence={use_fence}: unreplyable destination must set state Failed"
        );
        assert!(
            loaded.last_error() == Some("notice-no-authorized-destination"),
            "use_fence={use_fence}: unreplyable destination must set notice-no-authorized-destination"
        );
        let deliveries: i64 = rusqlite::Connection::open(app_un.context.state_db_path())
            .expect("db")
            .query_row(
                "SELECT COUNT(*) FROM receiver_deliveries WHERE job_id = ?1",
                [accepted.job_id().to_string()],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            deliveries == 0,
            "use_fence={use_fence}: unreplyable destination must insert 0 deliveries"
        );
    }
}
