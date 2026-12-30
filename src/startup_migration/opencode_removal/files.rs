//! The plugin and skill links Brain installed for OpenCode in each workspace.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::startup_migration::prompt_free::transition;
use crate::startup_migration::ready_roots::{RESTORE_HOOKS, verify_safe_workspace_root};
use crate::startup_migration::{active_registry_store, lifecycle, session_grant};

/// The managed files 0.123.1 installs that differ from this release's.
const LAST_RELEASE: [(&str, &[u8], bool); 3] = [
    (
        "opencode_brain_plugin.js",
        include_bytes!("../assets/v0_123_1/opencode_brain_plugin.js"),
        false,
    ),
    (
        "agent_session_start_hook.py",
        include_bytes!("../assets/v0_123_1/agent_session_start_hook.py"),
        true,
    ),
    (
        "receiver_observation_bridge.py",
        include_bytes!("../assets/v0_123_1/receiver_observation_bridge.py"),
        true,
    ),
];

/// Remove Brain's OpenCode files from every ready workspace, returning one
/// notice for each file left behind. They are harmless, so a root that must not
/// be written keeps them and does not stop the start.
pub(super) fn remove(home: &Path) -> Vec<String> {
    lifecycle::ready_workspace_roots(home)
        .iter()
        .filter(|root| verify_safe_workspace_root(root, home, "remove OpenCode files").is_ok())
        .flat_map(|root| remove_from(root))
        .collect()
}

fn remove_from(root: &Path) -> Vec<String> {
    let mut notices = Vec::new();
    if is_real_directory(&root.join(".brain")) && is_real_directory(&root.join(".brain/hooks")) {
        notices.extend(remove_plugin(
            &root.join(".brain/hooks/opencode_brain_plugin.js"),
        ));
    }
    let directory = root.join(".opencode");
    if !is_real_directory(&directory) {
        return notices;
    }
    let plugins = directory.join("plugins");
    if is_real_directory(&plugins) {
        notices.extend(remove_plugin(&plugins.join("brain.js")));
        remove_if_empty(&plugins);
    }
    let skills = directory.join("skills");
    if is_real_directory(&skills) {
        for name in brain_skill_links(&skills) {
            if let Err(error) = fs::remove_file(skills.join(&name)) {
                notices.push(kept(&skills.join(&name), &error.to_string()));
            }
        }
        remove_if_empty(&skills);
    }
    remove_if_empty(&directory);
    notices
}

fn remove_plugin(path: &Path) -> Option<String> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() {
        return Some(kept(path, "it is not a regular file"));
    }
    match fs::read(path) {
        Ok(bytes) if installed_by_brain(&bytes) => fs::remove_file(path)
            .err()
            .map(|error| kept(path, &error.to_string())),
        Ok(_) => Some(kept(path, "it was edited after Brain installed it")),
        Err(error) => Some(kept(path, &error.to_string())),
    }
}

fn installed_by_brain(bytes: &[u8]) -> bool {
    transition::is_released_opencode_plugin(bytes)
        || bytes == lifecycle::legacy_opencode_plugin().as_bytes()
}

fn kept(path: &Path, reason: &str) -> String {
    format!(
        "Brain no longer runs OpenCode but left {} in place: {reason}. Delete it if you no longer need it.",
        path.display()
    )
}

/// The names in `directory` that are links exactly as Brain writes them.
fn brain_skill_links(directory: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let target = fs::read_link(entry.path()).ok()?;
            (target == brain_skill(&name)).then_some(name)
        })
        .collect()
}

fn brain_skill(name: &str) -> PathBuf {
    Path::new("../../.agents/skills").join(name)
}

fn is_real_directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
}

/// `remove_dir` refuses a directory that still holds anything.
fn remove_if_empty(directory: &Path) {
    let _ = fs::remove_dir(directory);
}

/// Every registered root, once each is known to accept 0.123.1's files.
pub(super) fn verify_restorable(home: &Path) -> Result<Vec<PathBuf>> {
    let roots =
        session_grant::validate_registry_and_roots(&active_registry_store(home), home, false)?
            .unwrap_or_default();
    for root in &roots {
        verify_safe_workspace_root(root, home, RESTORE_HOOKS)?;
        transition::verify_workspace_for_downgrade(root)?;
        let hooks = root.join(".brain/hooks");
        if hooks.try_exists()? {
            for (name, bytes, executable) in LAST_RELEASE {
                transition::verify_write(&hooks.join(name), bytes, executable)?;
            }
        }
        if let Some(name) = missing_skill_links(root)?.first() {
            crate::startup_migration::destination::verify_parent_for_write(
                &root.join(".opencode/skills").join(name),
            )?;
        }
    }
    Ok(roots)
}

fn missing_skill_links(root: &Path) -> Result<Vec<String>> {
    let skills = root.join(".opencode/skills");
    if fs::symlink_metadata(&skills).is_ok_and(|found| !found.is_dir()) {
        return Ok(Vec::new());
    }
    let mut missing = Vec::new();
    for name in brain_skill_links(&root.join(".claude/skills")) {
        match fs::symlink_metadata(skills.join(&name)) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => missing.push(name),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(missing)
}

/// Put 0.123.1's managed files and skill links back into a verified root.
///
/// A root without managed hooks gets none: 0.123.1 installs those itself.
pub(super) fn restore(root: &Path) -> Result<()> {
    let hooks = root.join(".brain/hooks");
    if is_real_directory(&hooks) {
        for (name, bytes, executable) in LAST_RELEASE {
            transition::atomic_write(&hooks.join(name), bytes, executable)?;
        }
    }
    let linked = missing_skill_links(root)?;
    let skills = root.join(".opencode/skills");
    if linked.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(&skills)?;
    for name in linked {
        std::os::unix::fs::symlink(brain_skill(&name), skills.join(name))?;
    }
    Ok(())
}
