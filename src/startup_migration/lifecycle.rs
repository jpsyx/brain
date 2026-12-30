use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

const BRAIN_HOOK_COMMANDS: &[&str] = &[
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py""#,
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py""#,
    r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_start_hook.py""#,
    r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py""#,
    r#"python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py""#,
    r#"python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py""#,
    r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_start_hook.py""#,
    r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py""#,
    "python3 .brain/hooks/agent_session_start_hook.py",
    "python3 .brain/hooks/agent_session_stop_hook.py",
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/claude_session_start_hook.py""#,
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/agent_session_start_hook.py""#,
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/claude_stop_hook.py""#,
    r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/agent_turn_complete_hook.py""#,
    r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/claude_session_start_hook.py""#,
    r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/agent_session_start_hook.py""#,
    r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/claude_stop_hook.py""#,
    r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/agent_turn_complete_hook.py""#,
    "python3 ~/brain/.claude/brain-hooks/claude_session_start_hook.py",
    "python3 ~/brain/.claude/brain-hooks/claude_stop_hook.py",
    "python3 .claude/brain-hooks/claude_session_start_hook.py",
    "python3 .claude/brain-hooks/agent_session_start_hook.py",
    "python3 .claude/brain-hooks/claude_stop_hook.py",
    "python3 .claude/brain-hooks/agent_turn_complete_hook.py",
];

/// Frozen at the last release that ran OpenCode: the versions this `down`
/// returns to still launch it, and the current script refuses its events.
const SESSION_START_SCRIPT: &str = include_str!("assets/v0_123_1/agent_session_start_hook.py");
const SESSION_STOP_SCRIPT: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/scripts/agent_session_stop_hook.py"
));
const CLAUDE_SESSION_START_SCRIPT: &str = concat!(
    "#!/usr/bin/env python3\n",
    "\"\"\"Compatibility launcher for Brain's generic session-start bridge.\"\"\"\n\n",
    "from pathlib import Path\n",
    "import runpy\n\n\n",
    "runpy.run_path(\n",
    "    str(Path(__file__).with_name(\"agent_session_start_hook.py\")),\n",
    "    run_name=\"__main__\",\n",
    ")\n",
);
const CLAUDE_STOP_SCRIPT: &str = concat!(
    "#!/usr/bin/env python3\n",
    "\"\"\"Compatibility launcher for Brain's generic turn-complete bridge.\"\"\"\n\n",
    "from pathlib import Path\n",
    "import runpy\n\n\n",
    "runpy.run_path(\n",
    "    str(Path(__file__).with_name(\"agent_turn_complete_hook.py\")),\n",
    "    run_name=\"__main__\",\n",
    ")\n",
);
const SESSION_START_SHIM: &str = concat!(
    "#!/usr/bin/env python3\n",
    "\"\"\"Forward a hook cached by a frontend that predates Brain 0.71.\"\"\"\n\n",
    "from pathlib import Path\n",
    "import runpy\n\n\n",
    "runpy.run_path(\n",
    "    str(Path(__file__).parents[2] / \".brain/hooks/agent_session_start_hook.py\"),\n",
    "    run_name=\"__main__\",\n",
    ")\n",
);
const SESSION_STOP_SHIM: &str = concat!(
    "#!/usr/bin/env python3\n",
    "\"\"\"Forward a hook cached by a frontend that predates Brain 0.71.\"\"\"\n\n",
    "from pathlib import Path\n",
    "import runpy\n\n\n",
    "runpy.run_path(\n",
    "    str(Path(__file__).parents[2] / \".brain/hooks/agent_session_stop_hook.py\"),\n",
    "    run_name=\"__main__\",\n",
    ")\n",
);
const OPENCODE_PLUGIN: &str = include_str!("assets/v0_123_1/opencode_brain_plugin.js");

pub(super) fn up(home: &Path) -> Result<()> {
    remove_global_json_hooks(&home.join(".claude/settings.json"))?;
    remove_global_json_hooks(&home.join(".codex/hooks.json"))?;
    remove_global_opencode_plugins(home)?;
    install_workspace_hooks(home)
}

pub(super) fn down(home: &Path) -> Result<()> {
    remove_global_json_hooks(&home.join(".claude/settings.json"))?;
    remove_global_opencode_plugins(home)?;
    let roots = workspace_roots(home);
    for root in &roots {
        remove_current_workspace_scripts(root)?;
        remove_workspace_codex_hooks(root)?;
        restore_previous_workspace_lifecycle(root)?;
    }
    restore_previous_global_codex_hooks(&home.join(".codex/hooks.json"))
}

fn remove_global_json_hooks(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    crate::command::server::update_agent_hook_json(path, |settings| {
        for event in ["SessionStart", "Stop"] {
            remove_entries(settings, event);
        }
        prune_empty_hooks(settings);
    })
    .with_context(|| format!("remove global Brain hooks from {}", path.display()))
}

