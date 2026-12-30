//! Whether a start may write to the workspaces it is about to reconcile.
//!
//! A root must be a real directory of this user to be written, and only then.
//! Every command reconciles, also one that only reads, so a root that became a
//! link after Brain set it up stays usable until something in it is due.

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::prompt_free::transition;
use super::{capture_directory, lifecycle};

/// Verify every root before the first write to any of them, and return the
/// ones whose managed hooks or settings are to be installed.
pub(super) fn verify_ready_roots<'roots>(
    roots: &'roots [PathBuf],
    home: &Path,
    upgrades_registry: bool,
) -> Result<Vec<&'roots Path>> {
    let mut install = Vec::new();
    for root in roots {
        if let Some(risk) = Risk::of(root, home)? {
            if let Some(path) = pending_write(root, home)? {
                let name = path.strip_prefix(root).unwrap_or(&path);
                return Err(risk.refusal(root, &format!("write {}", name.display())));
            }
            if upgrades_registry {
                return Err(risk.refusal(root, "upgrade its workspace registry"));
            }
        } else if transition::verify_workspace(root)? {
            install.push(root.as_path());
        }
    }
    Ok(install)
}

/// The first file a migration would create or replace in `root`. Bundled skills
/// are not among them: their refresh comes later and refuses a link itself.
fn pending_write(root: &Path, home: &Path) -> Result<Option<PathBuf>> {
    if let Some(path) = transition::pending_writes(root)?.into_iter().next() {
        return Ok(Some(path));
    }
    Ok(crate::command::server::pending_agent_hook(root, home)?
        .or_else(|| lifecycle::pending_shim(root))
        .or_else(|| capture_directory::missing(root)))
}

/// What a downgrade needs a root for.
pub(super) const RESTORE_HOOKS: &str = "restore the previous hooks";

pub(super) fn verify_safe_workspace_root(root: &Path, home: &Path, need: &str) -> Result<()> {
    Risk::of(root, home)?.map_or(Ok(()), |risk| Err(risk.refusal(root, need)))
}

/// Why a write below a root could land somewhere it should not.
enum Risk {
    NotADirectory,
    AnotherOwner,
}

impl Risk {
    fn of(root: &Path, home: &Path) -> Result<Option<Self>> {
        let meta = fs::symlink_metadata(root)
            .with_context(|| format!("inspect workspace root {}", root.display()))?;
        if !meta.is_dir() {
            return Ok(Some(Self::NotADirectory));
        }
        let expected_uid = fs::metadata(home)
            .with_context(|| format!("inspect home directory {}", home.display()))?
            .uid();
        Ok((meta.uid() != expected_uid).then_some(Self::AnotherOwner))
    }

    fn refusal(&self, root: &Path, need: &str) -> anyhow::Error {
        let root = root.display();
        match self {
            Self::NotADirectory => anyhow::anyhow!(
                "refusing unsafe workspace root (symlink or non-directory): {root}\n\
                 Brain has to {need}. Put the real directory at this path, then try again."
            ),
            Self::AnotherOwner => anyhow::anyhow!(
                "refusing workspace root not owned by current user: {root}\n\
                 Brain has to {need}. Make yourself the owner, then try again."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_users_root_is_refused_for_a_write_and_named_with_it() {
        let root = tempfile::tempdir().unwrap();
        // No test runs as the owner of `/`.
        let system = Path::new("/");

        let refusal = verify_ready_roots(&[root.path().to_path_buf()], system, false)
            .unwrap_err()
            .to_string();

        assert!(refusal.contains("not owned by current user"), "{refusal}");
        assert!(
            refusal.contains("write .brain/hooks/agent_session_start_hook.py"),
            "{refusal}"
        );
        assert!(fs::read_dir(root.path()).unwrap().next().is_none());
    }
}
