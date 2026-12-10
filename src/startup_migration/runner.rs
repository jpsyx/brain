//! Step execution for automatic machine migrations: current, installer,
//! and explicit runs, with the version stamp they maintain.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};

use super::version::Version;
use super::{
    BRAIN_SKILLS_VERSION, MIGRATIONS, PRE_MIGRATION_VERSION, TASK_DELETION_SKILLS_VERSION,
    invocation, receive, setup, sync_engine, task_deletion_skills,
};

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

pub(super) fn run_current_prepared(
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

/// Settle deferred breaking migrations once all incompatible live TUIs and
/// servers have exited. Returns `Ok(guard)` with shared `startup.lock` ready
/// for ordinary dispatch, or `Err(PendingMigrationBlockedError)` if
/// incompatible processes are still running.
pub fn settle_pending_if_needed(guard: invocation::Guard) -> Result<invocation::Guard> {
    let home = home_dir()?;
    let settled = settle_pending_at(&home, guard, |from_version| {
        run_explicit(from_version, env!("CARGO_PKG_VERSION"))
    })?;
    Ok(settled)
}

fn settle_pending_at(
    home: &Path,
    guard: invocation::Guard,
    apply_migrations: impl FnOnce(&str) -> Result<()>,
) -> Result<invocation::Guard> {
    if super::pending::read_pending_migration(home)?.is_none() {
        return Ok(guard);
    }
    drop(guard);
    let exclusive =
        invocation::Guard::exclusive_startup_at(home, invocation::DEFAULT_EXCLUSIVE_WAIT)?;
    let Some(pending) = super::pending::read_pending_migration(home)? else {
        drop(exclusive);
        return invocation::Guard::acquire_shared_at(home);
    };
    let _ = sync_engine::stop_runners(home);
    wait_for_exiting_old_server(
        home,
        pending.required_epoch,
        std::time::Duration::from_secs(3),
    )?;
    let live = super::live::scan_live_instances(home)?;
    let blocking: Vec<String> = live
        .iter()
        .filter(|instance| {
            !super::compat::instance_compatible_with(instance.compat_epoch, pending.required_epoch)
        })
        .map(super::live::LiveInstance::label)
        .collect();
    if !blocking.is_empty() {
        return Err(anyhow::Error::new(
            super::pending::PendingMigrationBlockedError {
                to_version: pending.to_version,
                blocking_labels: blocking,
            },
        ));
    }
    let current = env!("CARGO_PKG_VERSION");
    eprintln!(
        "{}",
        crate::theme::Theme::active().info(&format!(
            "Applying deferred Brain migrations ({} -> {current})…",
            pending.from_version
        ))
    );
    apply_migrations(&pending.from_version)?;
    super::pending::remove_pending_migration(home)?;
    drop(exclusive);
    invocation::Guard::acquire_shared_at(home)
}

fn wait_for_exiting_old_server(
    home: &Path,
    required_epoch: u32,
    timeout: std::time::Duration,
) -> Result<()> {
    let started = std::time::Instant::now();
    let deadline = started + timeout;
    let mut tried_stop = false;
    loop {
        let live = super::live::scan_live_instances(home)?;
        let incompatible: Vec<_> = live
            .iter()
            .filter(|instance| {
                !super::compat::instance_compatible_with(instance.compat_epoch, required_epoch)
            })
            .collect();
        if incompatible.is_empty()
            || incompatible
                .iter()
                .any(|instance| instance.kind == super::live::LiveKind::Tui)
        {
            return Ok(());
        }
        let now = std::time::Instant::now();
        if now >= deadline {
            return Ok(());
        }
        if !tried_stop && started.elapsed() >= std::time::Duration::from_millis(500) {
            tried_stop = true;
            let _ = super::live::stop_idle_background_server(
                home,
                deadline.saturating_duration_since(now),
            )?;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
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
    let home = home_dir()?;
    sync_engine::stop_runners(&home).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: stopping the sync runners for the installer handoff failed: {error:#}"
        ));
    })?;
    let _installation = if from > to {
        invocation::Guard::exclusive_downgrade()
    } else {
        invocation::Guard::exclusive_startup(invocation::DEFAULT_EXCLUSIVE_WAIT)
    }
    .inspect_err(|error| {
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

pub(super) fn run(home: &Path, from: Version, to: Version, reconcile: bool) -> Result<()> {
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
pub(super) fn run_step(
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

pub(super) fn run_with_refresh(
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

pub(super) fn runs_on_upgrade(introduced: Version, from: Version, to: Version) -> bool {
    introduced > from && introduced <= to
}

pub(super) fn runs_on_downgrade(introduced: Version, from: Version, to: Version) -> bool {
    introduced <= from && introduced > to
}

pub(crate) fn home_dir() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("HOME is not set"))
}

pub(super) fn state_path() -> PathBuf {
    crate::paths::machine_config_dir().join("migrations/version")
}

pub(super) fn read_state(path: &Path) -> Result<Option<Version>> {
    match std::fs::read_to_string(path) {
        Ok(value) => Version::parse(value.trim()).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => {
            Err(error).with_context(|| format!("read migration state {}", path.display()))
        }
    }
}

pub(super) fn write_state(path: &Path, version: Version) -> Result<()> {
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
mod settle_tests {
    use super::*;
    use crate::startup_migration::live::{LiveGuard, LiveKind, LiveRecord};
    use crate::startup_migration::pending::{
        build_pending_record, is_pending_migration_blocked, read_pending_migration,
        write_pending_migration,
    };

    #[test]
    fn settle_pending_blocks_when_incompatible_tui_is_alive() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_pending_migration(
            home,
            &build_pending_record(
                None,
                "0.114.0",
                "0.115.0",
                1,
                2,
                &"a".repeat(64),
                "2026-12-09T00:00:00Z",
            ),
        )
        .unwrap();
        let _old_tui = LiveGuard::register_at(
            home,
            LiveRecord {
                schema_version: 1,
                kind: LiveKind::Tui,
                pid: std::process::id(),
                version: "0.114.0".to_owned(),
                compat_epoch: 1,
                workspace_id: None,
                workspace_name: Some("brain".to_owned()),
            },
        )
        .unwrap();
        let shared = invocation::Guard::shared_for_test(home).unwrap();
        let mut applied = false;
        let err = settle_pending_at(home, shared, |_| {
            applied = true;
            Ok(())
        })
        .err()
        .expect("should block while incompatible TUI is alive");
        assert!(!applied);
        assert!(is_pending_migration_blocked(&err), "{err:#}");
        assert!(read_pending_migration(home).unwrap().is_some());
    }

    #[test]
    fn settle_pending_applies_and_removes_marker_once_quiescent() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        write_pending_migration(
            home,
            &build_pending_record(
                None,
                "0.114.0",
                "0.115.0",
                1,
                2,
                &"a".repeat(64),
                "2026-12-09T00:00:00Z",
            ),
        )
        .unwrap();
        let shared = invocation::Guard::shared_for_test(home).unwrap();
        let mut applied_from = None;
        let _settled_guard = settle_pending_at(home, shared, |from| {
            applied_from = Some(from.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(applied_from.as_deref(), Some("0.114.0"));
        assert_eq!(read_pending_migration(home).unwrap(), None);
    }
}
