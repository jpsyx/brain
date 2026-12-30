//! Workspace-sensitive lifecycle integration for configured agent frontends.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

fn replace_managed_event(
    settings: &mut serde_json::Value,
    style: crate::agent::HookCommandStyle,
    event: crate::agent::ManagedEvent,
    command: &str,
) {
    let managed_commands = crate::agent::repair_managed_commands(style, event);
    let hooks = settings
        .as_object_mut()
        .expect("settings JSON root is an object")
        .entry("hooks")
        .or_insert_with(|| serde_json::json!({}));
    let events = hooks
        .as_object_mut()
        .expect("hooks JSON is an object")
        .entry(event.as_str())
        .or_insert_with(|| serde_json::json!([]));
    let list = events.as_array_mut().expect("hook event is an array");
    if crate::agent::has_exact_managed_hook_for_install(
        list,
        style,
        event,
        command,
        &managed_commands,
    ) {
        return;
    }
    list.retain_mut(|entry| {
        let Some(items) = entry
            .get_mut("hooks")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return true;
        };
        items.retain(|item| {
            !item
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|candidate| managed_commands.iter().any(|managed| candidate == managed))
        });
        !items.is_empty()
    });
    list.push(serde_json::json!({"hooks": [{"type": "command", "command": command}]}));
}

fn replace_managed_events(settings: &mut serde_json::Value, style: crate::agent::HookCommandStyle) {
    for event in crate::agent::ManagedEvent::ALL {
        // Both styles name the script through a root variable, so no command
        // embeds this machine's resolved path.
        let command =
            crate::agent::render_hook_command(style, crate::agent::HookLayout::Private, event);
        replace_managed_event(settings, style, event, &command);
    }
}

/// The first file [`install`] would create or replace in a root whose managed
/// files have already been validated.
pub(crate) fn pending_write(root: &Path, home: &Path) -> Result<Option<PathBuf>> {
    for installation in lifecycle_installations() {
        let path = installation.path(root, home);
        let missing_lock = installation
            .auxiliary_paths(root, home)
            .into_iter()
            .find(|lock| !lock.exists());
        if missing_lock.is_some() {
            return Ok(missing_lock);
        }
        let pending = match installation.payload() {
            crate::agent::LifecyclePayload::StaticFile { contents, .. } => {
                artifact_differs(&path, contents)
            }
            crate::agent::LifecyclePayload::HookSettings { style, .. } => {
                json::replacement(&path, |settings| replace_managed_events(settings, style))?
                    .is_some()
            }
        };
        if pending {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

#[cfg(test)]
fn has_exact_managed_hook<Command: AsRef<str>>(
    list: &[serde_json::Value],
    managed_commands: &[Command],
    command: &str,
) -> bool {
    let mut canonical_count = 0_usize;
    for entry in list {
        let Some(items) = entry.get("hooks").and_then(serde_json::Value::as_array) else {
            continue;
        };
        for item in items {
            let Some(candidate) = item.get("command").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if candidate == command {
                if item.get("type").and_then(serde_json::Value::as_str) != Some("command") {
                    return false;
                }
                canonical_count += 1;
            } else if managed_commands
                .iter()
                .any(|managed| candidate == managed.as_ref())
            {
                return false;
            }
        }
    }
    canonical_count == 1
}

#[cfg(test)]
fn replace_entry<Command: AsRef<str>>(
    settings: &mut serde_json::Value,
    event: &str,
    managed_commands: &[Command],
    command: &str,
) {
    let hooks = settings
        .as_object_mut()
        .expect("settings JSON root is an object")
        .entry("hooks")
        .or_insert_with(|| serde_json::json!({}));
    let events = hooks
        .as_object_mut()
        .expect("hooks JSON is an object")
        .entry(event)
        .or_insert_with(|| serde_json::json!([]));
    let list = events.as_array_mut().expect("hook event is an array");
    if has_exact_managed_hook(list, managed_commands, command) {
        return;
    }
    list.retain_mut(|entry| {
        let Some(items) = entry
            .get_mut("hooks")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return true;
        };
        items.retain(|item| {
            !item
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|candidate| {
                    managed_commands
                        .iter()
                        .any(|managed| candidate == managed.as_ref())
                })
        });
        !items.is_empty()
    });
    list.push(serde_json::json!({"hooks": [{"type": "command", "command": command}]}));
}

#[cfg(test)]
fn claude_project_dir_command(hook_path: &Path) -> String {
    let relative = hook_path
        .to_string_lossy()
        .trim_start_matches('/')
        .to_owned();
    format!(
        r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{CLAUDE_PROJECT_DIR:-${{BRAIN_ROOT}}}}/{relative}""#
    )
}

