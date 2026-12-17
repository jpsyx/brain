//! Context-sensitive probe preparation, environment sanitization, and error mapping.

use std::path::{Path, PathBuf};

use crate::agent::{
    AgentError, AgentKind,
    command_probe::{Budget, CancelToken, sanitized_path_env, set_env},
    direct_command::is_loader_or_interpreter_var,
};

use super::{
    Admission, Preflight, PreflightError, PreflightInput,
    cache::{CacheError, IdentityError},
    layers::ManagedPaths,
};

const SAFE_CONTEXT_BASE_VARS: &[&str] = &[
    "HOME",
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "TMPDIR",
    "SHELL",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "NO_COLOR",
    "TZ",
    "BRAIN_ACTOR_ID",
    "BRAIN_CHANNEL",
    "BRAIN_WORKSPACE",
    "BRAIN_WORKSPACE_ID",
    "BRAIN_ROOT",
    "BRAIN_AGENT_KIND",
];

const SAFE_OPENCODE_CONTEXT_VARS: &[&str] = &[
    "OPENCODE_CONFIG_CONTENT",
    "OPENCODE_CONFIG",
    "OPENCODE_CONFIG_DIR",
    "OPENCODE_DISABLE_PROJECT_CONFIG",
    "OPENCODE_PURE",
    "OPENCODE_DISABLE_AUTOUPDATE",
    "OPENCODE_DISABLE_MODELS_FETCH",
    "OPENCODE_DISABLE_LSP_DOWNLOAD",
];

const SAFE_PI_CONTEXT_VARS: &[&str] = &["PI_OFFLINE", "PI_SKIP_VERSION_CHECK", "PI_TELEMETRY"];

/// Validated, sanitized inputs for one context-sensitive probe.
pub(in crate::agent) struct ContextProbe {
    pub(in crate::agent) executable: PathBuf,
    pub(in crate::agent) args: Vec<String>,
    pub(in crate::agent) environment: Vec<(String, String)>,
    pub(in crate::agent) admission: Admission,
    pub(in crate::agent) budget: Budget,
    pub(in crate::agent) cancel: CancelToken,
}

/// Parse, resolve, validate layers, and sanitize environment before a context-sensitive probe.
pub(in crate::agent) fn prepare_context_probe(
    kind: AgentKind,
    raw_command: &str,
    cwd: &Path,
    base_environment: &[(String, String)],
    probe_safe_args_only: bool,
) -> Result<ContextProbe, AgentError> {
    let budget = Budget::default_now();
    let cancel = CancelToken::new();
    let path_value = base_environment
        .iter()
        .rfind(|(name, _)| name == "PATH")
        .map_or_else(sanitized_path_env, |(_, value)| sanitize_path_value(value));
    let path_os = std::ffi::OsString::from(&path_value);
    let home = base_environment
        .iter()
        .rfind(|(name, _)| name == "HOME")
        .map(|(_, value)| value.as_str())
        .filter(|value| !value.is_empty())
        .map(Path::new);
    let managed = ManagedPaths::system();
    let preflight = Preflight::prepare(&PreflightInput {
        kind,
        raw_command,
        workspace_root: Some(cwd),
        workspace_id: None,
        home,
        managed: &managed,
        env: base_environment,
        path_env: Some(path_os.as_os_str()),
        budget,
        cancel: cancel.clone(),
    })
    .map_err(|error| match error {
        PreflightError::NotFound => unavailable_error(kind),
        PreflightError::Rejected(err) => err,
    })?;
    let args = if probe_safe_args_only {
        preflight.isolated_probe_args()?
    } else {
        preflight.command().args.clone()
    };
    let environment =
        sanitize_context_probe_env(kind, base_environment, &preflight.command().assignments);
    Ok(ContextProbe {
        executable: preflight.resolved_executable().to_path_buf(),
        args,
        environment,
        admission: preflight.admission(),
        budget,
        cancel,
    })
}

/// Build an allowlisted environment for a context-sensitive probe.
///
/// Strips launch identity, response paths, skill/receiver tokens, lifecycle and
/// resume bindings, loader/interpreter variables, hook overrides, and credentials.
#[must_use]
pub(super) fn sanitize_context_probe_env(
    kind: AgentKind,
    base: &[(String, String)],
    assignments: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env = vec![("PATH".to_owned(), sanitized_path_env())];
    for (name, value) in base {
        if name == "PATH" {
            set_env(&mut env, "PATH".to_owned(), sanitize_path_value(value));
            continue;
        }
        if is_loader_or_interpreter_var(name) || is_credential_var(name) {
            continue;
        }
        let allowed = SAFE_CONTEXT_BASE_VARS.contains(&name.as_str())
            || match kind {
                AgentKind::Claude => name == "CLAUDE_CONFIG_DIR" && is_safe_absolute_dir(value),
                AgentKind::Codex => name == "CODEX_HOME" && is_safe_absolute_dir(value),
                AgentKind::OpenCode => SAFE_OPENCODE_CONTEXT_VARS.contains(&name.as_str()),
                AgentKind::Pi => {
                    SAFE_PI_CONTEXT_VARS.contains(&name.as_str())
                        || (matches!(
                            name.as_str(),
                            "PI_CODING_AGENT_DIR" | "PI_CODING_AGENT_SESSION_DIR"
                        ) && is_safe_absolute_dir(value))
                }
            };
        if allowed {
            set_env(&mut env, name.clone(), value.clone());
        }
    }
    for (name, value) in assignments {
        set_env(&mut env, name.clone(), value.clone());
    }
    env
}

