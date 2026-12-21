use std::os::unix::fs::PermissionsExt as _;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::agent::ChildExitObservation;
use crate::tui::state::DELIVERY_UNCERTAIN;

#[test]
fn main_readiness_timeout_discards_queued_requests_reports_remedy_and_blocks_later_tick_drain() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    let clock = test_clock(&mut app);
    app.brain.use_real_async_workers_for_test();

    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    assert!(app.open_or_focus_brain(Some("cold prompt n1")));
    app.send_brain_prompt("queued followup n2");
    app.send_brain_prompt("queued followup n3");

    app.drain_pending_launches_for_test();
    app.tick_manual_sessions();
    assert!(recording.inputs().is_empty());

    // Advance deterministic monotonic clock past the 90 s readiness timeout without publishing ready.
    clock.advance(Duration::from_secs(91));
    app.poll_pending_launches();

    assert!(
        app.status
            .error()
            .is_some_and(|err| err.contains("Verify managed lifecycle hooks are enabled")),
        "readiness timeout must surface AbsentEvent remedy, got: {:?}",
        app.status.error()
    );
    assert!(
        flash_text(&app).is_some_and(|text| text.contains("Discarded 2 unsent requests.")),
        "readiness timeout must flash discarded request count, got: {:?}",
        flash_text(&app)
    );

    // Subsequent ticks MUST NEVER drain the timed-out requests into the unready child.
    app.tick_manual_sessions();
    app.poll_pending_launches();
    assert!(
        recording.inputs().is_empty(),
        "timed-out Main must never drain discarded requests on later ticks: {:?}",
        sent_strings(&recording)
    );

    // Even a new follow-up sent to this timed-out generation must be refused rather than written.
    assert!(!app.open_or_focus_brain(Some("post-timeout prompt")));
    app.tick_manual_sessions();
    assert!(
        recording.inputs().is_empty(),
        "timed-out Main must not accept new follow-ups into an unready child: {:?}",
        sent_strings(&recording)
    );
}

#[test]
fn exited_before_ready_discards_queued_requests_and_settles_once_without_double_reporting() {
    // Case A: Child reports !is_alive() with Unknown exit observation -> discards immediately,
    // surfaces AbsentEvent remedy, and blocks later ticks from draining.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.brain.use_real_async_workers_for_test();

        let alive = Arc::new(AtomicBool::new(true));
        let exit_obs = Arc::new(std::sync::Mutex::new(ChildExitObservation::Running));
        let sends = Arc::new(std::sync::Mutex::new(Vec::new()));
        app.brain
            .replace_brain_transport(Box::new(ControlledExitTransport {
                alive: Arc::clone(&alive),
                exit_obs: Arc::clone(&exit_obs),
                sends: Arc::clone(&sends),
            }));

        assert!(app.open_or_focus_brain(Some("n1")));
        app.send_brain_prompt("n2 should discard");
        app.drain_pending_launches_for_test();
        assert!(sends.lock().unwrap().is_empty());

        alive.store(false, Ordering::SeqCst);
        *exit_obs.lock().unwrap() = ChildExitObservation::Unknown;
        app.poll_pending_launches();

        assert!(
            flash_text(&app).is_some_and(|text| text.contains("Discarded 1 unsent request.")),
            "ExitedBeforeReady must discard queued Main requests immediately, got: {:?}",
            flash_text(&app)
        );
        assert!(
            app.status
                .error()
                .is_some_and(|err| err.contains("Verify managed lifecycle hooks are enabled")),
            "ExitedBeforeReady with Unknown exit must surface AbsentEvent remedy, got: {:?}",
            app.status.error()
        );
        app.tick_manual_sessions();
        assert!(sends.lock().unwrap().is_empty());
    }

    // Case B: Child exits non-zero between Stage 1 and Stage 3 -> single settlement retires Main
    // once without emitting both an error banner and a second startup alert on the next tick.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.brain.use_real_async_workers_for_test();

        let alive = Arc::new(AtomicBool::new(true));
        let exit_obs = Arc::new(std::sync::Mutex::new(ChildExitObservation::Running));
        let sends = Arc::new(std::sync::Mutex::new(Vec::new()));
        app.brain
            .replace_brain_transport(Box::new(ControlledExitTransport {
                alive: Arc::clone(&alive),
                exit_obs: Arc::clone(&exit_obs),
                sends: Arc::clone(&sends),
            }));

        assert!(app.open_or_focus_brain(Some("n1")));
        app.send_brain_prompt("n2 should discard");
        app.drain_pending_launches_for_test();

        alive.store(false, Ordering::SeqCst);
        *exit_obs.lock().unwrap() = ChildExitObservation::Exited { success: false };
        app.poll_pending_launches();

        assert!(
            app.brain.main_controller().is_none(),
            "ExitedBeforeReady with concrete Exited observation must settle and retire Main once"
        );
        assert!(
            app.status.error().is_none(),
            "single settlement must not double-report status.error alongside startup alert: {:?}",
            app.status.error()
        );
        assert!(
            app.status
                .alert()
                .is_some_and(|a| a.contains("exited during startup")),
            "expected startup-failed alert, got: {:?}",
            app.status.alert()
        );
        assert!(
            flash_text(&app).is_some_and(|text| text.contains("Discarded 1 unsent request.")),
            "discarded count flash must be preserved, got: {:?}",
            flash_text(&app)
        );
        app.tick_manual_sessions();
        assert!(sends.lock().unwrap().is_empty());
    }
}

