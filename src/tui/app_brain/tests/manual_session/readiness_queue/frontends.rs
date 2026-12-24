use std::time::Duration;

use super::*;

#[test]
fn promptless_pre_turn_frontends_gate_all_queued_requests_on_ready_marker() {
    // 1. Fresh Claude & pi are pre-turn-ready.
    for kind in [AgentKind::Claude, AgentKind::Pi] {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, kind);
        app.brain.use_real_async_workers_for_test();

        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        assert!(app.open_or_focus_brain(None));
        app.send_brain_prompt("promptless queued n1");
        app.send_brain_prompt("promptless queued n2");

        app.drain_pending_launches_for_test();
        app.tick_manual_sessions();
        assert!(
            recording.inputs().is_empty(),
            "{kind:?} promptless launch must wait for lifecycle/ready before draining n1/n2: {:?}",
            sent_strings(&recording)
        );

        let lifecycle_dir = app
            .brain
            .main_controller()
            .and_then(crate::agent::AgentController::active_lifecycle_dir)
            .expect("lifecycle dir")
            .to_path_buf();
        publish_ready_marker(&lifecycle_dir, kind);
        app.poll_pending_launches();

        let sent = sent_strings(&recording);
        let n1_pos = sent
            .iter()
            .position(|s| s.contains("promptless queued n1"))
            .expect("n1 drained after ready");
        let n2_pos = sent
            .iter()
            .position(|s| s.contains("promptless queued n2"))
            .expect("n2 drained after ready");
        assert!(n1_pos < n2_pos, "{kind:?} FIFO broken: {sent:?}");

        let count_after_ready = sent.len();
        app.tick_manual_sessions();
        app.poll_pending_launches();
        assert_eq!(
            recording.inputs().len(),
            count_after_ready,
            "{kind:?} extra ticks must never duplicate drained requests"
        );
    }

    // 2. Resumed OpenCode publishes lifecycle/ready at plugin load, so promptless resume is also pre-turn-ready.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let session = AgentSession::new("session-1").expect("fixture opencode session");
        {
            let prior = test_app(&temporary, &cli, AgentKind::OpenCode);
            let scope = SessionScope::new(
                AgentKind::OpenCode,
                prior.context.workspace().id(),
                prior.brain.interactive_actor().clone(),
            );
            SessionStore::register(&prior.services, &session, "prior-shell", 42, &scope).unwrap();
            SessionStore::release(&prior.services, "prior-shell").unwrap();
        }
        let mut app = test_app(&temporary, &cli, AgentKind::OpenCode);
        app.brain.use_real_async_workers_for_test();
        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        assert!(app.open_or_focus_brain(None));
        app.send_brain_prompt("resumed opencode n1");
        app.send_brain_prompt("resumed opencode n2");

        app.drain_pending_launches_for_test();
        app.tick_manual_sessions();
        assert!(
            recording.inputs().is_empty(),
            "resumed OpenCode promptless launch must wait for lifecycle/ready: {:?}",
            sent_strings(&recording)
        );

        let lifecycle_dir = app
            .brain
            .main_controller()
            .and_then(crate::agent::AgentController::active_lifecycle_dir)
            .expect("lifecycle dir")
            .to_path_buf();
        publish_ready_marker(&lifecycle_dir, AgentKind::OpenCode);
        app.poll_pending_launches();

        let sent = sent_strings(&recording);
        let n1_pos = sent
            .iter()
            .position(|s| s.contains("resumed opencode n1"))
            .expect("n1 drained");
        let n2_pos = sent
            .iter()
            .position(|s| s.contains("resumed opencode n2"))
            .expect("n2 drained");
        assert!(n1_pos < n2_pos, "resumed OpenCode FIFO broken: {sent:?}");
    }
}

