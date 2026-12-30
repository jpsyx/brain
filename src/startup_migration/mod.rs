//! Automatic, version-directed machine migrations.

pub(crate) mod brain_skills;
mod capture_directory;
pub mod compat;
mod destination;
pub mod invocation;
mod job_socket_cutover;
mod lifecycle;
pub mod live;
mod live_ownership;
mod live_updates;
mod manual_session;
mod opencode_removal;
pub mod pending;
mod pi_frontend;
mod prompt_free;
mod ready_roots;
mod receive;
mod receiver_delivery;
mod receiver_launch;
mod receiver_lifecycle_observation;
mod receiver_model;
mod receiver_notice_cutover;
mod receiver_observation;
mod receiver_recovery;
mod receiver_recovery_cleanup;
mod receiver_session_registration;
mod receiver_unavailable_notice;
mod runner;
mod session_grant;
mod setup;
mod skill_refresh;
mod sync_engine;
mod task_deletion_skills;
mod version;
pub(crate) use lifecycle::install_missing_workspace_hooks;
pub use skill_refresh::refresh_workspace_skills;

pub(crate) use runner::home_dir;
pub use runner::{
    recover_interrupted_pull, run_current, run_explicit, run_installer, settle_pending_if_needed,
};
pub(crate) use runner::{run_current_with_refresh, run_current_with_setup};
#[cfg(test)]
use runner::{runs_on_downgrade, runs_on_upgrade};

use std::path::Path;

use anyhow::Result;

use version::Version;

const LIFECYCLE_VERSION: Version = Version::new(0, 71, 0);
const RECEIVER_MODEL_VERSION: Version = Version::new(0, 72, 0);
const RECEIVER_LAUNCH_VERSION: Version = Version::new(0, 75, 0);
const RECEIVER_SESSION_REGISTRATION_VERSION: Version = Version::new(0, 75, 1);
const RECEIVER_OBSERVATION_VERSION: Version = Version::new(0, 80, 0);
const RECEIVER_LIFECYCLE_OBSERVATION_VERSION: Version = Version::new(0, 81, 0);
const RECEIVER_RECOVERY_VERSION: Version = Version::new(0, 84, 0);
const RECEIVER_RECOVERY_CLEANUP_VERSION: Version = Version::new(0, 84, 8);
const RECEIVER_UNAVAILABLE_NOTICE_VERSION: Version = Version::new(0, 84, 12);
const RECEIVER_DELIVERY_VERSION: Version = Version::new(0, 85, 0);
const RECEIVER_NOTICE_CUTOVER_VERSION: Version = Version::new(0, 86, 0);
const JOB_SOCKET_CUTOVER_VERSION: Version = Version::new(0, 86, 2);
const MANUAL_SESSION_VERSION: Version = Version::new(0, 87, 0);
const PI_FRONTEND_VERSION: Version = Version::new(0, 91, 0);
const CAPTURE_DIRECTORY_VERSION: Version = Version::new(0, 94, 0);
const TASK_DELETION_SKILLS_VERSION: Version = Version::new(0, 102, 25);
const BRAIN_SKILLS_VERSION: Version = Version::new(0, 106, 0);
const SYNC_ENGINE: Version = Version::new(0, 112, 0);
const LIVE_UPDATES_VERSION: Version = Version::new(0, 120, 0);
const PROMPT_FREE_VERSION: Version = Version::new(0, 121, 0);
const SESSION_GRANT_VERSION: Version = Version::new(0, 122, 0);
const OPENCODE_REMOVAL_VERSION: Version = Version::new(0, 124, 0);
const LIVE_OWNERSHIP_VERSION: Version = Version::new(0, 125, 0);
/// The first Brain that binds workspaces to the new sync engine (plan unit
/// M6.1). Genesis raises the legacy remote manifest's minimum to it.
pub const SYNC_ENGINE_VERSION: &str = "0.112.0";
const PRE_MIGRATION_VERSION: Version = Version::new(0, 70, 0);

struct Migration {
    introduced: Version,
    #[cfg_attr(not(test), allow(dead_code))]
    compat_epoch: u32,
    up: fn(&Path) -> Result<()>,
    down: fn(&Path) -> Result<()>,
}