fn remove_entries(settings: &mut serde_json::Value, event: &str) {
    let Some(entries) = settings
        .get_mut("hooks")
        .and_then(|hooks| hooks.get_mut(event))
        .and_then(serde_json::Value::as_array_mut)
    else {
        return;
    };
    entries.retain_mut(|entry| {
        let Some(hooks) = entry
            .get_mut("hooks")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return true;
        };
        hooks.retain(|hook| {
            !hook
                .get("command")
                .and_then(serde_json::Value::as_str)
                .is_some_and(is_brain_hook_command)
        });
        !hooks.is_empty()
    });
}

fn prune_empty_hooks(settings: &mut serde_json::Value) {
    let Some(root) = settings.as_object_mut() else {
        return;
    };
    let Some(hooks) = root
        .get_mut("hooks")
        .and_then(serde_json::Value::as_object_mut)
    else {
        return;
    };
    hooks.retain(|_, entries| entries.as_array().is_none_or(|entries| !entries.is_empty()));
    if hooks.is_empty() {
        root.remove("hooks");
    }
}

fn is_brain_hook_command(command: &str) -> bool {
    BRAIN_HOOK_COMMANDS.contains(&command)
}

fn remove_global_opencode_plugins(home: &Path) -> Result<()> {
    let mut candidates = vec![home.join(".config/opencode/plugins/brain.js")];
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        candidates.push(PathBuf::from(xdg).join("opencode/plugins/brain.js"));
    }
    candidates.push(home.join(".opencode/plugins/brain.js"));
    candidates.sort();
    candidates.dedup();
    for path in candidates {
        let Ok(contents) = std::fs::read_to_string(&path) else {
            continue;
        };
        if contents.contains("Brain lifecycle bridge for OpenCode") {
            std::fs::remove_file(&path)
                .with_context(|| format!("remove global OpenCode plugin {}", path.display()))?;
        }
    }
    Ok(())
}

const ACTIVE_SESSION_SHIMS: [(&str, &str); 4] = [
    (
        ".claude/brain-hooks/claude_session_start_hook.py",
        SESSION_START_SHIM,
    ),
    (
        ".claude/brain-hooks/agent_session_start_hook.py",
        SESSION_START_SHIM,
    ),
    (".claude/brain-hooks/claude_stop_hook.py", SESSION_STOP_SHIM),
    (
        ".claude/brain-hooks/agent_turn_complete_hook.py",
        SESSION_STOP_SHIM,
    ),
];

fn install_workspace_hooks(home: &Path) -> Result<()> {
    for root in ready_workspace_roots(home) {
        crate::command::server::refresh_agent_hooks(&root)
            .with_context(|| format!("install workspace hooks in {}", root.display()))?;
        install_active_session_shims(&root, false)?;
    }
    Ok(())
}

/// Regenerate only missing agent lifecycle files in `root` after first contact
/// completes, preserving customized copies the join installed from the store.
pub(crate) fn install_missing_workspace_hooks(root: &Path) -> Result<()> {
    crate::command::server::refresh_missing_agent_hooks(root)
        .with_context(|| format!("install missing workspace hooks in {}", root.display()))?;
    install_active_session_shims(root, true)
}

pub(super) fn ready_workspace_roots(home: &Path) -> Vec<PathBuf> {
    ready_workspace_roots_from(
        home,
        &super::active_registry_store(home),
        crate::sync::v2::contact::awaiting_record,
    )
}

pub(super) fn workspace_roots(home: &Path) -> Vec<PathBuf> {
    ready_workspace_roots_from(home, &super::active_registry_store(home), |_, _| false)
}

fn ready_workspace_roots_from(
    home: &Path,
    store: &crate::workspace::RegistryStore,
    awaiting: impl Fn(&crate::workspace::WorkspaceRecord, &Path) -> bool,
) -> Vec<PathBuf> {
    let registry = match crate::workspace::RegistryStore::load_readable(store.path()) {
        Ok(registry) => registry,
        Err(crate::workspace::RegistryError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        }) => {
            return Vec::new();
        }
        Err(crate::workspace::RegistryError::UnsupportedSchemaVersion { found, .. })
            if found > crate::workspace::REGISTRY_SCHEMA_VERSION =>
        {
            crate::logging::log(format!(
                "startup migration: refusing lifecycle hook reconciliation for newer registry schema {found}"
            ));
            return Vec::new();
        }
        Err(error) => {
            // Only fall back to the legacy root when env.json is a pre-v2 flat
            // legacy file (neither `schema_version` nor `workspaces`); fail closed
            // without touching `$HOME/brain` on malformed or invalid registries.
            let is_legacy_flat = std::fs::read(store.path())
                .ok()
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                .and_then(|doc| doc.as_object().cloned())
                .is_some_and(|obj| {
                    !obj.contains_key("schema_version") && !obj.contains_key("workspaces")
                });
            if !is_legacy_flat {
                crate::logging::log(format!(
                    "startup migration: skipping lifecycle hook reconciliation for invalid registry: {error}"
                ));
                return Vec::new();
            }
            crate::logging::log(format!(
                "startup migration: reading the registry for lifecycle hooks failed: {error}; falling back to the legacy root"
            ));
            let legacy_root = crate::paths::brain_root_path();
            return legacy_root
                .is_dir()
                .then_some(legacy_root)
                .into_iter()
                .collect();
        }
    };
    registry
        .workspaces
        .values()
        .filter(|record| {
            if !record.root.is_dir() {
                return false;
            }
            let state =
                crate::workspace::WorkspacePaths::new(home, record.workspace_id).sync_v2_dir();
            !awaiting(record, &state)
        })
        .map(|record| record.root.clone())
        .collect()
}

