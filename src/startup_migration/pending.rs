//! Installed-version metadata and deferred breaking-migration state.

use std::fmt::{Display, Formatter};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use brain_sync::durable::SyncDurably as _;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Exit code returned when ordinary CLI commands are blocked by unsettled
/// breaking migrations waiting for older running Brain processes (`EX_TEMPFAIL`).
pub const PENDING_MIGRATION_EXIT_CODE: i32 = 75;
/// Schema version written into `installed-version.json` and `pending.json`.
pub const METADATA_SCHEMA_VERSION: u32 = 1;

/// On-disk record of the Brain binary currently published in the install target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledVersion {
    pub schema_version: u32,
    pub version: String,
    pub compat_epoch: u32,
    pub binary_sha256: String,
}

/// On-disk marker recording breaking migrations deferred until incompatible processes exit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingMigration {
    pub schema_version: u32,
    pub from_version: String,
    pub to_version: String,
    pub from_epoch: u32,
    pub required_epoch: u32,
    /// Minimum runtime compatibility epoch authorized to settle this marker
    /// (D50 / M2-F5). Omitted on legacy epoch <= 2 markers; always emitted on
    /// epoch >= 3 deferrals so older binaries with `deny_unknown_fields` refuse
    /// and preserve `pending.json` instead of settling it prematurely.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_settler_epoch: Option<u32>,
    pub target_sha256: String,
    pub created_at: String,
}

/// Typed error raised when ordinary commands cannot settle pending breaking migrations yet.
#[derive(Debug, Clone)]
pub struct PendingMigrationBlockedError {
    pub to_version: String,
    pub blocking_labels: Vec<String>,
}

impl Display for PendingMigrationBlockedError {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Brain {} is installed with pending migrations waiting for older running Brain process(es) ({}). Restart open Brain TUIs (Ctrl+P -> \"Restart brain\") or run `brain killall`, then retry.",
            self.to_version,
            self.blocking_labels.join(", ")
        )
    }
}

impl std::error::Error for PendingMigrationBlockedError {}

/// Returns whether `error` is or wraps a [`PendingMigrationBlockedError`].
#[must_use]
pub fn is_pending_migration_blocked(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<PendingMigrationBlockedError>()
            .is_some()
    })
}

/// Path to the installed-version metadata file under `home`.
#[must_use]
pub fn installed_version_path(home: &Path) -> PathBuf {
    home.join(".cache/brain/installed-version.json")
}

/// Path to the deferred breaking-migration marker file under `home`.
#[must_use]
pub fn pending_migration_path(home: &Path) -> PathBuf {
    home.join(".cache/brain/migrations/pending.json")
}

/// Pure helper that preserves the earliest unmigrated `from_version`,
/// `from_epoch`, and `created_at` across chained live upgrades.
#[must_use]
pub fn build_pending_record(
    existing: Option<&PendingMigration>,
    from_version: &str,
    to_version: &str,
    from_epoch: u32,
    required_epoch: u32,
    target_sha256: &str,
    now_rfc3339: &str,
) -> PendingMigration {
    let min_settler = |eff_epoch: u32, prev_min: Option<u32>| -> Option<u32> {
        let floor = prev_min.unwrap_or(0).max(if eff_epoch >= 3 { eff_epoch } else { 0 });
        (floor > 0).then_some(floor)
    };
    existing.map_or_else(
        || PendingMigration {
            schema_version: METADATA_SCHEMA_VERSION,
            from_version: from_version.to_owned(),
            to_version: to_version.to_owned(),
            from_epoch,
            required_epoch,
            minimum_settler_epoch: min_settler(required_epoch, None),
            target_sha256: target_sha256.to_owned(),
            created_at: now_rfc3339.to_owned(),
        },
        |previous| {
            let eff_epoch = previous.required_epoch.max(required_epoch);
            PendingMigration {
                schema_version: METADATA_SCHEMA_VERSION,
                from_version: previous.from_version.clone(),
                to_version: to_version.to_owned(),
                from_epoch: previous.from_epoch,
                required_epoch: eff_epoch,
                minimum_settler_epoch: min_settler(eff_epoch, previous.minimum_settler_epoch),
                target_sha256: target_sha256.to_owned(),
                created_at: previous.created_at.clone(),
            }
        },
    )
}

/// Reads the published installed-version metadata under `home`, if present.
pub fn read_installed_version(home: &Path) -> Result<Option<InstalledVersion>> {
    read_owned_json(home, &installed_version_path(home))
}

/// Atomically writes the published installed-version metadata under `home`.
pub fn write_installed_version(home: &Path, record: &InstalledVersion) -> Result<()> {
    write_owned_json(home, &installed_version_path(home), record)
}

