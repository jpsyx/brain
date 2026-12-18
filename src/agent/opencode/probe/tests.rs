use std::{
    os::unix::{fs::PermissionsExt, process::CommandExt as _},
    process::Command,
    sync::{Barrier, Mutex},
    thread,
    time::{Duration, Instant},
};

use crate::agent::frontend::shell_quote;

use super::*;

struct FixtureRunner {
    outputs: Mutex<Vec<ProbeOutput>>,
}

impl FixtureRunner {
    fn new(help: &str, session_help: &str) -> Self {
        Self::with_version_and_debug(
            "1.18.14\n",
            help,
            session_help,
            "--pure run without external plugins\n",
        )
    }

    fn with_version(version: &str, help: &str, session_help: &str) -> Self {
        Self::with_version_and_debug(
            version,
            help,
            session_help,
            "--pure run without external plugins\n",
        )
    }

    fn with_version_and_debug(
        version: &str,
        help: &str,
        session_help: &str,
        debug_help: &str,
    ) -> Self {
        Self {
            outputs: Mutex::new(vec![
                ProbeOutput::success(version),
                ProbeOutput::success(help),
                ProbeOutput::success(session_help),
                ProbeOutput::success(debug_help),
                ProbeOutput::success("{}\n"),
                ProbeOutput::success("{}\n"),
            ]),
        }
    }

    fn compatible_without_agent() -> Self {
        Self::new(
            "--prompt <text>\n--session <id>\n",
            "--format <format> json\n",
        )
    }
}

impl ProbeRunner for FixtureRunner {
    fn run(&self, _command: &str, _arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError> {
        Ok(self.outputs.lock().expect("fixture outputs").remove(0))
    }

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run(command, arguments)
    }
}

#[derive(Default)]
struct RecordingRunner {
    calls: Mutex<Vec<(String, Vec<String>)>>,
}

impl ProbeRunner for RecordingRunner {
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError> {
        self.calls.lock().expect("recorded calls").push((
            command.to_owned(),
            arguments
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        ));
        let output = match arguments {
            ["--version"] => "1.18.14\n",
            ["--help"] => "--agent <name>\n--prompt <text>\n--session <id>\n",
            ["session", "list", "--help"] => "--format <format> json\n",
            ["debug", "config", "--help"] => "--pure run without external plugins\n",
            ["debug", "config", "--pure"] | ["debug", "config"] => "{}\n",
            _ => return Err(ProbeRunError::Start),
        };
        Ok(ProbeOutput::success(output))
    }

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run(command, arguments)
    }
}

