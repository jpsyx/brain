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
    workspace_root: &Path,
    environment: &[(String, String)],
    budget: Budget,
    cancel: &CancelToken,
) -> Result<Vec<String>, AgentError> {
    ensure_budget_and_cancel(budget, cancel)?;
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
    let executable = resolved.resolved_executable;
    let base_args = resolved.command.args;
    let canonical_root = fs::canonicalize(workspace_root).map_err(|error| {
        AgentError::Frontend(format!("canonicalize Codex workspace root: {error}"))
    })?;

    let user_config = load_user_codex_config(environment)?;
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

    ensure_budget_and_cancel(budget, cancel)?;
    let before = inventory::query_hook_inventory(
        &executable,
        &base_args,
        &canonical_root,
        environment,
        budget,
        cancel,
    )?;

    let mut overrides = Vec::new();
    if let Some(projects_override) =
        trust::build_projects_trust_override(existing_projects, &canonical_root)?
    {
        overrides.push(projects_override);
    }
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
            environment,
            budget,
            cancel,
        )?;
        trust::verify_post_trust_inventory(&before, &after, &canonical_root)?;
    }

    Ok(overrides)
}

fn load_user_codex_config(
    environment: &[(String, String)],
) -> Result<Option<DocumentMut>, AgentError> {
    let codex_home = env_lookup(environment, "CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env_lookup(environment, "HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
                .map(|home| home.join(".codex"))
        });
    let Some(config_path) = codex_home.map(|dir| dir.join("config.toml")) else {
        return Ok(None);
    };
    match fs::read_to_string(&config_path) {
        Ok(text) => text
            .parse::<DocumentMut>()
            .map(Some)
            .map_err(|error| {
                AgentError::Frontend(format!("parse Codex user config.toml: {error}"))
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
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
