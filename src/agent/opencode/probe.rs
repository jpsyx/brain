//! Read-only OpenCode command compatibility probing.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use crate::agent::AgentError;

const UNAVAILABLE: &str = "OpenCode is unavailable: the configured command could not run. Install OpenCode or set `brain env set opencode_cmd <command>`.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompatibilityReport {
    version: Option<String>,
}

impl CompatibilityReport {
    #[must_use]
    pub(crate) fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }
}

mod runner;

pub(super) use runner::read_only_output;
#[cfg(test)]
use runner::terminate_process_group;
use runner::{ProbeOutput, ProbeRunError, ProbeRunner, ShellProbeRunner};

#[derive(Default)]
struct ProbeCache {
    successful: Mutex<HashMap<String, CompatibilityReport>>,
}

static PROBE_CACHE: OnceLock<ProbeCache> = OnceLock::new();

#[cfg(test)]
pub(crate) fn seed_fixture_compatibility(command: &str) {
    let previous = PROBE_CACHE
        .get_or_init(ProbeCache::default)
        .successful
        .lock()
        .expect("OpenCode probe cache lock")
        .insert(command.to_owned(), CompatibilityReport { version: None });
    assert!(previous.is_none(), "fixture command must be unique");
}

pub(super) fn ensure_compatible(command: &str) -> Result<(), AgentError> {
    compatibility(command).map(|_| ())
}

pub(super) fn compatibility(command: &str) -> Result<CompatibilityReport, AgentError> {
    inspect_cached_with(
        command,
        &ShellProbeRunner::default(),
        PROBE_CACHE.get_or_init(ProbeCache::default),
    )
}

fn inspect_cached_with(
    command: &str,
    runner: &dyn ProbeRunner,
    cache: &ProbeCache,
) -> Result<CompatibilityReport, AgentError> {
    let mut successful = cache.successful.lock().expect("OpenCode probe cache lock");
    if let Some(report) = successful.get(command).cloned() {
        return Ok(report);
    }
    let report = inspect_with(command, runner)?;
    successful.insert(command.to_owned(), report.clone());
    drop(successful);
    Ok(report)
}

fn inspect_with(
    command: &str,
    runner: &dyn ProbeRunner,
) -> Result<CompatibilityReport, AgentError> {
    // The configured command string never reaches the log; only the stage,
    // its timing, and its failure class do.
    let started = std::time::Instant::now();
    let run_stage = |stage: &str,
                     result: Result<ProbeOutput, ProbeRunError>|
     -> Result<ProbeOutput, AgentError> {
        match result {
            Ok(output) if output.success => Ok(output),
            Ok(_) => {
                crate::logging::log(format!(
                    "opencode probe failed stage={stage} elapsed_ms={} error=non_zero_exit",
                    started.elapsed().as_millis()
                ));
                Err(AgentError::Frontend(UNAVAILABLE.to_owned()))
            }
            Err(error) => {
                crate::logging::log(format!(
                    "opencode probe failed stage={stage} elapsed_ms={} error={}",
                    started.elapsed().as_millis(),
                    crate::agent::command_probe::probe_run_error_label(error)
                ));
                Err(AgentError::Frontend(UNAVAILABLE.to_owned()))
            }
        }
    };
    let version = run_stage("version", runner.run_isolated(command, &["--version"]))?;
    let help = run_stage("help", runner.run_isolated(command, &["--help"]))?;
    let session_help = run_stage(
        "session_help",
        runner.run_isolated(command, &["session", "list", "--help"]),
    )?;
    let help_output = help.combined_output();
    for option in ["--agent", "--prompt", "--session"] {
        if !has_option(&help_output, option) {
            crate::logging::log(format!(
                "opencode probe incompatible surface=TUI missing={option}"
            ));
            return Err(incompatible("TUI", option));
        }
    }
    let session_output = session_help.combined_output();
    if !has_option(&session_output, "--format")
        || !session_output.split_whitespace().any(|token| {
            token
                .trim_matches(|character: char| !character.is_alphanumeric())
                .eq_ignore_ascii_case("json")
        })
    {
        crate::logging::log(
            "opencode probe incompatible surface=session-list missing=--format json",
        );
        return Err(incompatible("session-list", "--format json"));
    }
    let config_help = runner
        .run_isolated(command, &["debug", "config", "--help"])
        .map_err(|error| {
            crate::logging::log(format!(
                "opencode probe failed stage=config_help error={}",
                crate::agent::command_probe::probe_run_error_label(error)
            ));
            incompatible("config", "debug config --pure")
        })?;
    if !config_help.success || !has_option(&config_help.combined_output(), "--pure") {
        crate::logging::log("opencode probe incompatible surface=config missing=--pure");
        return Err(incompatible("config", "debug config --pure"));
    }
    for (load_plugin, capability) in [
        (false, "generated capability schema"),
        (true, "Brain lifecycle plugin"),
    ] {
        let resolved = runner.run_config(command, load_plugin).map_err(|error| {
            crate::logging::log(format!(
                "opencode probe failed stage=config load_plugin={load_plugin} error={}",
                crate::agent::command_probe::probe_run_error_label(error)
            ));
            incompatible("config", capability)
        })?;
        if !resolved.success
            || serde_json::from_str::<serde_json::Value>(&resolved.stdout)
                .ok()
                .and_then(|value| value.as_object().cloned())
                .is_none()
        {
            crate::logging::log(format!(
                "opencode probe incompatible surface=config capability={capability}"
            ));
            return Err(incompatible("config", capability));
        }
    }
    let report = CompatibilityReport {
        version: parse_version(&version.combined_output()),
    };
    crate::logging::log(format!(
        "opencode probe ok version={} elapsed_ms={}",
        report.version().unwrap_or("unknown"),
        started.elapsed().as_millis()
    ));
    Ok(report)
}

fn has_option(output: &str, option: &str) -> bool {
    output.split_whitespace().any(|token| {
        token.trim_matches(|character: char| character == ',' || character == ':') == option
    })
}

fn incompatible(surface: &str, capability: &str) -> AgentError {
    AgentError::Frontend(format!(
        "OpenCode is incompatible: missing {surface} capability `{capability}`. Update OpenCode or set `brain env set opencode_cmd <command>` to a compatible command."
    ))
}

fn parse_version(output: &str) -> Option<String> {
    output.split_whitespace().find_map(|token| {
        let candidate = token.trim_start_matches(['v', 'V']);
        (candidate.len() <= 64
            && candidate.starts_with(|character: char| character.is_ascii_digit())
            && candidate.chars().all(|character| {
                character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '+')
            }))
        .then(|| candidate.to_owned())
    })
}

#[cfg(test)]
mod tests;
