//! Bounded, direct-exec probe runner with shared monotonic deadlines and cleanup.

#[cfg(test)]
use std::ffi::OsStr;
#[cfg(test)]
use std::os::unix::fs::PermissionsExt as _;
use std::{
    os::unix::fs::DirBuilderExt as _,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod budget;
mod io;

#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod tests;

pub(crate) use budget::{Budget, CancelToken, ProbeStage};
pub(in crate::agent) use io::PipedRpcChild;

const FALLBACK_PATH: &str = "/usr/bin:/bin";
const ISOLATED_INHERITED_VARS: &[&str] = &["LANG", "LC_ALL", "LC_CTYPE", "TERM", "NO_COLOR", "TZ"];
const DEFAULT_INHERITED_VARS: &[&str] = &[
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "NO_COLOR",
    "TZ",
];

#[derive(Debug)]
pub(in crate::agent) struct ProbeOutput {
    pub(in crate::agent) success: bool,
    pub(in crate::agent) stdout: String,
    pub(in crate::agent) stderr: String,
}

impl ProbeOutput {
    #[cfg(test)]
    pub(super) fn success(stdout: &str) -> Self {
        Self {
            success: true,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        }
    }

    pub(in crate::agent) fn combined_output(&self) -> String {
        format!("{}\n{}", self.stdout, self.stderr)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::agent) enum ProbeRunError {
    Start,
    Wait,
    Capture,
    OutputLimitExceeded,
    Cancelled,
    TimedOut,
}

pub(in crate::agent) const fn probe_run_error_label(error: ProbeRunError) -> &'static str {
    match error {
        ProbeRunError::Start => "start",
        ProbeRunError::Wait => "wait",
        ProbeRunError::Capture => "capture",
        ProbeRunError::OutputLimitExceeded => "output_limit",
        ProbeRunError::Cancelled => "cancelled",
        ProbeRunError::TimedOut => "timed_out",
    }
}

#[cfg(test)]
pub(super) trait ProbeRunner {
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError>;

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run(command, arguments)
    }
}

pub(super) struct ShellProbeRunner {
    timeout: Duration,
    output_limit: usize,
    budget: Option<Budget>,
    cancel: Option<CancelToken>,
}

impl ShellProbeRunner {
    pub(in crate::agent) const fn for_stage(stage: ProbeStage) -> Self {
        Self::with_limits(stage.timeout(), stage.stream_limit())
    }

    pub(in crate::agent) const fn with_limits(timeout: Duration, output_limit: usize) -> Self {
        Self {
            timeout,
            output_limit,
            budget: None,
            cancel: None,
        }
    }

    pub(in crate::agent) fn with_budget(mut self, budget: Budget, cancel: CancelToken) -> Self {
        self.budget = Some(budget);
        self.cancel = Some(cancel);
        self
    }

    #[cfg(test)]
    pub(super) fn run_at(
        &self,
        command: &str,
        arguments: &[&str],
        cwd: Option<&Path>,
    ) -> Result<ProbeOutput, ProbeRunError> {
        self.run_at_with_environment(command, arguments, cwd, None)
    }

    #[cfg(test)]
    pub(super) fn run_at_with_environment(
        &self,
        command: &str,
        arguments: &[&str],
        cwd: Option<&Path>,
        environment: Option<&[(String, String)]>,
    ) -> Result<ProbeOutput, ProbeRunError> {
        let parsed = parse_probe_command(command).ok_or(ProbeRunError::Start)?;
        let working_dir = cwd.map_or_else(
            || std::borrow::Cow::Owned(std::env::temp_dir()),
            std::borrow::Cow::Borrowed,
        );
        let mut merged_env = environment.map_or_else(default_probe_environment, ToOwned::to_owned);
        for (name, value) in parsed.assignments {
            set_env(&mut merged_env, name, value);
        }
        let executable = resolve_probe_executable(&parsed.executable, &working_dir, &merged_env)
            .ok_or(ProbeRunError::Start)?;
        let mut argv = parsed.args;
        argv.extend(arguments.iter().map(|argument| (*argument).to_owned()));
        self.run_direct(&executable, &argv, &working_dir, &merged_env, None)
    }