/// The first shim [`up`] would create or replace in `root`.
pub(super) fn pending_shim(root: &Path) -> Option<PathBuf> {
    ACTIVE_SESSION_SHIMS
        .iter()
        .map(|(relative, contents)| (root.join(relative), contents))
        .find(|(path, contents)| crate::command::server::agent_artifact_differs(path, contents))
        .map(|(path, _)| path)
}

fn install_active_session_shims(root: &Path, missing_only: bool) -> Result<()> {
    for (relative, contents) in ACTIVE_SESSION_SHIMS {
        if missing_only && std::fs::symlink_metadata(root.join(relative)).is_ok() {
            continue;
        }
        crate::command::server::write_agent_workspace_artifact(
            root,
            Path::new(relative),
            contents,
            0o755,
        )?;
    }
    Ok(())
}

fn remove_current_workspace_scripts(root: &Path) -> Result<()> {
    let directory = root.join(".brain/hooks");
    for name in ["agent_session_start_hook.py", "agent_session_stop_hook.py"] {
        remove_file_if_present(&directory.join(name))?;
    }
    remove_directory_if_empty(&directory)?;
    if let Some(parent) = directory.parent() {
        remove_directory_if_empty(parent)?;
    }
    Ok(())
}

fn remove_workspace_codex_hooks(root: &Path) -> Result<()> {
    let path = root.join(".codex/hooks.json");
    if !path.exists() {
        return Ok(());
    }
    crate::command::server::update_agent_hook_json(&path, |settings| {
        for event in ["SessionStart", "Stop"] {
            remove_entries(settings, event);
        }
        prune_empty_hooks(settings);
    })?;
    let settings: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    if settings.as_object().is_some_and(serde_json::Map::is_empty) {
        remove_file_if_present(&path)?;
    }
    Ok(())
}

fn restore_previous_workspace_lifecycle(root: &Path) -> Result<()> {
    for (relative, contents) in [
        (
            ".claude/brain-hooks/agent_session_start_hook.py",
            SESSION_START_SCRIPT,
        ),
        (
            ".claude/brain-hooks/agent_turn_complete_hook.py",
            SESSION_STOP_SCRIPT,
        ),
        (
            ".claude/brain-hooks/claude_session_start_hook.py",
            CLAUDE_SESSION_START_SCRIPT,
        ),
        (
            ".claude/brain-hooks/claude_stop_hook.py",
            CLAUDE_STOP_SCRIPT,
        ),
    ] {
        crate::command::server::write_agent_workspace_artifact(
            root,
            Path::new(relative),
            contents,
            0o755,
        )?;
    }
    let claude_settings = root.join(".claude/settings.json");
    set_hook_entries(
        &claude_settings,
        r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/agent_session_start_hook.py""#,
        r#"python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/agent_turn_complete_hook.py""#,
    )?;
    crate::command::server::write_agent_workspace_artifact(
        root,
        Path::new(".opencode/plugins/brain.js"),
        &legacy_opencode_plugin(),
        0o644,
    )
}

/// The plugin a downgrade past 0.71.0 writes, pointed at that layout's hooks.
pub(super) fn legacy_opencode_plugin() -> String {
    OPENCODE_PLUGIN
        .replace(".brain/hooks", ".claude/brain-hooks")
        .replace("agent_session_stop_hook.py", "agent_turn_complete_hook.py")
        .replace("session_stop_bridge", "turn_complete_bridge")
}

fn restore_previous_global_codex_hooks(path: &Path) -> Result<()> {
    set_hook_entries(
        path,
        r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/agent_session_start_hook.py""#,
        r#"python3 "${BRAIN_ROOT:-$HOME/brain}/.claude/brain-hooks/agent_turn_complete_hook.py""#,
    )
}

