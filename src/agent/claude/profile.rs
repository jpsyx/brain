//! Private per-launch `CLAUDE_CONFIG_DIR` profile materialization bound to
//! Claude's native `projects`/`sessions` stores without leaking account metadata.

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
};

use serde_json::{Map, Value, json};

use crate::agent::{
    AgentError,
    command_probe::{Budget, CancelToken},
    preflight::{is_safe_absolute_dir, read_regular_file_bounded},
};

/// Prepared private Claude profile directory and narrow child env bindings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreparedClaudeProfile {
    pub(crate) config_dir: PathBuf,
    /// The user's own Claude folder.
    pub(crate) native_config_dir: PathBuf,
    pub(crate) profile_json_path: PathBuf,
    pub(crate) secure_storage_selector: Option<(String, String)>,
}

/// Materialize an isolated private `CLAUDE_CONFIG_DIR` for one workspace root using a default
/// budget and cancel token (for unit tests).
#[cfg(test)]
pub(crate) fn prepare_private_profile(
    bundle_claude_dir: &Path,
    workspace_root: &Path,
    home: &Path,
    native_env: &[(String, String)],
) -> Result<PreparedClaudeProfile, AgentError> {
    prepare_private_profile_bounded(
        bundle_claude_dir,
        workspace_root,
        home,
        native_env,
        Budget::default_now(),
        &CancelToken::new(),
    )
}

