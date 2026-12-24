//! Non-blocking detection and formatting of live Brain binary updates.

use std::path::Path;

use crate::startup_migration::pending::{
    InstalledVersion, PendingMigration, read_installed_version, read_pending_migration,
};

/// Live update detected on disk relative to the running TUI binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AvailableUpdate {
    pub(crate) installed_version: String,
    pub(crate) migration_pending: bool,
}

/// Purely compares `running_version` against on-disk installed and pending metadata.
#[must_use]
pub(crate) fn detect_available_update(
    running_version: &str,
    installed: Option<&InstalledVersion>,
    pending: Option<&PendingMigration>,
) -> Option<AvailableUpdate> {
    if let Some(pending) = pending {
        return Some(AvailableUpdate {
            installed_version: pending.to_version.clone(),
            migration_pending: true,
        });
    }
    if let Some(installed) = installed
        && installed.version != running_version
    {
        return Some(AvailableUpdate {
            installed_version: installed.version.clone(),
            migration_pending: false,
        });
    }
    None
}

/// Formats the one-line bottom notice strip shown when a newer binary is installed.
#[must_use]
pub(crate) fn format_update_strip(update: &AvailableUpdate) -> String {
    if update.migration_pending {
        format!(
            " ⚠ Restart required for v{} (migrations pending) · Ctrl+P -> Restart brain",
            update.installed_version
        )
    } else {
        format!(
            " Update ready: v{} · Ctrl+P -> Restart brain",
            update.installed_version
        )
    }
}

/// Formats the command-palette row label for `RestartBrain` given any detected update.
#[must_use]
pub(crate) fn format_restart_palette_label(update: Option<&AvailableUpdate>) -> String {
    match update {
        Some(update) if update.migration_pending => format!(
            "Restart brain (apply pending v{} migrations)",
            update.installed_version
        ),
        Some(update) => format!("Restart brain (update to v{})", update.installed_version),
        None => "Restart brain".to_owned(),
    }
}

/// Probes `home` for installed-version and pending-migration metadata without throwing.
#[must_use]
pub(crate) fn probe_available_update_at(
    home: &Path,
    running_version: &str,
) -> Option<AvailableUpdate> {
    let installed = read_installed_version(home).ok().flatten();
    let pending = read_pending_migration(home).ok().flatten();
    detect_available_update(running_version, installed.as_ref(), pending.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup_migration::pending::METADATA_SCHEMA_VERSION;

    fn installed(version: &str) -> InstalledVersion {
        InstalledVersion {
            schema_version: METADATA_SCHEMA_VERSION,
            version: version.to_owned(),
            compat_epoch: 1,
            binary_sha256: "a".repeat(64),
        }
    }

    fn pending(to_version: &str) -> PendingMigration {
        PendingMigration {
            schema_version: METADATA_SCHEMA_VERSION,
            from_version: "0.114.0".to_owned(),
            to_version: to_version.to_owned(),
            from_epoch: 1,
            required_epoch: 2,
            minimum_settler_epoch: None,
            target_sha256: "b".repeat(64),
            created_at: "2026-12-09T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn detect_returns_none_when_running_matches_installed_and_no_pending() {
        assert_eq!(
            detect_available_update("0.114.0", Some(&installed("0.114.0")), None),
            None
        );
        assert_eq!(detect_available_update("0.114.0", None, None), None);
    }

    #[test]
    fn detect_returns_compatible_update_when_installed_version_differs() {
        assert_eq!(
            detect_available_update("0.114.0", Some(&installed("0.114.1")), None),
            Some(AvailableUpdate {
                installed_version: "0.114.1".to_owned(),
                migration_pending: false,
            })
        );
    }

    #[test]
    fn detect_prefers_pending_migration_flag_over_installed_version() {
        assert_eq!(
            detect_available_update(
                "0.114.0",
                Some(&installed("0.114.0")),
                Some(&pending("0.115.0")),
            ),
            Some(AvailableUpdate {
                installed_version: "0.115.0".to_owned(),
                migration_pending: true,
            })
        );
    }

    #[test]
    fn format_strip_and_palette_label_distinguish_compatible_vs_pending() {
        let compatible_update = AvailableUpdate {
            installed_version: "0.114.1".to_owned(),
            migration_pending: false,
        };
        let breaking_update = AvailableUpdate {
            installed_version: "0.115.0".to_owned(),
            migration_pending: true,
        };

        assert!(format_update_strip(&compatible_update).contains("Update ready: v0.114.1"));
        assert!(format_update_strip(&compatible_update).contains("Restart brain"));
        assert!(format_update_strip(&breaking_update).contains("Restart required for v0.115.0"));
        assert!(format_update_strip(&breaking_update).contains("migrations pending"));

        assert_eq!(format_restart_palette_label(None), "Restart brain");
        assert_eq!(
            format_restart_palette_label(Some(&compatible_update)),
            "Restart brain (update to v0.114.1)"
        );
        assert_eq!(
            format_restart_palette_label(Some(&breaking_update)),
            "Restart brain (apply pending v0.115.0 migrations)"
        );
    }
}
