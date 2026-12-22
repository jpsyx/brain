use std::{
    path::Path,
    thread,
    time::{Duration, Instant},
};

use nix::{errno::Errno, sys::signal::{Signal, kill}, unistd::Pid};

use super::*;
use crate::agent::{AgentTransport, HookMetadata, LaunchSpec};

fn spec(command: &str, cwd: &Path) -> LaunchSpec {
    LaunchSpec::new(command, cwd.to_path_buf(), Vec::new(), HookMetadata::none())
}

fn wait_for_file(path: &Path) {
    for _ in 0..300 {
        if path.is_file() {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("PTY child did not create {}", path.display());
}

#[test]
fn safe_pgid_rejects_zero_one_and_overflow_and_accepts_valid_pids() {
    assert_eq!(shutdown::safe_pgid(0), None);
    assert_eq!(shutdown::safe_pgid(1), None);
    assert_eq!(shutdown::safe_pgid(u32::MAX), None);
    assert_eq!(shutdown::safe_pgid((i32::MAX as u32) + 1), None);
    assert_eq!(shutdown::safe_pgid(2), Some(Pid::from_raw(2)));
    assert_eq!(
        shutdown::safe_pgid(i32::MAX as u32),
        Some(Pid::from_raw(i32::MAX))
    );
}

#[test]
fn proc_stat_matches_live_pgid_handles_spaces_parens_and_zombies() {
    assert!(shutdown::proc_stat_matches_live_pgid(
        "42 (my (weird) proc) S 1 100 100 0 -1",
        100
    ));
    assert!(!shutdown::proc_stat_matches_live_pgid(
        "42 (my proc) Z 1 100 100 0 -1",
        100
    ));
    assert!(!shutdown::proc_stat_matches_live_pgid(
        "42 (my proc) X 1 100 100 0 -1",
        100
    ));
    assert!(!shutdown::proc_stat_matches_live_pgid(
        "42 (my proc) S 1 200 200 0 -1",
        100
    ));
    assert!(!shutdown::proc_stat_matches_live_pgid("malformed", 100));
}

#[test]
fn best_effort_sighup_with_none_and_no_killer_is_noop() {
    shutdown::best_effort_sighup(None, None);
}

#[test]
fn shutdown_timeout_retry_drains_descendant_after_leader_died_on_attempt_1() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let heartbeat = temporary.path().join("retry_descendant_heartbeat");
    let command = format!(
        "(trap '' HUP; i=0; while [ \"$i\" -lt 250 ]; do printf x >> {}; sleep 0.02; i=$((i+1)); done) & sleep 30",
        crate::agent::frontend::shell_quote(&heartbeat.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    let leader_pid = AgentTransport::child_pid(&pty).expect("spawned leader pid");
    wait_for_file(&heartbeat);

    // Attempt 1: SIGHUP-only budget kills the leader (`sleep 30`), while the
    // descendant traps HUP and survives past the 150 ms budget -> timeout Err.
    let attempt1 = pty.shutdown_with_stages(&[(Signal::SIGHUP, Duration::from_millis(150))]);
    assert!(
        attempt1.is_err(),
        "Attempt 1 must fail with timeout while descendant is still alive"
    );
    assert!(
        !AgentTransport::is_alive(&pty),
        "leader must have died on Attempt 1 (exercising PROD-B1 mode 2)"
    );
    assert_eq!(
        AgentTransport::child_pid(&pty),
        Some(leader_pid),
        "leader PID must remain pinned until group drain succeeds"
    );
    let raw_leader = Pid::from_raw(i32::try_from(leader_pid).expect("pid fits i32"));
    assert_eq!(
        kill(raw_leader, None),
        Ok(()),
        "leader zombie must remain unreaped after failed Attempt 1"
    );

    // Attempt 2: normal shutdown() MUST NOT short-circuit on `!is_alive()`;
    // it must drain the surviving descendant and then reap the leader.
    let started = Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("Attempt 2 must drain surviving descendant and reap leader");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "Attempt 2 exceeded 2s budget: {:?}",
        started.elapsed()
    );
    assert_eq!(AgentTransport::child_pid(&pty), None);
    assert_eq!(
        kill(raw_leader, None),
        Err(Errno::ESRCH),
        "leader must be reaped after Attempt 2 drains group"
    );

    thread::sleep(Duration::from_millis(80));
    let settled = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    thread::sleep(Duration::from_millis(200));
    let final_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    assert_eq!(
        final_size, settled,
        "descendant kept writing after Attempt 2 shutdown"
    );

    // Attempt 3: idempotent no-op after drain & reap.
    AgentTransport::shutdown(&mut pty).expect("Attempt 3 must be idempotent no-op");
}

#[test]
fn shutdown_timeout_retry_kills_leader_that_survived_attempt_1() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let command = format!(
        "trap '' HUP; touch {}; sleep 30",
        crate::agent::frontend::shell_quote(&ready.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    let leader_pid = AgentTransport::child_pid(&pty).expect("spawned leader pid");
    wait_for_file(&ready);

    // Attempt 1: SIGHUP-only budget times out while leader ignores SIGHUP.
    let attempt1 = pty.shutdown_with_stages(&[(Signal::SIGHUP, Duration::from_millis(100))]);
    assert!(
        attempt1.is_err(),
        "Attempt 1 must time out when leader ignores SIGHUP"
    );
    assert!(
        AgentTransport::is_alive(&pty),
        "leader must still be alive after SIGHUP-only Attempt 1"
    );
    assert_eq!(AgentTransport::child_pid(&pty), Some(leader_pid));

    // Attempt 2: normal shutdown() escalates to SIGTERM/SIGKILL and reaps leader.
    let started = Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("Attempt 2 must terminate leader that survived Attempt 1");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "Attempt 2 exceeded 2s budget: {:?}",
        started.elapsed()
    );
    assert!(!AgentTransport::is_alive(&pty));
    assert_eq!(AgentTransport::child_pid(&pty), None);
    let raw_leader = Pid::from_raw(i32::try_from(leader_pid).expect("pid fits i32"));
    assert_eq!(kill(raw_leader, None), Err(Errno::ESRCH));
}

#[test]
fn dropping_undrained_transport_bounds_drop_and_eventually_reaps_slow_child() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let release = temporary.path().join("release");
    // Ignore SIGHUP so the child stays alive well past DROP_REAP_GRACE (50 ms)
    // until the test writes `release` (bounded to 4 s so a failing test never
    // leaves a runaway process).
    let command = format!(
        "trap '' HUP; touch {}; i=0; while [ ! -f {} ] && [ \"$i\" -lt 200 ]; do sleep 0.02; i=$((i+1)); done; exit 0",
        crate::agent::frontend::shell_quote(&ready.display().to_string()),
        crate::agent::frontend::shell_quote(&release.display().to_string()),
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    let leader_pid = AgentTransport::child_pid(&pty).expect("spawned leader pid");
    wait_for_file(&ready);
    let raw_leader = Pid::from_raw(i32::try_from(leader_pid).expect("pid fits i32"));

    let drop_started = Instant::now();
    drop(pty);
    let drop_elapsed = drop_started.elapsed();
    assert!(
        drop_elapsed < Duration::from_millis(500),
        "Drop must stay bounded near DROP_REAP_GRACE (50 ms), took {drop_elapsed:?}"
    );
    assert_eq!(
        kill(raw_leader, None),
        Ok(()),
        "slow child should still be running when bounded Drop returns"
    );

    // Let the child remain alive past DROP_REAP_GRACE (~150-200 ms total), then
    // release it and confirm the async reaper eventually reaps the zombie.
    thread::sleep(Duration::from_millis(120));
    std::fs::write(&release, b"exit\n").expect("write release marker");

    let reap_deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if kill(raw_leader, None) == Err(Errno::ESRCH) {
            return;
        }
        assert!(
            Instant::now() < reap_deadline,
            "leader PID {leader_pid} remained an unreaped zombie after slow exit following Drop"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn dropping_undrained_transport_reaps_slow_child_even_if_observer_already_exited() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let release = temporary.path().join("release");
    let command = format!(
        "trap '' HUP; touch {}; i=0; while [ ! -f {} ] && [ \"$i\" -lt 200 ]; do sleep 0.02; i=$((i+1)); done; exit 0",
        crate::agent::frontend::shell_quote(&ready.display().to_string()),
        crate::agent::frontend::shell_quote(&release.display().to_string()),
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    let leader_pid = AgentTransport::child_pid(&pty).expect("spawned leader pid");
    wait_for_file(&ready);
    let raw_leader = Pid::from_raw(i32::try_from(leader_pid).expect("pid fits i32"));

    // Simulate the boundary race where the observer exits just before Drop
    // publishes `child` into the shared handoff slot.
    let handoff = pty.reap_handoff.as_ref().expect("observer handoff slot");
    let exit_state = pty.exit_status.as_ref().expect("exit state");
    shutdown::finish_observer_and_reap_handoff(handoff, exit_state);

    let drop_started = Instant::now();
    drop(pty);
    let drop_elapsed = drop_started.elapsed();
    assert!(
        drop_elapsed < Duration::from_millis(500),
        "Drop fallback must stay bounded near DROP_REAP_GRACE (50 ms), took {drop_elapsed:?}"
    );
    assert_eq!(
        kill(raw_leader, None),
        Ok(()),
        "slow child should still be running when bounded Drop returns"
    );

    thread::sleep(Duration::from_millis(120));
    std::fs::write(&release, b"exit\n").expect("write release marker");

    let reap_deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if kill(raw_leader, None) == Err(Errno::ESRCH) {
            return;
        }
        assert!(
            Instant::now() < reap_deadline,
            "leader PID {leader_pid} remained an unreaped zombie in observer-exited fallback path"
        );
        thread::sleep(Duration::from_millis(10));
    }
}
