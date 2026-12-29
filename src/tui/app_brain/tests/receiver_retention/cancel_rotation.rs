use super::super::*;
use super::support::{
    accept_channel_job, active_registration, actor_for, count_ready_notices, count_registrations,
    restarted_receiver_app, rotate_session_p_to_n, setup_receiver_app,
};

use crate::server::receiver::Channel;
use crate::state::{CancelOutcome, CancelRequest, ReceiverAttemptKind, ReceiverJobState};

#[test]
fn d71_finding2_cancel_receiver_run_fences_live_rotated_session_in_tx() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "cancel rotation in-tx", 100);

        let transport = TransportRecording::default();
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();
        assert_eq!(transport.launch_specs().len(), 1);

        let (inst, placeholder_p) = active_registration(app.context.state_db_path());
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
        let request = CancelRequest {
            workspace_id: app.context.workspace().id(),
            job_id: loaded.id(),
            token: loaded.token(),
            conversation_id: loaded.conversation_id(),
            actor: actor_for(channel),
            channel,
            agent_kind: AgentKind::Claude,
            attempt_kind: ReceiverAttemptKind::Ordinary,
            claim_owner: inst.clone(),
            instance: Some(inst),
            pid,
            handle_generation: 1,
            registered_session_id: Some(placeholder_p.clone()),
            actual_session_id: Some(placeholder_p),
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
        assert_eq!(after.recovery_cleanup_session_id(), Some(native_n.as_str()));
    }
}

#[test]
fn d71_finding2_post_fence_rotation_dead_pid_restart_settles_and_unblocks_fifo() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, clock, db) = setup_receiver_app(&temporary);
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

        // Simulate process death: mark rotated N's PID dead.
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
            "{channel:?}: dead rotated N with P.locked_pid = NULL must be detected as stale (no permanent wedge)"
        );

        // Restart a fresh TUI and tick: settle first job to AnswerReady, unlock BOTH P and N,
        // delete registration, and allow later FIFO job to proceed.
        let mut restarted = restarted_receiver_app(&temporary, &clock);
        let restarted_transport = TransportRecording::default();
        restarted
            .brain
            .replace_receiver_transport(restarted_transport.transport());

        clock.advance(std::time::Duration::from_secs(10));
        finish_absent_receiver_cleanup(&mut restarted, first.job_id());

        let settled = db.receiver_job(first.job_id()).unwrap().unwrap();
        assert_eq!(
            settled.state(),
            ReceiverJobState::AnswerReady,
            "{channel:?}: post-fence P->N dead-PID restart must settle to AnswerReady"
        );
        assert_eq!(settled.recovery_cleanup_instance(), None);
        assert_eq!(settled.recovery_cleanup_session_id(), None);
        assert_eq!(
            count_ready_notices(app.context.state_db_path(), first.job_id()),
            1
        );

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
}

#[test]
fn d71_finding2_live_ctrl_x_close_after_rotation_settles_to_answer_ready() {
    for channel in [Channel::Email, Channel::Sms] {
        let temporary = tempfile::tempdir().expect("tempdir");
        let (mut app, _clock, db) = setup_receiver_app(&temporary);
        let first = accept_channel_job(&app, &db, channel, "live cancel after rotation", 100);

        let transport = TransportRecording::default();
        app.brain.replace_receiver_transport(transport.transport());
        app.tick_receiver();
        let handle = app.brain.projected_handles()[0];

        let (inst, placeholder_p) = active_registration(app.context.state_db_path());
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
