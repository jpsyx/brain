//! Atomic, verified per-workspace transition between the frozen M1 baseline
//! layout (`HookLayout::Legacy`) and the target prompt-free layout
//! (`HookLayout::Private`).
//!
//! The downgrades also install the OpenCode plugin of the version they return
//! to. Removing it on the way up belongs to `super::super::opencode_removal`.

use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use brain_sync::durable::SyncDurably as _;
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::recognized_digests::{
    OPENCODE_PLUGIN_PRIOR_SHA256, PI_EXTENSION_PRIOR_SHA256, RECEIVER_BRIDGE_PRIOR_SHA256,
    START_HOOK_PRIOR_SHA256, STOP_HOOK_PRIOR_SHA256,
};
use crate::agent::{
    HookCommandStyle, HookLayout, ManagedEvent, render_hook_command, repair_managed_commands,
};

struct ManagedAsset {
    name: &'static str,
    m1_baseline: &'static [u8],
    m2_predecessor: &'static [u8],
    current: &'static [u8],
    prior_sha256: &'static [&'static str],
    executable: bool,
}

const SHARED_ASSETS: [ManagedAsset; 4] = [
    ManagedAsset {
        name: "agent_session_start_hook.py",
        m1_baseline: include_bytes!("../assets/m1/agent_session_start_hook.py"),
        m2_predecessor: include_bytes!("../assets/m2/agent_session_start_hook.py"),
        current: include_bytes!("../../../scripts/agent_session_start_hook.py"),
        prior_sha256: START_HOOK_PRIOR_SHA256,
        executable: true,
    },
    ManagedAsset {
        name: "agent_session_stop_hook.py",
        m1_baseline: include_bytes!("../assets/m1/agent_session_stop_hook.py"),
        m2_predecessor: include_bytes!("../assets/m2/agent_session_stop_hook.py"),
        current: include_bytes!("../../../scripts/agent_session_stop_hook.py"),
        prior_sha256: STOP_HOOK_PRIOR_SHA256,
        executable: true,
    },
    ManagedAsset {
        name: "receiver_observation_bridge.py",
        m1_baseline: include_bytes!("../assets/m1/receiver_observation_bridge.py"),
        m2_predecessor: include_bytes!("../assets/m2/receiver_observation_bridge.py"),
        current: include_bytes!("../../../scripts/receiver_observation_bridge.py"),
        prior_sha256: RECEIVER_BRIDGE_PRIOR_SHA256,
        executable: true,
    },
    ManagedAsset {
        name: "pi_brain_extension.ts",
        m1_baseline: include_bytes!("../assets/m1/pi_brain_extension.ts"),
        m2_predecessor: include_bytes!("../assets/m2/pi_brain_extension.ts"),
        current: include_bytes!("../../../scripts/pi_brain_extension.ts"),
        prior_sha256: PI_EXTENSION_PRIOR_SHA256,
        executable: false,
    },
];

const OPENCODE_M1_BASELINE: &[u8] = include_bytes!("../assets/m1/opencode_brain_plugin.js");
const OPENCODE_M2_PREDECESSOR: &[u8] = include_bytes!("../assets/m2/opencode_brain_plugin.js");
const OPENCODE_LAST: &[u8] = include_bytes!("../assets/v0_122_100/opencode_brain_plugin.js");

/// Verify every managed path and JSON file under `root` BEFORE mutating anything.
pub(in crate::startup_migration) fn verify_workspace(root: &Path) -> Result<()> {
    if !root.is_dir() {
        bail!("workspace root is unavailable: {}", root.display());
    }
    for rel_dir in [".brain", ".brain/hooks", ".claude", ".codex"] {
        reject_symlink(&root.join(rel_dir))?;
    }
    for asset in &SHARED_ASSETS {
        let path = root.join(".brain/hooks").join(asset.name);
        verify_recognized_file(
            &path,
            asset.m1_baseline,
            asset.m2_predecessor,
            asset.current,
            asset.prior_sha256,
        )?;
    }
    for (rel_json, style) in [
        (".claude/settings.json", HookCommandStyle::ClaudeProjectDir),
        (".codex/hooks.json", HookCommandStyle::PortableBrainRoot),
    ] {
        let path = root.join(rel_json);
        reject_symlink(&path)?;
        if path.exists() {
            let bytes = read_regular_confined_file(&path)?;
            let mut parsed: Value = serde_json::from_slice(&bytes)
                .with_context(|| format!("parse managed hook settings {}", path.display()))?;
            if !parsed.is_object() {
                bail!("managed hook settings must be a JSON object: {}", path.display());
            }
            // Dry-run the hook JSON update so malformed `hooks` structures fail
            // BEFORE any registry barrier or file mutation occurs.
            replace_managed_event_commands(&mut parsed, style, HookLayout::Private)
                .with_context(|| format!("validate managed hook settings {}", path.display()))?;
        }
    }
    Ok(())
}