    pub(in crate::agent) fn run_direct(
        &self,
        executable: &Path,
        arguments: &[String],
        cwd: &Path,
        environment: &[(String, String)],
        stdin: Option<&[u8]>,
    ) -> Result<ProbeOutput, ProbeRunError> {
        // The configured command string, argument values, and child output
        // never reach the log; only shape, timing, exit code, and outcome do.
        let started = Instant::now();
        let cancel = self.cancel.clone().unwrap_or_default();
        if cancel.is_cancelled() {
            return Err(ProbeRunError::Cancelled);
        }
        let Some(deadline) = self.stage_deadline(started) else {
            crate::logging::log(format!(
                "agent probe failed args_n={} elapsed_ms=0 error=timed_out",
                arguments.len(),
            ));
            return Err(ProbeRunError::TimedOut);
        };
        let remaining_ms = deadline.saturating_duration_since(started).as_millis();
        crate::logging::log(format!(
            "agent probe start args_n={} timeout_ms={remaining_ms}",
            arguments.len(),
        ));
        let spec = io::ProbeSpec {
            executable,
            args: arguments,
            cwd,
            environment,
            stdin,
            stream_limit: self.output_limit,
        };
        let result = io::run_direct(&spec, deadline, &cancel);
        let elapsed_ms = started.elapsed().as_millis();
        match result {
            Ok((output, exit_code)) => {
                crate::logging::log(format!(
                    "agent probe exited exit_code={}",
                    exit_code.map_or_else(|| "signal".to_owned(), |code| code.to_string())
                ));
                crate::logging::log(format!(
                    "agent probe done args_n={} elapsed_ms={elapsed_ms} success={} stdout_bytes={} stderr_bytes={}",
                    arguments.len(),
                    output.success,
                    output.stdout.len(),
                    output.stderr.len(),
                ));
                Ok(output)
            }
            Err(error) => {
                crate::logging::log(format!(
                    "agent probe failed args_n={} elapsed_ms={elapsed_ms} error={}",
                    arguments.len(),
                    probe_run_error_label(error),
                ));
                Err(error)
            }
        }
    }

    fn stage_deadline(&self, now: Instant) -> Option<Instant> {
        if self.timeout.is_zero() {
            return None;
        }
        self.budget.map_or_else(
            || now.checked_add(self.timeout),
            |budget| budget.stage_end(now, self.timeout),
        )
    }
}

pub(super) fn create_private_probe_dir(prefix: &str) -> Result<PathBuf, ProbeRunError> {
    let directory =
        std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4().simple()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .map_err(|_| ProbeRunError::Start)?;
    Ok(directory)
}

pub(super) fn sanitized_path_env() -> String {
    let Some(raw) = std::env::var_os("PATH") else {
        return FALLBACK_PATH.to_owned();
    };
    let filtered = std::env::split_paths(&raw)
        .filter(|entry| entry.is_absolute())
        .collect::<Vec<_>>();
    std::env::join_paths(filtered)
        .ok()
        .and_then(|joined| joined.into_string().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| FALLBACK_PATH.to_owned())
}

pub(super) fn isolated_environment(directory: &Path) -> Vec<(String, String)> {
    let path = directory.display().to_string();
    let mut env = vec![
        ("PATH".to_owned(), sanitized_path_env()),
        ("HOME".to_owned(), path.clone()),
        ("XDG_CONFIG_HOME".to_owned(), path.clone()),
        ("XDG_CACHE_HOME".to_owned(), path.clone()),
        ("XDG_DATA_HOME".to_owned(), path.clone()),
        ("XDG_STATE_HOME".to_owned(), path.clone()),
        ("TMPDIR".to_owned(), path),
    ];
    for name in ISOLATED_INHERITED_VARS {
        if let Ok(value) = std::env::var(name) {
            set_env(&mut env, (*name).to_owned(), value);
        }
    }
    env
}

pub(super) fn default_probe_environment() -> Vec<(String, String)> {
    let mut env = vec![("PATH".to_owned(), sanitized_path_env())];
    for name in DEFAULT_INHERITED_VARS {
        if let Ok(value) = std::env::var(name) {
            set_env(&mut env, (*name).to_owned(), value);
        }
    }
    env
}

