use super::*;
use crate::agent::{AgentTransport, HookMetadata, LaunchSpec};
use std::time::Duration;

fn spec(command: &str, cwd: &Path) -> LaunchSpec {
    LaunchSpec::new(command, cwd.to_path_buf(), Vec::new(), HookMetadata::none())
}

fn wait_until_stopped(pty: &PtyPane) {
    for _ in 0..300 {
        if !AgentTransport::is_alive(pty) {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("PTY child did not stop");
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

/// Run a command in a small PTY and block until the child exits and its
/// output has been parsed into the vt100 screen + scrollback.
fn run_and_settle(command: &str, rows: u16, cols: u16) -> PtyPane {
    run_and_settle_with_env(command, &[], rows, cols)
}

fn run_and_settle_with_env(
    command: &str,
    environment: &[(String, String)],
    rows: u16,
    cols: u16,
) -> PtyPane {
    // On macOS a child that prints and exits before its exit observer attaches
    // blocks the spawn for good, so it waits until the spawn has returned.
    let gate = tempfile::tempdir().expect("a gate directory");
    let open = gate.path().join("open");
    let command = gated(&open, command);
    let pty =
        PtyPane::spawn_shell_command_with_env(&command, environment, Path::new("."), rows, cols)
            .expect("spawn pty");
    std::fs::write(&open, "").expect("open the gate");
    for _ in 0..300 {
        if !pty.is_alive() {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    // Let the reader thread drain the final bytes after EOF.
    thread::sleep(Duration::from_millis(80));
    pty
}

/// `command`, held until the file at `open` exists.
fn gated(open: &Path, command: &str) -> String {
    format!(
        "until [ -e {} ]; do sleep 0.01; done; {command}",
        crate::agent::frontend::shell_quote(&open.display().to_string())
    )
}

#[test]
fn the_gate_reads_any_temporary_directory_name() {
    let root = tempfile::tempdir().expect("a directory");
    for name in ["temp", "with spaces", "Sam's Temp"] {
        let directory = root.path().join(name);
        std::fs::create_dir(&directory).expect("the directory");
        let open = directory.join("open");
        std::fs::write(&open, "").expect("open the gate");

        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &gated(&open, "printf ran")])
            .output()
            .expect("run the shell");

        assert_eq!(String::from_utf8_lossy(&output.stdout), "ran", "{name}");
    }
}

#[test]
fn transport_does_not_inherit_unrelated_workspace_secrets() {
    const CHILD_MARKER: &str = "BRAIN_PTY_ENV_LEAK_CHILD";
    const SECRET: &str = "OTHER_WORKSPACE_SECRET";
    if std::env::var_os(CHILD_MARKER).is_some() {
        let pty = run_and_settle(
            "printf '%s|%s' \"${OTHER_WORKSPACE_SECRET-absent}\" \
             \"${BRAIN_PTY_ENV_LEAK_CHILD-absent}\"",
            5,
            80,
        );
        assert!(pty.contents().contains("absent|absent"));
        return;
    }

    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "pty_pane::tests::transport_does_not_inherit_unrelated_workspace_secrets",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD_MARKER, "must-not-reach-agent")
        .env(SECRET, "another-workspace-token")
        .output()
        .expect("spawn isolated test child");

    assert!(
        output.status.success(),
        "isolated child failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn transport_does_not_rehydrate_unrelated_secrets_from_shell_profiles() {
    const CHILD_MARKER: &str = "BRAIN_PTY_PROFILE_LEAK_CHILD";
    const SECRET: &str = "OTHER_WORKSPACE_PROFILE_SECRET";
    if std::env::var_os(CHILD_MARKER).is_some() {
        let home = tempfile::tempdir().expect("isolated profile home");
        let shell = std::env::var("SHELL").expect("injected test shell");
        let profile = match Path::new(&shell).file_name().and_then(|name| name.to_str()) {
            Some("zsh") => ".zshrc",
            Some("bash") => ".bashrc",
            other => panic!("unsupported profile test shell: {other:?}"),
        };
        std::fs::write(
            home.path().join(profile),
            format!("export {SECRET}=profile-rehydrated\n"),
        )
        .expect("write isolated shell profile");
        std::fs::write(
            home.path().join(".profile"),
            format!("export {SECRET}=profile-rehydrated\n"),
        )
        .expect("write isolated POSIX login profile");
        let environment = vec![
            ("HOME".to_owned(), home.path().display().to_string()),
            ("PATH".to_owned(), "/usr/bin:/bin".to_owned()),
        ];

        let pty = run_and_settle_with_env(
            "printf '%s' \"${OTHER_WORKSPACE_PROFILE_SECRET-absent}\"",
            &environment,
            5,
            80,
        );
        assert!(pty.contents().contains("absent"));
        assert!(!pty.contents().contains("profile-rehydrated"));
        return;
    }

    let shell = ["/bin/zsh", "/bin/bash"]
        .into_iter()
        .find(|candidate| Path::new(candidate).is_file())
        .expect("profile-loading test shell");
    let output = std::process::Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "pty_pane::tests::transport_does_not_rehydrate_unrelated_secrets_from_shell_profiles",
            "--exact",
            "--nocapture",
        ])
        .env(CHILD_MARKER, "1")
        .env("SHELL", shell)
        .output()
        .expect("spawn isolated profile test child");

    assert!(
        output.status.success(),
        "isolated child failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn non_login_sh_does_not_source_home_profile() {
    let home = tempfile::tempdir().expect("isolated profile home");
    std::fs::write(
        home.path().join(".profile"),
        "export OTHER_WORKSPACE_PROFILE_SECRET=profile-rehydrated\n",
    )
    .expect("write isolated profile");
    let run = |mode: &str| {
        std::process::Command::new("/bin/sh")
            .args([
                mode,
                "printf '%s' \"${OTHER_WORKSPACE_PROFILE_SECRET-absent}\"",
            ])
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin:/bin")
            .output()
            .expect("run isolated /bin/sh")
    };

    let login = run("-lc");
    let non_login = run("-c");
    eprintln!(
        "/bin/sh -lc: {:?}; /bin/sh -c: {:?}",
        String::from_utf8_lossy(&login.stdout),
        String::from_utf8_lossy(&non_login.stdout)
    );
    assert!(login.status.success());
    assert!(non_login.status.success());
    assert_eq!(login.stdout, b"profile-rehydrated");
    assert_eq!(non_login.stdout, b"absent");
}

#[test]
fn transport_spawns_from_the_complete_launch_spec() {
    let directory = tempfile::tempdir().expect("temporary cwd");
    let spec = LaunchSpec::new(
        // Gated as in `run_and_settle_with_env`.
        "until [ -e open ]; do sleep 0.01; done; \
         printf '%s\\n' \"$PWD\"; printf '%s' \"$BRAIN_TRANSPORT_MARKER\"",
        directory.path().to_path_buf(),
        vec![(
            "BRAIN_TRANSPORT_MARKER".to_owned(),
            "launch-spec-env".to_owned(),
        )],
        HookMetadata::none(),
    );
    let mut pty = PtyPane::new(5, 80);

    AgentTransport::spawn(&mut pty, &spec).expect("spawn through transport");
    std::fs::write(directory.path().join("open"), "").expect("open the gate");
    for _ in 0..300 {
        if !AgentTransport::is_alive(&pty) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(80));

    let output = AgentTransport::snapshot(&pty);
    assert!(output.contains(&directory.path().display().to_string()));
    assert!(output.contains("launch-spec-env"));
}

#[test]
fn dormant_transport_has_inert_lifecycle_and_rejects_input() {
    let mut pty = PtyPane::new(5, 80);

    assert!(!AgentTransport::is_alive(&pty));
    assert_eq!(AgentTransport::snapshot(&pty), "");
    assert_eq!(
        AgentTransport::send(&mut pty, InputSequence::bytes(b"ignored")),
        Err(AgentError::Transport("PTY child is not running".to_owned()))
    );
    AgentTransport::shutdown(&mut pty).expect("dormant shutdown");
    AgentTransport::shutdown(&mut pty).expect("repeated dormant shutdown");
    assert!(!AgentTransport::is_alive(&pty));
}

#[test]
fn transport_rejects_input_after_the_child_exits() {
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec("true", Path::new("."))).expect("spawn child");
    wait_until_stopped(&pty);

    assert_eq!(
        AgentTransport::send(&mut pty, InputSequence::bytes(b"too late")),
        Err(AgentError::Transport("PTY child is not running".to_owned()))
    );
}

#[test]
fn transport_rejects_a_second_spawn_while_the_child_is_alive() {
    let mut pty = PtyPane::new(5, 80);
    let running = spec("sleep 30", Path::new("."));
    AgentTransport::spawn(&mut pty, &running).expect("spawn child");

    assert_eq!(
        AgentTransport::spawn(&mut pty, &spec("true", Path::new("."))),
        Err(AgentError::Transport(
            "cannot replace a running PTY child".to_owned()
        ))
    );
    AgentTransport::shutdown(&mut pty).expect("confirmed shutdown");
    wait_until_stopped(&pty);
}

#[test]
fn spawn_failure_leaves_the_transport_dormant_and_reusable() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let mut pty = PtyPane::new(5, 80);
    let missing_shell = temporary.path().join("missing-shell");

    assert!(pty.start(CommandBuilder::new(missing_shell)).is_err());
    assert!(!AgentTransport::is_alive(&pty));
    assert_eq!(
        AgentTransport::send(&mut pty, InputSequence::bytes(b"ignored")),
        Err(AgentError::Transport("PTY child is not running".to_owned()))
    );

    AgentTransport::spawn(&mut pty, &spec("true", temporary.path())).expect("spawn after failure");
    wait_until_stopped(&pty);
}