/// Reads the deferred breaking-migration marker under `home`, if present.
pub fn read_pending_migration(home: &Path) -> Result<Option<PendingMigration>> {
    read_owned_json(home, &pending_migration_path(home))
}

/// Non-throwing probe for whether a deferred breaking migration marker is
/// currently present under the active `HOME`.
#[must_use]
pub fn has_pending_migration() -> bool {
    super::home_dir()
        .ok()
        .and_then(|home| read_pending_migration(&home).ok())
        .flatten()
        .is_some()
}

/// Atomically writes the deferred breaking-migration marker under `home`.
pub fn write_pending_migration(home: &Path, record: &PendingMigration) -> Result<()> {
    write_owned_json(home, &pending_migration_path(home), record)
}

/// Removes the deferred breaking-migration marker under `home` if it exists.
pub fn remove_pending_migration(home: &Path) -> Result<()> {
    let path = pending_migration_path(home);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

fn read_owned_json<T: serde::de::DeserializeOwned>(home: &Path, path: &Path) -> Result<Option<T>> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("inspecting {}", path.display())),
    };
    ensure!(
        metadata.is_file() && metadata.uid() == fs::metadata(home)?.uid(),
        "unsafe Brain metadata file {}",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed =
        serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(parsed))
}

fn write_owned_json<T: Serialize>(home: &Path, path: &Path, value: &T) -> Result<()> {
    let parent = path.parent().context("metadata path has no parent")?;
    crate::skills::install_transaction::prepare_cache_directory(&home.join(".cache/brain"))?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("securing {}", parent.display()))?;
    let temp = parent.join(format!(".tmp-{}", Uuid::new_v4()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(nix::libc::O_NOFOLLOW)
        .open(&temp)
        .with_context(|| format!("creating {}", temp.display()))?;
    let bytes = serde_json::to_vec(value).context("serializing Brain metadata")?;
    let write_result = (|| -> Result<()> {
        file.write_all(&bytes)?;
        file.sync_durably()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_version_round_trips_atomically_with_owner_only_permissions() {
        let temp_home = tempfile::tempdir().unwrap();
        assert_eq!(read_installed_version(temp_home.path()).unwrap(), None);

        let record = InstalledVersion {
            schema_version: METADATA_SCHEMA_VERSION,
            version: "0.114.0".to_owned(),
            compat_epoch: 1,
            binary_sha256: "a".repeat(64),
        };
        write_installed_version(temp_home.path(), &record).unwrap();
        assert_eq!(
            read_installed_version(temp_home.path()).unwrap().as_ref(),
            Some(&record)
        );
        let mode = fs::symlink_metadata(installed_version_path(temp_home.path()))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn chained_pending_record_preserves_earliest_from_version_and_max_epoch() {
        let first = build_pending_record(
            None,
            "0.114.0",
            "0.115.0",
            1,
            2,
            &"b".repeat(64),
            "2026-12-09T10:00:00Z",
        );
        let second = build_pending_record(
            Some(&first),
            "0.115.0",
            "0.116.0",
            2,
            2,
            &"c".repeat(64),
            "2026-12-10T10:00:00Z",
        );
        assert_eq!(second.from_version, "0.114.0");
        assert_eq!(second.from_epoch, 1);
        assert_eq!(second.to_version, "0.116.0");
        assert_eq!(second.required_epoch, 2);
        assert_eq!(second.target_sha256, "c".repeat(64));
        assert_eq!(second.created_at, "2026-12-09T10:00:00Z");

        let temp_home = tempfile::tempdir().unwrap();
        write_pending_migration(temp_home.path(), &second).unwrap();
        assert_eq!(
            read_pending_migration(temp_home.path()).unwrap().as_ref(),
            Some(&second)
        );
        remove_pending_migration(temp_home.path()).unwrap();
        assert_eq!(read_pending_migration(temp_home.path()).unwrap(), None);
    }

    #[test]
    fn pending_migration_blocked_error_is_typed_and_actionable() {
        let error = anyhow::Error::new(PendingMigrationBlockedError {
            to_version: "0.115.0".to_owned(),
            blocking_labels: vec!["TUI brain (pid 42)".to_owned()],
        });
        assert!(is_pending_migration_blocked(&error));
        let text = error.to_string();
        assert!(text.contains("0.115.0"), "{text}");
        assert!(text.contains("TUI brain (pid 42)"), "{text}");
        assert!(text.contains("Restart brain"), "{text}");
        assert!(text.contains("brain killall"), "{text}");
    }
}
