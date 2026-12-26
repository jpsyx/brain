//! Read-only pi command compatibility and configuration probing.
//!
//! Three questions, in the order a user hits them: can the configured command
//! run at all, is it new enough to expose everything Brain appends to it, and
//! is this machine's pi configured with a model it can actually run a turn
//! with. The first two use a disposable configuration root; the third is a
//! question *about* the user's configuration, so it reads the real one, offline
//! and without writing.

use std::{path::Path, sync::OnceLock};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{
        Budget, CancelToken, ProbeOutput, ProbeRunError, ProbeStage, ShellProbeRunner,
        create_private_probe_dir, default_probe_environment, probe_run_error_label, set_env,
    },
    preflight::{
        CacheEntry, CapabilityCache, Preflight, PreflightError, is_safe_absolute_dir,
        map_cache_error, unavailable_error,
    },
};

#[cfg(test)]
mod tests;

/// The lowest pi release carrying every surface Brain depends on: `--session-id`
/// (0.76.0), the `agent_settled` extension event and the `--session-id` create
/// warning (0.80.4), and the auth-readiness surfaces (0.84.1).
const MINIMUM_VERSION: (u64, u64, u64) = (0, 84, 1);
const MINIMUM_VERSION_LABEL: &str = "0.84.1";

/// Flags Brain appends to every pi launch.
const REQUIRED_FLAGS: [&str; 6] = [
    "--session-id",
    "--append-system-prompt",
    "--extension",
    "--skill",
    "--no-skills",
    "--no-approve",
];

pub(super) const UNAVAILABLE: &str = "pi is unavailable: the configured command could not run. Install pi 0.84.1 or later, or set `brain env set pi_cmd <command>` to a compatible command.";
const MALFORMED: &str = "pi is incompatible: the configured command returned an unrecognized version. Update pi to 0.84.1 or later, or set `brain env set pi_cmd <command>` to a compatible command.";
const UNREADABLE_CATALOG: &str = "pi is not configured: `pi --list-models` could not be read on this machine. Run `pi --list-models` yourself, or set `brain env set pi_cmd <command>` to a working command.";
const NO_MODELS: &str = "pi is not configured: no model's provider credentials resolve on this machine, so the brain panel could not run a turn. Run `pi` and use `/login`, or export the provider's API key, then check `pi --list-models`.";

/// Timeout and limit for the model catalog, which reads the user's providers
/// rather than printing a fixed string.
const CATALOG_STAGE: ProbeStage = ProbeStage::Inventory;
const ISOLATED_PI_PROBE_ENV: [(&str, &str); 2] = [
    ("PI_OFFLINE", "1"),
    ("PI_SKIP_VERSION_CHECK", "1"),
];

static BUILD_CACHE: OnceLock<CapabilityCache<String>> = OnceLock::new();

pub(super) fn ensure_compatible_with(
    command: &str,
    workspace_root: Option<&Path>,
    home: Option<&Path>,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(), AgentError> {
    let preflight = Preflight::for_command(
        AgentKind::Pi,
        command,
        workspace_root,
        None,
        home,
        budget,
        cancel.clone(),
    )
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(AgentKind::Pi),
        PreflightError::Rejected(err) => err,
    })?;
    compatibility(&preflight).map(|_| ())
}

pub(super) fn compatibility(preflight: &Preflight) -> Result<Option<String>, AgentError> {
    // Only version and help capability are cached; the model catalog is always
    // read fresh so credential or configuration changes take effect immediately.
    let key = preflight.capability_key(None);
    let cache = BUILD_CACHE.get_or_init(CapabilityCache::default);
    let label = cache
        .get_or_compute(
            &key,
            preflight.budget().effective_end(),
            preflight.cancel(),
            || {
                let version = inspect_build(preflight)?;
                Ok(CacheEntry {
                    version: Some(version.clone()),
                    value: version,
                })
            },
        )
        .map_err(|error| map_cache_error(AgentKind::Pi, error))?
        .value;
    inspect_catalog(preflight)?;
    Ok(Some(label))
}

