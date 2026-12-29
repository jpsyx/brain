use super::*;

fn pty_controller(command: &str) -> (AgentController, LaunchRequest) {
    let (mut controller, recording, workspace, actor) = controller();
    controller.frontend = Box::new(RecordingFrontend {
        recording,
        available: true,
        command: command.to_owned(),
    });
    controller.transport = Box::new(crate::pty_pane::PtyPane::new(24, 80));
    let launch = request(
        workspace,
        actor,
        SessionPlan::resume(AgentSession::new("first").unwrap()),
    );
    (controller, launch)
}

fn wait_for_leader_exit(controller: &AgentController) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while controller.is_alive().unwrap() {
        assert!(
            std::time::Instant::now() < deadline,
            "PTY leader did not exit"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[test]
fn an_unowned_running_pty_rejects_replacement_without_stopping_or_losing_its_bundle() {
    let (mut controller, launch) = pty_controller("exec sleep 600");
    controller.launch(&launch).unwrap();
    let pid = controller.transport.child_pid().unwrap();
    let lifecycle = controller.active_lifecycle_dir().unwrap().to_path_buf();

    assert!(controller.launch(&launch).is_err());

    assert!(
        controller.is_alive().unwrap(),
        "replacement must leave the first child running"
    );
    assert_eq!(controller.transport.child_pid(), Some(pid));
    assert_eq!(controller.active_lifecycle_dir(), Some(lifecycle.as_path()));
    let lock = std::fs::File::open(lifecycle.parent().unwrap().join("owner.lock")).unwrap();
    assert!(fs2::FileExt::try_lock_exclusive(&lock).is_err());
    assert!(!controller.has_pending_cleanup());
    controller.shutdown().unwrap();
    assert!(!lifecycle.exists());
}

#[test]
fn an_unowned_pty_with_live_descendants_keeps_its_bundle_on_replacement_refusal() {
    let (mut controller, launch) = pty_controller("trap '' HUP; (sleep 5) & exit 0");
    controller.launch(&launch).unwrap();
    wait_for_leader_exit(&controller);
    let pid = controller.transport.child_pid().unwrap();
    let lifecycle = controller.active_lifecycle_dir().unwrap().to_path_buf();

    assert!(controller.launch(&launch).is_err());
    assert_eq!(controller.transport.child_pid(), Some(pid));
    assert_eq!(controller.active_lifecycle_dir(), Some(lifecycle.as_path()));
    let lock = std::fs::File::open(lifecycle.parent().unwrap().join("owner.lock")).unwrap();
    assert!(fs2::FileExt::try_lock_exclusive(&lock).is_err());
    assert!(!controller.has_pending_cleanup());
    controller.shutdown().unwrap();
    assert!(!lifecycle.exists());
}

#[test]
fn an_unowned_drained_pty_can_launch_again() {
    let (mut controller, launch) = pty_controller("true");
    controller.launch(&launch).unwrap();
    wait_for_leader_exit(&controller);
    let previous = controller.active_lifecycle_dir().unwrap().to_path_buf();

    controller.launch(&launch).unwrap();
    assert_ne!(controller.active_lifecycle_dir(), Some(previous.as_path()));
    assert!(!controller.has_pending_cleanup());
    controller.shutdown().unwrap();
}
