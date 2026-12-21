use super::receiver_durable_support::{ReceiverClock, accept_email_job, accept_sms_job};
use super::*;

use crate::server::receiver::Channel;
use crate::state::{ReceiverJobState, ReceiverSessionBinding};
use crate::tui::receiver::{DurableReceiverRun, ReceiverLaunchBoundary};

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

fn rotate_session_in_db(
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
        .expect("load placeholder");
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
    .expect("insert N");
    conn.execute(
        "UPDATE brain_sessions SET locked_pid = NULL
         WHERE workspace_id = ?1 AND brain_instance_id = ?2 AND agent_session_id = ?3",
        rusqlite::params![workspace_id.to_string(), instance, placeholder_p],
    )
    .expect("unlock P");
}

struct RotatingFailingSpawnTransport {
    state_db: PathBuf,
    workspace_id: WorkspaceId,
    native_n: String,
    source: Option<String>,
    fail_shutdowns: usize,
}

impl AgentTransport for RotatingFailingSpawnTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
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
        rotate_session_in_db(
            &self.state_db,
            self.workspace_id,
            &inst,
            &placeholder_p,
            &self.native_n,
            self.source.as_deref(),
            pid,
        );
        Err(AgentError::Transport(
            "spawn err after hook rotation".to_owned(),
        ))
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
        if self.fail_shutdowns > 0 {
            self.fail_shutdowns -= 1;
            return Err(AgentError::Transport("stuck child".to_owned()));
        }
        Ok(())
    }
}

struct OrderCheckTransport {
    clock: ReceiverClock,
    state_db: PathBuf,
    shutdown_seen_before_fence: Arc<Mutex<bool>>,
}

impl AgentTransport for OrderCheckTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        self.clock.advance(std::time::Duration::from_secs(31));
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Ok(())
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        let fenced: Option<String> = rusqlite::Connection::open(&self.state_db)
            .expect("db")
            .query_row(
                "SELECT recovery_cleanup_instance FROM receiver_jobs LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("select fence");
        *self.shutdown_seen_before_fence.lock().unwrap() = fenced.is_none();
        Ok(())
    }
}

