//! Production private-profile trust isolation and auth-parity verification
//! for Claude launches prepared by `AgentController`.

use std::{
    fs::{self, OpenOptions},
    io::Write as _,
    os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _},
    path::Path,
};

use brain_sync::durable::SyncDurably as _;
use serde_json::Value;

use crate::agent::{
    AgentError, AgentKind,
    claude::{auth, probe, profile, settings, user_setup},
    command_probe::{
        Budget, CancelToken, ProbeRunError, ProbeStage, ShellProbeRunner, probe_run_error_label,
    },
    direct_command::{parse_launch, resolve_executable},
    registry::HookLayout,
};

/// Inputs for materializing a private per-launch Claude trust profile.
pub(super) struct PrivateTrustRequest<'a> {
    pub(super) command: &'a str,
    pub(super) checked_command: Option<&'a crate::agent::preflight::binding::CheckedCommand>,
    pub(super) version_already_verified: bool,
    pub(super) bundle_root: &'a Path,
    pub(super) workspace_root: &'a Path,
    pub(super) home: &'a Path,
    /// Whether the session may use the skills and plugins the user has for
    /// every project. A workspace-only session has a list of its own.
    pub(super) shares_skills_and_plugins: bool,
    pub(super) budget: Budget,
    pub(super) cancel: &'a CancelToken,
}

/// Materialize an isolated `CLAUDE_CONFIG_DIR` inside `bundle_root/claude`,
/// mirror bypass-prompt acknowledgement only when already selected and allowed,
/// verify native/prepared `auth status --json` parity, and bind the child env.
pub(super) fn apply_private_trust(
    params: &PrivateTrustRequest<'_>,
    environment: &mut Vec<(String, String)>,
) -> Result<(), AgentError> {
    let command = params.command;
    let bundle_root = params.bundle_root;
    let workspace_root = params.workspace_root;
    let home = params.home;
    let budget = params.budget;
    let cancel = params.cancel;
    ensure_budget_and_cancel(budget, cancel)?;
    let (executable, base_args) = if let Some(checked) = params.checked_command {
        checked.recheck_fast(budget.effective_end(), cancel)?;
        (
            checked.pinned_executable().to_path_buf(),
            checked.pinned_args().to_vec(),
        )
    } else {
        let parsed = parse_launch(AgentKind::Claude, command)?;
        let path_env = env_lookup(environment, "PATH").map(str::to_owned);
        let resolved = resolve_executable(
            AgentKind::Claude,
            &parsed,
            path_env.as_deref().map(std::ffi::OsStr::new),
            budget.effective_end(),
            cancel,
        )
        .map_err(|_| AgentError::Frontend(probe::UNAVAILABLE.to_owned()))?;
        (resolved.resolved_executable, parsed.args)
    };

    let probe_env = build_probe_env(home, environment);
    if !params.version_already_verified {
        ensure_budget_and_cancel(budget, cancel)?;
        let version_out = run_claude_subcommand(
            budget,
            cancel,
            &executable,
            &["--version".to_owned()],
            workspace_root,
            &probe_env,
            ProbeStage::VersionHelp,
        )?;
        if !version_out.success {
            return Err(AgentError::Frontend(probe::UNAVAILABLE.to_owned()));
        }
        probe::verify_supported_build(&version_out.combined_output()).inspect_err(|_| {
            let cat = crate::agent::classify_stage_failure(
                crate::agent::LaunchFailureStage::Compatibility,
            );
            crate::logging::log(format!("claude version gate failed category={}", cat.code()));
        })?;
    }

    let prepared = profile::prepare_private_profile_bounded(
        &bundle_root.join("claude"),
        workspace_root,
        home,
        environment,
        budget,
        cancel,
    )
    .inspect_err(|_| {
        let cat = crate::agent::classify_stage_failure(crate::agent::LaunchFailureStage::Policy);
        crate::logging::log(format!("claude profile gate failed category={}", cat.code()));
    })?;

    let user_settings = read_user_settings(&home.join(".claude/settings.json"), budget, cancel)?;
    let resolved_settings = settings::resolve_claude_settings_bounded(
        &base_args,
        workspace_root,
        user_settings.as_ref(),
        None,
        HookLayout::Private,
        budget,
        cancel,
    )?;
    if resolved_settings.skip_dangerous_prompt || user_settings.is_some() {
        write_private_settings(
            &prepared.config_dir.join("settings.json"),
            user_settings.as_ref(),
            resolved_settings.skip_dangerous_prompt,
            budget,
            cancel,
        )?;
    }

    user_setup::share_rules(&prepared.native_config_dir, &prepared.config_dir)?;
    if params.shares_skills_and_plugins {
        user_setup::share_skills_and_plugins(
            &prepared.native_config_dir,
            &prepared.config_dir,
            budget,
            cancel,
        )?;
    }

    let mut prepared_probe_env = probe_env.clone();
    bind_private_env(&mut prepared_probe_env, &prepared);

    ensure_budget_and_cancel(budget, cancel)?;
    let native_auth = query_auth_status(budget, cancel, &executable, workspace_root, &probe_env)?;
    ensure_budget_and_cancel(budget, cancel)?;
    let prepared_auth = query_auth_status(
        budget,
        cancel,
        &executable,
        workspace_root,
        &prepared_probe_env,
    )?;
    auth::verify_auth_status_parity(&native_auth, &prepared_auth, None).inspect_err(|_| {
        let cat = crate::agent::classify_stage_failure(crate::agent::LaunchFailureStage::Auth);
        crate::logging::log(format!("claude auth parity failed category={}", cat.code()));
    })?;

    bind_private_env(environment, &prepared);
    Ok(())
}

