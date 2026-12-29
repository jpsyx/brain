use super::*;
use crate::agent::AgentTransport;

#[test]
fn observer_attach_failure_retains_the_child_and_group_for_shutdown_retry() {
    let temporary = tempfile::tempdir().unwrap();
    let ready = temporary.path().join("ready");
    let command = format!(
        "trap '' HUP; touch {}; exec sleep 600",
        crate::agent::frontend::shell_quote(&ready.display().to_string())
    );
    let mut cmd = shell_command(None, &command);
    cmd.cwd(temporary.path());
    let mut pane = PtyPane::new(5, 80);
    let error = pane
        .start_with_observer(cmd, |_, _, _| {
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            while !ready.exists() && std::time::Instant::now() < deadline {
                thread::yield_now();
            }
            assert!(ready.exists());
            Err(shutdown::ObserverError::Unobserved(anyhow::anyhow!(
                "observer unavailable"
            )))
        })
        .unwrap_err();
    assert!(error.to_string().contains("observer unavailable"));
    assert!(
        pane.child.is_some(),
        "an unobserved group still needs cleanup custody"
    );
    let pid = pane.child_pid.unwrap();
    assert_eq!(
        pane.pinned_pgid.unwrap().as_raw(),
        i32::try_from(pid).unwrap()
    );
    assert!(!pane.group_drained);
    let stopped = AgentTransport::shutdown(&mut pane);
    assert!(
        stopped.is_ok(),
        "{stopped:?}; pid={pid}, pending={}, exit={:?}, group={:?}",
        pane.observer_pending,
        pane.exit_observation(),
        crate::ownership::process::ProcessProbe::group(
            &crate::ownership::process::SystemProbe,
            pid
        )
    );
    assert!(pane.child.is_none());
    assert!(pane.pinned_pgid.is_none());
    assert!(pane.group_drained);
    AgentTransport::shutdown(&mut pane).unwrap();
}

#[test]
fn an_observer_reap_error_after_proven_drain_never_retains_a_signallable_pid() {
    let temporary = tempfile::tempdir().unwrap();
    let mut cmd = shell_command(None, "exit 0");
    cmd.cwd(temporary.path());
    let mut pane = PtyPane::new(5, 80);
    assert!(
        pane.start_with_observer(cmd, |_, _, child| {
            child.wait().unwrap();
            Err(shutdown::ObserverError::Drained(anyhow::anyhow!(
                "reap error after group drain"
            )))
        })
        .is_err()
    );
    assert!(pane.child.is_none());
    assert!(pane.pinned_pgid.is_none());
    assert!(pane.group_drained);
    AgentTransport::shutdown(&mut pane).unwrap();
}