fn inspect_build(preflight: &Preflight) -> Result<String, AgentError> {
    // The configured command string never reaches the log.
    let started = std::time::Instant::now();
    let version = preflight
        .run_isolated_stage_with_env(
            ProbeStage::VersionHelp,
            &["--version"],
            &ISOLATED_PI_PROBE_ENV,
        )
        .map_err(|error| {
            crate::logging::log(format!(
                "pi probe failed stage=version elapsed_ms={} error={}",
                started.elapsed().as_millis(),
                probe_run_error_label(error)
            ));
            error.no_answer_or(AgentKind::Pi, unavailable_error(AgentKind::Pi))
        })?;
    if !version.success {
        crate::logging::log(format!(
            "pi probe failed stage=version elapsed_ms={} error=non_zero_exit",
            started.elapsed().as_millis()
        ));
        return Err(AgentError::Frontend(UNAVAILABLE.to_owned()));
    }
    let Some((label, parsed)) = parse_version(&version.combined_output()) else {
        crate::logging::log("pi probe failed stage=version error=unrecognized_version");
        return Err(incompatible_version(None));
    };
    if parsed < MINIMUM_VERSION {
        crate::logging::log(format!(
            "pi probe incompatible version={label} minimum={MINIMUM_VERSION_LABEL}"
        ));
        return Err(incompatible_version(Some(&label)));
    }
    let help = preflight
        .run_isolated_stage_with_env(
            ProbeStage::VersionHelp,
            &["--help"],
            &ISOLATED_PI_PROBE_ENV,
        )
        .map_err(|error| {
            crate::logging::log(format!(
                "pi probe failed stage=help elapsed_ms={} error={}",
                started.elapsed().as_millis(),
                probe_run_error_label(error)
            ));
            error.no_answer_or(AgentKind::Pi, unavailable_error(AgentKind::Pi))
        })?;
    if !help.success {
        crate::logging::log("pi probe failed stage=help error=non_zero_exit");
        return Err(AgentError::Frontend(UNAVAILABLE.to_owned()));
    }
    let help_output = help.combined_output();
    for flag in REQUIRED_FLAGS {
        if !advertises(&help_output, flag) {
            crate::logging::log(format!("pi probe incompatible missing={flag}"));
            return Err(missing_flag(flag));
        }
    }
    crate::logging::log(format!(
        "pi probe ok version={label} elapsed_ms={}",
        started.elapsed().as_millis()
    ));
    Ok(label)
}

fn inspect_catalog(preflight: &Preflight) -> Result<(), AgentError> {
    let started = std::time::Instant::now();
    let catalog = run_catalog(preflight).map_err(|error| {
        crate::logging::log(format!(
            "pi probe failed stage=catalog elapsed_ms={} error={}",
            started.elapsed().as_millis(),
            probe_run_error_label(error)
        ));
        error.no_answer_or(AgentKind::Pi, unavailable_error(AgentKind::Pi))
    })?;
    if !catalog.success {
        crate::logging::log("pi probe failed stage=catalog error=non_zero_exit");
        return Err(AgentError::Frontend(UNREADABLE_CATALOG.to_owned()));
    }
    if !lists_a_model(&catalog.stdout) {
        crate::logging::log("pi probe failed stage=catalog error=no_models");
        return Err(AgentError::Frontend(NO_MODELS.to_owned()));
    }
    Ok(())
}

