use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime},
};

use nix::{sys::signal::kill, unistd::Pid};

use super::{
    Budget, CancelToken, ProbeRunError, ProbeStage, ShellProbeRunner,
    budget::TOTAL_PREPARATION_CAP, io::PipedRpcChild, isolated_environment,
};

fn python_shebang() -> &'static str {
    if Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    }
}

fn write_script(dir: &Path, name: &str, shebang: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, format!("{shebang}\n{body}\n")).expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    path
}

fn pid_exists(pid: i32) -> bool {
    kill(Pid::from_raw(pid), None).is_ok()
}

fn wait_until_gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(1);
    while pid_exists(pid) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    !pid_exists(pid)
}

/// `pi --list-models` takes about 0.5 s on an idle machine and `pi --version`
/// 0.2 s. A loaded one was seen to make the latter ten times slower (BR-45).
#[test]
fn every_stage_outlasts_a_tenfold_slowdown_and_fits_the_launch() {
    for stage in [
        ProbeStage::VersionHelp,
        ProbeStage::AuthStatus,
        ProbeStage::Inventory,
        ProbeStage::OpenCodeConfig,
    ] {
        assert!(stage.timeout() >= Duration::from_secs(10), "{stage:?}");
        assert!(stage.timeout() < TOTAL_PREPARATION_CAP, "{stage:?}");
    }
}

#[test]
fn budget_caps_successive_stages_and_shortens_authority_only() {
    let now = Instant::now();
    let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000);

    assert_eq!(Budget::start(now, wall, Some(wall)), None);
    assert_eq!(
        Budget::start(now, wall, Some(wall - Duration::from_secs(1))),
        None
    );
    assert_eq!(Budget::for_duration(now, Duration::ZERO), None);

    let budget = Budget::start(now, wall, None).expect("30s default budget");
    assert_eq!(
        budget.stage_end(now, Duration::from_secs(15)),
        Some(now + Duration::from_secs(15))
    );
    let mid = now + Duration::from_secs(15);
    assert_eq!(
        budget.stage_end(mid, Duration::from_secs(15)),
        Some(now + Duration::from_secs(30))
    );
    let late = now + Duration::from_secs(28);
    assert_eq!(
        budget.stage_end(late, Duration::from_secs(15)),
        Some(now + Duration::from_secs(30))
    );
    let expired = now + Duration::from_secs(30);
    assert_eq!(budget.stage_end(expired, Duration::from_secs(2)), None);

    // Reauthorization never lengthens; shortening clamps authority.
    let lengthened = budget
        .shorten_authority(now, wall, wall + Duration::from_secs(120))
        .expect("still valid");
    assert_eq!(lengthened.effective_end(), now + Duration::from_secs(30));
    let shortened = budget
        .shorten_authority(now, wall, wall + Duration::from_secs(4))
        .expect("shortened");
    assert_eq!(shortened.effective_end(), now + Duration::from_secs(4));
    assert_eq!(
        shortened.stage_end(now, ProbeStage::OpenCodeConfig.timeout()),
        Some(now + Duration::from_secs(4))
    );
    assert_eq!(shortened.shorten_authority(now, wall, wall), None);

    assert_eq!(ProbeStage::VersionHelp.stream_limit(), 32 * 1_024);
    assert_eq!(ProbeStage::AuthStatus.stream_limit(), 32 * 1_024);
    assert_eq!(ProbeStage::Inventory.stream_limit(), 1_024 * 1_024);
    assert_eq!(
        ProbeStage::OpenCodeConfig.timeout(),
        Duration::from_secs(15)
    );
    assert_eq!(ProbeStage::OpenCodeConfig.stream_limit(), 1_024 * 1_024);
}

#[test]
fn expired_budget_rejects_before_spawning_process() {
    let temp = tempfile::tempdir().expect("tempdir");
    let canary = temp.path().join("canary");
    let script = write_script(
        temp.path(),
        "canary.sh",
        "#!/bin/sh",
        &format!(
            "echo ran > {}",
            crate::agent::frontend::shell_quote(&canary.display().to_string())
        ),
    );
    let past = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("past instant");
    let budget = Budget::for_duration(past, Duration::from_millis(1)).expect("past budget");
    let runner = ShellProbeRunner::for_stage(ProbeStage::VersionHelp)
        .with_budget(budget, CancelToken::new());
    let env = isolated_environment(temp.path());
    assert_eq!(
        runner
            .run_direct(&script, &[], temp.path(), &env, None)
            .err(),
        Some(ProbeRunError::TimedOut)
    );
    assert!(!canary.exists(), "expired budget must never spawn");
}