const MIGRATIONS: [Migration; 23] = [
    Migration {
        introduced: LIFECYCLE_VERSION,
        compat_epoch: 1,
        up: lifecycle::up,
        down: lifecycle::down,
    },
    Migration {
        introduced: RECEIVER_MODEL_VERSION,
        compat_epoch: 1,
        up: receiver_model::up,
        down: receiver_model::down,
    },
    Migration {
        introduced: RECEIVER_LAUNCH_VERSION,
        compat_epoch: 1,
        up: receiver_launch::up,
        down: receiver_launch::down,
    },
    Migration {
        introduced: RECEIVER_SESSION_REGISTRATION_VERSION,
        compat_epoch: 1,
        up: receiver_session_registration::up,
        down: receiver_session_registration::down,
    },
    Migration {
        introduced: RECEIVER_OBSERVATION_VERSION,
        compat_epoch: 1,
        up: receiver_observation::up,
        down: receiver_observation::down,
    },
    Migration {
        introduced: RECEIVER_LIFECYCLE_OBSERVATION_VERSION,
        compat_epoch: 1,
        up: receiver_lifecycle_observation::up,
        down: receiver_lifecycle_observation::down,
    },
    Migration {
        introduced: RECEIVER_RECOVERY_VERSION,
        compat_epoch: 1,
        up: receiver_recovery::up,
        down: receiver_recovery::down,
    },
    Migration {
        introduced: RECEIVER_RECOVERY_CLEANUP_VERSION,
        compat_epoch: 1,
        up: receiver_recovery_cleanup::up,
        down: receiver_recovery_cleanup::down,
    },
    Migration {
        introduced: RECEIVER_UNAVAILABLE_NOTICE_VERSION,
        compat_epoch: 1,
        up: receiver_unavailable_notice::up,
        down: receiver_unavailable_notice::down,
    },
    Migration {
        introduced: RECEIVER_DELIVERY_VERSION,
        compat_epoch: 1,
        up: receiver_delivery::up,
        down: receiver_delivery::down,
    },
    Migration {
        introduced: RECEIVER_NOTICE_CUTOVER_VERSION,
        compat_epoch: 1,
        up: receiver_notice_cutover::up,
        down: receiver_notice_cutover::down,
    },
    Migration {
        introduced: JOB_SOCKET_CUTOVER_VERSION,
        compat_epoch: 1,
        up: job_socket_cutover::up,
        down: job_socket_cutover::down,
    },
    Migration {
        introduced: MANUAL_SESSION_VERSION,
        compat_epoch: 1,
        up: manual_session::up,
        down: manual_session::down,
    },
    Migration {
        introduced: PI_FRONTEND_VERSION,
        compat_epoch: 1,
        up: pi_frontend::up,
        down: pi_frontend::down,
    },
    Migration {
        introduced: CAPTURE_DIRECTORY_VERSION,
        compat_epoch: 1,
        up: capture_directory::up,
        down: capture_directory::down,
    },
    Migration {
        introduced: TASK_DELETION_SKILLS_VERSION,
        compat_epoch: 1,
        up: task_deletion_skills::up,
        down: task_deletion_skills::down,
    },
    Migration {
        introduced: BRAIN_SKILLS_VERSION,
        compat_epoch: 1,
        up: brain_skills::up,
        down: brain_skills::down,
    },
    Migration {
        introduced: SYNC_ENGINE,
        compat_epoch: 1,
        up: sync_engine::up,
        down: sync_engine::down,
    },
    Migration {
        introduced: LIVE_UPDATES_VERSION,
        compat_epoch: 1,
        up: live_updates::up,
        down: live_updates::down,
    },
    Migration {
        introduced: PROMPT_FREE_VERSION,
        compat_epoch: 2,
        up: prompt_free::up,
        down: prompt_free::down,
    },
    Migration {
        introduced: SESSION_GRANT_VERSION,
        compat_epoch: 3,
        up: session_grant::up,
        down: session_grant::down,
    },
    Migration {
        introduced: OPENCODE_REMOVAL_VERSION,
        compat_epoch: 4,
        up: opencode_removal::up,
        down: opencode_removal::down,
    },
    Migration {
        introduced: LIVE_OWNERSHIP_VERSION,
        compat_epoch: 5,
        up: live_ownership::up,
        down: live_ownership::down,
    },
];

/// Resolve the single active machine config directory for `home`.
///
/// When `home` matches the process's `HOME` environment variable (every real
/// invocation and subprocess test), honors `XDG_CONFIG_HOME` via
/// [`crate::paths::machine_config_dir_from`] with no fallback to `$HOME/.config`
/// if the XDG directory is absent. When `home` is a different injected directory
/// (in-process unit tests), stays strictly inside `home/.config/brain` so tests
/// never touch ambient personal state.
pub(super) fn machine_config_dir_for(home: &Path) -> std::path::PathBuf {
    let matches_ambient_home = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .is_some_and(|ambient| {
            ambient == home
                || ambient
                    .canonicalize()
                    .ok()
                    .zip(home.canonicalize().ok())
                    .is_some_and(|(a, h)| a == h)
        });
    let xdg = matches_ambient_home
        .then(|| {
            std::env::var("XDG_CONFIG_HOME")
                .ok()
                .filter(|value| !value.is_empty())
        })
        .flatten();
    crate::paths::machine_config_dir_from(xdg.as_deref(), home)
}