/// Materialize an isolated private `CLAUDE_CONFIG_DIR` for one workspace root, bounding the native
/// `.claude.json` read with `O_NOFOLLOW | O_NONBLOCK`, `budget`, and `cancel`.
pub(crate) fn prepare_private_profile_bounded(
    bundle_claude_dir: &Path,
    workspace_root: &Path,
    home: &Path,
    native_env: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<PreparedClaudeProfile, AgentError> {
    let canon_home = fs::canonicalize(home).map_err(|_| {
        AgentError::Frontend("Claude native HOME directory cannot be resolved".to_owned())
    })?;
    let canon_ws = fs::canonicalize(workspace_root).map_err(|_| {
        AgentError::Frontend("Claude workspace root cannot be resolved".to_owned())
    })?;
    if canon_ws == canon_home {
        return Err(AgentError::Frontend(
            "Claude private trust isolation refuses a workspace rooted at HOME".to_owned(),
        ));
    }

    let explicit_config_dir = match env_lookup(native_env, "CLAUDE_CONFIG_DIR") {
        Some(raw) if !raw.is_empty() => {
            if !is_safe_absolute_dir(raw) {
                return Err(AgentError::Frontend(
                    "CLAUDE_CONFIG_DIR must be a clean absolute directory path".to_owned(),
                ));
            }
            Some(PathBuf::from(raw))
        }
        _ => None,
    };

    let native_config_dir = explicit_config_dir
        .clone()
        .unwrap_or_else(|| canon_home.join(".claude"));
    let native_profile_json = explicit_config_dir
        .as_ref()
        .map_or_else(|| canon_home.join(".claude.json"), |dir| dir.join(".claude.json"));

    let native_bytes = read_regular_file_bounded(&native_profile_json, budget, cancel)
        .map_err(|_| {
            AgentError::Frontend(
                "Claude native profile (.claude.json) is missing or unreadable; complete Claude onboarding first".to_owned(),
            )
        })?
        .ok_or_else(|| {
            AgentError::Frontend(
                "Claude native profile (.claude.json) is missing or unreadable; complete Claude onboarding first".to_owned(),
            )
        })?;
    let native_obj: Value = serde_json::from_slice(&native_bytes).map_err(|_| {
        AgentError::Frontend("Claude native profile (.claude.json) is malformed JSON".to_owned())
    })?;
    let native_map = native_obj.as_object().ok_or_else(|| {
        AgentError::Frontend("Claude native profile (.claude.json) must be a JSON object".to_owned())
    })?;

    if native_map.get("hasCompletedOnboarding") != Some(&Value::Bool(true)) {
        return Err(AgentError::Frontend(
            "Claude onboarding is not completed in native profile".to_owned(),
        ));
    }

    if let Some(projects) = native_map.get("projects").and_then(Value::as_object) {
        let raw_norm = workspace_root.to_string_lossy();
        let raw_trimmed = raw_norm.trim_end_matches('/');
        let canon_norm = canon_ws.to_string_lossy();
        let canon_trimmed = canon_norm.trim_end_matches('/');
        for (key, entry) in projects {
            let key_trimmed = key.trim_end_matches('/');
            let matches = key_trimmed == raw_trimmed
                || key_trimmed == canon_trimmed
                || fs::canonicalize(key_trimmed)
                    .ok()
                    .is_some_and(|resolved| resolved == canon_ws);
            if matches
                && entry
                    .as_object()
                    .and_then(|o| o.get("hasTrustDialogAccepted"))
                    == Some(&Value::Bool(false))
            {
                return Err(AgentError::Frontend(
                    "workspace is explicitly marked untrusted in Claude native profile".to_owned(),
                ));
            }
        }
    }

    // Determine secure-storage selector without weakening credential boundaries.
    let explicit_selector = env_lookup(native_env, "CLAUDE_SECURESTORAGE_CONFIG_DIR");
    let secure_storage_selector = if let Some(val) = explicit_selector {
        Some(("CLAUDE_SECURESTORAGE_CONFIG_DIR".to_owned(), val.to_owned()))
    } else if explicit_config_dir.is_none() && cfg!(target_os = "macos") {
        Some(("CLAUDE_SECURESTORAGE_CONFIG_DIR".to_owned(), String::new()))
    } else {
        return Err(AgentError::Frontend(
            "Claude private profile requires an explicit CLAUDE_SECURESTORAGE_CONFIG_DIR selector for custom config stores".to_owned(),
        ));
    };

    // Build minimal private .claude.json with ONLY one canonical project and non-secret UI state.
    let mut private_profile = Map::new();
    private_profile.insert("hasCompletedOnboarding".to_owned(), json!(true));
    if let Some(theme) = native_map.get("theme").and_then(Value::as_str) {
        private_profile.insert("theme".to_owned(), Value::String(theme.to_owned()));
    }
    if let Some(approved_keys) = native_map
        .get("customApiKeyResponses")
        .filter(|value| value.is_object())
    {
        private_profile.insert("customApiKeyResponses".to_owned(), approved_keys.clone());
    }
    let mut projects_map = Map::new();
    projects_map.insert(
        canon_ws.display().to_string(),
        json!({"hasTrustDialogAccepted": true}),
    );
    private_profile.insert("projects".to_owned(), Value::Object(projects_map));

    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder
        .create(bundle_claude_dir)
        .map_err(|error| AgentError::Frontend(format!("create private Claude dir: {error}")))?;
    fs::set_permissions(bundle_claude_dir, fs::Permissions::from_mode(0o700))
        .map_err(|error| AgentError::Frontend(format!("chmod private Claude dir: {error}")))?;

    let profile_json_path = bundle_claude_dir.join(".claude.json");
    let profile_bytes = serde_json::to_vec_pretty(&Value::Object(private_profile))
        .map_err(|error| AgentError::Frontend(format!("serialize private Claude profile: {error}")))?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&profile_json_path)
        .map_err(|error| AgentError::Frontend(format!("create private .claude.json: {error}")))?;
    file.write_all(&profile_bytes)
        .map_err(|error| AgentError::Frontend(format!("write private .claude.json: {error}")))?;
    fs::set_permissions(&profile_json_path, fs::Permissions::from_mode(0o600))
        .map_err(|error| AgentError::Frontend(format!("chmod private .claude.json: {error}")))?;

    // Map ONLY validated native `projects` and `sessions` data directories into private config_dir.
    // Create missing native `projects`/`sessions` stores on clean profiles so first-run transcripts
    // persist in the native store instead of the ephemeral per-launch bundle.
    if let Err(err) = fs::symlink_metadata(&native_config_dir)
        && err.kind() == std::io::ErrorKind::NotFound
    {
        builder.create(&native_config_dir).map_err(|error| {
            AgentError::Frontend(format!("create native Claude dir: {error}"))
        })?;
    }
    if fs::metadata(&native_config_dir).is_ok_and(|meta| meta.is_dir()) {
        for data_dir in ["projects", "sessions"] {
            let src = native_config_dir.join(data_dir);
            let mut data_builder = fs::DirBuilder::new();
            data_builder.mode(0o700);
            match data_builder.create(&src) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if !fs::metadata(&src).is_ok_and(|meta| meta.is_dir()) {
                        return Err(AgentError::Frontend(format!(
                            "native Claude `{data_dir}` path is not a directory"
                        )));
                    }
                }
                Err(error) => {
                    return Err(AgentError::Frontend(format!(
                        "create native Claude `{data_dir}` dir: {error}"
                    )));
                }
            }
            let canon_src = fs::canonicalize(&src).map_err(|_| {
                AgentError::Frontend(format!(
                    "cannot canonicalize native Claude `{data_dir}` dir"
                ))
            })?;
            let dst = bundle_claude_dir.join(data_dir);
            std::os::unix::fs::symlink(&canon_src, &dst).map_err(|error| {
                AgentError::Frontend(format!("link native Claude `{data_dir}` dir: {error}"))
            })?;
        }
    }

    Ok(PreparedClaudeProfile {
        config_dir: bundle_claude_dir.to_path_buf(),
        native_config_dir,
        profile_json_path,
        secure_storage_selector,
    })
}

fn env_lookup<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter()
        .rfind(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests;