#[test]
fn close_while_live_awaiting_readiness_discards_queue_and_fences_stale_ready_marker_on_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(Some("gen1 init")));
    app.send_brain_prompt("gen1 stale followup");
    app.drain_pending_launches_for_test();
    assert!(first.inputs().is_empty());

    let gen1_lifecycle_dir = app
        .brain
        .main_controller()
        .and_then(crate::agent::AgentController::active_lifecycle_dir)
        .expect("gen1 lifecycle dir")
        .to_path_buf();

    // Close Main while Live and awaiting readiness.
    assert!(app.close_main_session());
    assert!(app.brain.main_controller().is_none());
    assert!(
        flash_text(&app).is_some_and(|text| text.contains("Discarded 1 unsent request.")),
        "close while awaiting readiness must flash discarded count: {:?}",
        flash_text(&app)
    );

    // Reopen Main on generation 2 with its own queued follow-up.
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    assert!(app.open_or_focus_brain(Some("gen2 init")));
    app.send_brain_prompt("gen2 valid followup");
    app.drain_pending_launches_for_test();
    assert!(second.inputs().is_empty());

    let gen2_lifecycle_dir = app
        .brain
        .main_controller()
        .and_then(crate::agent::AgentController::active_lifecycle_dir)
        .expect("gen2 lifecycle dir")
        .to_path_buf();
    assert_ne!(gen1_lifecycle_dir, gen2_lifecycle_dir);

    // Writing a valid 0600 marker to generation 1's old lifecycle dir must NEVER wake generation 2.
    std::fs::create_dir_all(&gen1_lifecycle_dir).unwrap();
    std::fs::set_permissions(&gen1_lifecycle_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    publish_ready_marker(&gen1_lifecycle_dir, AgentKind::Claude);
    app.poll_pending_launches();
    app.tick_manual_sessions();
    assert!(
        second.inputs().is_empty(),
        "stale gen1 ready marker must never wake or drain gen2: {:?}",
        sent_strings(&second)
    );

    // Publishing generation 2's marker drains ONLY generation 2's follow-up.
    publish_ready_marker(&gen2_lifecycle_dir, AgentKind::Claude);
    app.poll_pending_launches();
    let sent = sent_strings(&second);
    assert_eq!(
        sent.iter().filter(|s| s.contains("gen2 valid followup")).count(),
        1,
        "gen2 followup must drain once on gen2 ready: {sent:?}"
    );
    assert!(
        sent.iter().all(|s| !s.contains("gen1 stale followup")),
        "gen1 discarded followup must never leak into gen2: {sent:?}"
    );
}

#[test]
fn live_queueing_while_awaiting_readiness_preserves_fifo_and_ready_drain_error_discards_safely() {
    // Part A: Queue additional prompts while Main is already Live and awaiting readiness -> FIFO.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.brain.use_real_async_workers_for_test();

        let recording = TransportRecording::default();
        app.brain.replace_brain_transport(recording.transport());

        assert!(app.open_or_focus_brain(Some("cold init n1")));
        app.send_brain_prompt("queued starting n2");
        app.drain_pending_launches_for_test();
        assert!(recording.inputs().is_empty());

        // Queue while Live and still awaiting readiness.
        assert!(app.open_or_focus_brain(Some("queued live n3")));
        assert!(app.open_or_focus_brain(Some("queued live n4")));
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
        let p2 = sent
            .iter()
            .position(|s| s.contains("queued starting n2"))
            .expect("n2");
        let p3 = sent
            .iter()
            .position(|s| s.contains("queued live n3"))
            .expect("n3");
        let p4 = sent
            .iter()
            .position(|s| s.contains("queued live n4"))
            .expect("n4");
        assert!(
            p2 < p3 && p3 < p4,
            "FIFO violated across Starting+Live queueing: {sent:?}"
        );
    }

    // Part B: Transport error during Ready-triggered drain emits DELIVERY_UNCERTAIN, discards
    // remaining queued items, never logs prompt content, and never replays on later ticks.
    {
        let temporary = tempfile::tempdir().unwrap();
        let cli = Cli::parse_from(["tasks"]);
        let mut app = test_app(&temporary, &cli, AgentKind::Claude);
        app.brain.use_real_async_workers_for_test();

        let send_calls = Arc::new(AtomicUsize::new(0));
        app.brain
            .replace_brain_transport(Box::new(CountingFailingSendTransport {
                send_calls: Arc::clone(&send_calls),
            }));

        let secret_n2 = "SECRET-READY-DRAIN-N2-NEVER-LOG";
        let secret_n3 = "SECRET-READY-DRAIN-N3-NEVER-LOG";
        assert!(app.open_or_focus_brain(Some("cold init n1")));
        app.send_brain_prompt(secret_n2);
        app.drain_pending_launches_for_test();
        assert!(app.open_or_focus_brain(Some(secret_n3)));
        assert_eq!(send_calls.load(Ordering::SeqCst), 0);

        let lifecycle_dir = app
            .brain
            .main_controller()
            .and_then(crate::agent::AgentController::active_lifecycle_dir)
            .expect("lifecycle dir")
            .to_path_buf();
        publish_ready_marker(&lifecycle_dir, AgentKind::Claude);

        let logs = crate::logging::capture_logs(|| {
            app.poll_pending_launches();
        });
        assert_eq!(
            send_calls.load(Ordering::SeqCst),
            1,
            "must fail on n2 and discard n3"
        );
        assert_eq!(app.status.error(), Some(DELIVERY_UNCERTAIN));
        assert!(
            logs.iter()
                .all(|line| !line.contains(secret_n2) && !line.contains(secret_n3)),
            "prompt text must never appear in logs on Ready-drain uncertainty: {logs:?}"
        );

        app.tick_manual_sessions();
        app.poll_pending_launches();
        assert_eq!(
            send_calls.load(Ordering::SeqCst),
            1,
            "uncertain Ready-drain error must never replay n2 or n3 on later ticks"
        );
    }
}
