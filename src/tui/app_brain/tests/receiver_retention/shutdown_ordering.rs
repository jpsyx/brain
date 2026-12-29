use super::super::receiver_durable_support::{ReceiverClock, accept_email_job};
use super::super::*;
use super::support::{
    active_registration, count_ready_notices, count_registrations, mark_all_locked_pids_dead,
    restarted_receiver_app, rotate_session_p_to_n, setup_receiver_app,
};

use crate::state::ReceiverJobState;
use crate::tui::receiver::ReceiverLaunchBoundary;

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
        let (inst, placeholder_p) = active_registration(&self.state_db);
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
        rusqlite::Connection::open(&self.state_db)
            .expect("db")
            .execute_batch("DROP TRIGGER block_fence_until_shutdown;")
            .expect("drop trigger");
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
fn d71_finding2_shutdown_launch_cleanup_runs_controller_shutdown_before_retry_fence() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, clock, db) = setup_receiver_app(&temporary);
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
    assert_eq!(
        db.receiver_job(first.job_id())
            .unwrap()
            .unwrap()
            .recovery_cleanup_instance(),
        None
    );

    // Block artifact cleanup so shutdown_receiver_runtime stops right after shutdown + retry-fence.
    let (inst, _) = active_registration(&state_db);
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

    // Remove artifact blocker and verify dead-PID restart settles the fenced rotated_n cleanly.
    std::fs::remove_dir(&blocker).expect("remove artifact blocker dir");
    mark_all_locked_pids_dead(&state_db);
    let mut restarted = restarted_receiver_app(&temporary, &clock);
    finish_absent_receiver_cleanup(&mut restarted, first.job_id());
    let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
    assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
    assert_eq!(settled.recovery_cleanup_instance(), None);
    assert_eq!(count_registrations(&state_db), 0);
    assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
}

#[test]
fn d71_b4_preserve_successful_spawn_runs_shutdown_before_fencing() {
    let temporary = tempfile::tempdir().expect("tempdir");
    let (mut app, clock, db) = setup_receiver_app(&temporary);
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

#[test]
fn d71_b4_owner_lost_fallback_respects_cleanup_authority() {
    // When receiver_run_retains_cleanup_authority == Ok(true), registration MUST be retained;
    // when receiver_run_retains_cleanup_authority == Ok(false), registration MUST be released.
    for retains_authority in [true, false] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, _clock, db) = setup_receiver_app(&temporary);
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
        let (inst, _) = active_registration(&state_db);
        if retains_authority {
            conn.execute(
                "UPDATE receiver_jobs
                 SET state = 'accepted', claim_owner = 'other-owner',
                     observation_instance = ?1, observation_session_id = 'obs-sess'
                 WHERE job_id = ?2",
                rusqlite::params![&inst, first.job_id().to_string()],
            )
            .expect("set accepted retaining authority");
        } else {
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