#[test]
fn hung_stdin_trickle_and_cancellation_all_terminate_group() {
    let temp = tempfile::tempdir().expect("tempdir");
    let env = isolated_environment(temp.path());

    // Hung stdin: child never reads stdin while we push 512 KiB.
    let sleeper = write_script(temp.path(), "sleeper.sh", "#!/bin/sh", "exec /bin/sleep 30");
    let payload = vec![b'a'; 512 * 1_024];
    let started = Instant::now();
    let result = ShellProbeRunner::with_limits(Duration::from_millis(250), 1_024).run_direct(
        &sleeper,
        &[],
        temp.path(),
        &env,
        Some(&payload),
    );
    assert_eq!(result.err(), Some(ProbeRunError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(3));

    // Trickle: child emits 1 byte every 30 ms forever; must NOT reset 250 ms cap.
    let trickle = write_script(
        temp.path(),
        "trickle.py",
        python_shebang(),
        "import sys, time\nwhile True:\n    sys.stdout.write('x'); sys.stdout.flush(); time.sleep(0.03)",
    );
    let started = Instant::now();
    let result = ShellProbeRunner::with_limits(Duration::from_millis(250), 1_024).run_direct(
        &trickle,
        &[],
        temp.path(),
        &env,
        None,
    );
    assert_eq!(result.err(), Some(ProbeRunError::TimedOut));
    assert!(started.elapsed() < Duration::from_secs(3));

    // Cancellation from another thread wakes up promptly on a 10 s probe.
    let pid_file = temp.path().join("cancel.pid");
    let pid_tmp = temp.path().join("cancel.pid.tmp");
    let cancel_script = write_script(
        temp.path(),
        "cancel.sh",
        "#!/bin/sh",
        &format!(
            "echo $$ > {} && mv {} {}\nexec /bin/sleep 30",
            crate::agent::frontend::shell_quote(&pid_tmp.display().to_string()),
            crate::agent::frontend::shell_quote(&pid_tmp.display().to_string()),
            crate::agent::frontend::shell_quote(&pid_file.display().to_string()),
        ),
    );
    let cancel = CancelToken::new();
    let trigger = cancel.clone();
    let wait_pid = pid_file.clone();
    let handle = thread::spawn(move || {
        let ready = Instant::now() + Duration::from_secs(5);
        while !wait_pid.exists() && Instant::now() < ready {
            thread::sleep(Duration::from_millis(5));
        }
        let cancelled_at = Instant::now();
        trigger.cancel();
        cancelled_at
    });
    let started = Instant::now();
    let runner = ShellProbeRunner::with_limits(Duration::from_secs(10), 1_024)
        .with_budget(Budget::default_now(), cancel);
    let result = runner.run_direct(&cancel_script, &[], temp.path(), &env, None);
    let cancelled_at = handle.join().expect("join cancel thread");
    assert_eq!(result.err(), Some(ProbeRunError::Cancelled));
    assert!(cancelled_at.elapsed() < Duration::from_secs(2));
    assert!(started.elapsed() < Duration::from_secs(7));
    let pid = std::fs::read_to_string(&pid_file)
        .expect("recorded pid")
        .trim()
        .parse::<i32>()
        .expect("pid");
    assert!(wait_until_gone(pid), "cancelled probe {pid} survived");
}

#[test]
fn split_multibyte_utf8_succeeds_and_truncated_utf8_fails() {
    let temp = tempfile::tempdir().expect("tempdir");
    let env = isolated_environment(temp.path());
    let split = write_script(
        temp.path(),
        "split.py",
        python_shebang(),
        "import sys, time\ndata = 'é🙂'.encode('utf-8')\nfor b in data:\n    sys.stdout.buffer.write(bytes([b])); sys.stdout.buffer.flush(); time.sleep(0.01)",
    );
    let output = ShellProbeRunner::with_limits(Duration::from_secs(5), 1_024)
        .run_direct(&split, &[], temp.path(), &env, None)
        .expect("valid split utf-8");
    assert_eq!(output.stdout, "é🙂");

    let truncated = write_script(
        temp.path(),
        "trunc.py",
        python_shebang(),
        "import sys\nsys.stdout.buffer.write(b'\\xf0\\x9f')",
    );
    assert_eq!(
        ShellProbeRunner::with_limits(Duration::from_secs(5), 1_024)
            .run_direct(&truncated, &[], temp.path(), &env, None)
            .err(),
        Some(ProbeRunError::Capture)
    );
}

#[test]
fn piped_rpc_counts_cumulative_notifications_and_kills_group_on_drop() {
    let temp = tempfile::tempdir().expect("tempdir");
    let env = isolated_environment(temp.path());
    let pid_file = temp.path().join("rpc.pid");
    let rpc_script = write_script(
        temp.path(),
        "rpc.py",
        python_shebang(),
        &format!(
            "import os, sys, time\nwith open({:?}, 'w') as f: f.write(str(os.getpid()))\nif sys.stdin.readline():\n    sys.stdout.write('{{\"method\":\"note\",\"data\":\"' + ('x'*30) + '\"}}\\n')\n    sys.stdout.flush()\nif sys.stdin.readline():\n    sys.stdout.write('{{\"id\":1,\"result\":\"' + ('y'*40) + '\"}}\\n')\n    sys.stdout.flush()\ntime.sleep(30)",
            pid_file.display().to_string()
        ),
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let cancel = CancelToken::new();
    let pid = {
        let mut rpc =
            PipedRpcChild::spawn(&rpc_script, &[], temp.path(), &env, 80, deadline, &cancel)
                .expect("spawn rpc");
        rpc.write_frame(r#"{"id":1,"method":"init"}"#, deadline, &cancel)
            .expect("write frame 1");
        let first = rpc
            .read_frame(deadline, &cancel)
            .expect("first frame")
            .expect("some");
        assert!(first.contains("\"note\""), "{first}");
        rpc.write_frame(r#"{"id":2,"method":"hooks/list"}"#, deadline, &cancel)
            .expect("write frame 2");
        // Second frame pushes cumulative total past 80 bytes and is rejected.
        assert_eq!(
            rpc.read_frame(deadline, &cancel).err(),
            Some(ProbeRunError::OutputLimitExceeded)
        );
        std::fs::read_to_string(&pid_file)
            .expect("rpc pid")
            .trim()
            .parse::<i32>()
            .expect("pid")
    };
    assert!(wait_until_gone(pid), "rpc process {pid} survived drop");
}

#[test]
fn leader_exit_with_descendant_holding_pipe_kills_descendant_and_reaps_leader() {
    let temp = tempfile::tempdir().expect("tempdir");
    let env = isolated_environment(temp.path());
    let leader_file = temp.path().join("leader.pid");
    let child_file = temp.path().join("child.pid");
    let script = write_script(
        temp.path(),
        "orphan.sh",
        "#!/bin/sh",
        &format!(
            "echo $$ > {}\n/bin/sleep 30 &\necho $! > {}\necho ready\nexit 0",
            crate::agent::frontend::shell_quote(&leader_file.display().to_string()),
            crate::agent::frontend::shell_quote(&child_file.display().to_string()),
        ),
    );
    let result = ShellProbeRunner::with_limits(Duration::from_millis(3_500), 1_024).run_direct(
        &script,
        &[],
        temp.path(),
        &env,
        None,
    );
    assert_eq!(result.err(), Some(ProbeRunError::TimedOut));
    let leader = std::fs::read_to_string(&leader_file)
        .expect("leader pid")
        .trim()
        .parse::<i32>()
        .expect("leader");
    let descendant = std::fs::read_to_string(&child_file)
        .expect("descendant pid")
        .trim()
        .parse::<i32>()
        .expect("descendant");
    assert!(
        wait_until_gone(descendant),
        "descendant {descendant} survived"
    );
    assert!(wait_until_gone(leader), "leader {leader} was not reaped");
}

#[test]
fn budget_clamps_overflow_durations_and_rpc_drains_stdout_while_writing_large_frame() {
    // N4: huge durations must not panic when computing Instant deadlines.
    let now = Instant::now();
    let clamped = Budget::for_duration(now, Duration::MAX).expect("clamped budget");
    assert!(clamped.stage_end(now, Duration::MAX).is_some());

    // M5: PipedRpcChild::write_frame drains stdout concurrently so bidirectional large frames never deadlock,
    // and drain_stderr stays bounded by remaining budget.
    let temp = tempfile::tempdir().expect("tempdir");
    let env = isolated_environment(temp.path());
    let script = write_script(
        temp.path(),
        "duplex_rpc.py",
        python_shebang(),
        r#"import sys
# Emit >128 KiB on stdout while reading stdin so naive blocking write_all would deadlock.
payload = "y" * 16384 + "\n"
for _ in range(8):
    sys.stdout.write(payload)
    sys.stdout.flush()
line = sys.stdin.readline()
sys.stderr.write("err-note\n")
sys.stderr.flush()
sys.stdout.write(f"len={len(line)}\n")
sys.stdout.flush()
"#,
    );
    let cancel = CancelToken::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut rpc = PipedRpcChild::spawn(
        &script,
        &[],
        temp.path(),
        &env,
        512 * 1_024,
        deadline,
        &cancel,
    )
    .expect("spawn rpc");
    let big_frame = "x".repeat(128 * 1_024);
    rpc.write_frame(&big_frame, deadline, &cancel)
        .expect("write_frame must not deadlock while stdout is full");
    let mut saw_len = false;
    for _ in 0..16 {
        if let Some(frame) = rpc.read_frame(deadline, &cancel).expect("read_frame")
            && frame.starts_with("len=")
        {
            saw_len = true;
            break;
        }
    }
    assert!(saw_len, "expected echoed length frame");
}