pub(super) fn set_env(env: &mut Vec<(String, String)>, name: String, value: String) {
    if let Some((_, existing)) = env.iter_mut().find(|(key, _)| key == &name) {
        *existing = value;
    } else {
        env.push((name, value));
    }
}

#[cfg(test)]
pub(super) fn terminate_process_group(child: &mut std::process::Child) {
    let Ok(pid) = i32::try_from(child.id()) else {
        let _ = child.kill();
        return;
    };
    if nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(pid),
        nix::sys::signal::Signal::SIGKILL,
    )
    .is_err()
    {
        let _ = child.kill();
    }
}

#[cfg(test)]
impl Default for ShellProbeRunner {
    fn default() -> Self {
        Self::for_stage(ProbeStage::VersionHelp)
    }
}

#[cfg(test)]
impl ProbeRunner for ShellProbeRunner {
    fn run(&self, command: &str, arguments: &[&str]) -> Result<ProbeOutput, ProbeRunError> {
        self.run_at(command, arguments, None)
    }

    fn run_isolated(
        &self,
        command: &str,
        arguments: &[&str],
    ) -> Result<ProbeOutput, ProbeRunError> {
        let directory = create_private_probe_dir("brain-agent-probe")?;
        let environment = isolated_environment(&directory);
        let result =
            self.run_at_with_environment(command, arguments, Some(&directory), Some(&environment));
        let _ = std::fs::remove_dir_all(directory);
        result
    }
}

#[cfg(test)]
struct ParsedProbeCommand {
    assignments: Vec<(String, String)>,
    executable: PathBuf,
    args: Vec<String>,
}

#[cfg(test)]
fn parse_probe_command(command: &str) -> Option<ParsedProbeCommand> {
    let words = crate::agent::direct_command::parse_words(command)?;
    let mut assignments = Vec::new();
    let mut index = 0;

    while let Some(word) = words.get(index) {
        if !word.quoted_before_equals
            && crate::agent::direct_command::is_env_assignment(&word.value)
        {
            let (name, value) = word.value.split_once('=')?;
            set_env(&mut assignments, name.to_owned(), value.to_owned());
            index += 1;
        } else {
            break;
        }
    }

    while let Some(word) = words.get(index) {
        let is_env = Path::new(&word.value)
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|name| name.eq_ignore_ascii_case("env"));
        if !is_env {
            break;
        }
        index += 1;
        while let Some(next) = words.get(index) {
            if next.value.starts_with('-') {
                return None;
            }
            if !next.value.contains('=') {
                break;
            }
            if !crate::agent::direct_command::is_env_assignment(&next.value) {
                return None;
            }
            let (name, value) = next.value.split_once('=')?;
            set_env(&mut assignments, name.to_owned(), value.to_owned());
            index += 1;
        }
    }

    let executable = &words.get(index)?.value;
    if executable.is_empty()
        || executable.starts_with('-')
        || executable.ends_with('/')
        || executable.contains('=')
    {
        return None;
    }
    let basename = Path::new(executable).file_name().and_then(OsStr::to_str)?;
    if crate::agent::direct_command::is_shell_name(basename) {
        return None;
    }
    let args = words[index + 1..]
        .iter()
        .map(|word| word.value.clone())
        .collect();
    Some(ParsedProbeCommand {
        assignments,
        executable: PathBuf::from(executable),
        args,
    })
}

#[cfg(test)]
fn resolve_probe_executable(
    executable: &Path,
    cwd: &Path,
    environment: &[(String, String)],
) -> Option<PathBuf> {
    let has_separator = executable.is_absolute() || executable.components().count() > 1;
    if has_separator {
        let candidate = if executable.is_absolute() {
            executable.to_path_buf()
        } else {
            cwd.join(executable)
        };
        return is_runnable(&candidate).then_some(candidate);
    }
    let path_value = environment
        .iter()
        .rfind(|(name, _)| name == "PATH")
        .map_or(FALLBACK_PATH, |(_, value)| value.as_str());
    for directory in std::env::split_paths(path_value) {
        if !directory.is_absolute() {
            continue;
        }
        let candidate = directory.join(executable);
        if is_runnable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
fn is_runnable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}