fn bind_private_env(
    environment: &mut Vec<(String, String)>,
    prepared: &profile::PreparedClaudeProfile,
) {
    environment.retain(|(k, _)| k != "CLAUDE_CONFIG_DIR");
    environment.push((
        "CLAUDE_CONFIG_DIR".to_owned(),
        prepared.config_dir.display().to_string(),
    ));
    if let Some((key, value)) = &prepared.secure_storage_selector {
        environment.retain(|(k, _)| k != key);
        environment.push((key.clone(), value.clone()));
    }
}

fn write_private_settings(
    settings_json_path: &Path,
    user_settings: Option<&Value>,
    include_skip_dangerous_prompt: bool,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<(), AgentError> {
    ensure_budget_and_cancel(budget, cancel)?;
    let mut doc = match user_settings {
        Some(Value::Object(map)) => {
            let mut filtered = map.clone();
            filtered.remove("hooks");
            if !include_skip_dangerous_prompt {
                filtered.remove("skipDangerousModePermissionPrompt");
            }
            Value::Object(filtered)
        }
        _ => Value::Object(serde_json::Map::new()),
    };
    let obj = doc.as_object_mut().ok_or_else(|| {
        AgentError::Frontend("private Claude settings is not a JSON object".to_owned())
    })?;
    if include_skip_dangerous_prompt {
        obj.insert(
            "skipDangerousModePermissionPrompt".to_owned(),
            Value::Bool(true),
        );
    }
    let rendered = serde_json::to_vec_pretty(&doc).map_err(|error| {
        AgentError::Frontend(format!("serialize private Claude settings: {error}"))
    })?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .custom_flags(nix::fcntl::OFlag::O_NOFOLLOW.bits())
        .open(settings_json_path)
        .map_err(|error| {
            AgentError::Frontend(format!("update private Claude settings: {error}"))
        })?;
    file.write_all(&rendered)
        .and_then(|()| file.sync_durably())
        .map_err(|error| {
            AgentError::Frontend(format!("write private Claude settings: {error}"))
        })?;
    fs::set_permissions(settings_json_path, fs::Permissions::from_mode(0o600)).map_err(
        |error| AgentError::Frontend(format!("chmod private Claude settings: {error}")),
    )?;
    Ok(())
}

fn query_auth_status(
    budget: Budget,
    cancel: &CancelToken,
    executable: &Path,
    workspace_root: &Path,
    environment: &[(String, String)],
) -> Result<Value, AgentError> {
    let args = vec![
        "auth".to_owned(),
        "status".to_owned(),
        "--json".to_owned(),
    ];
    let output = run_claude_subcommand(
        budget,
        cancel,
        executable,
        &args,
        workspace_root,
        environment,
        ProbeStage::AuthStatus,
    )?;
    if !output.success {
        return Err(AgentError::Frontend(
            "Claude `auth status --json` exited with non-zero status".to_owned(),
        ));
    }
    serde_json::from_str::<Value>(output.stdout.trim()).map_err(|_| {
        AgentError::Frontend("Claude `auth status --json` returned malformed JSON".to_owned())
    })
}

fn run_claude_subcommand(
    budget: Budget,
    cancel: &CancelToken,
    executable: &Path,
    args: &[String],
    cwd: &Path,
    environment: &[(String, String)],
    stage: ProbeStage,
) -> Result<crate::agent::command_probe::ProbeOutput, AgentError> {
    ShellProbeRunner::for_stage(stage)
        .with_budget(budget, cancel.clone())
        .run_direct(executable, args, cwd, environment, None)
        .map_err(|err| probe_error(stage, err))
}

fn probe_error(stage: ProbeStage, err: ProbeRunError) -> AgentError {
    err.no_answer_or(
        AgentKind::Claude,
        AgentError::Frontend(format!(
            "Claude {:?} probe failed ({})",
            stage,
            probe_run_error_label(err)
        )),
    )
}

/// Read the user's own Claude settings, which dotfile managers often keep
/// elsewhere and link into place. Claude follows that link, and so does the
/// layer scan, so only the file it leads to must pass the bounded read.
fn read_user_settings(
    path: &Path,
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<Value>, AgentError> {
    let target = match fs::canonicalize(path) {
        Ok(target) => target,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AgentError::Frontend(format!(
                "read Claude user settings.json: open {}: {error}",
                path.display()
            )));
        }
    };
    match crate::agent::preflight::read_regular_file_bounded(&target, budget, cancel) {
        Ok(Some(bytes)) => {
            let parsed = serde_json::from_slice(&bytes).map_err(|_| {
                AgentError::Frontend("Claude user settings.json is malformed JSON".to_owned())
            })?;
            Ok(Some(parsed))
        }
        Ok(None) => Ok(None),
        Err(error) => Err(AgentError::Frontend(format!(
            "read Claude user settings.json: {error}"
        ))),
    }
}