#[test]
fn promptless_first_turn_frontends_send_first_request_and_recheck_readiness_before_followups() {
    for kind in [AgentKind::Codex, AgentKind::OpenCode] {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, kind);
        let clock = test_clock(&mut app);
        app.brain.use_real_async_workers_for_test();

        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        assert!(app.open_or_focus_brain(None));
        app.send_brain_prompt("first turn n1");
        app.send_brain_prompt("second followup n2");

        // Attach: n1 MUST go immediately (preventing Codex/cold-OpenCode deadlock),
        // while n2 MUST wait because n1 flipped brain_turn_active=true inside the drain loop!
        app.drain_pending_launches_for_test();
        app.tick_manual_sessions();

        let before_ready = sent_strings(&recording);
        assert_eq!(
            before_ready
                .iter()
                .filter(|s| s.contains("first turn n1"))
                .count(),
            1,
            "{kind:?} must send first queued prompt n1 without waiting for ready: {before_ready:?}"
        );
        assert_eq!(
            before_ready
                .iter()
                .filter(|s| s.contains("second followup n2"))
                .count(),
            0,
            "{kind:?} must re-check readiness inside drain loop and hold n2 until ready: {before_ready:?}"
        );

        let lifecycle_dir = app
            .brain
            .main_controller()
            .and_then(crate::agent::AgentController::active_lifecycle_dir)
            .expect("lifecycle dir")
            .to_path_buf();
        publish_ready_marker(&lifecycle_dir, kind);
        app.poll_pending_launches();

        let after_ready = sent_strings(&recording);
        let n1_pos = after_ready
            .iter()
            .position(|s| s.contains("first turn n1"))
            .expect("n1");
        let n2_pos = after_ready
            .iter()
            .position(|s| s.contains("second followup n2"))
            .expect("n2 drained after ready");
        assert!(n1_pos < n2_pos, "{kind:?} FIFO violated: {after_ready:?}");
        assert_eq!(
            after_ready
                .iter()
                .filter(|s| s.contains("first turn n1"))
                .count(),
            1,
            "{kind:?} n1 must never duplicate"
        );
        assert_eq!(
            after_ready
                .iter()
                .filter(|s| s.contains("second followup n2"))
                .count(),
            1,
            "{kind:?} n2 must never duplicate"
        );

        // Extra ticks and long idle time after ready never duplicate or time out.
        clock.advance(Duration::from_secs(300));
        app.tick_manual_sessions();
        app.poll_pending_launches();
        assert_eq!(recording.inputs().len(), after_ready.len());
        assert!(app.status.error().is_none());
    }
}

#[test]
fn idle_promptless_first_turn_frontends_do_not_timeout_until_first_turn_starts() {
    for kind in [AgentKind::Codex, AgentKind::OpenCode] {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, kind);
        let clock = test_clock(&mut app);

        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        assert!(app.open_or_focus_brain(None));
        clock.advance(Duration::from_secs(120));
        app.poll_pending_launches();
        assert!(
            app.status.error().is_none(),
            "{kind:?} idle promptless Main must not spuriously time out before first turn: {:?}",
            app.status.error()
        );

        // First prompt starts the turn and arms the 90 s readiness timeout; n2 waits for ready.
        assert!(app.open_or_focus_brain(Some("start turn n1")));
        assert!(app.open_or_focus_brain(Some("waiting followup n2")));
        assert_eq!(
            sent_strings(&recording)
                .iter()
                .filter(|s| s.contains("start turn n1"))
                .count(),
            1
        );
        assert_eq!(
            sent_strings(&recording)
                .iter()
                .filter(|s| s.contains("waiting followup n2"))
                .count(),
            0
        );

        // 91 s after first turn started without ready -> times out and discards n2.
        clock.advance(Duration::from_secs(91));
        app.poll_pending_launches();
        assert!(
            app.status
                .error()
                .is_some_and(|err| err.contains("Verify managed lifecycle hooks are enabled")),
            "{kind:?} must time out 90 s after first turn starts: {:?}",
            app.status.error()
        );
        app.tick_manual_sessions();
        assert_eq!(
            sent_strings(&recording)
                .iter()
                .filter(|s| s.contains("waiting followup n2"))
                .count(),
            0,
            "{kind:?} timed-out followup n2 must never drain"
        );
    }
}

#[test]
fn prompted_cold_launch_keeps_n1_in_launch_command_and_no_duplicates_across_ticks() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    assert!(app.open_or_focus_brain(Some("cold prompt n1")));
    app.send_brain_prompt("queued followup n2");

    app.drain_pending_launches_for_test();
    app.tick_manual_sessions();
    let specs = recording.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        specs[0].command.contains("cold prompt n1"),
        "cold prompt n1 must be passed via initial launch command: {}",
        specs[0].command
    );
    assert!(recording.inputs().is_empty());

    let lifecycle_dir = app
        .brain
        .main_controller()
        .and_then(crate::agent::AgentController::active_lifecycle_dir)
        .expect("lifecycle dir")
        .to_path_buf();
    publish_ready_marker(&lifecycle_dir, AgentKind::Claude);
    app.poll_pending_launches();

    let sent = sent_strings(&recording);
    assert_eq!(
        sent.iter()
            .filter(|s| s.contains("queued followup n2"))
            .count(),
        1
    );
    assert!(
        sent.iter().all(|s| !s.contains("cold prompt n1")),
        "cold prompt n1 must never be re-sent over PTY input: {sent:?}"
    );

    let count = recording.inputs().len();
    for _ in 0..3 {
        app.tick_manual_sessions();
        app.poll_pending_launches();
    }
    assert_eq!(
        recording.inputs().len(),
        count,
        "repeated ticks after Ready must never duplicate queued delivery"
    );
}