/// [`verify_workspace`], plus the OpenCode plugin paths a downgrade writes.
pub(in crate::startup_migration) fn verify_workspace_for_downgrade(root: &Path) -> Result<()> {
    verify_workspace(root)?;
    for rel_dir in [".opencode", ".opencode/plugins"] {
        reject_symlink(&root.join(rel_dir))?;
    }
    for plugin in [
        ".brain/hooks/opencode_brain_plugin.js",
        ".opencode/plugins/brain.js",
    ] {
        verify_recognized_file(
            &root.join(plugin),
            OPENCODE_M1_BASELINE,
            OPENCODE_M2_PREDECESSOR,
            OPENCODE_LAST,
            OPENCODE_PLUGIN_PRIOR_SHA256,
        )?;
    }
    Ok(())
}

/// Whether `bytes` are an OpenCode plugin some Brain release installed.
pub(in crate::startup_migration) fn is_released_opencode_plugin(bytes: &[u8]) -> bool {
    is_recognized_bytes(
        bytes,
        OPENCODE_M1_BASELINE,
        OPENCODE_M2_PREDECESSOR,
        OPENCODE_LAST,
        OPENCODE_PLUGIN_PRIOR_SHA256,
    )
}

/// Apply the forward `up` transition to one already-verified workspace root.
pub(in crate::startup_migration) fn apply_up(root: &Path) -> Result<()> {
    let hooks_dir = root.join(".brain/hooks");
    fs::create_dir_all(&hooks_dir)?;
    for asset in &SHARED_ASSETS {
        atomic_write(&hooks_dir.join(asset.name), asset.current, asset.executable)?;
    }
    update_hook_json(
        &root.join(".claude/settings.json"),
        HookCommandStyle::ClaudeProjectDir,
        HookLayout::Private,
    )?;
    update_hook_json(
        &root.join(".codex/hooks.json"),
        HookCommandStyle::PortableBrainRoot,
        HookLayout::Private,
    )?;
    Ok(())
}

/// Apply the M2 -> M1 downgrade transition to one already-verified workspace
/// root, restoring the exact frozen M1 managed scripts while preserving the
/// private hook layout.
pub(in crate::startup_migration) fn apply_down_to_m1(root: &Path) -> Result<()> {
    let hooks_dir = root.join(".brain/hooks");
    fs::create_dir_all(&hooks_dir)?;
    for asset in &SHARED_ASSETS {
        atomic_write(
            &hooks_dir.join(asset.name),
            asset.m2_predecessor,
            asset.executable,
        )?;
    }
    atomic_write(
        &hooks_dir.join("opencode_brain_plugin.js"),
        OPENCODE_M2_PREDECESSOR,
        false,
    )?;
    update_hook_json(
        &root.join(".claude/settings.json"),
        HookCommandStyle::ClaudeProjectDir,
        HookLayout::Private,
    )?;
    update_hook_json(
        &root.join(".codex/hooks.json"),
        HookCommandStyle::PortableBrainRoot,
        HookLayout::Private,
    )?;
    Ok(())
}

/// Apply the reverse `down` transition to one already-verified workspace root
/// (crossing 0.121.0 back to the pre-M1 legacy layout).
pub(in crate::startup_migration) fn apply_down(root: &Path) -> Result<()> {
    let hooks_dir = root.join(".brain/hooks");
    fs::create_dir_all(&hooks_dir)?;
    for asset in &SHARED_ASSETS {
        atomic_write(
            &hooks_dir.join(asset.name),
            asset.m1_baseline,
            asset.executable,
        )?;
    }
    let legacy_plugins_dir = root.join(".opencode/plugins");
    fs::create_dir_all(&legacy_plugins_dir)?;
    atomic_write(
        &legacy_plugins_dir.join("brain.js"),
        OPENCODE_M1_BASELINE,
        false,
    )?;
    update_hook_json(
        &root.join(".claude/settings.json"),
        HookCommandStyle::ClaudeProjectDir,
        HookLayout::Legacy,
    )?;
    update_hook_json(
        &root.join(".codex/hooks.json"),
        HookCommandStyle::PortableBrainRoot,
        HookLayout::Legacy,
    )?;
    let new_plugin = hooks_dir.join("opencode_brain_plugin.js");
    if new_plugin.exists() && is_released_opencode_plugin(&fs::read(&new_plugin)?) {
        fs::remove_file(&new_plugin)?;
    }
    Ok(())
}

