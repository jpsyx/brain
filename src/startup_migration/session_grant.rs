//! Reversible 0.122.0 M2 session-grant bridge and registry v4 <-> v5 migration
//! (Task 9 + D49 + D52 + D53).
//!
//! Ordering invariants:
//! - `up`: validate the active registry (refusing symlinks, malformed records,
//!   and future schemas) and ALL targeted workspace roots FIRST (zero writes on
//!   error). Next, publish the old-refused transition barrier by upgrading
//!   `env.json` to schema v5 (including hoisting any v2/v3 machine-global env
//!   values and preserving compatible unknown fields) inside a locked private
//!   `RegistryStore` transaction BEFORE mutating the first workspace hook.
//!   Finally, install M2 grant-aware bridges in every validated root.
//! - `down`: validate the active registry and ALL targeted workspace roots FIRST
//!   (refusing unavailable affected roots), restore exact M1 (`assets/m2/*`)
//!   bridges in every root FIRST while schema v5 still blocks stray old clients,
//!   THEN atomically downgrade `env.json` from schema v5 back to schema v4
//!   (preserving compatible unknown fields) inside a locked private
//!   `RegistryStore` transaction LAST.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use brain_sync::durable::SyncDurably as _;
use serde_json::Value;

use crate::workspace::{MachineRegistry, RegistryError, RegistryStore};

use super::prompt_free::transition;

/// Validate the active registry and ALL targeted roots, then publish schema v5
/// as a durable old-refused transition barrier BEFORE any earlier migration or
/// reconciliation step writes a single M2 hook.
pub(super) fn preflight_and_publish_v5_barrier(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let Some(roots) = validate_registry_and_roots(&store, home, true)? else {
        return Ok(());
    };
    // Epochs four and five share schema v5. Even a current registry needs
    // this check before lifecycle reconciliation can replace an edited hook.
    let needs_registry_upgrade = registry_needs_v5_upgrade(&store)?;
    verify_ready_roots(&roots, home)?;
    if needs_registry_upgrade {
        upgrade_registry_in_transaction(&store)?;
    }
    Ok(())
}

/// Upgrade all ready registered workspaces under `home` to the M2 grant-aware
/// bridges and publish registry schema v5 before mutating the first hook.
pub(super) fn up(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let Some(roots) = validate_registry_and_roots(&store, home, true)? else {
        return Ok(());
    };
    let needs_registry_upgrade = registry_needs_v5_upgrade(&store)?;
    if !needs_registry_upgrade && roots.iter().all(|root| workspace_hooks_already_current(root)) {
        return Ok(());
    }
    verify_ready_roots(&roots, home)?;
    // D52 durable old-refused barrier FIRST: once schema v5 is committed,
    // any interrupted prefix before all hooks finish is fenced from M1 clients.
    if needs_registry_upgrade {
        upgrade_registry_in_transaction(&store)?;
    }
    for root in &roots {
        transition::apply_up(root)?;
    }
    Ok(())
}