#[test]
fn d71_b4_rotated_fresh_session_and_non_fresh_sources_live_shutdown_restart_and_idempotency() {
    let sources: [(Option<&str>, Channel); 5] = [
        (Some("startup"), Channel::Email),
        (Some("compact"), Channel::Sms),
        (Some("clear"), Channel::Email),
        (Some("new"), Channel::Sms),
        (None, Channel::Email),
    ];
    for (idx, (source, channel)) in sources.into_iter().enumerate() {
        for bound_prior in [false, true] {
            // Mode 0: live settlement + idempotency; Mode 1: orderly shutdown; Mode 2: dead-PID restart.
            for mode in 0..3 {
                let temporary = tempfile::tempdir().expect("tempdir");
                let cli = Cli::parse_from(["tasks"]);
                let mut app = test_app(&temporary, &cli, AgentKind::Claude);
                app.receiver.record_intent(true);
                let clock = ReceiverClock::new();
                app.services
                    .replace_receiver_sync_runtime(Box::new(clock.clone()));
                let db = Db::open(app.context.workspace()).expect("state DB");
                let first =
                    accept_channel_job(&app, &db, channel, "rotated non-fresh source", 100);

                if bound_prior {
                    let prior = ReceiverSessionBinding::new(AgentKind::Claude, "prior-missing")
                        .expect("binding");
                    db.update_receiver_conversation(
                        first.conversation_id(),
                        "prior summary",
                        Some(&prior),
                        clock.unix_ms(),
                    )
                    .expect("bind prior");
                }

                // Rotate P -> N inside spawn() BEFORE spawn_prepared fences, so fencing observes N!
                let state_db = app.context.state_db_path().to_path_buf();
                let workspace_id = app.context.workspace().id();
                let native_n = format!("rotated-src-{idx}-{bound_prior}-{mode}");

                let fail_shutdowns = if mode == 2 { 2 } else { 1 };
                app.brain
                    .replace_receiver_transport(Box::new(RotatingFailingSpawnTransport {
                        state_db: state_db.clone(),
                        workspace_id,
                        native_n: native_n.clone(),
                        source: source.map(str::to_owned),
                        fail_shutdowns,
                    }));

                app.tick_receiver();
                let fenced = db.receiver_job(first.job_id()).unwrap().unwrap();
                assert_eq!(fenced.state(), ReceiverJobState::Failed);
                assert_eq!(
                    fenced.recovery_cleanup_session_id(),
                    Some(native_n.as_str()),
                    "source={source:?} bound={bound_prior} mode={mode}: fence must capture rotated N"
                );

                match mode {
                    0 => {
                        // Verify fence_uncertain_ordinary_launch idempotency on rotated N != P,
                        // then restore LaunchCleanupPending and settle live.
                        let run = app.receiver.take_durable_run();
                        let DurableReceiverRun::LaunchCleanupPending(pending) = run else {
                            panic!("expected LaunchCleanupPending");
                        };
                        let idempotent = db
                            .fence_uncertain_ordinary_launch(
                                pending.claimed.claim.job().id(),
                                pending.claimed.claim.job().token(),
                                pending.claimed.claim.claim().owner(),
                                &pending.attribution,
                                clock.unix_ms(),
                            )
                            .expect("idempotent fence");
                        assert_eq!(
                            idempotent.as_deref(),
                            Some(native_n.as_str()),
                            "fence_uncertain_ordinary_launch must be idempotent on rotated N"
                        );
                        app.receiver
                            .store_durable_run(DurableReceiverRun::LaunchCleanupPending(pending));
                        app.tick_receiver();
                        app.tick_receiver();

                        let settled_live = db.receiver_job(first.job_id()).unwrap().unwrap();
                        assert_eq!(
                            settled_live.state(),
                            ReceiverJobState::AnswerReady,
                            "source={source:?} bound={bound_prior} mode=0: must settle to AnswerReady"
                        );
                        assert_eq!(settled_live.recovery_cleanup_instance(), None);
                        assert_eq!(count_registrations(&state_db), 0);
                        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);

                        let extra = TransportRecording::default();
                        app.brain.replace_receiver_transport(extra.transport());
                        clock.advance(std::time::Duration::from_secs(125));
                        app.tick_receiver();
                        assert_eq!(
                            extra.launch_specs().len(),
                            0,
                            "source={source:?} bound={bound_prior}: 0 duplicate spawns past +125s"
                        );
                    }
                    1 => {
                        app.shutdown_receiver_runtime();
                    }
                    _ => {
                        app.shutdown_receiver_runtime();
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
                            .replace_receiver_sync_runtime(Box::new(clock.clone()));
                        let extra = TransportRecording::default();
                        restarted
                            .brain
                            .replace_receiver_transport(extra.transport());
                        clock.advance(std::time::Duration::from_secs(125));
                        restarted.tick_receiver();
                        assert_eq!(extra.launch_specs().len(), 0);
                    }
                }
                if mode != 0 {
                    let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
                    assert_eq!(
                        settled.state(),
                        ReceiverJobState::AnswerReady,
                        "source={source:?} bound={bound_prior} mode={mode}: must settle to AnswerReady"
                    );
                    assert_eq!(settled.recovery_cleanup_instance(), None);
                    assert_eq!(count_registrations(&state_db), 0);
                    assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
                }
            }
        }
    }
}

