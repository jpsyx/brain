//! Reversible migration for live Brain updates (0.114.0).

use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result};

pub(super) fn up(home: &Path) -> Result<()> {
    let _ = super::live::prepare_live_dir(home)?;
    Ok(())
}

pub(super) fn down(home: &Path) -> Result<()> {
    remove_file_if_present(&home.join(".cache/brain/startup.lock"))?;
    remove_file_if_present(&super::pending::installed_version_path(home))?;
    remove_file_if_present(&super::pending::pending_migration_path(home))?;
    let live = super::live::live_dir(home);
    match fs::remove_dir_all(&live) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", live.display())),
    }
}

fn remove_file_if_present(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup_migration::pending::{
        InstalledVersion, METADATA_SCHEMA_VERSION, build_pending_record, installed_version_path,
        pending_migration_path, write_installed_version, write_pending_migration,
    };

    #[test]
    fn up_creates_live_dir_and_down_cleans_all_live_update_artifacts() {
        let temp_home = tempfile::tempdir().unwrap();
        up(temp_home.path()).unwrap();
        assert!(super::super::live::live_dir(temp_home.path()).is_dir());

        let startup_lock = temp_home.path().join(".cache/brain/startup.lock");
        fs::write(&startup_lock, b"").unwrap();
        write_installed_version(
            temp_home.path(),
            &InstalledVersion {
                schema_version: METADATA_SCHEMA_VERSION,
                version: "0.114.0".to_owned(),
                compat_epoch: 1,
                binary_sha256: "a".repeat(64),
            },
        )
        .unwrap();
        write_pending_migration(
            temp_home.path(),
            &build_pending_record(
                None,
                "0.114.0",
                "0.115.0",
                1,
                2,
                &"b".repeat(64),
                "2026-12-09T00:00:00Z",
            ),
        )
        .unwrap();

        down(temp_home.path()).unwrap();
        assert!(!super::super::live::live_dir(temp_home.path()).exists());
        assert!(!startup_lock.exists());
        assert!(!installed_version_path(temp_home.path()).exists());
        assert!(!pending_migration_path(temp_home.path()).exists());
    }
}