#[test]
fn shutdown_stops_the_child_and_rejects_later_input() {
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec("sleep 30", Path::new("."))).expect("spawn child");

    AgentTransport::shutdown(&mut pty).expect("confirmed shutdown");
    assert_eq!(
        AgentTransport::send(&mut pty, InputSequence::bytes(b"too late")),
        Err(AgentError::Transport("PTY child is not running".to_owned()))
    );
}

#[test]
fn dropping_the_transport_stops_its_child() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let heartbeat = temporary.path().join("heartbeat");
    let command = format!(
        "while :; do printf x >> {}; sleep 0.02; done",
        crate::agent::frontend::shell_quote(&heartbeat.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&heartbeat);

    drop(pty);
    thread::sleep(Duration::from_millis(100));
    let settled_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    thread::sleep(Duration::from_millis(200));
    let final_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    assert_eq!(
        final_size, settled_size,
        "PTY child remained active after drop"
    );
}

#[test]
fn scroll_up_enters_scrollback_and_scroll_down_returns() {
    // 200 lines into a 5-row terminal pushes ~195 rows into scrollback.
    let pty = run_and_settle("seq 1 200", 5, 20);
    assert_eq!(pty.scrollback_offset(), 0, "starts pinned to the live tail");

    pty.scroll_up(10);
    assert_eq!(pty.scrollback_offset(), 10);

    pty.scroll_down(4);
    assert_eq!(pty.scrollback_offset(), 6);

    // Over-scrolling down saturates at the live tail (0).
    pty.scroll_down(1000);
    assert_eq!(pty.scrollback_offset(), 0);
}