#[test]
fn rejects_help_without_the_agent_flag_and_redacts_the_command() {
    let runner = FixtureRunner::compatible_without_agent();
    let command = "private-wrapper --model local-secret";

    let error = inspect_with(command, &runner).expect_err("missing --agent");
    let message = error.to_string();

    assert_eq!(
        message,
        "frontend error: OpenCode is incompatible: missing TUI capability `--agent`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    );
    assert!(!message.contains("private-wrapper"));
    assert!(!message.contains("local-secret"));
}

#[test]
fn rejects_help_without_the_prompt_flag() {
    let runner = FixtureRunner::new(
        "--agent <name>\n--session <id>\n",
        "--format <format> json\n",
    );

    let error = inspect_with("opencode", &runner).expect_err("missing --prompt");

    assert_eq!(
        error.to_string(),
        "frontend error: OpenCode is incompatible: missing TUI capability `--prompt`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    );
}

#[test]
fn rejects_help_without_the_session_flag() {
    let runner = FixtureRunner::new(
        "--agent <name>\n--prompt <text>\n",
        "--format <format> json\n",
    );

    let error = inspect_with("opencode", &runner).expect_err("missing --session");

    assert_eq!(
        error.to_string(),
        "frontend error: OpenCode is incompatible: missing TUI capability `--session`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    );
}

#[test]
fn rejects_session_list_help_without_json_format_support() {
    let runner = FixtureRunner::new(
        "--agent <name>\n--prompt <text>\n--session <id>\n",
        "List sessions\n",
    );

    let error = inspect_with("opencode", &runner).expect_err("missing JSON session list");

    assert_eq!(
        error.to_string(),
        "frontend error: OpenCode is incompatible: missing session-list capability `--format json`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    );
}

#[test]
fn rejects_debug_config_without_the_pure_schema_probe_surface() {
    let runner = FixtureRunner::with_version_and_debug(
        "1.18.14\n",
        "--agent <name>\n--prompt <text>\n--session <id>\n",
        "--format <format> json\n",
        "show resolved configuration\n",
    );

    let error = inspect_with("opencode", &runner).expect_err("missing pure config probe");

    assert_eq!(
        error.to_string(),
        "frontend error: OpenCode is incompatible: missing config capability `debug config --pure`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    );
}

#[test]
fn accepts_opencode_1_18_14_and_records_its_version() {
    let runner = FixtureRunner::new(
        "--agent <name>\n--prompt <text>\n--session <id>\n",
        "--format <format> json\n",
    );

    let report = inspect_with("opencode", &runner).expect("compatible OpenCode");

    assert_eq!(report.version(), Some("1.18.14"));
}

#[test]
fn accepts_a_future_version_when_its_features_are_compatible() {
    let runner = FixtureRunner::with_version(
        "9.4.0-next.2\n",
        "--agent <name>\n--prompt <text>\n--session <id>\n",
        "--format <format> json\n",
    );

    let report = inspect_with("opencode", &runner).expect("future compatible OpenCode");

    assert_eq!(report.version(), Some("9.4.0-next.2"));
}

#[test]
fn shell_runner_probes_a_configured_wrapper_with_ordinary_flags() {
    let temporary = tempfile::tempdir().expect("temporary command directory");
    let script = temporary.path().join("fake opencode");
    let shebang = if Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    };
    std::fs::write(
        &script,
        format!(
            "{shebang}\nimport sys\nargs = sys.argv[1:]\nif args[:2] != ['--model', 'ordinary']:\n    sys.exit(64)\nrest = ' '.join(args[2:])\ntable = {{\n    '--version': '1.18.14',\n    '--help': '--agent <name>\\n--prompt <text>\\n--session <id>',\n    'session list --help': '--format <format> json',\n    'debug config --help': '--pure run without external plugins',\n    'debug config --pure': '{{}}',\n    'debug config': '{{}}',\n}}\nif rest not in table:\n    sys.exit(65)\nprint(table[rest])\n"
        ),
    )
    .expect("write fake OpenCode");
    let mut permissions = std::fs::metadata(&script)
        .expect("fake metadata")
        .permissions();
    permissions.set_mode(0o700);
    std::fs::set_permissions(&script, permissions).expect("make fake executable");
    let quoted = script.display().to_string().replace('\'', "'\\''");
    let command = format!("'{quoted}' --model ordinary");

    let runner = ShellProbeRunner::with_limits(Duration::from_secs(10), 32 * 1_024);
    let report = inspect_with(&command, &runner).expect("wrapped command");

    assert_eq!(report.version(), Some("1.18.14"));
}

#[test]
fn shell_runner_terminates_a_stalled_probe_at_its_deadline() {
    let runner = ShellProbeRunner::with_limits(Duration::from_millis(75), 1_024);
    let started = Instant::now();

    let error = runner
        .run("/bin/sleep", &["2"])
        .expect_err("stalled probe must time out");

    assert_eq!(error, ProbeRunError::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn process_group_termination_kills_the_wrapped_descendant() {
    let temporary = tempfile::tempdir().expect("temporary command directory");
    let script = temporary.path().join("stalled-opencode");
    let pid_path = temporary.path().join("descendant.pid");
    std::fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" > \"$BRAIN_PROBE_PID_FILE\"\nwhile :; do sleep 1; done\n",
    )
    .expect("write stalled command");
    let mut permissions = std::fs::metadata(&script)
        .expect("stalled metadata")
        .permissions();
    permissions.set_mode(0o700);
    std::fs::set_permissions(&script, permissions).expect("make stalled command executable");
    let command = format!(
        "BRAIN_PROBE_PID_FILE={} {}",
        shell_quote(&pid_path.display().to_string()),
        shell_quote(&script.display().to_string())
    );
    let mut child = Command::new("/bin/sh")
        .args(["-c", &format!("{command} --version")])
        .process_group(0)
        .spawn()
        .expect("spawn stalled process group");
    let ready_deadline = Instant::now() + Duration::from_secs(2);
    let pid = loop {
        if let Ok(contents) = std::fs::read_to_string(&pid_path)
            && let Ok(pid) = contents.trim().parse::<i32>()
        {
            break pid;
        }
        assert!(
            Instant::now() < ready_deadline,
            "stalled process group did not report a descendant PID"
        );
        thread::sleep(Duration::from_millis(5));
    };
    terminate_process_group(&mut child);
    child.wait().expect("reap process-group leader");

    let gone_deadline = Instant::now() + Duration::from_secs(1);
    while nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
        && Instant::now() < gone_deadline
    {
        thread::sleep(Duration::from_millis(5));
    }
    assert!(
        nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_err(),
        "terminated descendant {pid} survived"
    );
}

#[test]
fn shell_runner_rejects_stdout_and_stderr_overflow() {
    let temporary = tempfile::tempdir().expect("temporary command directory");
    let script = temporary.path().join("noisy-opencode");
    std::fs::write(
        &script,
        "#!/bin/sh\nif [ \"$1\" = stdout ]; then printf '%0256d' 0; else printf '%0256d' 0 >&2; fi\n",
    )
    .expect("write noisy command");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))
        .expect("make noisy command executable");
    let command = shell_quote(&script.display().to_string());
    let runner = ShellProbeRunner::with_limits(Duration::from_secs(5), 128);

    assert_eq!(
        runner.run(&command, &["stdout"]).err(),
        Some(ProbeRunError::OutputLimitExceeded)
    );
    assert_eq!(
        runner.run(&command, &["stderr"]).err(),
        Some(ProbeRunError::OutputLimitExceeded)
    );
}

#[test]
fn successful_probe_is_cached_once_per_exact_configured_command() {
    let runner = RecordingRunner::default();
    let cache = CapabilityCache::default();
    let budget = Budget::default_now();
    let cancel = CancelToken::new();
    let key_one = CapabilityKey::synthetic_for_test(
        "opencode",
        "opencode",
        vec!["--model".to_owned(), "one".to_owned()],
    );
    let key_two = CapabilityKey::synthetic_for_test(
        "opencode",
        "opencode",
        vec!["--model".to_owned(), "two".to_owned()],
    );

    inspect_cached_with(
        "opencode --model one",
        &key_one,
        &runner,
        budget,
        &cancel,
        &cache,
    )
    .expect("first probe");
    inspect_cached_with(
        "opencode --model one",
        &key_one,
        &runner,
        budget,
        &cancel,
        &cache,
    )
    .expect("cached probe");
    inspect_cached_with(
        "opencode --model two",
        &key_two,
        &runner,
        budget,
        &cancel,
        &cache,
    )
    .expect("distinct probe");

    let calls = runner.calls.lock().expect("recorded calls");
    assert_eq!(calls.len(), 12);
    assert!(
        calls[..6]
            .iter()
            .all(|(command, _)| command == "opencode --model one")
    );
    assert!(
        calls[6..]
            .iter()
            .all(|(command, _)| command == "opencode --model two")
    );
    drop(calls);
}

#[test]
fn concurrent_successful_checks_share_one_probe_flight() {
    let runner = RecordingRunner::default();
    let cache = CapabilityCache::default();
    let key = CapabilityKey::synthetic_for_test("opencode", "opencode", Vec::new());
    let start = Barrier::new(3);

    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                start.wait();
                inspect_cached_with(
                    "opencode",
                    &key,
                    &runner,
                    Budget::default_now(),
                    &CancelToken::new(),
                    &cache,
                )
                .expect("compatible probe");
            });
        }
        start.wait();
    });

    assert_eq!(runner.calls.lock().expect("recorded calls").len(), 6);
}

