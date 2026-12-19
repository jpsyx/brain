//! Reversible 0.122.0 M2 session-grant bridge and registry v4 <-> v5 migration
//! (Task 9 + D49).
//!
//! Ordering invariants:
//! - `up`: validate all targeted workspace roots FIRST, install M2 grant-aware
//!   bridges in every root, THEN atomically upgrade `env.json` to schema v5.
//! - `down`: validate all targeted workspace roots FIRST (refusing unavailable
//!   affected roots), restore exact M1 (`assets/m2/*`) bridges in every root
//!   FIRST while schema v5 still blocks stray old binaries, THEN atomically
//!   downgrade `env.json` from schema v5 back to schema v4 LAST.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde_json::Value;

use super::prompt_free::transition;

/// Upgrade all ready registered workspaces under `home` to the M2 grant-aware
/// bridges and publish registry schema v5.
pub(super) fn up(home: &Path) -> Result<()> {
    let env_path = registry_path_for(home);
    let Some((doc, roots)) = load_registry_and_roots(&env_path, home, true)? else {
        return Ok(());
    };
    for root in &roots {
        transition::verify_workspace(root)?;
    }
    for root in &roots {
        transition::apply_up(root)?;
    }
    if let Some(upgraded) = upgrade_json_to_v5(&doc) {
        atomic_write_json(&env_path, &upgraded)?;
    }
    Ok(())
}

/// Downgrade all affected registered workspaces under `home` back to exact M1
/// bridges FIRST, then downgrade `env.json` from schema v5 to schema v4 LAST.
pub(super) fn down(home: &Path) -> Result<()> {
    let env_path = registry_path_for(home);
    let Some((doc, roots)) = load_registry_and_roots(&env_path, home, false)? else {
        return Ok(());
    };
    for root in &roots {
        transition::verify_workspace(root)?;
    }
    for root in &roots {
        transition::apply_down_to_m1(root)?;
    }
    if let Some(downgraded) = crate::workspace::registry::downgrade_registry_to_v4(&doc) {
        atomic_write_json(&env_path, &downgraded)?;
    }
    Ok(())
}

fn registry_path_for(home: &Path) -> PathBuf {
    let home_default = home.join(".config/brain/env.json");
    if home_default.exists() {
        return home_default;
    }
    let real = crate::workspace::RegistryStore::real().path().to_path_buf();
    if real.exists() {
        return real;
    }
    home_default
}

fn load_registry_and_roots(
    env_path: &Path,
    home: &Path,
    skip_awaiting_first_contact: bool,
) -> Result<Option<(Value, Vec<PathBuf>)>> {
    let bytes = match fs::read(env_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("read registry {}", env_path.display()));
        }
    };
    let doc: Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("parse registry {}", env_path.display()))?;
    if let Some(version) = doc.get("schema_version").and_then(Value::as_u64)
        && version > u64::from(crate::workspace::REGISTRY_SCHEMA_VERSION)
    {
        anyhow::bail!(
            "unsupported workspace registry schema {version}; expected at most {}",
            crate::workspace::REGISTRY_SCHEMA_VERSION
        );
    }
    let mut roots = BTreeSet::new();
    if let Some(workspaces) = doc.get("workspaces").and_then(Value::as_object) {
        for entry in workspaces.values() {
            let Some(root_str) = entry.get("root").and_then(Value::as_str) else {
                continue;
            };
            let root = PathBuf::from(root_str);
            if skip_awaiting_first_contact && !root.exists() {
                continue;
            }
            // Respect awaiting-first-contact records on forward upgrade.
            if skip_awaiting_first_contact
                && let Ok(record) = serde_json::from_value::<crate::workspace::WorkspaceRecord>(
                    entry.clone(),
                )
                && crate::sync::v2::contact::awaiting_record(&record, home)
            {
                continue;
            }
            roots.insert(root);
        }
    }
    Ok(Some((doc, roots.into_iter().collect())))
}

fn upgrade_json_to_v5(doc: &Value) -> Option<Value> {
    let object = doc.as_object()?;
    let version = object.get("schema_version").and_then(Value::as_u64)?;
    if version >= u64::from(crate::workspace::REGISTRY_SCHEMA_VERSION) {
        return None;
    }
    if !matches!(version, 2..=4) {
        return None;
    }
    let mut upgraded = object.clone();
    upgraded.insert(
        "schema_version".to_owned(),
        Value::from(crate::workspace::REGISTRY_SCHEMA_VERSION),
    );
    Some(Value::Object(upgraded))
}

fn atomic_write_json(path: &Path, value: &Value) -> Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let mut rendered = serde_json::to_vec_pretty(value)?;
    rendered.push(b'\n');
    let tmp = parent.join(format!(
        ".env.json.tmp-{}",
        uuid::Uuid::new_v4()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags((nix::fcntl::OFlag::O_NOFOLLOW | nix::fcntl::OFlag::O_CLOEXEC).bits())
        .open(&tmp)
        .with_context(|| format!("create temporary registry {}", tmp.display()))?;
    let write_res = file.write_all(&rendered).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(error).with_context(|| format!("write temporary registry {}", tmp.display()));
    }
    fs::rename(&tmp, path)
        .with_context(|| format!("replace registry {} from {}", path.display(), tmp.display()))?;
    Ok(())
}
