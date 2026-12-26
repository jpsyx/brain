//! Read-only OpenCode command compatibility probing.

use std::{path::Path, sync::OnceLock};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{Budget, CancelToken},
    preflight::{
        CacheEntry, CapabilityCache, CapabilityKey, Preflight, PreflightError, map_cache_error,
        unavailable_error,
    },
};

pub(super) const UNAVAILABLE: &str = "OpenCode is unavailable: the configured command could not run. Install OpenCode or set `brain env set opencode_cmd <command>`.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompatibilityReport {
    version: Option<String>,
    supports_mini: bool,
}

impl CompatibilityReport {
    #[must_use]
    pub(crate) fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    #[must_use]
    pub(crate) const fn supports_mini(&self) -> bool {
        self.supports_mini
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn for_test(version: &str, supports_mini: bool) -> Self {
        Self {
            version: Some(version.to_owned()),
            supports_mini,
        }
    }
}

mod fixture;
mod runner;

pub(super) use runner::read_only_output_with;
use runner::{PreflightProbeRunner, ProbeOutput, ProbeRunError, ProbeRunner};

static PROBE_CACHE: OnceLock<CapabilityCache<CompatibilityReport>> = OnceLock::new();

#[cfg(test)]
pub(crate) fn seed_fixture_compatibility(command: &str) {
    let preflight = Preflight::for_command(
        AgentKind::OpenCode,
        command,
        None,
        None,
        None,
        Budget::default_now(),
        CancelToken::new(),
    )
    .expect("fixture command must pass preflight");
    let inserted = PROBE_CACHE
        .get_or_init(CapabilityCache::default)
        .insert_for_test(
            preflight.capability_key(None),
            CacheEntry {
                version: Some("1.19.5".to_owned()),
                value: CompatibilityReport {
                    version: Some("1.19.5".to_owned()),
                    supports_mini: true,
                },
            },
        );
    assert!(inserted, "fixture command must be unique");
}

pub(super) fn compatibility_with(
    command: &str,
    workspace_root: Option<&Path>,
    home: Option<&Path>,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<CompatibilityReport, AgentError> {
    let preflight = Preflight::for_command(
        AgentKind::OpenCode,
        command,
        workspace_root,
        None,
        home,
        budget,
        cancel.clone(),
    )
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(AgentKind::OpenCode),
        PreflightError::Rejected(err) => err,
    })?;
    if preflight.admission() == crate::agent::preflight::Admission::Isolate {
        return Err(AgentError::Frontend(
            "OpenCode preflight refused: untrusted project configuration or plugins require explicit plugin isolation before launch.".to_owned(),
        ));
    }
    compatibility(&preflight)
}

pub(super) fn compatibility(preflight: &Preflight) -> Result<CompatibilityReport, AgentError> {
    let runner = PreflightProbeRunner::new(preflight);
    inspect_cached_with(
        "",
        &preflight.capability_key(None),
        &runner,
        preflight.budget(),
        preflight.cancel(),
        PROBE_CACHE.get_or_init(CapabilityCache::default),
    )
}

fn inspect_cached_with(
    command: &str,
    key: &CapabilityKey,
    runner: &dyn ProbeRunner,
    budget: Budget,
    cancel: &CancelToken,
    cache: &CapabilityCache<CompatibilityReport>,
) -> Result<CompatibilityReport, AgentError> {
    let entry = cache
        .get_or_compute(key, budget.effective_end(), cancel, || {
            let report = inspect_with(command, runner)?;
            Ok(CacheEntry {
                version: report.version.clone(),
                value: report,
            })
        })
        .map_err(|error| map_cache_error(AgentKind::OpenCode, error))?;
    Ok(entry.value)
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
                Err(error.no_answer_or(
                    AgentKind::OpenCode,
                    AgentError::Frontend(UNAVAILABLE.to_owned()),
                ))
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
            error.no_answer_or(AgentKind::OpenCode, incompatible("config", "debug config --pure"))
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
            error.no_answer_or(AgentKind::OpenCode, incompatible("config", capability))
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
        supports_mini: has_option(&help_output, "--mini"),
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