fn reject_symlink(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            bail!(
                "refusing symlinked managed lifecycle path {}; replace with a real file or directory before retrying",
                path.display()
            );
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn read_regular_confined_file(path: &Path) -> Result<Vec<u8>> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK | nix::libc::O_CLOEXEC)
        .open(path)
        .with_context(|| format!("open managed file {}", path.display()))?;
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        bail!("refusing non-regular managed file {}", path.display());
    }
    if meta.nlink() != 1 {
        bail!("refusing hardlinked managed file {}", path.display());
    }
    if let Some(parent) = path.parent()
        && let Ok(parent_meta) = fs::metadata(parent)
        && meta.uid() != parent_meta.uid()
    {
        bail!("refusing managed file not owned by workspace owner {}", path.display());
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn is_recognized_bytes(
    bytes: &[u8],
    m1_baseline: &[u8],
    m2_predecessor: &[u8],
    current: &[u8],
    prior_sha256: &[&str],
) -> bool {
    if bytes == m1_baseline || bytes == m2_predecessor || bytes == current {
        return true;
    }
    if prior_sha256.is_empty() {
        return false;
    }
    let digest = format!("{:x}", Sha256::digest(bytes));
    prior_sha256.contains(&digest.as_str())
}

fn verify_recognized_file(
    path: &Path,
    m1_baseline: &[u8],
    m2_predecessor: &[u8],
    current: &[u8],
    prior_sha256: &[&str],
) -> Result<()> {
    reject_symlink(path)?;
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
        Ok(_) => {}
    }
    let bytes = read_regular_confined_file(path)?;
    if is_recognized_bytes(&bytes, m1_baseline, m2_predecessor, current, prior_sha256) {
        Ok(())
    } else {
        bail!(
            "refusing to overwrite modified managed file {}; back it up or run `brain tasks doctor -w <workspace>` for repair guidance",
            path.display()
        )
    }
}

fn update_hook_json(path: &Path, style: HookCommandStyle, layout: HookLayout) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut doc = if path.exists() {
        let bytes = fs::read(path)?;
        serde_json::from_slice::<Value>(&bytes)?
    } else {
        serde_json::json!({})
    };
    replace_managed_event_commands(&mut doc, style, layout)?;
    let mut rendered = serde_json::to_string_pretty(&doc)?;
    rendered.push('\n');
    atomic_write(path, rendered.as_bytes(), false)
}

fn replace_managed_event_commands(
    doc: &mut Value,
    style: HookCommandStyle,
    layout: HookLayout,
) -> Result<()> {
    let root_obj = doc
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("hook settings root is not a JSON object"))?;
    let hooks_val = root_obj
        .entry("hooks".to_owned())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    let hooks_obj = hooks_val
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("`hooks` field is not a JSON object"))?;

    for event in ManagedEvent::ALL {
        let target_cmd = render_hook_command(style, layout, event);
        let recognized = repair_managed_commands(style, event);
        let event_val = hooks_obj
            .entry(event.as_str().to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
        let groups = event_val
            .as_array_mut()
            .ok_or_else(|| anyhow::anyhow!("hook event `{}` is not an array", event.as_str()))?;
        let mut replaced = false;
        for group in groups.iter_mut() {
            if let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut) {
                for handler in handlers.iter_mut() {
                    if let Some(cmd) = handler.get("command").and_then(Value::as_str)
                        && (cmd == target_cmd || recognized.iter().any(|r| r == cmd))
                        && let Some(obj) = handler.as_object_mut()
                    {
                        obj.insert("command".to_owned(), Value::String(target_cmd.clone()));
                        replaced = true;
                    }
                }
            }
        }
        if !replaced {
            groups.push(serde_json::json!({
                "hooks": [{
                    "type": "command",
                    "command": target_cmd,
                }]
            }));
        }
    }
    Ok(())
}

pub(in crate::startup_migration) fn atomic_write(path: &Path, bytes: &[u8], executable: bool) -> Result<()> {
    let mode = if executable { 0o755 } else { 0o644 };
    if let Ok(existing_meta) = fs::symlink_metadata(path)
        && existing_meta.file_type().is_file()
        && (existing_meta.mode() & 0o777) == mode
        && fs::read(path).ok().as_deref() == Some(bytes)
    {
        return Ok(());
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("missing parent directory for {}", path.display()))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| anyhow::anyhow!("invalid file name for {}", path.display()))?;
    let tmp_name = format!(".{file_name}.brain-tmp-{}", uuid::Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp_path)?;
    file.write_all(bytes)?;
    file.sync_durably()?;
    drop(file);
    fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))?;
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_durably();
    }
    Ok(())
}