/// Read a regular, non-symlink file via `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`
/// with a strict size cap so FIFOs or symlinks never block or escape.
pub(super) fn read_confined_regular_bytes(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(
            (nix::fcntl::OFlag::O_NOFOLLOW
                | nix::fcntl::OFlag::O_NONBLOCK
                | nix::fcntl::OFlag::O_CLOEXEC)
                .bits(),
        )
        .open(path)
        .with_context(|| format!("open regular file {}", path.display()))?;
    let meta = file
        .metadata()
        .with_context(|| format!("inspect file {}", path.display()))?;
    ensure!(
        meta.file_type().is_file(),
        "refusing non-regular file {}",
        path.display()
    );
    let max_u64 = u64::try_from(max_bytes).unwrap_or(u64::MAX);
    ensure!(
        meta.len() <= max_u64,
        "refusing oversized file {}",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(max_u64.saturating_add(1))
        .read_to_end(&mut bytes)
        .with_context(|| format!("read regular file {}", path.display()))?;
    ensure!(
        bytes.len() <= max_bytes,
        "refusing oversized file {}",
        path.display()
    );
    Ok(bytes)
}

fn registry_needs_v5_upgrade(store: &RegistryStore) -> Result<bool> {
    let path = store.path();
    let bytes = read_confined_regular_bytes(path, 4 * 1024 * 1024)?;
    let doc: Value =
        serde_json::from_slice(&bytes).with_context(|| format!("parse registry {}", path.display()))?;
    Ok(crate::workspace::registry::upgrade_registry_to_current(&doc).is_some())
}

pub(super) fn workspace_hooks_already_current(root: &Path) -> bool {
    const CURRENT_SCRIPTS: [(&str, &[u8]); 4] = [
        (
            "agent_session_start_hook.py",
            include_bytes!("../../scripts/agent_session_start_hook.py"),
        ),
        (
            "agent_session_stop_hook.py",
            include_bytes!("../../scripts/agent_session_stop_hook.py"),
        ),
        (
            "receiver_observation_bridge.py",
            include_bytes!("../../scripts/receiver_observation_bridge.py"),
        ),
        (
            "pi_brain_extension.ts",
            include_bytes!("../../scripts/pi_brain_extension.ts"),
        ),
    ];
    let hooks = root.join(".brain/hooks");
    CURRENT_SCRIPTS.iter().all(|(name, expected)| {
        read_confined_regular_bytes(&hooks.join(name), 256 * 1024)
            .is_ok_and(|bytes| bytes == *expected)
    })
}

/// Downgrade all affected registered workspaces under `home` back to exact M1
/// bridges FIRST (while schema v5 still fences stray old clients), then
/// downgrade `env.json` from schema v5 to schema v4 LAST.
pub(super) fn down(home: &Path) -> Result<()> {
    let store = super::active_registry_store(home);
    let Some(roots) = validate_registry_and_roots(&store, home, false)? else {
        return Ok(());
    };
    for root in &roots {
        verify_safe_workspace_root(root, home)?;
        transition::verify_workspace_for_downgrade(root)?;
    }
    for root in &roots {
        transition::apply_down_to_m1(root)?;
    }
    downgrade_registry_in_transaction(&store)?;
    Ok(())
}

pub(super) fn validate_registry_and_roots(
    store: &RegistryStore,
    home: &Path,
    skip_awaiting_first_contact: bool,
) -> Result<Option<Vec<PathBuf>>> {
    let path = store.path();
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.file_type().is_file(),
                "refusing unsafe non-regular workspace registry {}",
                path.display()
            );
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(error).with_context(|| format!("inspect registry {}", path.display()));
        }
    }
    // Defer cleanly for pre-v2 flat legacy env.json until workspace bootstrap
    // upgrades it; fail closed on malformed JSON or invalid versioned registries.
    let raw_bytes = fs::read(path).with_context(|| format!("read registry {}", path.display()))?;
    let raw_doc: Value = serde_json::from_slice(&raw_bytes)
        .with_context(|| format!("parse registry {}", path.display()))?;
    if raw_doc
        .as_object()
        .is_some_and(|obj| !obj.contains_key("schema_version") && !obj.contains_key("workspaces"))
    {
        return Ok(None);
    }
    // Strict full-registry validation (schema <= 5, valid UUIDs, valid roots, no malformed entries).
    let registry = match RegistryStore::load_readable(path) {
        Ok(registry) => registry,
        Err(RegistryError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        }) => return Ok(None),
        Err(error) => {
            return Err(anyhow::anyhow!(
                "invalid workspace registry {}: {error}",
                path.display()
            ));
        }
    };
    let mut roots = BTreeSet::new();
    for record in registry.workspaces.values() {
        let sync_state =
            crate::workspace::WorkspacePaths::new(home, record.workspace_id).sync_v2_dir();
        if skip_awaiting_first_contact
            && crate::sync::v2::contact::awaiting_record(record, &sync_state)
        {
            continue;
        }
        match fs::symlink_metadata(&record.root) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if skip_awaiting_first_contact {
                    continue;
                }
                anyhow::bail!(
                    "cannot safely downgrade unavailable workspace root {}",
                    record.root.display()
                );
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("inspect workspace root {}", record.root.display())
                });
            }
            Ok(_) => {}
        }
        roots.insert(record.root.clone());
    }
    Ok(Some(roots.into_iter().collect()))
}

pub(super) fn verify_ready_roots(roots: &[PathBuf], home: &Path) -> Result<()> {
    for root in roots {
        verify_safe_workspace_root(root, home)?;
        transition::verify_workspace(root)?;
    }
    Ok(())
}

pub(super) fn verify_safe_workspace_root(root: &Path, home: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(root)
        .with_context(|| format!("inspect workspace root {}", root.display()))?;
    ensure!(
        !meta.file_type().is_symlink() && meta.file_type().is_dir(),
        "refusing unsafe workspace root (symlink or non-directory): {}",
        root.display()
    );
    let expected_uid = fs::metadata(home)
        .with_context(|| format!("inspect home directory {}", home.display()))?
        .uid();
    ensure!(
        meta.uid() == expected_uid,
        "refusing workspace root not owned by current user: {}",
        root.display()
    );
    Ok(())
}