#[test]
fn d71_b4_prefence_transient_db_error_skips_125s_requeue_retries_tick2_and_does_not_swallow_other_instance()
{
    // Subcase A: transient DB error on initial fence AND tick-1 prefence ->
    // prefence_failed = true skips reconcile_receiver_job() at +125s (0 duplicate spawns),
    // then once DB error clears, tick-2 prefences BEFORE reconcile_receiver_job() and settles!
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "prefence transient error", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("stuck 1");
        transport.fail_next_shutdown("stuck 2");
        app.brain.replace_receiver_transport(transport.transport());

        // Block fence_uncertain_ordinary_launch UPDATE on receiver_jobs at spawn boundary.
        let trigger_db = state_db.clone();
        app.receiver.install_launch_boundary_hook(
            ReceiverLaunchBoundary::Spawn,
            Box::new(move || {
                rusqlite::Connection::open(&trigger_db)
                    .expect("db")
                    .execute_batch(
                        "CREATE TRIGGER fail_prefence_update
                         BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                         BEGIN SELECT RAISE(ABORT, 'transient fence error'); END;",
                    )
                    .expect("install trigger");
            }),
        );

        app.tick_receiver();
        assert_eq!(transport.launch_specs().len(), 1);
        assert_eq!(
            db.receiver_job(first.job_id())
                .unwrap()
                .unwrap()
                .recovery_cleanup_instance(),
            None,
            "initial fence failed due to transient trigger"
        );

        // Advance +125s while trigger is STILL active: prefence fails -> prefence_failed = true ->
        // MUST skip reconcile_receiver_job() so 120s RequeuePreAcceptance NEVER fires!
        clock.advance(std::time::Duration::from_secs(125));
        app.tick_receiver();
        assert_eq!(
            transport.launch_specs().len(),
            1,
            "prefence_failed must skip reconcile_receiver_job at +125s (0 duplicate spawns)"
        );
        assert_ne!(
            db.receiver_job(first.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::Retrying,
            "must NOT RequeuePreAcceptance while prefence_failed"
        );

        // Clear transient DB error -> next ticks prefence BEFORE reconcile_receiver_job,
        // stop child, acknowledge cleanup, and settle cleanly to AnswerReady!
        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute_batch("DROP TRIGGER fail_prefence_update;")
            .expect("drop trigger");
        app.tick_receiver();
        app.tick_receiver();
        app.tick_receiver();

        let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
        assert_eq!(settled.recovery_cleanup_instance(), None);
        assert_eq!(count_registrations(&state_db), 0);
        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
        assert_eq!(transport.launch_specs().len(), 1);
    }

    // Subcase B: recovery.rs:143 MUST NOT swallow a cleanup effect belonging to a DIFFERENT
    // cleanup_instance even when job_id and token match the local LaunchCleanupPending!
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "other instance cleanup guard", 100);
        let state_db = app.context.state_db_path().to_path_buf();
        let scope = SessionScope::new(
            AgentKind::Claude,
            app.context.workspace().id(),
            email_actor(),
        );

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("stuck 1");
        transport.fail_next_shutdown("stuck 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        // Now overwrite the durable cleanup fence on the SAME job_id + token so it belongs to
        // a DIFFERENT dead instance `'other-dead-inst'`.
        let other_sess = AgentSession::new("other-dead-sess").expect("sess");
        db.register_receiver_session(
            first.conversation_id(),
            &other_sess,
            "other-dead-inst",
            999_999,
            &scope,
        )
        .expect("register other dead inst");
        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute(
                "UPDATE receiver_jobs
                 SET recovery_cleanup_instance = 'other-dead-inst',
                     recovery_cleanup_session_id = 'other-dead-sess'
                 WHERE job_id = ?1",
                [first.job_id().to_string()],
            )
            .expect("reassign fence to other dead inst");

        // Tick: reconcile_receiver_job emits effect for 'other-dead-inst';
        // recovery.rs:143 sees effect.cleanup_instance() != Some(pending.attribution.instance()),
        // so it MUST NOT swallow the effect — cleanup_reconciled_absent cleans up 'other-dead-inst'!
        app.tick_receiver();
        let after = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(
            after.recovery_cleanup_instance(),
            None,
            "recovery.rs:143 must NOT swallow another instance's cleanup effect for the same job/token"
        );
        assert_eq!(after.state(), ReceiverJobState::AnswerReady);
    }
}

#[test]
fn d71_b4_shutdown_receiver_runtime_handles_transient_fs_and_db_errors() {
    // Subcase A: artifact cleanup FS error during shutdown_receiver_runtime preserves fence & registration.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "shutdown fs error", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("initial stuck");
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();

        let inst = db
            .receiver_job(first.job_id())
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance()
            .expect("fenced inst")
            .to_owned();
        // Put a directory at responses/<inst>.json so cleanup_receiver_instance_files_checked fails.
        let blocker = app
            .context
            .workspace()
            .paths()
            .cache_dir()
            .join(format!("responses/{inst}.json"));
        std::fs::create_dir_all(&blocker).expect("create dir blocker");

        app.shutdown_receiver_runtime();
        let after = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(after.state(), ReceiverJobState::Failed);
        assert_eq!(after.recovery_cleanup_instance(), Some(inst.as_str()));
        assert_eq!(count_registrations(&state_db), 1);
    }

    // Subcase B: transient DB error on acknowledge_receiver_cleanup_by_ids preserves fence & registration.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "shutdown ack db error", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("initial stuck");
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();

        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute_batch(
                "CREATE TRIGGER fail_ack_delete
                 BEFORE DELETE ON receiver_session_registrations
                 BEGIN SELECT RAISE(ABORT, 'transient ack db err'); END;",
            )
            .expect("install trigger");

        app.shutdown_receiver_runtime();
        let after = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(after.state(), ReceiverJobState::Failed);
        assert!(after.recovery_cleanup_instance().is_some());
        assert_eq!(count_registrations(&state_db), 1);
    }

    // Subcase C: transient DB error on terminalize_uncertain_receiver_launch & release_receiver_session
    // when LaunchCleanupPending is unfenced preserves registration cleanly without panicking.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let _ = accept_email_job(&app, &db, "shutdown term/release db error", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("initial stuck");
        app.brain.replace_receiver_transport(transport.transport());

        let hook_db = state_db.clone();
        app.receiver.install_launch_boundary_hook(
            ReceiverLaunchBoundary::Spawn,
            Box::new(move || {
                rusqlite::Connection::open(&hook_db)
                    .expect("db")
                    .execute_batch(
                        "CREATE TRIGGER block_fence_only
                         BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                         BEGIN SELECT RAISE(ABORT, 'fence blocked'); END;",
                    )
                    .expect("install");
            }),
        );
        app.tick_receiver();
        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute_batch(
                "CREATE TRIGGER fail_term_del
                 BEFORE DELETE ON receiver_session_registrations
                 BEGIN SELECT RAISE(ABORT, 'transient term/release db err'); END;",
            )
            .expect("install release trigger");

        app.shutdown_receiver_runtime();
        assert_eq!(count_registrations(&state_db), 1);
    }
}

