//! Codex version and build compatibility probe (`codex-cli 0.178.0`).

use std::sync::OnceLock;

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{ProbeStage, probe_run_error_label},
    preflight::{CacheEntry, CapabilityCache, Preflight, map_cache_error},
};

const SUPPORTED_VERSION: (u64, u64, u64) = (0, 178, 0);
const SUPPORTED_VERSION_LABEL: &str = "0.178.0";

static PROBE_CACHE: OnceLock<CapabilityCache<String>> = OnceLock::new();

pub(crate) fn compatibility(preflight: &Preflight) -> Result<Option<String>, AgentError> {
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
        .map_err(|error| map_cache_error(AgentKind::Codex, error))?;
    Ok(Some(entry.value))
}

fn inspect(preflight: &Preflight) -> Result<String, AgentError> {
    let output = preflight
        .run_isolated_stage(ProbeStage::VersionHelp, &["--version"])
        .map_err(|error| {
            crate::logging::log(format!(
                "codex probe failed error={}",
                probe_run_error_label(error)
            ));
            AgentError::Frontend(format!(
                "Codex is unavailable: install codex-cli {SUPPORTED_VERSION_LABEL} or set `brain env set codex_cmd <command>`."
            ))
        })?;
    if !output.success {
        return Err(AgentError::Frontend(format!(
            "Codex is unavailable: install codex-cli {SUPPORTED_VERSION_LABEL} or set `brain env set codex_cmd <command>`."
        )));
    }
    verify_codex_build(&output.combined_output())
}

/// Verify single-line `codex-cli 0.178.0` output.
pub(crate) fn verify_codex_build(output: &str) -> Result<String, AgentError> {
    let trimmed = output.trim();
    if trimmed.contains('\n') {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: unrecognized multiline version output; expected codex-cli {SUPPORTED_VERSION_LABEL}."
        )));
    }
    let Some(rest) = trimmed.strip_prefix("codex-cli ") else {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: unrecognized version output; expected codex-cli {SUPPORTED_VERSION_LABEL}."
        )));
    };
    let mut parts = rest.split('.');
    let parsed = (|| {
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next()?.parse::<u64>().ok()?;
        let patch = parts.next()?.parse::<u64>().ok()?;
        if parts.next().is_some() {
            return None;
        }
        Some((major, minor, patch))
    })();
    let Some(version) = parsed else {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: malformed version output; expected codex-cli {SUPPORTED_VERSION_LABEL}."
        )));
    };
    if version != SUPPORTED_VERSION {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: version {rest} is not supported; expected codex-cli {SUPPORTED_VERSION_LABEL}."
        )));
    }
    Ok(rest.to_owned())
}