/// Map a frontend's missing-executable error to its exact user-facing message.
#[must_use]
pub(crate) fn unavailable_error(kind: AgentKind) -> AgentError {
    let message = match kind {
        AgentKind::Claude => crate::agent::claude::probe_unavailable_message(),
        AgentKind::Codex => {
            "Codex is unavailable: the configured command could not run. Install Codex or set `brain env set codex_cmd <command>`."
        }
        AgentKind::OpenCode => crate::agent::opencode::probe_unavailable_message(),
        AgentKind::Pi => crate::agent::pi::probe_unavailable_message(),
    };
    AgentError::Frontend(message.to_owned())
}

/// Map a `CacheError<AgentError>` into a redacted `AgentError`.
#[must_use]
pub(in crate::agent) fn map_cache_error(
    kind: AgentKind,
    error: CacheError<AgentError>,
) -> AgentError {
    match error {
        CacheError::Cancelled => preflight_error(kind, "compatibility probe was cancelled"),
        CacheError::TimedOut => preflight_error(kind, "compatibility probe timed out"),
        CacheError::Inner(err) => err,
    }
}

pub(in crate::agent) fn is_safe_absolute_dir(value: &str) -> bool {
    !value.is_empty() && Path::new(value).is_absolute() && !value.chars().any(char::is_control)
}

pub(super) fn ambient_selector_env(kind: AgentKind) -> Vec<(String, String)> {
    let keys: &[&str] = match kind {
        AgentKind::Claude => &["CLAUDE_CONFIG_DIR"],
        AgentKind::Codex => &["CODEX_HOME"],
        AgentKind::OpenCode => &[
            "XDG_CONFIG_HOME",
            "OPENCODE_CONFIG_CONTENT",
            "OPENCODE_CONFIG",
            "OPENCODE_CONFIG_DIR",
            "OPENCODE_DISABLE_PROJECT_CONFIG",
            "OPENCODE_PURE",
        ],
        AgentKind::Pi => &["PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR"],
    };
    keys.iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| ((*name).to_owned(), value))
        })
        .collect()
}

pub(super) fn map_identity_error(kind: AgentKind, error: IdentityError) -> PreflightError {
    match error {
        IdentityError::NotFound => PreflightError::NotFound,
        IdentityError::NotRegularFile => {
            PreflightError::Rejected(preflight_error(kind, "executable is not a regular file"))
        }
        IdentityError::TooLarge => PreflightError::Rejected(preflight_error(
            kind,
            "executable exceeds the maximum inspected size",
        )),
        IdentityError::Changed => PreflightError::Rejected(preflight_error(
            kind,
            "executable changed during preflight hashing",
        )),
        IdentityError::Cancelled => {
            PreflightError::Rejected(preflight_error(kind, "preflight was cancelled"))
        }
        IdentityError::TimedOut => {
            PreflightError::Rejected(preflight_error(kind, "preflight budget expired"))
        }
        IdentityError::Io => PreflightError::Rejected(preflight_error(
            kind,
            "executable could not be read for verification",
        )),
    }
}

pub(super) fn preflight_error(kind: AgentKind, reason: &str) -> AgentError {
    let label = crate::agent::registration(kind).label();
    AgentError::Frontend(format!("{label} preflight refused: {reason}."))
}

fn sanitize_path_value(raw: &str) -> String {
    let filtered = std::env::split_paths(raw)
        .filter(|entry| entry.is_absolute())
        .collect::<Vec<_>>();
    std::env::join_paths(filtered)
        .ok()
        .and_then(|joined| joined.into_string().ok())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "/usr/bin:/bin".to_owned())
}

fn is_credential_var(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    upper.ends_with("_API_KEY")
        || upper.ends_with("_TOKEN")
        || upper.ends_with("_SECRET")
        || upper.contains("_SECRET_")
        || upper.ends_with("_PASSWORD")
        || upper.ends_with("_PASSWD")
        || upper.contains("_PRIVATE_KEY")
        || upper.contains("_CREDENTIAL")
        || matches!(
            upper.as_str(),
            "SSH_AUTH_SOCK"
                | "NETRC"
                | "AWS_ACCESS_KEY_ID"
                | "AWS_SECRET_ACCESS_KEY"
                | "AWS_SESSION_TOKEN"
        )
}
