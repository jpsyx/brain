use std::{os::fd::AsRawFd as _, time::Duration};

use super::{ProbeRunner as _, ShellProbeRunner};

/// A probe runs in its own process group, so an inherited controlling
/// terminal on standard input stops it with `SIGTTIN` and the deadline
/// reports the frontend as unavailable. Probes never read input.
#[test]
fn probe_does_not_inherit_the_parent_standard_input() {
    let (reader, _writer) = nix::unistd::pipe().expect("pipe");
    let saved = nix::unistd::dup(0).expect("save standard input");
    nix::unistd::dup2(reader.as_raw_fd(), 0).expect("redirect standard input");
    let probed = ShellProbeRunner::with_limits(Duration::from_millis(750), 1_024).run("cat", &[]);
    nix::unistd::dup2(saved, 0).expect("restore standard input");
    nix::unistd::close(saved).expect("close saved standard input");

    let output = probed.expect("probe reads no input and exits immediately");
    assert!(output.success);
    assert_eq!(output.stdout.len(), 0);
}

#[test]
fn invalid_utf8_stdout_is_rejected_instead_of_changing_instruction_bytes() {
    let output = ShellProbeRunner::default().run("printf '\\377'", &[]);
    assert!(matches!(output, Err(super::ProbeRunError::Capture)));
}

#[test]
fn rejects_valid_json_followed_by_excess_bytes_instead_of_truncating() {
    use std::os::unix::fs::PermissionsExt as _;
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("flood.sh");
    std::fs::write(
        &path,
        "#!/bin/sh\npayload='{\"ok\":true}                                                                                                                                '\nif [ \"$1\" = \"stdout\" ]; then printf '%s' \"$payload\"; else printf '%s' \"$payload\" >&2; fi\n",
    )
    .expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("chmod script");
    let command = crate::agent::frontend::shell_quote(&path.display().to_string());
    let runner = ShellProbeRunner::with_limits(Duration::from_secs(2), 64);
    assert_eq!(
        runner.run(&command, &["stdout"]).err(),
        Some(super::ProbeRunError::OutputLimitExceeded),
        "stdout overflow must be rejected"
    );
    assert_eq!(
        runner.run(&command, &["stderr"]).err(),
        Some(super::ProbeRunError::OutputLimitExceeded),
        "stderr overflow must be rejected"
    );
}

#[test]
fn rejects_and_terminates_descendant_holding_pipe_after_leader_exits() {
    use std::os::unix::fs::PermissionsExt as _;
    let temp = tempfile::tempdir().expect("tempdir");
    let pid_file = temp.path().join("descendant.pid");
    let script = temp.path().join("orphan_pipe");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n/bin/sleep 30 &\nprintf '%s' \"$!\" > {}\nprintf 'ready\\n'\nexit 0\n",
            crate::agent::frontend::shell_quote(&pid_file.display().to_string())
        ),
    )
    .expect("write script");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    let command = crate::agent::frontend::shell_quote(&script.display().to_string());
    let runner = ShellProbeRunner::with_limits(Duration::from_millis(3_500), 1_024);
    let result = runner.run(&command, &[]);
    let descendant = std::fs::read_to_string(&pid_file)
        .ok()
        .and_then(|text| text.trim().parse::<i32>().ok());
    let deadline = std::time::Instant::now() + Duration::from_secs(1);
    let mut alive = descendant
        .is_some_and(|pid| nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok());
    while alive && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        alive = descendant.is_some_and(|pid| {
            nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
        });
    }
    if let Some(pid) = descendant
        && alive
    {
        let _ = nix::sys::signal::kill(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
    assert_eq!(result.err(), Some(super::ProbeRunError::TimedOut));
    assert!(descendant.is_some(), "descendant PID should be recorded");
    assert!(!alive, "descendant holding pipe survived after probe exit");
}

#[test]
fn invalid_utf8_stderr_is_rejected() {
    use std::os::unix::fs::PermissionsExt as _;
    let temp = tempfile::tempdir().expect("tempdir");
    let path = temp.path().join("bad_stderr.sh");
    std::fs::write(&path, "#!/bin/sh\nprintf '\\377\\376' >&2\n").expect("write script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).expect("chmod script");
    let command = crate::agent::frontend::shell_quote(&path.display().to_string());
    let output = ShellProbeRunner::default().run(&command, &[]);
    assert!(matches!(output, Err(super::ProbeRunError::Capture)));
}
