//! Production scoped Codex project and hook trust synthesis using bounded
//! `codex app-server` `hooks/list` RPC and lossless `toml_edit` serialization.

use std::{
    fs,
    path::{Path, PathBuf},
};

use toml_edit::{DocumentMut, Item};

use crate::agent::{
    AgentError, AgentKind,
    codex::{inventory, trust},
    command_probe::{Budget, CancelToken},
    direct_command::{parse_launch, resolve_executable},
};

/// Query live Codex hook inventory, synthesize scoped `-c projects={...}` and
/// `-c hooks.state={...}` overrides covering ONLY the canonical workspace and
/// Brain's four verified hooks, re-inventory with those overrides, and fail
/// closed on any mismatch.
pub(super) fn synthesize_scoped_trust(
    command: &str,
    checked_command: Option<&crate::agent::preflight::binding::CheckedCommand>,
    workspace_root: &Path,
    home: &Path,
    environment: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Vec<String>, AgentError> {
    ensure_budget_and_cancel(budget, cancel)?;
    let (executable, base_args) = if let Some(checked) = checked_command {
        checked.recheck_fast(budget.effective_end(), cancel)?;
        (
            checked.pinned_executable().to_path_buf(),
            checked.pinned_args().to_vec(),
        )
    } else {
        let parsed = parse_launch(AgentKind::Codex, command)?;
        let path_env = env_lookup(environment, "PATH").map(str::to_owned);
        let resolved = resolve_executable(
            AgentKind::Codex,
            &parsed,
            path_env.as_deref().map(std::ffi::OsStr::new),
            budget.effective_end(),
            cancel,
        )
        .map_err(|_| {
            AgentError::Frontend(
                "Codex is unavailable: configured command could not be resolved".to_owned(),
            )
        })?;
        (resolved.resolved_executable, resolved.command.args)
    };
    let canonical_root = fs::canonicalize(workspace_root).map_err(|error| {
        AgentError::Frontend(format!("canonicalize Codex workspace root: {error}"))
    })?;

    let user_config = load_user_codex_config(home, environment, budget, cancel)?;
    let existing_projects = user_config
        .as_ref()
        .and_then(|doc| doc.get("projects"))
        .and_then(Item::as_table);
    let existing_hooks_state = user_config
        .as_ref()
        .and_then(|doc| doc.get("hooks"))
        .and_then(Item::as_table)
        .and_then(|hooks| hooks.get("state"))
        .and_then(Item::as_table);

    let probe_env = build_probe_env(home, environment);
    let mut overrides = Vec::new();
    let hooks_disabled_by_user = user_config
        .as_ref()
        .and_then(|doc| doc.get("features"))
        .and_then(Item::as_table_like)
        .and_then(|features| features.get("codex_hooks"))
        .and_then(Item::as_bool)
        == Some(false);
    if !hooks_disabled_by_user {
        overrides.push("features.codex_hooks=true".to_owned());
    }
    if let Some(projects_override) =
        trust::build_projects_trust_override(existing_projects, &canonical_root)?
    {
        overrides.push(projects_override);
    }

    ensure_budget_and_cancel(budget, cancel)?;
    let mut before_args = base_args.clone();
    for entry in &overrides {
        before_args.push("-c".to_owned());
        before_args.push(entry.clone());
    }
    let before = inventory::query_hook_inventory(
        &executable,
        &before_args,
        &canonical_root,
        &probe_env,
        budget,
        cancel,
    )?;

    if let Some(hooks_override) =
        trust::plan_scoped_hook_trust(&before, &canonical_root, existing_hooks_state)?
    {
        overrides.push(hooks_override);
    }

    if !overrides.is_empty() {
        ensure_budget_and_cancel(budget, cancel)?;
        let mut post_args = base_args;
        for entry in &overrides {
            post_args.push("-c".to_owned());
            post_args.push(entry.clone());
        }
        let after = inventory::query_hook_inventory(
            &executable,
            &post_args,
            &canonical_root,
            &probe_env,
            budget,
            cancel,
        )?;
        trust::verify_post_trust_inventory(&before, &after, &canonical_root)?;
    }

    Ok(overrides)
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

fn load_user_codex_config(
    home: &Path,
    environment: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Option<DocumentMut>, AgentError> {
    let codex_home = env_lookup(environment, "CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map_or_else(|| home.join(".codex"), PathBuf::from);
    let config_path = codex_home.join("config.toml");
    match crate::agent::preflight::read_regular_file_bounded(&config_path, budget, cancel) {
        Ok(Some(bytes)) => {
            let text = String::from_utf8(bytes).map_err(|error| {
                AgentError::Frontend(format!("parse Codex user config.toml: {error}"))
            })?;
            text.parse::<DocumentMut>().map(Some).map_err(|error| {
                AgentError::Frontend(format!("parse Codex user config.toml: {error}"))
            })
        }
        Ok(None) => Ok(None),
        Err(error) => Err(AgentError::Frontend(format!(
            "read Codex user config.toml: {error}"
        ))),
    }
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
            "Codex launch preparation was cancelled".to_owned(),
        ));
    }
    if std::time::Instant::now() >= budget.effective_end() {
        return Err(AgentError::Frontend(
            "Codex launch preparation exceeded its deadline".to_owned(),
        ));
    }
    Ok(())
}