fn upgrade_registry_in_transaction(store: &RegistryStore) -> Result<()> {
    let path = store.path();
    let preview_bytes =
        fs::read(path).with_context(|| format!("read registry {}", path.display()))?;
    let preview_doc: Value = serde_json::from_slice(&preview_bytes)
        .with_context(|| format!("parse registry {}", path.display()))?;
    if crate::workspace::registry::upgrade_registry_to_current(&preview_doc).is_none() {
        return Ok(());
    }
    store.transaction(|_| -> Result<()> {
        let path = store.path();
        let meta = fs::symlink_metadata(path)
            .with_context(|| format!("inspect registry {}", path.display()))?;
        ensure!(
            meta.file_type().is_file(),
            "refusing unsafe non-regular workspace registry {}",
            path.display()
        );
        // Re-validate strictly under lock before transforming raw JSON.
        let _validated = RegistryStore::load_readable(path)
            .with_context(|| format!("validate registry {}", path.display()))?;
        let bytes =
            fs::read(path).with_context(|| format!("read registry {}", path.display()))?;
        let doc: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("parse registry {}", path.display()))?;
        if let Some(upgraded) = crate::workspace::registry::upgrade_registry_to_current(&doc) {
            // Confirm upgraded JSON is a valid v5 MachineRegistry before persisting.
            let _checked: MachineRegistry = serde_json::from_value(upgraded.clone())
                .context("upgraded v5 registry failed schema validation")?;
            backup_registry_bytes(path, &bytes)
                .with_context(|| format!("back up registry {}", path.display()))?;
            RegistryStore::save_raw_value_atomic(path, &upgraded)
                .with_context(|| format!("persist upgraded registry {}", path.display()))?;
        }
        Ok(())
    })
}

fn backup_registry_bytes(env_path: &Path, body: &[u8]) -> Result<()> {
    use std::io::Write as _;
    let base = format!(
        "{}.legacy-backup",
        env_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("env.json")
    );
    for suffix in 0_u64.. {
        let name = if suffix == 0 {
            base.clone()
        } else {
            format!("{base}.{suffix}")
        };
        let backup_path = env_path.with_file_name(name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = match options.open(&backup_path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        };
        if let Err(error) = file.write_all(body).and_then(|()| file.sync_durably()) {
            let _ = fs::remove_file(&backup_path);
            return Err(error.into());
        }
        return Ok(());
    }
    unreachable!("u64 backup suffixes cannot be exhausted")
}

fn downgrade_registry_in_transaction(store: &RegistryStore) -> Result<()> {
    let path = store.path();
    let preview_bytes =
        fs::read(path).with_context(|| format!("read registry {}", path.display()))?;
    let preview_doc: Value = serde_json::from_slice(&preview_bytes)
        .with_context(|| format!("parse registry {}", path.display()))?;
    if crate::workspace::registry::downgrade_registry_to_v4(&preview_doc).is_none() {
        return Ok(());
    }
    store.transaction(|_| -> Result<()> {
        let path = store.path();
        let meta = fs::symlink_metadata(path)
            .with_context(|| format!("inspect registry {}", path.display()))?;
        ensure!(
            meta.file_type().is_file(),
            "refusing unsafe non-regular workspace registry {}",
            path.display()
        );
        let _validated = RegistryStore::load_readable(path)
            .with_context(|| format!("validate registry {}", path.display()))?;
        let bytes =
            fs::read(path).with_context(|| format!("read registry {}", path.display()))?;
        let doc: Value = serde_json::from_slice(&bytes)
            .with_context(|| format!("parse registry {}", path.display()))?;
        if let Some(downgraded) = crate::workspace::registry::downgrade_registry_to_v4(&doc) {
            // Confirm downgraded JSON still round-trips cleanly back to current schema.
            let round_trip = crate::workspace::registry::upgrade_registry_to_current(&downgraded)
                .context("downgraded v4 registry failed round-trip check")?;
            let _checked: MachineRegistry = serde_json::from_value(round_trip)
                .context("downgraded v4 registry failed schema validation")?;
            RegistryStore::save_raw_value_atomic(path, &downgraded)
                .with_context(|| format!("persist downgraded registry {}", path.display()))?;
        }
        Ok(())
    })
}