#[test]
fn read_only_output_isolates_xdg_state_and_cache_homes() {
    let temp = tempfile::tempdir().expect("temp dir");
    let py_script = temp.path().join("opencode.py");
    let shebang = if std::path::Path::new("/usr/bin/python3").is_file() {
        "#!/usr/bin/python3"
    } else {
        "#!/usr/bin/env python3"
    };
    std::fs::write(
        &py_script,
        format!(
            "{shebang}\nimport os\nprint('STATE=' + os.environ.get('XDG_STATE_HOME', ''))\nprint('CACHE=' + os.environ.get('XDG_CACHE_HOME', ''))\n"
        ),
    )
    .expect("write python probe script");
    std::fs::set_permissions(&py_script, std::fs::Permissions::from_mode(0o700))
        .expect("chmod python probe script");
    let script = crate::agent::compiled_fixture::wrap_script(
        temp.path(),
        "opencode",
        &py_script,
        &[],
    );

    let output = read_only_output_with(
        &script.to_string_lossy(),
        &["session", "list", "--format", "json", "--pure"],
        temp.path(),
        "session discovery",
        Budget::default_now(),
        &CancelToken::new(),
    )
    .expect("read-only probe succeeds");

    let mut seen_state = None;
    let mut seen_cache = None;
    for line in output.lines() {
        if let Some(val) = line.strip_prefix("STATE=") {
            seen_state = Some(val.to_owned());
        } else if let Some(val) = line.strip_prefix("CACHE=") {
            seen_cache = Some(val.to_owned());
        }
    }
    let state = seen_state.expect("XDG_STATE_HOME printed");
    let cache = seen_cache.expect("XDG_CACHE_HOME printed");
    assert!(
        state.contains("brain-opencode-ro-probe-") && state.ends_with("/state"),
        "expected isolated scratch XDG_STATE_HOME, got: {state}"
    );
    assert!(
        cache.contains("brain-opencode-ro-probe-") && cache.ends_with("/cache"),
        "expected isolated scratch XDG_CACHE_HOME, got: {cache}"
    );
    assert!(
        !std::path::Path::new(&state).exists(),
        "scratch XDG_STATE_HOME must be cleaned up on drop"
    );
    assert!(
        !std::path::Path::new(&cache).exists(),
        "scratch XDG_CACHE_HOME must be cleaned up on drop"
    );
}
