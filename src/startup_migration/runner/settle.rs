//! Deferred breaking-migration settlement once incompatible live processes exit.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;

use super::super::{compat, invocation, live, pending, sync_engine};
use super::{home_dir, run_explicit};

/// Settles deferred breaking migrations once incompatible live processes exit.
///
/// Returns `Ok(guard)` with shared `startup.lock` ready for ordinary dispatch,
/// or `Err(PendingMigrationBlockedError)` if incompatible TUIs or servers are
/// still running.
pub fn settle_pending_if_needed(guard: invocation::Guard) -> Result<invocation::Guard> {
    let home = home_dir()?;
    settle_pending_at(&home, guard, |from_version| {
        run_explicit(from_version, env!("CARGO_PKG_VERSION"))
    })
}

fn settle_pending_at(
    home: &Path,
    guard: invocation::Guard,
    apply_migrations: impl FnOnce(&str) -> Result<()>,
) -> Result<invocation::Guard> {
    if pending::read_pending_migration(home)?.is_none() {
        return Ok(guard);
    }
    drop(guard);
    let exclusive =
        invocation::Guard::exclusive_startup_at(home, invocation::DEFAULT_EXCLUSIVE_WAIT)?;
    let Some(pending_record) = pending::read_pending_migration(home)? else {
        drop(exclusive);
        return invocation::Guard::acquire_shared_at(home);
    };
    let required_settler_epoch = pending_record
        .minimum_settler_epoch
        .unwrap_or(0)
        .max(pending_record.required_epoch);
    if compat::RUNTIME_COMPAT_EPOCH < required_settler_epoch {
        return Err(anyhow::Error::new(pending::PendingMigrationBlockedError {
            to_version: pending_record.to_version,
            blocking_labels: vec![format!(
                "current Brain runtime epoch {} is older than required settler epoch {}",
                compat::RUNTIME_COMPAT_EPOCH,
                required_settler_epoch
            )],
        }));
    }
    let _ = sync_engine::stop_runners(home);
    wait_for_exiting_old_server(home, pending_record.required_epoch, Duration::from_secs(3))?;
    let blocking: Vec<String> = incompatible_live_instances(home, pending_record.required_epoch)?
        .into_iter()
        .map(|instance| instance.label())
        .collect();
    if !blocking.is_empty() {
        return Err(anyhow::Error::new(pending::PendingMigrationBlockedError {
            to_version: pending_record.to_version,
            blocking_labels: blocking,
        }));
    }
    let current = env!("CARGO_PKG_VERSION");
    eprintln!(
        "{}",
        crate::theme::Theme::active().info(&format!(
            "Applying deferred Brain migrations ({} -> {current})…",
            pending_record.from_version
        ))
    );
    apply_migrations(&pending_record.from_version)?;
    pending::remove_pending_migration(home)?;
    drop(exclusive);
    invocation::Guard::acquire_shared_at(home)
}

fn incompatible_live_instances(
    home: &Path,
    required_epoch: u32,
) -> Result<Vec<live::LiveInstance>> {
    Ok(live::scan_live_instances(home)?
        .into_iter()
        .filter(|instance| !compat::instance_compatible_with(instance.compat_epoch, required_epoch))
        .collect())
}

fn wait_for_exiting_old_server(home: &Path, required_epoch: u32, timeout: Duration) -> Result<()> {
    let started = Instant::now();
    let deadline = started + timeout;
    let mut tried_stop = false;
    loop {
        let incompatible = incompatible_live_instances(home, required_epoch)?;
        if incompatible.is_empty()
            || incompatible
                .iter()
                .any(|instance| instance.kind == live::LiveKind::Tui)
        {
            return Ok(());
        }
        let now = Instant::now();
        if now >= deadline {
            return Ok(());
        }
        if !tried_stop && started.elapsed() >= Duration::from_millis(500) {
            tried_stop = true;
            let _ =
                live::stop_idle_background_server(home, deadline.saturating_duration_since(now))?;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::startup_migration::live::{LiveGuard, LiveKind, LiveRecord};
    use crate::startup_migration::pending::{
        build_pending_record, is_pending_migration_blocked, read_pending_migration,
        write_pending_migration,
    };

    #[test]
    fn settle_pending_blocks_when_incompatible_tui_is_alive() {
        let temp_home = tempfile::tempdir().unwrap();
        let home = temp_home.path();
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
            &LiveRecord {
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
        let error = settle_pending_at(home, shared, |_| {
            applied = true;
            Ok(())
        })
        .err()
        .expect("should block while incompatible TUI is alive");
        assert!(!applied);
        assert!(is_pending_migration_blocked(&error), "{error:#}");
        assert!(read_pending_migration(home).unwrap().is_some());
    }

    #[test]
    fn settle_pending_applies_and_removes_marker_once_quiescent() {
        let temp_home = tempfile::tempdir().unwrap();
        let home = temp_home.path();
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