fn set_hook_entries(path: &Path, session_start: &str, stop: &str) -> Result<()> {
    crate::command::server::update_agent_hook_json(path, |settings| {
        for event in ["SessionStart", "Stop"] {
            remove_entries(settings, event);
        }
        add_entry(settings, "SessionStart", session_start);
        add_entry(settings, "Stop", stop);
    })
}

fn add_entry(settings: &mut serde_json::Value, event: &str, command: &str) {
    let root = settings
        .as_object_mut()
        .expect("hook settings root is an object");
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| serde_json::json!({}))
        .as_object_mut()
        .expect("hooks is an object");
    hooks
        .entry(event)
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .expect("hook event is an array")
        .push(serde_json::json!({
            "hooks": [{"type": "command", "command": command}]
        }));
}

fn remove_file_if_present(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => {
            Err(error).with_context(|| format!("remove lifecycle artifact {}", path.display()))
        }
    }
}

fn remove_directory_if_empty(path: &Path) -> Result<()> {
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Ok(())
        }
        Err(error) => {
            Err(error).with_context(|| format!("remove lifecycle directory {}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_identifies_only_exact_current_and_known_legacy_brain_commands() {
        assert!(is_brain_hook_command(
            r#"test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/agent_session_stop_hook.py""#
        ));
        assert!(is_brain_hook_command(
            r#"test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py""#
        ));
        assert!(is_brain_hook_command(
            r#"python3 "${BRAIN_ROOT}/.brain/hooks/agent_session_stop_hook.py""#
        ));
        assert!(is_brain_hook_command(
            "python3 .claude/brain-hooks/claude_session_start_hook.py"
        ));
        assert!(!is_brain_hook_command(
            "python3 /opt/user/agent_session_stop_hook.py"
        ));
        assert!(!is_brain_hook_command("python3 /tmp/unrelated.py"));
    }

    #[test]
    fn ready_workspace_roots_skips_workspaces_awaiting_first_contact() {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = temp.path().join("home");
        let bound_root = temp.path().join("bound-awaiting");
        let legacy_root = temp.path().join("legacy-bound-at-start");
        let pinned_root = temp.path().join("pinned-legacy");
        let local_root = temp.path().join("no-sync");
        for root in [&bound_root, &legacy_root, &pinned_root, &local_root] {
            std::fs::create_dir_all(root).expect("workspace root");
        }
        let store = crate::workspace::RegistryStore::from_path(temp.path().join("env.json"));
        let sync_block = |extra: serde_json::Value| {
            let mut block = serde_json::json!({
                "enabled": true,
                "b2_bucket": "fixture",
                "b2_path": "",
                "b2_key_id": "fixture-id",
                "b2_app_key": "fixture-key",
            });
            for (key, value) in extra.as_object().expect("object") {
                block[key] = value.clone();
            }
            block
        };
        let registry = serde_json::json!({
            "schema_version": 4,
            "default_workspace": "local",
            "workspaces": {
                "bound": {
                    "workspace_id": crate::workspace::WorkspaceId::new(),
                    "root": bound_root,
                    "local_user_id": "member",
                    "env": { "sync": sync_block(serde_json::json!({"protocol": 2})) }
                },
                "legacy": {
                    "workspace_id": crate::workspace::WorkspaceId::new(),
                    "root": legacy_root,
                    "local_user_id": "member",
                    "env": { "sync": sync_block(serde_json::json!({})) }
                },
                "pinned": {
                    "workspace_id": crate::workspace::WorkspaceId::new(),
                    "root": pinned_root,
                    "local_user_id": "member",
                    "env": { "sync": sync_block(serde_json::json!({"protocol": 1})) }
                },
                "local": {
                    "workspace_id": crate::workspace::WorkspaceId::new(),
                    "root": local_root,
                    "local_user_id": "member"
                }
            }
        });
        std::fs::write(store.path(), serde_json::to_vec(&registry).expect("json"))
            .expect("write registry");

        let mut ready = ready_workspace_roots_from(&home, &store, |record, state| {
            crate::sync::v2::contact::awaiting_block(record.env.get("sync"), state)
        });
        ready.sort();

        let mut expected = vec![local_root, pinned_root];
        expected.sort();
        assert_eq!(ready, expected);
    }

    #[test]
    fn install_missing_active_session_shims_keeps_existing_and_writes_missing() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        let existing = root.join(".claude/brain-hooks/claude_stop_hook.py");
        std::fs::create_dir_all(existing.parent().unwrap()).expect("parent");
        std::fs::write(&existing, "# custom copy from store\n").expect("write existing");

        install_active_session_shims(root, true).expect("install missing shims");

        assert_eq!(
            std::fs::read_to_string(&existing).expect("read existing"),
            "# custom copy from store\n"
        );
        for (relative, _) in ACTIVE_SESSION_SHIMS {
            assert!(root.join(relative).is_file(), "{relative} must exist");
        }
    }
}
