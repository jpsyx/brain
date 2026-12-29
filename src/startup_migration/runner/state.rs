//! Home-directory lookup and atomic migration version-stamp persistence.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use brain_sync::durable::SyncDurably as _;

use super::super::version::Version;

/// Reads the current user's `HOME` directory path from the environment.
pub(crate) fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))
}

pub(in crate::startup_migration) fn state_path_for(home: &Path) -> PathBuf {
    crate::startup_migration::machine_config_dir_for(home).join("migrations/version")
}

pub(in crate::startup_migration) fn read_state(path: &Path) -> Result<Option<Version>> {
    match std::fs::read_to_string(path) {
        Ok(value) => Version::parse(value.trim()).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| format!("read migration state {}", path.display()))
        }
    }
}

/// Explicit handoffs require a durable stamp. Determine the actual change
/// under the invocation lock, before a migration can alter workspace state.
pub(super) fn explicit_write_needed(path: &Path, version: Version) -> Result<bool> {
    use std::os::unix::fs::MetadataExt as _;

    match std::fs::symlink_metadata(path) {
        Ok(meta) => {
            anyhow::ensure!(meta.is_file(), "invalid migration state {}", path.display());
            let expected = format!("{version}\n");
            if meta.mode() & 0o777 == 0o600
                && super::super::session_grant::read_confined_regular_bytes(path, expected.len())
                    .is_ok_and(|bytes| bytes == expected.as_bytes())
            {
                return Ok(false);
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("inspect migration state"),
    }
    super::super::destination::verify_replacement(path)
        .with_context(|| format!("cannot update migration state {}", path.display()))?;
    Ok(true)
}

pub(in crate::startup_migration) fn write_state(path: &Path, version: Version) -> Result<()> {
    // Ordinary startup tolerates a failed stamp, but must not strand a
    // temporary file whose inherited ACL would forbid cleanup.
    #[cfg(target_os = "macos")]
    super::super::destination::verify_replacement(path)?;
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)
        .with_context(|| format!("create migration state directory {}", parent.display()))?;
    let temporary = parent.join(format!(".version.tmp-{}", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temporary)
        .with_context(|| format!("create migration state {}", temporary.display()))?;
    let result = (|| {
        writeln!(file, "{version}")
            .with_context(|| format!("write migration state {}", temporary.display()))?;
        file.sync_durably()
            .with_context(|| format!("sync migration state {}", temporary.display()))?;
        drop(file);
        std::fs::rename(&temporary, path).with_context(|| {
            format!(
                "replace migration state {} from {}",
                path.display(),
                temporary.display()
            )
        })?;
        Ok(())
    })();
    if result.is_err()
        && let Err(error) = std::fs::remove_file(&temporary)
        && error.kind() != std::io::ErrorKind::NotFound
    {
        crate::logging::log(format!(
            "startup migration: removing the temporary version stamp {} failed: {error}",
            temporary.display()
        ));
    }
    result
}