#[test]
fn d71_b4_preserve_successful_spawn_ordering_and_owner_lost_fallback_authority() {
    // Subcase A: prove preserve_successful_spawn runs controller.shutdown() BEFORE fencing.
    {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "preserve ordering check", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let shutdown_before_fence = Arc::new(Mutex::new(false));
        app.brain
            .replace_receiver_transport(Box::new(OrderCheckTransport {
                clock,
                state_db: state_db.clone(),
                shutdown_seen_before_fence: Arc::clone(&shutdown_before_fence),
            }));

        app.tick_receiver();
        assert!(
            *shutdown_before_fence.lock().unwrap(),
            "preserve_successful_spawn MUST call controller.shutdown() BEFORE fence_uncertain_ordinary_launch"
        );
        assert!(
            db.receiver_job(first.job_id())
                .unwrap()
                .unwrap()
                .recovery_cleanup_instance()
                .is_some()
        );

        // Tick 2 settles cleanly.
        app.tick_receiver();
        assert_eq!(
            db.receiver_job(first.job_id()).unwrap().unwrap().state(),
            ReceiverJobState::AnswerReady
        );
        assert_eq!(count_registrations(&state_db), 0);
        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
    }

    // Subcase B: owner-lost Ok(false) fallback in continue_launch_cleanup_pending:
    // - when receiver_run_retains_cleanup_authority == Ok(true), registration MUST be retained;
    // - when receiver_run_retains_cleanup_authority == Ok(false), registration MUST be released.
    for retains_authority in [true, false] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_email_job(&app, &db, "owner-lost fallback authority", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("stuck 1");
        app.brain.replace_receiver_transport(transport.transport());

        let hook_db = state_db.clone();
        app.receiver.install_launch_boundary_hook(
            ReceiverLaunchBoundary::Spawn,
            Box::new(move || {
                rusqlite::Connection::open(&hook_db)
                    .expect("db")
                    .execute_batch(
                        "CREATE TRIGGER block_fence_owner_lost
                         BEFORE UPDATE OF recovery_cleanup_instance ON receiver_jobs
                         BEGIN SELECT RAISE(ABORT, 'fence blocked'); END;",
                    )
                    .expect("install");
            }),
        );
        app.tick_receiver();

        let conn = rusqlite::Connection::open(&state_db).expect("db");
        conn.execute_batch("DROP TRIGGER block_fence_owner_lost;")
            .expect("drop");
        let inst: String = conn
            .query_row(
                "SELECT brain_instance_id FROM receiver_session_registrations LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("inst");
        if retains_authority {
            // Job moved to 'accepted' with observation_instance still pointing to `inst`:
            // fence returns Ok(None), ack returns Ok(false), terminalize returns Ok(false),
            // receiver_run_retains_cleanup_authority returns Ok(true) -> MUST RETAIN registration!
            conn.execute(
                "UPDATE receiver_jobs
                 SET state = 'accepted', claim_owner = 'other-owner',
                     observation_instance = ?1, observation_session_id = 'obs-sess'
                 WHERE job_id = ?2",
                rusqlite::params![&inst, first.job_id().to_string()],
            )
            .expect("set accepted retaining authority");
        } else {
            // Job moved to 'done' owned by another instance:
            // fence returns Ok(None), ack returns Ok(false), terminalize returns Ok(false),
            // receiver_run_retains_cleanup_authority returns Ok(false) -> MUST RELEASE registration!
            conn.execute(
                "UPDATE receiver_jobs
                 SET state = 'done', claim_owner = NULL, claim_expires_at_unix_ms = NULL,
                     observation_instance = NULL, recovery_cleanup_instance = NULL
                 WHERE job_id = ?1",
                [first.job_id().to_string()],
            )
            .expect("set done no authority");
        }

        // Tick 2 consumes defer_once; tick 3 runs continue_launch_cleanup_pending.
        app.tick_receiver();
        app.tick_receiver();

        let expected_regs = i64::from(retains_authority);
        assert_eq!(
            count_registrations(&state_db),
            expected_regs,
            "retains_authority={retains_authority}: registration count mismatch on owner-lost Ok(false) fallback"
        );
    }
}

#[test]
fn d71_b4_bound_conversation_dead_pid_restart_and_125s_stuck_cleanup_detached() {
    // Subcase A: Bound-conversation fresh-fallback dead-PID restart cleanup across Email and SMS.
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "bound dead-pid restart", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let prior =
            ReceiverSessionBinding::new(AgentKind::Claude, "prior-missing-bound").expect("bind");
        db.update_receiver_conversation(
            first.conversation_id(),
            "prior summary",
            Some(&prior),
            clock.unix_ms(),
        )
        .expect("bind conversation");

        let transport = TransportRecording::default();
        transport.fail_next_spawn("spawn err");
        transport.fail_next_shutdown("stuck 1");
        transport.fail_next_shutdown("stuck 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        app.shutdown_receiver_runtime();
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
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let restarted_transport = TransportRecording::default();
        restarted
            .brain
            .replace_receiver_transport(restarted_transport.transport());

        clock.advance(std::time::Duration::from_secs(125));
        restarted.tick_receiver();

        let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
        assert_eq!(settled.recovery_cleanup_instance(), None);
        assert_eq!(count_registrations(&state_db), 0);
        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
        assert_eq!(restarted_transport.launch_specs().len(), 0);
    }

    // Subcase B: +125s during stuck CleanupDetached recovery across Email and SMS ->
    // 0 duplicate spawns, then settles cleanly to AnswerReady once shutdown succeeds.
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.receiver.record_intent(true);
        let clock = ReceiverClock::new();
        app.services
            .replace_receiver_sync_runtime(Box::new(clock.clone()));
        let db = Db::open(app.context.workspace()).expect("state DB");
        let first = accept_channel_job(&app, &db, channel, "stuck cleanup detached 125s", 100);
        let state_db = app.context.state_db_path().to_path_buf();

        let session =
            AgentSession::new(uuid::Uuid::new_v4().to_string()).expect("recovery session");
        let _transcript =
            ClaudeTranscript::create(app.context.workspace().root(), session.as_str());
        let actor = match channel {
            Channel::Email => email_actor(),
            Channel::Sms => sms_actor(),
        };
        let scope = SessionScope::new(AgentKind::Claude, app.context.workspace().id(), actor);
        SessionStore::register(&db, &session, "prior-owner", 41, &scope).expect("register");
        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute(
                "UPDATE brain_sessions SET source = 'startup' WHERE agent_session_id = ?1",
                [session.as_str()],
            )
            .expect("source");
        SessionStore::release(&db, "prior-owner").expect("release");
        let binding = ReceiverSessionBinding::new(AgentKind::Claude, session.as_str()).unwrap();
        db.update_receiver_conversation(
            first.conversation_id(),
            "portable",
            Some(&binding),
            clock.unix_ms(),
        )
        .expect("bind");
        rusqlite::Connection::open(&state_db)
            .expect("db")
            .execute(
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
                    first.job_id().to_string(),
                ],
            )
            .expect("set due recovery");

        let transport = TransportRecording::default();
        transport.fail_next_spawn("recovery spawn err");
        transport.fail_next_shutdown("stuck detached 1");
        transport.fail_next_shutdown("stuck detached 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        assert!(app.receiver.spawned_recovery_durable_run().is_some());

        // Advance +125s while CleanupDetached shutdown is still stuck!
        clock.advance(std::time::Duration::from_secs(125));
        app.tick_receiver();
        assert_eq!(
            transport.launch_specs().len(),
            1,
            "{channel:?}: +125s during stuck CleanupDetached must NEVER duplicate-spawn"
        );
        assert_eq!(count_registrations(&state_db), 1);

        // Next ticks allow shutdown to succeed and settle CleanupDetached cleanly.
        app.tick_receiver();
        app.tick_receiver();
        app.tick_receiver();
        assert!(app.receiver.spawned_recovery_durable_run().is_none());
        let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
        assert_eq!(settled.recovery_cleanup_instance(), None);
        assert_eq!(count_registrations(&state_db), 0);
        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
        assert_eq!(transport.launch_specs().len(), 1);
    }
}
