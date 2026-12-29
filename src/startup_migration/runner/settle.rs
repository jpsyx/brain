//! Deferred and ordinary breaking-migration settlement once incompatible live
//! processes exit (D49–D50, D52 / M2-F6).

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;

use super::super::{
    PRE_MIGRATION_VERSION, active_registry_store, compat, invocation, live, machine_config_dir_for,
    pending, recorded_compat_epoch, required_compat_epoch, sync_engine, version::Version,
};
use super::{home_dir, read_state, run_explicit};

/// Settles deferred or ordinary breaking migrations under an exclusive
/// `startup.lock` once incompatible live processes exit.
///
/// Returns `Ok(guard)` with shared `startup.lock` ready for ordinary dispatch,
/// or `Err(PendingMigrationBlockedError)` (exit 75) if incompatible TUIs or
/// servers (including an active habits server) are still running.
pub fn settle_pending_if_needed(guard: invocation::Guard) -> Result<invocation::Guard> {
    let home = home_dir()?;
    settle_pending_at(
        &home,
        guard,
        |from_version| run_explicit(from_version, env!("CARGO_PKG_VERSION")),
        true,
    )
}

fn settle_pending_at(
    home: &Path,
    guard: invocation::Guard,
    apply_migrations: impl FnOnce(&str) -> Result<()>,
    verify_running_exe: bool,
) -> Result<invocation::Guard> {
    let state_path = machine_config_dir_for(home).join("migrations/version");
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let has_pending = pending::read_pending_migration(home)?.is_some();
    if !has_pending && !ordinary_breaking_transition_needed(home, &state_path, current)? {
        return Ok(guard);
    }

    drop(guard);
    let exclusive =
        invocation::Guard::exclusive_startup_at(home, invocation::DEFAULT_EXCLUSIVE_WAIT)?;
    if verify_running_exe {
        invocation::verify_executable(&std::env::current_exe()?, env!("CARGO_PKG_VERSION"))?;
    }

    // Re-read authoritative state inside the exclusive lock to avoid lock-upgrade races.
    let current_str = env!("CARGO_PKG_VERSION");
    let existing_pending = pending::read_pending_migration(home)?;
    let (from_version_str, from_epoch, required_epoch, to_version_str, from_pending_marker) =
        if let Some(pending_record) = existing_pending.as_ref() {
            let required_settler_epoch = pending_record
                .minimum_settler_epoch
                .unwrap_or(0)
                .max(pending_record.required_epoch);
            if compat::RUNTIME_COMPAT_EPOCH < required_settler_epoch {
                return Err(anyhow::Error::new(pending::PendingMigrationBlockedError {
                    to_version: pending_record.to_version.clone(),
                    blocking_labels: vec![format!(
                        "current Brain runtime epoch {} is older than required settler epoch {}",
                        compat::RUNTIME_COMPAT_EPOCH,
                        required_settler_epoch
                    )],
                }));
            }
            // B9: Also factor in breaking epochs crossed from `pending.from_version` to `current`
            // (and any stale <5 registry), so a stale epoch-2 pending.json never bypasses epoch-3 checks.
            let from_ver = Version::parse(&pending_record.from_version)
                .unwrap_or(PRE_MIGRATION_VERSION);
            let effective_required = pending_record
                .required_epoch
                .max(required_compat_epoch(from_ver, current))
                .max(if active_registry_schema_below_current(home) {
                    compat::RUNTIME_COMPAT_EPOCH
                } else {
                    0
                });
            (
                pending_record.from_version.clone(),
                pending_record.from_epoch,
                effective_required,
                current_str.to_owned(),
                true,
            )
        } else if let Some(transition) =
            plan_ordinary_breaking_transition(home, &state_path, current)?
        {
            (
                transition.from_version.to_string(),
                transition.from_epoch,
                transition.required_epoch,
                current_str.to_owned(),
                false,
            )
        } else {
            drop(exclusive);
            let shared = invocation::Guard::acquire_shared_at(home)?;
            if verify_running_exe {
                invocation::verify_executable(
                    &std::env::current_exe()?,
                    env!("CARGO_PKG_VERSION"),
                )?;
            }
            return Ok(shared);
        };

    wait_for_exiting_old_server(home, required_epoch, Duration::from_secs(3))?;
    let blocking: Vec<String> = incompatible_live_instances(home, required_epoch)?
        .into_iter()
        .map(|instance| instance.label())
        .collect();
    if !blocking.is_empty() {
        // Write or upgrade-chain pending.json whenever absent or when required_epoch/target grew.
        let needs_record_update = existing_pending.as_ref().is_none_or(|prev| {
            prev.required_epoch < required_epoch
                || (required_epoch >= 3 && prev.minimum_settler_epoch.is_none())
                || prev.to_version != to_version_str
        });
        if needs_record_update {
            let record = pending::build_pending_record(
                existing_pending.as_ref(),
                &from_version_str,
                &to_version_str,
                from_epoch,
                required_epoch,
                &current_exe_sha256_or_fallback(),
                &utc_now_rfc3339(),
            );
            pending::write_pending_migration(home, &record)?;
        }
        return Err(anyhow::Error::new(pending::PendingMigrationBlockedError {
            to_version: to_version_str,
            blocking_labels: blocking,
        }));
    }

    let _ = sync_engine::stop_runners(home);
    if from_pending_marker {
        eprintln!(
            "{}",
            crate::theme::Theme::active().info(&format!(
                "Applying deferred Brain migrations ({from_version_str} -> {current_str})…"
            ))
        );
        apply_migrations(&from_version_str)?;
        pending::remove_pending_migration(home)?;
        drop(exclusive);
        let shared = invocation::Guard::acquire_shared_at(home)?;
        if verify_running_exe {
            invocation::verify_executable(&std::env::current_exe()?, env!("CARGO_PKG_VERSION"))?;
        }
        return Ok(shared);
    }
    // Ordinary breaking transition with no pending.json: keep exclusive
    // `startup.lock` held so `main.rs` runs repair/setup/recovery/`run_current`
    // in its natural order under exclusive ownership, then downgrades to shared.
    Ok(exclusive.into_startup_guard())
}