/// Resolve the single active workspace registry store for `home`.
pub(crate) fn active_registry_store(home: &Path) -> crate::workspace::RegistryStore {
    crate::workspace::RegistryStore::from_path(machine_config_dir_for(home).join("env.json"))
}

/// Highest compatibility epoch already applied at `recorded`.
#[must_use]
fn recorded_compat_epoch(recorded: Version) -> u32 {
    MIGRATIONS
        .iter()
        .filter(|migration| migration.introduced <= recorded)
        .map(|migration| migration.compat_epoch)
        .max()
        .unwrap_or(0)
}

/// Highest compatibility epoch required to migrate from `from` to `to`.
#[must_use]
fn required_compat_epoch(from: Version, to: Version) -> u32 {
    if from >= to {
        return 0;
    }
    MIGRATIONS
        .iter()
        .filter(|migration| migration.introduced > from && migration.introduced <= to)
        .map(|migration| migration.compat_epoch)
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_migration_epoch_is_within_runtime_compat_epoch() {
        let invalid: Vec<_> = MIGRATIONS
            .iter()
            .filter(|migration| migration.compat_epoch > compat::RUNTIME_COMPAT_EPOCH)
            .map(|migration| {
                format!(
                    "{} (epoch {})",
                    migration.introduced, migration.compat_epoch
                )
            })
            .collect();
        assert!(
            invalid.is_empty(),
            "migrations exceed RUNTIME_COMPAT_EPOCH {}: {}",
            compat::RUNTIME_COMPAT_EPOCH,
            invalid.join(", ")
        );
    }

    #[test]
    fn the_sync_engine_version_is_its_migration_boundary() {
        assert_eq!(Version::parse(SYNC_ENGINE_VERSION).unwrap(), SYNC_ENGINE);
        let before = Version::new(0, 111, 19);
        let up = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, before, SYNC_ENGINE))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();
        assert_eq!(up, vec![SYNC_ENGINE]);
    }

    #[test]
    fn cleanup_fence_boundary_is_exactly_adjacent_to_0847() {
        let before = Version::new(0, 84, 7);
        let cleanup = Version::new(0, 84, 8);
        let down = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_downgrade(migration.introduced, cleanup, before))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();
        let up = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, before, cleanup))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();

        assert_eq!(down, vec![RECEIVER_RECOVERY_CLEANUP_VERSION]);
        assert_eq!(up, vec![RECEIVER_RECOVERY_CLEANUP_VERSION]);
    }

    #[test]
    fn unavailable_notice_boundary_is_exactly_adjacent_to_08411() {
        let before = Version::new(0, 84, 11);
        let notice = Version::new(0, 84, 12);
        let down = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_downgrade(migration.introduced, notice, before))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();
        let up = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, before, notice))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();

        assert_eq!(down, vec![RECEIVER_UNAVAILABLE_NOTICE_VERSION]);
        assert_eq!(up, vec![RECEIVER_UNAVAILABLE_NOTICE_VERSION]);
    }

    #[test]
    fn durable_delivery_boundary_is_exactly_adjacent_to_08422() {
        let before = Version::new(0, 84, 22);
        let delivery = Version::new(0, 85, 0);
        let down = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_downgrade(migration.introduced, delivery, before))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();
        let up = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, before, delivery))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();

        assert_eq!(down, vec![RECEIVER_DELIVERY_VERSION]);
        assert_eq!(up, vec![RECEIVER_DELIVERY_VERSION]);
    }

    #[test]
    fn job_socket_cutover_boundary_is_exactly_adjacent_to_0861() {
        let before = Version::new(0, 86, 1);
        let cutover = Version::new(0, 86, 2);
        let down = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_downgrade(migration.introduced, cutover, before))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();
        let up = MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, before, cutover))
            .map(|migration| migration.introduced)
            .collect::<Vec<_>>();

        assert_eq!(down, vec![JOB_SOCKET_CUTOVER_VERSION]);
        assert_eq!(up, vec![JOB_SOCKET_CUTOVER_VERSION]);
    }
}