/// pi's model catalog, read offline from a fresh empty working directory so no
/// project-local extensions or hooks can execute during the check.
fn run_catalog(preflight: &Preflight) -> Result<ProbeOutput, ProbeRunError> {
    let safe_args = preflight
        .isolated_probe_args()
        .map_err(|_| ProbeRunError::Start)?;
    let directory = create_private_probe_dir("brain-pi-catalog-probe")?;
    let mut environment = default_probe_environment();
    if let Some(home) = preflight.home() {
        set_env(
            &mut environment,
            "HOME".to_owned(),
            home.display().to_string(),
        );
        set_env(
            &mut environment,
            "XDG_CONFIG_HOME".to_owned(),
            home.join(".config").display().to_string(),
        );
        set_env(
            &mut environment,
            "XDG_CACHE_HOME".to_owned(),
            home.join(".cache").display().to_string(),
        );
        set_env(
            &mut environment,
            "XDG_DATA_HOME".to_owned(),
            home.join(".local/share").display().to_string(),
        );
        set_env(
            &mut environment,
            "XDG_STATE_HOME".to_owned(),
            home.join(".local/state").display().to_string(),
        );
    }
    for name in ["PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR"] {
        if let Ok(value) = std::env::var(name)
            && is_safe_absolute_dir(&value)
        {
            set_env(&mut environment, name.to_owned(), value);
        }
    }
    for (name, value) in &preflight.command().assignments {
        set_env(&mut environment, name.clone(), value.clone());
    }
    for (name, value) in ISOLATED_PI_PROBE_ENV {
        set_env(&mut environment, name.to_owned(), value.to_owned());
    }
    let mut argv = safe_args;
    argv.push("--list-models".to_owned());
    let result = ShellProbeRunner::for_stage(CATALOG_STAGE)
        .with_budget(preflight.budget(), preflight.cancel().clone())
        .run_direct(
            preflight.resolved_executable(),
            &argv,
            &directory,
            &environment,
            None,
        );
    let _ = std::fs::remove_dir_all(directory);
    result
}

/// Whether `pi --list-models` printed its table header and at least one model.
///
/// An unconfigured pi prints `No models available.` instead, and a pi with no
/// resolvable provider credentials prints exactly that too, so the presence of
/// a data row is the honest signal.
fn lists_a_model(stdout: &str) -> bool {
    let mut rows = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    rows.next()
        .is_some_and(|header| header.starts_with("provider"))
        && rows.next().is_some()
}

/// Whether a help listing advertises `flag` as its own option token.
fn advertises(output: &str, flag: &str) -> bool {
    output.split_whitespace().any(|token| {
        token.trim_matches(|character: char| matches!(character, ',' | ':' | '.')) == flag
    })
}

fn incompatible_version(found: Option<&str>) -> AgentError {
    found.map_or_else(
        || AgentError::Frontend(MALFORMED.to_owned()),
        |label| {
            AgentError::Frontend(format!(
                "pi is incompatible: version {label} is older than the {MINIMUM_VERSION_LABEL} Brain requires for caller-chosen session ids and settled-turn completion. Update pi, or set `brain env set pi_cmd <command>` to a compatible command."
            ))
        },
    )
}

fn missing_flag(flag: &str) -> AgentError {
    AgentError::Frontend(format!(
        "pi is incompatible: the configured command does not advertise `{flag}`. Update pi to {MINIMUM_VERSION_LABEL} or later, or set `brain env set pi_cmd <command>` to a compatible command."
    ))
}

/// pi prints a bare version (`0.85.1`), so the whole line must be one version
/// token: anything else is some other program answering `--version`.
fn parse_version(output: &str) -> Option<(String, (u64, u64, u64))> {
    let candidate = output.trim();
    let candidate = candidate.strip_prefix('v').unwrap_or(candidate);
    let numeric = candidate
        .split_once(['-', '+'])
        .map_or(candidate, |(head, _)| head);
    let mut components = numeric.split('.');
    let major = components.next()?.parse::<u64>().ok()?;
    let minor = components.next()?.parse::<u64>().ok()?;
    let patch = components.next()?.parse::<u64>().ok()?;
    if components.next().is_some() {
        return None;
    }
    Some((candidate.to_owned(), (major, minor, patch)))
}