struct OrdinaryTransition {
    from_version: Version,
    from_epoch: u32,
    required_epoch: u32,
}

fn ordinary_breaking_transition_needed(
    home: &Path,
    state_path: &Path,
    current: Version,
) -> Result<bool> {
    Ok(plan_ordinary_breaking_transition(home, state_path, current)?.is_some())
}

fn plan_ordinary_breaking_transition(
    home: &Path,
    state_path: &Path,
    current: Version,
) -> Result<Option<OrdinaryTransition>> {
    let recorded = read_state(state_path)?;
    if let Some(recorded_version) = recorded {
        if recorded_version < current {
            let from_epoch = recorded_compat_epoch(recorded_version);
            let required = required_compat_epoch(recorded_version, current);
            if required > from_epoch {
                return Ok(Some(OrdinaryTransition {
                    from_version: recorded_version,
                    from_epoch,
                    required_epoch: required,
                }));
            }
        }
        if recorded_version <= current && active_registry_schema_below_current(home) {
            return Ok(Some(OrdinaryTransition {
                from_version: recorded_version,
                from_epoch: recorded_compat_epoch(recorded_version),
                required_epoch: compat::RUNTIME_COMPAT_EPOCH,
            }));
        }
        return Ok(None);
    }

    // No version stamp yet: if an existing versioned workspace registry or live
    // Brain process is present, treat this as a breaking transition from
    // pre-migration so ordinary invocations cannot race or overwrite existing
    // state. Legacy pre-v2 flat `env.json` files defer to workspace bootstrap.
    if active_registry_is_versioned(home) || !live::scan_live_instances(home)?.is_empty() {
        return Ok(Some(OrdinaryTransition {
            from_version: PRE_MIGRATION_VERSION,
            from_epoch: 0,
            required_epoch: compat::RUNTIME_COMPAT_EPOCH,
        }));
    }
    Ok(None)
}

fn active_registry_is_versioned(home: &Path) -> bool {
    let store = active_registry_store(home);
    let Ok(bytes) = super::super::session_grant::read_confined_regular_bytes(store.path(), 4 * 1024 * 1024) else {
        return false;
    };
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    doc.as_object()
        .is_some_and(|obj| obj.contains_key("schema_version") || obj.contains_key("workspaces"))
}

fn active_registry_schema_below_current(home: &Path) -> bool {
    let store = active_registry_store(home);
    let Ok(bytes) = super::super::session_grant::read_confined_regular_bytes(store.path(), 4 * 1024 * 1024) else {
        return false;
    };
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    doc.get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|version| version < u64::from(crate::workspace::REGISTRY_SCHEMA_VERSION))
}

fn current_exe_sha256_or_fallback() -> String {
    use sha2::{Digest as _, Sha256};

    std::env::current_exe()
        .ok()
        .and_then(|path| std::fs::read(path).ok())
        .map_or_else(
            || "0".repeat(64),
            |bytes| {
                let digest = Sha256::digest(&bytes);
                let mut hex = String::with_capacity(64);
                for byte in digest {
                    use std::fmt::Write as _;
                    let _ = write!(&mut hex, "{byte:02x}");
                }
                hex
            },
        )
}

fn utc_now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub(super) fn incompatible_live_instances(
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
        let error = settle_pending_at(
            home,
            shared,
            |_| {
                applied = true;
                Ok(())
            },
            false,
        )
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
        let _settled_guard = settle_pending_at(
            home,
            shared,
            |from| {
                applied_from = Some(from.to_owned());
                Ok(())
            },
            false,
        )
        .unwrap();
        assert_eq!(applied_from.as_deref(), Some("0.114.0"));
        assert_eq!(read_pending_migration(home).unwrap(), None);
    }

    #[test]
    fn ordinary_breaking_upgrade_defers_when_incompatible_tui_is_live_without_pending() {
        let temp_home = tempfile::tempdir().unwrap();
        let home = temp_home.path();
        let stamp = home.join(".config/brain/migrations/version");
        std::fs::create_dir_all(stamp.parent().unwrap()).unwrap();
        std::fs::write(&stamp, "0.121.29\n").unwrap();
        let _old_tui = LiveGuard::register_at(
            home,
            &LiveRecord {
                schema_version: 1,
                kind: LiveKind::Tui,
                pid: std::process::id(),
                version: "0.121.29".to_owned(),
                compat_epoch: 2,
                workspace_id: None,
                workspace_name: Some("brain".to_owned()),
            },
        )
        .unwrap();
        let shared = invocation::Guard::shared_for_test(home).unwrap();
        let mut applied = false;
        let error = settle_pending_at(
            home,
            shared,
            |_| {
                applied = true;
                Ok(())
            },
            false,
        )
        .err()
        .expect("ordinary breaking upgrade must defer while epoch-2 TUI is live");
        assert!(!applied);
        assert!(is_pending_migration_blocked(&error), "{error:#}");
        let pending = read_pending_migration(home)
            .unwrap()
            .expect("pending.json written on ordinary breaking deferral");
        assert_eq!(pending.from_version, "0.121.29");
        assert_eq!(pending.required_epoch, compat::RUNTIME_COMPAT_EPOCH);
        assert_eq!(
            pending.minimum_settler_epoch,
            Some(compat::RUNTIME_COMPAT_EPOCH)
        );
    }
}
