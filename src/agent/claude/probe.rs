use std::{path::Path, sync::OnceLock};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{Budget, CancelToken, ProbeStage, probe_run_error_label},
    preflight::{
        CacheEntry, CapabilityCache, Preflight, PreflightError, map_cache_error, unavailable_error,
    },
};

const MINIMUM_VERSION: (u64, u64, u64) = (2, 1, 196);
const MINIMUM_VERSION_LABEL: &str = "2.1.196";
#[cfg(test)]
const PRIVATE_PROFILE_VERSION: (u64, u64, u64) = (2, 1, 345);
#[cfg(test)]
const PRIVATE_PROFILE_VERSION_LABEL: &str = "2.1.345";
pub(super) const UNAVAILABLE: &str = "Claude is unavailable: the configured command could not run. Install Claude Code 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command.";
const MALFORMED: &str = "Claude is incompatible: the configured command returned an unrecognized version. Update Claude Code to 2.1.196 or later, or set `brain env set claude_cmd <command>` to a compatible command.";

static PROBE_CACHE: OnceLock<CapabilityCache<String>> = OnceLock::new();

pub(super) fn ensure_compatible_in(
    command: &str,
    workspace_root: Option<&Path>,
    home: Option<&Path>,
) -> Result<(), AgentError> {
    let preflight = Preflight::for_command(
        AgentKind::Claude,
        command,
        workspace_root,
        None,
        home,
        Budget::default_now(),
        CancelToken::new(),
    )
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(AgentKind::Claude),
        PreflightError::Rejected(err) => err,
    })?;
    compatibility(&preflight).map(|_| ())
}

pub(super) fn compatibility(preflight: &Preflight) -> Result<Option<String>, AgentError> {
    let key = preflight.capability_key(None);
    let cache = PROBE_CACHE.get_or_init(CapabilityCache::default);
    let entry = cache
        .get_or_compute(
            &key,
            preflight.budget().effective_end(),
            preflight.cancel(),
            || {
                let version = inspect(preflight)?;
                Ok(CacheEntry {
                    version: Some(version.clone()),
                    value: version,
                })
            },
        )
        .map_err(|error| map_cache_error(AgentKind::Claude, error))?;
    Ok(Some(entry.value))
}

fn inspect(preflight: &Preflight) -> Result<String, AgentError> {
    // The configured command string never reaches the log.
    let started = std::time::Instant::now();
    let output = preflight
        .run_isolated_stage(ProbeStage::VersionHelp, &["--version"])
        .map_err(|error| {
            crate::logging::log(format!(
                "claude probe failed elapsed_ms={} error={}",
                started.elapsed().as_millis(),
                probe_run_error_label(error)
            ));
            AgentError::Frontend(UNAVAILABLE.to_owned())
        })?;
    if !output.success {
        crate::logging::log(format!(
            "claude probe failed elapsed_ms={} error=non_zero_exit",
            started.elapsed().as_millis()
        ));
        return Err(AgentError::Frontend(UNAVAILABLE.to_owned()));
    }
    let Some((label, version)) = parse_version(&output.combined_output()) else {
        crate::logging::log(format!(
            "claude probe failed elapsed_ms={} error=unrecognized_version",
            started.elapsed().as_millis()
        ));
        return Err(AgentError::Frontend(MALFORMED.to_owned()));
    };
    if version < MINIMUM_VERSION {
        crate::logging::log(format!(
            "claude probe incompatible version={label} minimum={MINIMUM_VERSION_LABEL}"
        ));
        return Err(AgentError::Frontend(format!(
            "Claude is incompatible: version {label} does not provide the required `prompt_id` hook field. Update Claude Code to {MINIMUM_VERSION_LABEL} or later, or set `brain env set claude_cmd <command>` to a compatible command."
        )));
    }
    crate::logging::log(format!(
        "claude probe ok version={label} elapsed_ms={}",
        started.elapsed().as_millis()
    ));
    Ok(label)
}

fn parse_version(output: &str) -> Option<(String, (u64, u64, u64))> {
    if output.trim().contains('\n') {
        return None;
    }
    let candidate = output.trim().strip_suffix(" (Claude Code)")?;
    let mut components = candidate.split('.');
    let major = components.next()?.parse::<u64>().ok()?;
    let minor = components.next()?.parse::<u64>().ok()?;
    let patch = components.next()?.parse::<u64>().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some((candidate.to_owned(), (major, minor, patch)))
}

/// Exact build gate for Claude's private per-launch `CLAUDE_CONFIG_DIR` profile contract.
#[cfg(test)]
pub(super) fn verify_private_profile_build(version_output: &str) -> Result<String, AgentError> {
    let Some((label, version)) = parse_version(version_output) else {
        return Err(AgentError::Frontend(format!(
            "Claude private-profile isolation requires exact build {PRIVATE_PROFILE_VERSION_LABEL} (Claude Code); unrecognized version output."
        )));
    };
    if version != PRIVATE_PROFILE_VERSION {
        return Err(AgentError::Frontend(format!(
            "Claude private-profile isolation requires exact build {PRIVATE_PROFILE_VERSION_LABEL} (Claude Code), found {label}; install the supported build or configure `claude_cmd`."
        )));
    }
    Ok(label)
}
