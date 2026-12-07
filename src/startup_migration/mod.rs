//! Automatic, version-directed machine migrations.

pub(crate) mod brain_skills;
mod capture_directory;
pub mod invocation;
mod job_socket_cutover;
mod lifecycle;
mod manual_session;
mod pi_frontend;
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
mod setup;
mod skill_refresh;
mod sync_engine;
mod task_deletion_skills;
mod version;
pub(crate) use lifecycle::install_missing_workspace_hooks;
pub use skill_refresh::refresh_workspace_skills;

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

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
/// The first Brain that binds workspaces to the new sync engine (plan unit
/// M6.1). Genesis raises the legacy remote manifest's minimum to it.
pub const SYNC_ENGINE_VERSION: &str = "0.112.0";
const PRE_MIGRATION_VERSION: Version = Version::new(0, 70, 0);

struct Migration {
    introduced: Version,
    up: fn(&Path) -> Result<()>,
    down: fn(&Path) -> Result<()>,
}

const MIGRATIONS: [Migration; 18] = [
    Migration {
        introduced: LIFECYCLE_VERSION,
        up: lifecycle::up,
        down: lifecycle::down,
    },
    Migration {
        introduced: RECEIVER_MODEL_VERSION,
        up: receiver_model::up,
        down: receiver_model::down,
    },
    Migration {
        introduced: RECEIVER_LAUNCH_VERSION,
        up: receiver_launch::up,
        down: receiver_launch::down,
    },
    Migration {
        introduced: RECEIVER_SESSION_REGISTRATION_VERSION,
        up: receiver_session_registration::up,
        down: receiver_session_registration::down,
    },
    Migration {
        introduced: RECEIVER_OBSERVATION_VERSION,
        up: receiver_observation::up,
        down: receiver_observation::down,
    },
    Migration {
        introduced: RECEIVER_LIFECYCLE_OBSERVATION_VERSION,
        up: receiver_lifecycle_observation::up,
        down: receiver_lifecycle_observation::down,
    },
    Migration {
        introduced: RECEIVER_RECOVERY_VERSION,
        up: receiver_recovery::up,
        down: receiver_recovery::down,
    },
    Migration {
        introduced: RECEIVER_RECOVERY_CLEANUP_VERSION,
        up: receiver_recovery_cleanup::up,
        down: receiver_recovery_cleanup::down,
    },
    Migration {
        introduced: RECEIVER_UNAVAILABLE_NOTICE_VERSION,
        up: receiver_unavailable_notice::up,
        down: receiver_unavailable_notice::down,
    },
    Migration {
        introduced: RECEIVER_DELIVERY_VERSION,
        up: receiver_delivery::up,
        down: receiver_delivery::down,
    },
    Migration {
        introduced: RECEIVER_NOTICE_CUTOVER_VERSION,
        up: receiver_notice_cutover::up,
        down: receiver_notice_cutover::down,
    },
    Migration {
        introduced: JOB_SOCKET_CUTOVER_VERSION,
        up: job_socket_cutover::up,
        down: job_socket_cutover::down,
    },
    Migration {
        introduced: MANUAL_SESSION_VERSION,
        up: manual_session::up,
        down: manual_session::down,
    },
    Migration {
        introduced: PI_FRONTEND_VERSION,
        up: pi_frontend::up,
        down: pi_frontend::down,
    },
    Migration {
        introduced: CAPTURE_DIRECTORY_VERSION,
        up: capture_directory::up,
        down: capture_directory::down,
    },
    Migration {
        introduced: TASK_DELETION_SKILLS_VERSION,
        up: task_deletion_skills::up,
        down: task_deletion_skills::down,
    },
    Migration {
        introduced: BRAIN_SKILLS_VERSION,
        up: brain_skills::up,
        down: brain_skills::down,
    },
    Migration {
        introduced: SYNC_ENGINE,
        up: sync_engine::up,
        down: sync_engine::down,
    },
];

/// Reconcile every migration owned by this binary before ordinary dispatch.
pub fn run_current() -> Result<()> {
    run_current_with_refresh(&mut crate::skills::repair::RefreshAttempt::new(
        crate::skills::reconcile::RefreshMode::Compatibility,
    ))
}