#[cfg(test)]
fn portable_root_command(hook_path: &Path) -> String {
    let relative = hook_path
        .to_string_lossy()
        .trim_start_matches('/')
        .to_owned();
    format!(r#"test -z "${{BRAIN_ROOT-}}" || python3 "${{BRAIN_ROOT}}/{relative}""#)
}

mod json;

pub(crate) use json::update_json_file;
#[cfg(test)]
use json::update_json_file_with_temporary;
use json::{hook_temporary_path, update_json_file_with_temporary_and_lock};

mod artifact;

#[cfg(test)]
use artifact::needs_rewrite;
pub(crate) use artifact::{artifact_differs, write_workspace_artifact};
use artifact::{resolve_confined_write_destination, write_static_file};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InstallPolicy {
    /// Reconcile every Brain-owned static artifact and hook entry.
    Reconcile,
    /// Only create missing static artifacts; merge missing Brain hooks into
    /// JSON settings without overwriting existing copies.
    MissingOnly,
}

pub(super) fn install(root: &Path) -> Result<()> {
    let home = std::path::PathBuf::from(
        std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set"))?,
    );
    match install_for_home(root, &home) {
        Ok(()) => {
            crate::logging::log("receiver hooks installed mode=reconcile");
            Ok(())
        }
        Err(error) => {
            crate::logging::log(format!(
                "receiver hooks install failed mode=reconcile detail={}",
                crate::logging::format_error_chain(error.as_ref())
            ));
            Err(error)
        }
    }
}

pub(super) fn install_missing(root: &Path) -> Result<()> {
    let home = std::path::PathBuf::from(
        std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME is not set"))?,
    );
    match install_missing_for_home(root, &home) {
        Ok(()) => {
            crate::logging::log("receiver hooks installed mode=missing-only");
            Ok(())
        }
        Err(error) => {
            crate::logging::log(format!(
                "receiver hooks install failed mode=missing-only detail={}",
                crate::logging::format_error_chain(error.as_ref())
            ));
            Err(error)
        }
    }
}

fn install_for_home(root: &Path, home: &Path) -> Result<()> {
    install_for_home_with(root, home, |_| Ok(()))
}

fn install_missing_for_home(root: &Path, home: &Path) -> Result<()> {
    install_for_home_with_policy(root, home, InstallPolicy::MissingOnly, |_| Ok(()))
}

pub(crate) fn lifecycle_installations() -> Vec<crate::agent::LifecycleInstallation> {
    crate::agent::SHARED_BRIDGE_LIFECYCLE
        .iter()
        .copied()
        .chain(
            crate::agent::registrations()
                .iter()
                .flat_map(|registration| registration.lifecycle().iter().copied()),
        )
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LifecycleInstallStep {
    Directory(crate::agent::LifecycleInstallation),
    Lock(crate::agent::LifecycleInstallation),
    Artifact(crate::agent::LifecycleInstallation),
}

pub(super) fn install_for_home_with(
    root: &Path,
    home: &Path,
    after_step: impl FnMut(LifecycleInstallStep) -> Result<()>,
) -> Result<()> {
    install_for_home_with_policy(root, home, InstallPolicy::Reconcile, after_step)
}

fn install_for_home_with_policy(
    root: &Path,
    home: &Path,
    policy: InstallPolicy,
    mut after_step: impl FnMut(LifecycleInstallStep) -> Result<()>,
) -> Result<()> {
    for installation in lifecycle_installations() {
        let path = installation.path(root, home);
        let payload = installation.payload();
        if policy == InstallPolicy::MissingOnly
            && matches!(payload, crate::agent::LifecyclePayload::StaticFile { .. })
            && std::fs::symlink_metadata(&path).is_ok()
        {
            continue;
        }
        let static_destination = match payload {
            crate::agent::LifecyclePayload::StaticFile { .. } => {
                Some(resolve_confined_write_destination(&path, root)?)
            }
            crate::agent::LifecyclePayload::HookSettings { .. } => None,
        };
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create lifecycle directory {}", parent.display()))?;
        after_step(LifecycleInstallStep::Directory(installation))?;
        match payload {
            crate::agent::LifecyclePayload::StaticFile { contents, mode } => {
                write_static_file(
                    &path,
                    static_destination
                        .as_deref()
                        .expect("static lifecycle payload has a resolved destination"),
                    contents,
                    mode,
                )?;
            }
            crate::agent::LifecyclePayload::HookSettings { style, .. } => {
                update_json_file_with_temporary_and_lock(
                    &path,
                    &hook_temporary_path(&path),
                    |settings| replace_managed_events(settings, style),
                    || after_step(LifecycleInstallStep::Lock(installation)),
                )?;
            }
        }
        after_step(LifecycleInstallStep::Artifact(installation))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