#[test]
fn scroll_up_is_clamped_to_available_scrollback() {
    let pty = run_and_settle("seq 1 200", 5, 20);
    // Asking for far more than exists clamps to the real scrollback
    // length rather than running off the end.
    pty.scroll_up(1_000_000);
    let max = pty.scrollback_offset();
    assert!(max > 0, "should have real scrollback to enter");
    // Asking again past the top is idempotent (already clamped).
    pty.scroll_up(1_000_000);
    assert_eq!(pty.scrollback_offset(), max);
}

#[test]
fn a_pane_scrolled_back_past_its_height_still_shows_one_screen_of_rows() {
    let pty = run_and_settle("seq 1 200", 5, 20);

    pty.scroll_up(50);

    let contents = pty.contents();
    let rows: Vec<&str> = contents.lines().collect();
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(rows.first(), Some(&"147"));
    assert_eq!(rows.last(), Some(&"151"));
}

#[test]
fn pty_answers_safe_vt_capability_queries_without_emitting_newlines() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out_file = dir.path().join("reply.txt");
    let cmd = format!(
        "stty -echo raw; printf '\\033[6n\\033]11;?\\007'; \
         python3 -c 'import os,select,sys; \
         fd=sys.stdin.fileno(); buf=bytearray(); \
         [buf.extend(os.read(fd,256)) for _ in range(20) if select.select([fd],[],[],0.05)[0]]; \
         open({:?}, \"wb\").write(buf)'",
        out_file.display().to_string()
    );
    let pty = run_and_settle(&cmd, 24, 80);
    assert!(!pty.is_alive());
    let reply = std::fs::read(&out_file).expect("read captured terminal replies");
    let text = String::from_utf8_lossy(&reply);
    assert!(
        text.contains("\x1b[1;1R"),
        "expected DSR cursor position reply, got {text:?}"
    );
    assert!(
        text.contains("\x1b]11;rgb:0000/0000/0000\x1b\\"),
        "expected OSC 11 background reply, got {text:?}"
    );
    assert!(
        !reply.contains(&b'\n') && !reply.contains(&b'\r'),
        "terminal query replies must never emit Enter/newlines: {text:?}"
    );
}

