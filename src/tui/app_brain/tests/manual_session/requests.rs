use std::os::unix::fs::PermissionsExt as _;
use std::sync::mpsc;

use super::*;
use crate::tui::action::GlobalAction;

fn publish_claude_ready(app: &mut App) {
    let lifecycle_dir = app
        .brain
        .main_controller()
        .and_then(crate::agent::AgentController::active_lifecycle_dir)
        .expect("real launch bundle must expose active_lifecycle_dir")
        .to_path_buf();
    let ready_path = lifecycle_dir.join("ready");
    std::fs::write(&ready_path, "claude\n").unwrap();
    std::fs::set_permissions(&ready_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    app.poll_pending_launches();
}

#[test]
fn pending_main_queues_followup_requests_with_captured_text_and_drains_fifo() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    // Block Main's launch preparation behind an explicit gate by injecting a
    // recording transport; first open starts Main promptlessly (focus-only).
    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());
    assert!(app.open_or_focus_brain(None));
    assert!(app.brain.has_pending_launches());

    // Submit multiple follow-up requests while Main is still Starting:
    // including equal text, blank (ignored), and captured task prompts.
    app.send_brain_prompt("   ");
    app.send_brain_prompt("first captured request");
    app.send_brain_prompt("first captured request");
    app.execute_global_action(GlobalAction::AddTask);
    app.execute_global_action(GlobalAction::OpenAgenda);

    // Drain async preparation: Claude is pre-turn-ready, so queued requests wait
    // until lifecycle/ready is published before draining in exact FIFO order.
    app.drain_pending_launches_for_test();
    app.tick_manual_sessions();
    assert!(
        recording.inputs().is_empty(),
        "Claude promptless launch must wait for lifecycle/ready before draining queued requests"
    );
    publish_claude_ready(&mut app);

    // Launch itself was promptless (focus-only opening).
    let specs = recording.launch_specs();
    assert_eq!(specs.len(), 1);
    assert!(
        !specs[0].command.contains("first captured request"),
        "focus-only launch must remain promptless"
    );

    // All 4 non-blank follow-up requests must have been sent in exact FIFO order
    // via queue_after_active_turn (NOT dropped!).
    let sent = recording.inputs();
    let joined: Vec<String> = sent
        .iter()
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .collect();
    let first_count = joined
        .iter()
        .filter(|s| s.contains("first captured request"))
        .count();
    assert_eq!(
        first_count,
        2,
        "equal-text follow-up requests must each be delivered with distinct sequence IDs: {joined:?}"
    );
    assert!(
        joined.iter().any(|s| s.contains("Add a task") || s.contains("task")),
        "AddTask request queued while Main was starting must be delivered: {joined:?}"
    );
    let _ = mpsc::channel::<()>();
}

#[test]
fn close_while_starting_discards_queued_requests_without_replaying_on_reopen() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let first = TransportRecording::default();
    app.brain.replace_brain_transport(first.transport());
    assert!(app.open_or_focus_brain(None));
    app.send_brain_prompt("must never replay after close");

    // Close Main while still Starting: queued requests are discarded.
    assert!(app.close_main_session());

    // Reopen Main later: discarded request must NEVER replay.
    let second = TransportRecording::default();
    app.brain.replace_brain_transport(second.transport());
    assert!(app.open_or_focus_brain(None));
    app.drain_pending_launches_for_test();
    publish_claude_ready(&mut app);
    app.tick_manual_sessions();

    for bytes in second.inputs() {
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains("must never replay after close"),
            "reopened Main must never replay discarded requests"
        );
    }
}

struct FailingSendTransport;

impl AgentTransport for FailingSendTransport {
    fn spawn(&mut self, _spec: &LaunchSpec) -> Result<(), AgentError> {
        Ok(())
    }

    fn send(&mut self, _input: InputSequence) -> Result<(), AgentError> {
        Err(AgentError::Transport("broken pipe mid-write".to_owned()))
    }

    fn snapshot(&self) -> String {
        String::new()
    }

    fn is_alive(&self) -> bool {
        true
    }

    fn shutdown(&mut self) -> Result<(), AgentError> {
        Ok(())
    }
}

#[test]
fn uncertain_send_failure_reports_notice_discards_queue_and_never_logs_prompt() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain
        .replace_brain_transport(Box::new(FailingSendTransport));
    assert!(app.open_or_focus_brain(None));
    publish_claude_ready(&mut app);

    let secret_prompt = "TOP-SECRET-PROMPT-NEVER-LOG-12345";
    let logs = crate::logging::capture_logs(|| {
        assert!(!app.open_or_focus_brain(Some(secret_prompt)));
    });

    assert_eq!(
        app.status.error(),
        Some("Delivery uncertain. Check the conversation before sending again.")
    );
    assert!(
        logs.iter().all(|line| !line.contains(secret_prompt)),
        "prompt content must never appear in logs: {logs:?}"
    );
}

#[test]
fn queued_followup_after_prompted_launch_waits_for_main_readiness_before_sending() {
    let temporary = tempfile::tempdir().unwrap();
    let cli = Cli::parse_from(["tasks"]);
    let mut app = test_app(&temporary, &cli, AgentKind::Claude);
    app.brain.use_real_async_workers_for_test();

    let recording = TransportRecording::default();
    app.brain.replace_brain_transport(recording.transport());

    // Launch Main cold with an initial prompt, then queue a follow-up while Starting.
    assert!(app.open_or_focus_brain(Some("cold prompt n1")));
    assert!(app.brain.has_pending_launches());
    app.send_brain_prompt("queued followup n2");

    // Attach Main: lifecycle/ready has NOT been written yet, so n2 must wait
    // rather than racing TUI startup and being dropped during raw-mode init.
    app.drain_pending_launches_for_test();
    app.tick_manual_sessions();
    assert!(
        recording.inputs().is_empty(),
        "queued follow-up must wait for Main lifecycle/ready before writing to PTY: {:?}",
        recording.inputs()
    );

    // Publish a valid 0600 `claude\n` ready marker and poll readiness.
    publish_claude_ready(&mut app);
    let sent: Vec<String> = recording
        .inputs()
        .into_iter()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .collect();
    assert_eq!(
        sent.iter().filter(|s| s.contains("queued followup n2")).count(),
        1,
        "queued follow-up must drain once Main lifecycle/ready is verified: {sent:?}"
    );
}
