//! Step execution for automatic machine migrations: current, installer,
//! and explicit runs, with the version stamp they maintain.

mod settle;
mod state;

use std::path::Path;

use anyhow::{Context as _, Result};

use super::version::Version;
use super::{
    BRAIN_SKILLS_VERSION, MIGRATIONS, PRE_MIGRATION_VERSION, SESSION_GRANT_VERSION,
    TASK_DELETION_SKILLS_VERSION, active_registry_store, invocation, receive, session_grant,
    setup, sync_engine, task_deletion_skills,
};

pub use settle::settle_pending_if_needed;
pub(crate) use state::home_dir;
pub(super) use state::{read_state, state_path_for, write_state};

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
    let state_path = state_path_for(&home);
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
        attempt.capture_legacy_roots(&home, &active_registry_store(&home))?;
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
    // A patch upgrade can omit the already-crossed managed migration entries.
    // Reconcile both skills and session-grant bridges before stamping or dispatch.
    reconcile_hooks(&home, from, current)?;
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
    // A direct handoff has no staged binary to publish with a pending marker.
    // It must stop before crossing the epoch of a live TUI or server.
    if from > to {
        if let Some(marker) = super::pending::read_pending_migration(&home)? {
            anyhow::bail!(
                "{}",
                super::compat::pending_downgrade_reason(&marker.from_version, &marker.to_version)
            );
        }
    } else {
        let epoch = super::recorded_compat_epoch(to);
        let blocking = settle::incompatible_live_instances(&home, epoch)?
            .into_iter()
            .map(|instance| instance.label())
            .collect::<Vec<_>>();
        anyhow::ensure!(
            blocking.is_empty(),
            "Restart older Brain processes before upgrading ({})",
            blocking.join(", ")
        );
    }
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
    let path = state_path_for(&home);
    let write_stamp = state::explicit_write_needed(&path, to)?;
    run(&home, from, to, from == to).inspect_err(|error| {
        crate::logging::log(format!(
            "startup migration: explicit run from {from} to {to} failed: {error:#}"
        ));
    })?;
    if !write_stamp {
        return Ok(());
    }
    write_state(&path, to).inspect_err(|error| {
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
        attempt.capture_legacy_roots(home, &active_registry_store(home))?;
    }
    run_with_refresh(home, from, to, reconcile, Some(&mut attempt), None)?;
    if from <= to {
        reconcile_hooks(home, from, to)?;
        task_deletion_skills::up_with_attempt(home, Some(&mut attempt))?;
    }
    Ok(())
}

fn reconcile_hooks(home: &Path, from: Version, to: Version) -> Result<()> {
    // A patch upgrade skips the ownership step. Reconcile its record as
    // well as the same hooks on the first run after an interrupted creation.
    if from >= super::LIVE_OWNERSHIP_VERSION && from < to {
        super::live_ownership::up(home)?;
    } else if to >= SESSION_GRANT_VERSION {
        session_grant::up(home)?;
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
    // B7: Before any earlier forward/reconcile migration writes managed hooks,
    // validate all roots and publish the schema-v5 barrier so no interrupted
    // prefix can expose M2 hooks to an M1 binary or clobber modified files.
    if from <= to && to >= SESSION_GRANT_VERSION {
        session_grant::preflight_and_publish_v5_barrier(home)?;
    }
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
        // Check the older restore before ownership removal only when both
        // boundaries are crossed. A 0.124 target never installs OpenCode.
        if from >= super::LIVE_OWNERSHIP_VERSION && to < super::OPENCODE_REMOVAL_VERSION {
            super::opencode_removal::preflight_down(home)?;
        }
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