#[test]
fn shutdown_escalates_and_terminates_child_that_ignores_sighup() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let command = format!(
        "trap '' HUP; touch {}; sleep 30",
        crate::agent::frontend::shell_quote(&ready.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&ready);

    let started = std::time::Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("shutdown must escalate past SIGHUP and confirm child exit");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "SIGHUP->SIGTERM escalation exceeded 2s budget: {:?}",
        started.elapsed()
    );
    assert!(!AgentTransport::is_alive(&pty));
}

#[test]
fn shutdown_escalates_to_sigkill_when_child_ignores_sighup_and_sigterm() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let command = format!(
        "trap '' HUP TERM; touch {}; sleep 30",
        crate::agent::frontend::shell_quote(&ready.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&ready);

    let started = std::time::Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("shutdown must escalate to SIGKILL and confirm child exit");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "SIGHUP->SIGTERM->SIGKILL escalation exceeded 2s budget: {:?}",
        started.elapsed()
    );
    assert!(!AgentTransport::is_alive(&pty));
}

#[test]
fn shutdown_terminates_descendant_in_pty_process_group() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let heartbeat = temporary.path().join("descendant_heartbeat");
    let command = format!(
        "(trap '' HUP; while :; do printf x >> {}; sleep 0.02; done) & sleep 30",
        crate::agent::frontend::shell_quote(&heartbeat.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&heartbeat);

    let started = std::time::Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("shutdown must terminate both leader and PTY process-group descendants");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "process-group descendant shutdown exceeded 2s budget: {:?}",
        started.elapsed()
    );
    assert!(!AgentTransport::is_alive(&pty));
    thread::sleep(Duration::from_millis(80));
    let settled_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    thread::sleep(Duration::from_millis(200));
    let final_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    assert_eq!(
        final_size, settled_size,
        "descendant in PTY process group kept writing after shutdown"
    );
}

#[test]
fn shutdown_drains_live_descendant_after_leader_already_exited() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let heartbeat = temporary.path().join("orphan_heartbeat");
    // Ignore SIGHUP before forking so the descendant survives the kernel's
    // session-leader-exit SIGHUP, and bound the loop to 5s so a failing test
    // never leaks a runaway background process.
    let command = format!(
        "trap '' HUP; (i=0; while [ \"$i\" -lt 250 ]; do printf x >> {}; sleep 0.02; i=$((i+1)); done) & exit 0",
        crate::agent::frontend::shell_quote(&heartbeat.display().to_string())
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&heartbeat);
    wait_until_stopped(&pty);
    assert!(!AgentTransport::is_alive(&pty));

    let started = std::time::Instant::now();
    AgentTransport::shutdown(&mut pty)
        .expect("shutdown must still drain process-group descendants after leader exit");
    assert!(
        started.elapsed() <= Duration::from_secs(2),
        "shutdown exceeded 2s budget: {:?}",
        started.elapsed()
    );

    thread::sleep(Duration::from_millis(80));
    let settled_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    thread::sleep(Duration::from_millis(200));
    let final_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    assert_eq!(
        final_size, settled_size,
        "descendant kept writing after shutdown when leader had already exited"
    );
}

#[test]
fn leader_stays_pinned_unreaped_until_shutdown_drains_and_reaps_then_shutdown_is_idempotent() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let ready = temporary.path().join("ready");
    let release = temporary.path().join("release");
    let command = format!(
        "touch {}; i=0; while [ ! -f {} ] && [ \"$i\" -lt 300 ]; do sleep 0.01; i=$((i+1)); done; exit 0",
        crate::agent::frontend::shell_quote(&ready.display().to_string()),
        crate::agent::frontend::shell_quote(&release.display().to_string()),
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&ready);
    let pid = AgentTransport::child_pid(&pty).expect("spawned leader pid");
    std::fs::write(&release, b"go\n").expect("release leader");
    wait_until_stopped(&pty);
    assert_eq!(
        AgentTransport::exit_observation(&pty),
        ChildExitObservation::Exited { success: true }
    );

    // Leader must remain unreaped (zombie) to pin PID/PGID until shutdown drains & reaps.
    let raw_pid = nix::unistd::Pid::from_raw(i32::try_from(pid).expect("pid fits i32"));
    assert_eq!(
        nix::sys::signal::kill(raw_pid, None),
        Ok(()),
        "leader PID {pid} was reaped prematurely before shutdown()"
    );

    AgentTransport::shutdown(&mut pty).expect("shutdown drains and reaps leader");
    assert_eq!(
        AgentTransport::child_pid(&pty),
        None,
        "child_pid must be cleared once leader is reaped"
    );
    assert_eq!(
        nix::sys::signal::kill(raw_pid, None),
        Err(nix::errno::Errno::ESRCH),
        "leader PID {pid} must be reaped after shutdown()"
    );

    // Subsequent shutdown calls must be idempotent no-ops.
    AgentTransport::shutdown(&mut pty).expect("second shutdown must be idempotent");
    assert_eq!(AgentTransport::child_pid(&pty), None);
}

