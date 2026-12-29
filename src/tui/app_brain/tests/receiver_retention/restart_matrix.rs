use super::super::*;
use super::support::{
    accept_channel_job, active_registration, count_ready_notices, count_registrations,
    mark_all_locked_pids_dead, restarted_receiver_app, rotate_session_p_to_n,
    seed_due_recovery_job, setup_receiver_app,
};

use crate::server::receiver::Channel;
use crate::state::{ReceiverJobState, ReceiverSessionBinding};
use crate::tui::receiver::DurableReceiverRun;

struct RotatingFailingSpawnTransport {
    state_db: PathBuf,
    workspace_id: WorkspaceId,
    native_n: String,
    source: Option<String>,
    fail_shutdowns: usize,
}

impl AgentTransport for RotatingFailingSpawnTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        let (inst, placeholder_p) = active_registration(&self.state_db);
        let pid = i32::try_from(std::process::id()).unwrap();
        rotate_session_p_to_n(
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
                let (mut app, clock, db) = setup_receiver_app(&temporary);
                let first = accept_channel_job(&app, &db, channel, "rotated non-fresh source", 100);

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

                // Rotate P -> N inside spawn() BEFORE spawn_prepared fences, so fencing observes N.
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
                        mark_all_locked_pids_dead(&state_db);
                        let mut restarted = restarted_receiver_app(&temporary, &clock);
                        let extra = TransportRecording::default();
                        restarted
                            .brain
                            .replace_receiver_transport(extra.transport());
                        clock.advance(std::time::Duration::from_secs(125));
                        finish_absent_receiver_cleanup(&mut restarted, first.job_id());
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
fn d71_b4_bound_conversation_dead_pid_restart_settles_without_replay() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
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
        mark_all_locked_pids_dead(&state_db);

        let mut restarted = restarted_receiver_app(&temporary, &clock);
        let restarted_transport = TransportRecording::default();
        restarted
            .brain
            .replace_receiver_transport(restarted_transport.transport());

        clock.advance(std::time::Duration::from_secs(125));
        finish_absent_receiver_cleanup(&mut restarted, first.job_id());

        let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(settled.state(), ReceiverJobState::AnswerReady);
        assert_eq!(settled.recovery_cleanup_instance(), None);
        assert_eq!(count_registrations(&state_db), 0);
        assert_eq!(count_ready_notices(&state_db, first.job_id()), 1);
        assert_eq!(restarted_transport.launch_specs().len(), 0);
    }
}

#[test]
fn d71_b4_stuck_cleanup_detached_blocks_125s_replay_and_settles_on_recovery() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "stuck cleanup detached 125s", 100);
        let state_db = app.context.state_db_path().to_path_buf();
        let _transcript = seed_due_recovery_job(
            &app,
            &db,
            &clock,
            channel,
            first.job_id(),
            first.conversation_id(),
        );

        let transport = TransportRecording::default();
        transport.fail_next_spawn("recovery spawn err");
        transport.fail_next_shutdown("stuck detached 1");
        transport.fail_next_shutdown("stuck detached 2");
        app.brain.replace_receiver_transport(transport.transport());

        app.tick_receiver();
        assert!(app.receiver.spawned_recovery_durable_run().is_some());

        // Advance +125s while CleanupDetached shutdown is still stuck.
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