/// Consume an explicit interrupted receive continuation after startup prerequisites.
pub fn recover_interrupted_pull(cli: &mut crate::cli::Cli) -> Result<bool> {
    receive::recover_pull(cli)
}

pub(crate) fn run_current_with_refresh(
    attempt: &mut crate::skills::repair::RefreshAttempt,
) -> Result<()> {
    run_current_prepared(attempt, None)
}

pub(crate) fn run_current_with_setup(prepare: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut attempt = crate::skills::repair::RefreshAttempt::new(
        crate::skills::reconcile::RefreshMode::Compatibility,
    );
    run_current_prepared(&mut attempt, Some(setup::Preparation::new(prepare)))
}

fn run_current_prepared(
    attempt: &mut crate::skills::repair::RefreshAttempt,
    mut preparation: Option<setup::Preparation<'_>>,
) -> Result<()> {
    let home = home_dir()?;
    let state_path = state_path();
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let recorded = read_state(&state_path).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: reading the version stamp {} failed: {error:#}",
            state_path.display()
        ));
    })?;
    crate::logging::log(format!(
        "startup migration: recorded version {recorded:?}, binary version {current}"
    ));
    let from = recorded.unwrap_or(PRE_MIGRATION_VERSION);
    if recorded.is_some_and(|version| version < BRAIN_SKILLS_VERSION) {
        attempt.capture_legacy_roots(&home, &crate::workspace::RegistryStore::real())?;
    }
    run_with_refresh(
        &home,
        from,
        current,
        true,
        Some(&mut *attempt),
        preparation.as_mut(),
    )?;
    if let Some(preparation) = preparation.as_mut()
        && preparation.pending()
    {
        preparation.run()?;
    }
    // A patch upgrade can omit the already-crossed managed migration entry.
    // Reuse this invocation's retained attempt before stamping or dispatch,
    // whether traversal reached that entry or setup required a preparation.
    task_deletion_skills::up_with_attempt(&home, Some(attempt))?;
    if recorded != Some(current) {
        // Reconciliation is idempotent, so an unwritable stamp only means the
        // next ordinary command will repeat it. Do not mask that command's own
        // diagnostics when its config path is intentionally read-only.
        if let Err(error) = write_state(&state_path, current) {
            crate::logging::log(format!(
                "startup migration: writing the version stamp {} failed: {error:#}; the next command repeats the reconciliation",
                state_path.display()
            ));
        } else {
            crate::logging::log(format!(
                "startup migration: stamped version {current} at {}",
                state_path.display()
            ));
        }
    }
    Ok(())
}

/// Validate the modern installer's downgrade handoff before any migration IO.
pub fn run_installer(args: &crate::cli::InternalMigrationArgs) -> Result<()> {
    let from = Version::parse(&args.from_version)?;
    let to = Version::parse(&args.to_version)?;
    anyhow::ensure!(
        args.installer_refresh_protocol
            .is_none_or(|protocol| protocol == 1),
        "unsupported installer refresh protocol"
    );
    anyhow::ensure!(
        !(from >= TASK_DELETION_SKILLS_VERSION && to < TASK_DELETION_SKILLS_VERSION)
            || args.installer_refresh_protocol == Some(1),
        "this historical installer cannot complete the required skill refresh; use /path/to/current/install.sh --target-source /path/to/target-source"
    );
    crate::logging::log(format!(
        "startup migration: installer handoff from {from} to {to}"
    ));
    sync_engine::stop_runners(&home_dir()?).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: stopping the sync runners for the installer handoff failed: {error:#}"
        ));
    })?;
    let _installation = invocation::Guard::exclusive().inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: taking the invocation lock failed: {error:#}"
        ));
    })?;
    run_explicit(&args.from_version, &args.to_version)
}

/// Run an installer-requested upgrade or downgrade without ordinary dispatch.
pub fn run_explicit(from: &str, to: &str) -> Result<()> {
    let home = home_dir()?;
    let from = Version::parse(from).context("parse installed Brain version")?;
    let to = Version::parse(to).context("parse target Brain version")?;
    let binary = Version::parse(env!("CARGO_PKG_VERSION"))?;
    anyhow::ensure!(
        from == binary || to == binary,
        "migration must start or end at this binary's version {binary}"
    );
    crate::logging::log(format!(
        "startup migration: explicit run from {from} to {to} (binary {binary})"
    ));
    run(&home, from, to, from == to).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: explicit run from {from} to {to} failed: {error:#}"
        ));
    })?;
    write_state(&state_path(), to).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: writing the version stamp after the explicit run failed: {error:#}"
        ));
    })
}

