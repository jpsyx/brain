//! Reversible 0.121.0 prompt-free managed lifecycle installation migration.
//!
//! Verifies all targeted registered workspaces BEFORE mutating any workspace,
//! then atomically transitions managed scripts, hook commands, and OpenCode
//! plugin location between the frozen baseline and the prompt-free target.

pub(super) mod transition;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;

use crate::workspace::{RegistryError, RegistryStore};

/// Upgrade all ready registered workspaces under `home` to the prompt-free layout.
pub(super) fn up(home: &Path) -> Result<()> {
    let roots = collect_roots(home, true)?;
    for root in &roots {
        transition::verify_workspace(root)?;
    }
    for root in &roots {
        transition::apply_up(root)?;
    }
    Ok(())
}

/// Downgrade all affected registered workspaces under `home` back to the frozen baseline.
pub(super) fn down(home: &Path) -> Result<()> {
    let roots = collect_roots(home, false)?;
    for root in &roots {
        transition::verify_workspace(root)?;
    }
    for root in &roots {
        transition::apply_down(root)?;
    }
    Ok(())
}

fn collect_roots(home: &Path, skip_awaiting_first_contact: bool) -> Result<Vec<PathBuf>> {
    let env_path = home.join(".config/brain/env.json");
    let registry = match RegistryStore::load_readable(&env_path) {
        Ok(reg) => reg,
        Err(RegistryError::Io {
            kind: std::io::ErrorKind::NotFound,
            ..
        }) => return Ok(Vec::new()),
        Err(err) => return Err(anyhow::anyhow!("failed to read workspace registry: {err}")),
    };
    let mut roots = BTreeSet::new();
    for record in registry.workspaces.values() {
        if skip_awaiting_first_contact
            && crate::sync::v2::contact::awaiting_record(record, home)
        {
            continue;
        }
        if record.root.exists() || !skip_awaiting_first_contact {
            roots.insert(record.root.clone());
        }
    }
    Ok(roots.into_iter().collect())
}

#[cfg(test)]
mod tests;
