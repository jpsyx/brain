//! Codex version and build compatibility probe (`codex-cli 0.178.0` or later).

use std::{path::Path, sync::OnceLock};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{Budget, CancelToken, ProbeStage, probe_run_error_label},
    preflight::{
        CacheEntry, CapabilityCache, Preflight, PreflightError, map_cache_error, unavailable_error,
    },
};

const MINIMUM_VERSION: (u64, u64, u64) = (0, 178, 0);
const MINIMUM_VERSION_LABEL: &str = "0.178.0";

static PROBE_CACHE: OnceLock<CapabilityCache<String>> = OnceLock::new();

pub(super) fn ensure_compatible_with(
    command: &str,
    workspace_root: Option<&Path>,
    home: Option<&Path>,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(), AgentError> {
    let preflight = Preflight::for_command(
        AgentKind::Codex,
        command,
        workspace_root,
        None,
        home,
        budget,
        cancel.clone(),
    )
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(AgentKind::Codex),
        PreflightError::Rejected(err) => err,
    })?;
    compatibility(&preflight).map(|_| ())
}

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
            error.no_answer_or(
                AgentKind::Codex,
                AgentError::Frontend(format!(
                    "Codex is unavailable: install codex-cli {MINIMUM_VERSION_LABEL} or later, or set `brain env set codex_cmd <command>`."
                )),
            )
        })?;
    if !output.success {
        return Err(AgentError::Frontend(format!(
            "Codex is unavailable: install codex-cli {MINIMUM_VERSION_LABEL} or later, or set `brain env set codex_cmd <command>`."
        )));
    }
    let version = verify_codex_probe_streams(&output.stdout, &output.stderr)?;
    if let Some(vendor_bin) = preflight.codex_vendor_binary() {
        let vendor_output = preflight
            .run_isolated_binary_stage(vendor_bin, ProbeStage::VersionHelp, &["--version"])
            .map_err(|error| {
                error.no_answer_or(
                    AgentKind::Codex,
                    AgentError::Frontend(format!(
                        "Codex is unavailable: native platform binary failed version probe; install codex-cli {MINIMUM_VERSION_LABEL} or later."
                    )),
                )
            })?;
        if !vendor_output.success {
            return Err(AgentError::Frontend(format!(
                "Codex is unavailable: native platform binary exited non-zero; install codex-cli {MINIMUM_VERSION_LABEL} or later."
            )));
        }
        let vendor_version =
            verify_codex_probe_streams(&vendor_output.stdout, &vendor_output.stderr)?;
        if vendor_version != version {
            return Err(AgentError::Frontend(format!(
                "Codex is incompatible: wrapper version {version} disagrees with native platform binary {vendor_version}; expected codex-cli {MINIMUM_VERSION_LABEL} or later."
            )));
        }
    }
    Ok(version)
}

const KNOWN_TEMP_CODEX_HOME_WARNING_PREFIX: &str = "WARNING: proceeding, even though we could not create PATH aliases: Cannot create Codex helper binaries because CODEX_HOME resolves to ";

/// Verify `codex --version` strictly from `stdout`, rejecting any unexpected
/// `stderr` noise while allowing only Codex's known non-fatal temp-dir
/// `CODEX_HOME` warning emitted during isolated probes.
pub(crate) fn verify_codex_probe_streams(stdout: &str, stderr: &str) -> Result<String, AgentError> {
    for line in stderr.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if !line.starts_with(KNOWN_TEMP_CODEX_HOME_WARNING_PREFIX) {
            return Err(AgentError::Frontend(format!(
                "Codex is incompatible: unexpected stderr output during version probe; expected codex-cli {MINIMUM_VERSION_LABEL} or later."
            )));
        }
    }
    verify_codex_build(stdout)
}

/// Verify single-line `codex-cli <version>` output at or above the minimum.
///
/// Newer builds are accepted. Every launch still asks that build for its hook
/// inventory before and after Brain's trust overrides, so one that answers
/// differently or stops honoring them is refused there.
pub(crate) fn verify_codex_build(output: &str) -> Result<String, AgentError> {
    let trimmed = output.trim();
    if trimmed.contains('\n') {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: unrecognized multiline version output; expected codex-cli {MINIMUM_VERSION_LABEL} or later."
        )));
    }
    let Some(rest) = trimmed.strip_prefix("codex-cli ") else {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: unrecognized version output; expected codex-cli {MINIMUM_VERSION_LABEL} or later."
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
            "Codex is incompatible: malformed version output; expected codex-cli {MINIMUM_VERSION_LABEL} or later."
        )));
    };
    if version < MINIMUM_VERSION {
        return Err(AgentError::Frontend(format!(
            "Codex is incompatible: version {rest} is too old for Brain. Update Codex to {MINIMUM_VERSION_LABEL} or later, or set `brain env set codex_cmd <command>` to a compatible command."
        )));
    }
    Ok(rest.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codex_that_never_answers_is_not_reported_as_missing() {
        let (_directory, preflight) =
            crate::agent::compiled_fixture::unanswering_preflight(AgentKind::Codex, "");

        assert_eq!(inspect(&preflight), Err(AgentError::NoAnswer(AgentKind::Codex)));
    }

    #[test]
    fn probe_streams_accept_clean_stdout_and_known_temp_codex_home_warning() {
        assert_eq!(
            verify_codex_probe_streams("codex-cli 0.178.0\n", ""),
            Ok("0.178.0".to_owned())
        );
        let warning = "WARNING: proceeding, even though we could not create PATH aliases: Cannot create Codex helper binaries because CODEX_HOME resolves to \"/tmp/brain-probe/.codex\" under the system temporary directory \"/tmp\".\n";
        assert_eq!(
            verify_codex_probe_streams("codex-cli 0.178.0\n", warning),
            Ok("0.178.0".to_owned())
        );
    }

    #[test]
    fn probe_streams_reject_arbitrary_stderr_and_stderr_only_versions() {
        assert!(verify_codex_probe_streams("codex-cli 0.178.0\n", "spoofed banner\n").is_err());
        assert!(verify_codex_probe_streams("", "codex-cli 0.178.0\n").is_err());
    }
}