fn build_probe_env(home: &Path, launch_env: &[(String, String)]) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| k != "HOME" && k != "PATH" && !k.starts_with("BRAIN_"))
        .collect();
    env.push(("HOME".to_owned(), home.display().to_string()));
    env.push((
        "PATH".to_owned(),
        crate::agent::command_probe::sanitized_path_env(),
    ));
    for (k, v) in launch_env {
        env.retain(|(existing, _)| existing != k);
        env.push((k.clone(), v.clone()));
    }
    env
}

fn env_lookup<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

fn ensure_budget_and_cancel(budget: Budget, cancel: &CancelToken) -> Result<(), AgentError> {
    if cancel.is_cancelled() {
        return Err(AgentError::Frontend(
            "Claude launch preparation was cancelled".to_owned(),
        ));
    }
    if std::time::Instant::now() >= budget.effective_end() {
        return Err(AgentError::Frontend(
            "Claude launch preparation exceeded its deadline".to_owned(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_timed_out_check_is_reported_as_no_answer() {
        assert_eq!(
            probe_error(ProbeStage::AuthStatus, ProbeRunError::TimedOut),
            AgentError::NoAnswer(AgentKind::Claude)
        );
        assert_eq!(
            probe_error(ProbeStage::AuthStatus, ProbeRunError::Start),
            AgentError::Frontend("Claude AuthStatus probe failed (start)".to_owned())
        );
    }

    fn read_settings(path: &Path) -> Result<Option<Value>, AgentError> {
        read_user_settings(path, Budget::default_now(), &CancelToken::new())
    }

    #[test]
    fn user_settings_kept_elsewhere_and_linked_into_place_are_read() {
        let home = tempfile::tempdir().unwrap();
        let kept = home.path().join("dotfiles-settings.json");
        fs::write(&kept, r#"{"model":"opus"}"#).unwrap();
        let linked = home.path().join("settings.json");
        std::os::unix::fs::symlink(&kept, &linked).unwrap();

        assert_eq!(
            read_settings(&linked),
            Ok(Some(serde_json::json!({"model": "opus"})))
        );
    }

    #[test]
    fn user_settings_that_do_not_exist_are_optional_even_behind_a_link() {
        let home = tempfile::tempdir().unwrap();
        let missing = home.path().join("missing.json");
        let dangling = home.path().join("settings.json");
        std::os::unix::fs::symlink(&missing, &dangling).unwrap();

        assert_eq!(read_settings(&missing), Ok(None));
        assert_eq!(read_settings(&dangling), Ok(None));
    }

    #[test]
    fn a_settings_link_to_something_that_is_not_a_file_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let fifo = home.path().join("pipe");
        nix::unistd::mkfifo(&fifo, nix::sys::stat::Mode::S_IRWXU).unwrap();
        let linked = home.path().join("settings.json");
        std::os::unix::fs::symlink(&fifo, &linked).unwrap();

        let error = read_settings(&linked).unwrap_err().to_string();
        assert!(error.contains("is not a regular file"), "{error}");
    }
}