#[test]
fn dropping_transport_after_leader_exit_signals_live_descendant() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let heartbeat = temporary.path().join("drop_descendant_heartbeat");
    // Spawn a descendant in the same setsid process group that ignores the
    // leader-exit SIGHUP, then restores default SIGHUP once reparented to PID 1
    // (bounded to 5s so a failing test never leaks an orphan process).
    let py = format!(
        "import os, signal, time; \
         signal.signal(signal.SIGHUP, signal.SIG_IGN); \
         orig_ppid = os.getpid(); \
         pid = os.fork(); \
         os._exit(0) if pid > 0 else None; \
         deadline = time.monotonic() + 5.0; \
         (lambda: [time.sleep(0.01) for _ in iter(lambda: os.getppid() == orig_ppid and time.monotonic() < deadline, False)])(); \
         signal.signal(signal.SIGHUP, signal.SIG_DFL); \
         p = {:?}; \
         [open(p, 'ab').write(b'x') and time.sleep(0.02) for _ in iter(lambda: time.monotonic() < deadline, False)]",
        heartbeat.display().to_string()
    );
    let command = format!(
        "python3 -c {}",
        crate::agent::frontend::shell_quote(&py)
    );
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec(&command, temporary.path())).expect("spawn child");
    wait_for_file(&heartbeat);
    wait_until_stopped(&pty);
    assert!(!AgentTransport::is_alive(&pty));

    drop(pty);
    thread::sleep(Duration::from_millis(120));
    let settled_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    thread::sleep(Duration::from_millis(200));
    let final_size = std::fs::metadata(&heartbeat)
        .expect("heartbeat metadata")
        .len();
    assert_eq!(
        final_size, settled_size,
        "Drop must signal live process-group descendants even after leader exit"
    );
}

#[test]
fn dropping_drained_transport_leaves_child_pid_cleared() {
    let mut pty = PtyPane::new(5, 80);
    AgentTransport::spawn(&mut pty, &spec("sleep 30", Path::new("."))).expect("spawn child");
    AgentTransport::shutdown(&mut pty).expect("shutdown");
    assert_eq!(
        AgentTransport::child_pid(&pty),
        None,
        "drained transport must clear child_pid before Drop"
    );
    drop(pty);
}

#[test]
fn a_character_cut_short_by_the_end_of_output_takes_one_placeholder() {
    for (command, expected) in [
        ("printf 'abc\\303'", "abc\u{fffd}"),
        ("printf 'abc\\342\\202'", "abc\u{fffd}"),
        ("printf 'abc\\360\\237\\230'", "abc\u{fffd}"),
        ("printf 'abc\\342\\202X'", "abc\u{fffd}X"),
        ("printf 'abc\\357\\277\\275'", "abc\u{fffd}"),
        (
            "printf 'abc\\342'; sleep 0.05; printf '\\202\\254'",
            "abc\u{20ac}",
        ),
        ("printf 'abc\\200'", "abc"),
        ("printf 'abc'", "abc"),
        ("true", ""),
    ] {
        let pty = run_and_settle(command, 4, 24);

        assert_eq!(pty.contents().trim_end(), expected, "{command}");
    }
}

#[test]
fn a_pane_narrowed_across_a_wide_character_keeps_showing_output() {
    let mut pty = PtyPane::spawn_shell_command_with_env(
        "stty -echo; printf '\\033[1;79H\\342\\230\\260'; read line; printf '\\r\\033[Kok'",
        &[],
        Path::new("."),
        5,
        80,
    )
    .expect("spawn pty");
    let shows = |pty: &PtyPane, text: &str| {
        (0..300).any(|_| {
            thread::sleep(Duration::from_millis(10));
            pty.contents().contains(text)
        })
    };
    assert!(shows(&pty, "\u{2630}"));

    pty.resize(5, 79);
    pty.send(b"\n".to_vec());

    assert!(shows(&pty, "ok"), "{:?}", pty.contents());
}