fn run(home: &Path, from: Version, to: Version, reconcile: bool) -> Result<()> {
    let mut attempt = crate::skills::repair::RefreshAttempt::new(
        crate::skills::reconcile::RefreshMode::Compatibility,
    );
    if from < BRAIN_SKILLS_VERSION {
        attempt.capture_legacy_roots(home, &crate::workspace::RegistryStore::real())?;
    }
    run_with_refresh(home, from, to, reconcile, Some(&mut attempt), None)?;
    if from <= to {
        task_deletion_skills::up_with_attempt(home, Some(&mut attempt))?;
    }
    Ok(())
}
/// Run one migration step, logging its version, direction, duration, and
/// outcome.
fn run_step(
    direction: &str,
    introduced: Version,
    step: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let started = std::time::Instant::now();
    crate::logging::log(format!(
        "startup migration: {direction} {introduced} starting"
    ));
    match step() {
        Ok(()) => {
            crate::logging::log(format!(
                "startup migration: {direction} {introduced} ok in {} ms",
                started.elapsed().as_millis()
            ));
            Ok(())
        }
        Err(error) => {
            crate::logging::log(format!(
                "startup migration: {direction} {introduced} failed after {} ms: {error:#}",
                started.elapsed().as_millis()
            ));
            Err(error)
        }
    }
}

fn run_with_refresh(
    home: &Path,
    from: Version,
    to: Version,
    reconcile: bool,
    mut attempt: Option<&mut crate::skills::repair::RefreshAttempt>,
    mut preparation: Option<&mut setup::Preparation<'_>>,
) -> Result<()> {
    crate::logging::log(format!(
        "startup migration: from {from} to {to} reconcile={reconcile}"
    ));
    if from < to {
        for migration in MIGRATIONS
            .iter()
            .filter(|migration| runs_on_upgrade(migration.introduced, from, to))
        {
            run_step("up", migration.introduced, || {
                if matches!(
                    migration.introduced,
                    TASK_DELETION_SKILLS_VERSION | BRAIN_SKILLS_VERSION
                ) {
                    if let Some(preparation) = preparation.as_deref_mut() {
                        preparation.run()?;
                    }
                    task_deletion_skills::up_with_attempt(home, attempt.as_deref_mut())
                } else {
                    (migration.up)(home)
                }
            })?;
        }
    } else if from > to {
        for migration in MIGRATIONS
            .iter()
            .rev()
            .filter(|migration| runs_on_downgrade(migration.introduced, from, to))
        {
            run_step("down", migration.introduced, || (migration.down)(home))?;
        }
    } else if reconcile {
        for migration in MIGRATIONS
            .iter()
            .filter(|migration| migration.introduced <= to)
        {
            run_step("reconcile", migration.introduced, || {
                if matches!(
                    migration.introduced,
                    TASK_DELETION_SKILLS_VERSION | BRAIN_SKILLS_VERSION
                ) {
                    if let Some(preparation) = preparation.as_deref_mut() {
                        preparation.run()?;
                    }
                    task_deletion_skills::up_with_attempt(home, attempt.as_deref_mut())
                } else {
                    (migration.up)(home)
                }
            })?;
        }
    }
    crate::logging::log(format!("startup migration: from {from} to {to} complete"));
    Ok(())
}

fn runs_on_upgrade(introduced: Version, from: Version, to: Version) -> bool {
    introduced > from && introduced <= to
}

fn runs_on_downgrade(introduced: Version, from: Version, to: Version) -> bool {
    introduced <= from && introduced > to
}

fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))
}

fn state_path() -> PathBuf {
    crate::paths::machine_config_dir().join("migrations/version")
}

fn read_state(path: &Path) -> Result<Option<Version>> {
    match std::fs::read_to_string(path) {
        Ok(value) => Version::parse(value.trim()).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| format!("read migration state {}", path.display()))
        }
    }
}

fn write_state(path: &Path, version: Version) -> Result<()> {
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
        file.sync_all()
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

#[cfg(test)]
mod tests {
    use super::*;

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
