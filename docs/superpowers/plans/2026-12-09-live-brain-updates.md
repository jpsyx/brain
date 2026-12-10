# Live Brain Updates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Allow `jpsyx update` and `./install.sh` to upgrade and reinstall `brain` while Brain TUIs and shared servers are running, deferring breaking migrations cleanly until incompatible processes restart, surfacing a TUI update indicator plus a `Restart brain` command-palette action, and switching `avandarmini` receiver updates to live install with post-install bounce.

**Architecture:** Replace Brain's lifetime `invocations.lock` hold with a short-lived `startup.lock` handed off atomically to per-process kernel-flocked records in `~/.cache/brain/live/`. Tag releases with a monotonic `RUNTIME_COMPAT_EPOCH` guarded by contract tests; same-epoch forward upgrades apply live, breaking-epoch upgrades defer migrations into `~/.cache/brain/migrations/pending.json` and settle automatically on the next clean start, and downgrades retain strict quiescence. Companion `jpsyx-cli` updates remove the workstation preflight block, bounce `avandarmini` receivers only after a live install succeeds, and treat deferred `brain skills sync` (exit `75`) as a non-fatal notice.

**Tech Stack:** Rust 2024 (`brain` workspace crate + `jpsyx-cli` crate), `fs2` OS advisory file locks, `nix` signals, `ratatui` / `crossterm` TUI, `serde_json`, `bash` (`install.sh`).

**Design Spec:** `docs/superpowers/specs/2026-12-09-live-brain-updates-design.md`

---

## File Structure

### Repository 1: `brain` (worktree `feat/live-brain-updates`, version `0.113.4` -> `0.114.0`)

- **Create:**
  - `src/startup_migration/compat.rs`: `RUNTIME_COMPAT_EPOCH`, `InstallDirection`, `InstallPlan`, `instance_compatible_with`, `install_direction`, `decide_install_plan`, and `runtime_compat_epoch_contract_guard`.
  - `src/startup_migration/live.rs`: `LiveKind`, `LiveInstance`, `LiveGuard`, kernel-flocked `~/.cache/brain/live/*.lock` registration/scanning/reaping, legacy `tui.lock` / `process.json` fallback, and `stop_idle_background_server`.
  - `src/startup_migration/pending.rs`: `InstalledVersion`, `PendingMigration`, `PENDING_MIGRATION_EXIT_CODE` (`75`), `PendingMigrationBlockedError`, atomic metadata IO, and chained pending-migration preservation.
  - `src/startup_migration/live_updates.rs`: Reversible `0.114.0` migration (`up` prepares `~/.cache/brain/live`; `down` cleans `live/`, `startup.lock`, `installed-version.json`, and `migrations/pending.json`).
  - `src/tui/update_notice.rs`: `AvailableUpdate`, pure `detect_available_update`, throttled disk reader, and status strip formatting.
  - `tests/live_updates.rs`: End-to-end installer and CLI integration tests for live upgrades, idle background servers, deferred breaking migrations, escape hatches, chained updates, and downgrade refusal/cleanup.
- **Modify:**
  - `src/state/mod.rs`: Export `CURRENT_SCHEMA_VERSION` (`pub(crate)`).
  - `src/startup_migration/mod.rs`: Add `compat_epoch` to `Migration`, register `0.114.0` migration and new submodules (`compat`, `live`, `pending`, `live_updates`).
  - `src/startup_migration/invocation.rs`: Switch `Guard::ordinary` to `startup.lock`, add `Guard::exclusive_startup(wait)` and `Guard::exclusive_downgrade()`.
  - `src/startup_migration/skill_refresh.rs`, `src/startup_migration/skill_refresh/replacement.rs`, `src/startup_migration/skill_refresh/replacement/tests.rs`: Live-upgrade vs deferred-migration vs downgrade orchestration and `installed-version.json` publication.
  - `src/startup_migration/runner.rs`: `settle_pending_if_needed`, `run_installer` lock modes.
  - `src/main.rs`, `src/command/dispatch.rs`, `src/command/server/lifecycle.rs`, `src/server/mod.rs`, `src/server/lifecycle/process/run_loop.rs`, `src/command/tasks.rs`, `src/command/tasks/browse.rs`, `src/tui/launch.rs`, `src/tui/runtime/builder.rs`, `src/tui/runtime/mod.rs`, `src/tui/runtime/shutdown.rs`, `src/tui/event_loop/setup/mod.rs`: Escape-hatch routing (`killall`, `server status`), startup settlement, explicit `Guard` -> `LiveGuard` handoff, `DispatchOutcome::RestartTui`, and safe `CommandExt::exec` restart.
  - `src/tui/mod.rs`, `src/tui/state/status.rs`, `src/tui/state/shell.rs`, `src/tui/runtime/tick.rs`, `src/tui/draw/mod.rs`, `src/tui/action/global.rs`, `src/tui/palette/context.rs`, `src/tui/palette/command/catalog.rs`, `src/tui/palette/command/naming.rs`, `src/tui/app_actions/targets.rs`, `src/tui/app_actions/global.rs`, `src/tui/event_loop/run.rs`, `src/tui/tests/palette_sections/parent_set.rs`: Update indicator strip and `GlobalAction::RestartBrain`.
  - `tests/brain_skill_migration/invocations.rs`: Align lock filename and escape-hatch expectations while keeping downgrade fences pinned.
  - `Cargo.toml`, `Cargo.lock`, `docs/architecture.md`, `docs/features.md`, `docs/keybindings.md`, `docs/decisions.md`, `docs/testing.md`.

### Repository 2: `jpsyx-configs` (worktree `feat/live-brain-updates`)

- **Modify:**
  - `jpsyx-cli/src/brain_receiver.rs`: Remove `ensure_local_brain_inactive()`, switch `avandarmini` to live install + post-install bounce of active receivers (`run_with_receiver_refresh`), scan `live/*.lock` + `startup.lock` during quiescence wait.
  - `jpsyx-cli/src/modules.rs`: Call `run_with_receiver_refresh`.
  - `jpsyx-cli/src/brain.rs`: Treat exit code `75` from `brain skills sync` as a non-fatal yellow deferred notice.
  - `jpsyx-cli/tests/brain_receiver_update.rs`: Update workstation and `avandarmini` integration coverage.
  - `docs/modules.md`, `docs/architecture.md`.

---

## Tasks

### Task 1: Runtime Compatibility Epoch, Contract Guard, and Install Plan Classifier

help-me-pick: implement L2 (hours=0.75 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Modify: `src/state/mod.rs:125-135`
- Create: `src/startup_migration/compat.rs`
- Modify: `src/startup_migration/mod.rs:1-165`

- [ ] **Step 1: Expose `CURRENT_SCHEMA_VERSION` from `src/state/mod.rs` and write failing RED tests in `src/startup_migration/compat.rs`**

In `src/state/mod.rs`, re-export the SQLite schema version alongside `manual_session_schema_down`:

```rust
pub(crate) use manual_session::schema::VERSION as CURRENT_SCHEMA_VERSION;
```

Create `src/startup_migration/compat.rs` with the pure types, `todo!()` function bodies for RED, and the unit test suite below:

```rust
//! Compatibility epoch contract and pure install-mode planning.

use super::version::Version;

/// Monotonic compatibility epoch for coexisting live Brain TUIs, shared servers,
/// and newly launched CLI invocations.
///
/// Bump ONLY when an older live TUI or shared server cannot safely coexist with
/// the new binary's migrations, `state.db` schema, control socket protocol,
/// workspace/user registry schemas, or managed skill package format.
pub const RUNTIME_COMPAT_EPOCH: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallDirection {
    FreshOrUpgrade,
    Downgrade,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CompatSubject {
    pub(crate) label: String,
    pub(crate) compat_epoch: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallPlan {
    /// Run migrations, refresh workspace skills, and publish binary now.
    ApplyNow,
    /// Breaking forward upgrade with incompatible live TUI(s): skip live state
    /// mutations, write/update pending.json, and publish the binary now.
    DeferMigrationsAndPublish { blocking: Vec<CompatSubject> },
    /// Downgrade refused because live processes exist or pending migrations
    /// have not settled.
    RefuseDowngrade { reason: String },
}

#[must_use]
pub(crate) fn install_direction(_from: Option<Version>, _to: Version) -> InstallDirection {
    todo!("implement install_direction")
}

#[must_use]
pub(crate) const fn instance_compatible_with(_instance_epoch: u32, _target_epoch: u32) -> bool {
    todo!("implement instance_compatible_with")
}

#[must_use]
pub(crate) fn decide_install_plan(
    _direction: InstallDirection,
    _required_epoch: u32,
    _live_subjects: &[CompatSubject],
    _existing_pending_epoch: Option<(String, String, u32)>,
) -> InstallPlan {
    todo!("implement decide_install_plan")
}
```

Append the unit test module to `src/startup_migration/compat.rs` (including the contract guard pinning `CONTROL_PROTOCOL_VERSION`, `CURRENT_SCHEMA_VERSION`, `REGISTRY_SCHEMA_VERSION`, `USERS_SCHEMA_VERSION`, `TASK_SCHEMA_VERSION`, skill `compatibility_revision`, `Profile::Current.schema()`, and `RUNTIME_COMPAT_EPOCH`):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn subject(label: &str, compat_epoch: u32) -> CompatSubject {
        CompatSubject {
            label: label.to_owned(),
            compat_epoch,
        }
    }

    #[test]
    fn runtime_compat_epoch_contract_guard() {
        assert_eq!(
            crate::server::control::CONTROL_PROTOCOL_VERSION,
            2,
            "control protocol changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::state::CURRENT_SCHEMA_VERSION,
            14,
            "state.db schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::workspace::REGISTRY_SCHEMA_VERSION,
            4,
            "workspace registry schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::users::USERS_SCHEMA_VERSION,
            1,
            "users schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::tasks::schema::TASK_SCHEMA_VERSION,
            2,
            "task schema changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            crate::skills::install_transaction::InstallVersion::current().compatibility_revision,
            2,
            "skill compatibility revision changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(
            super::super::skill_refresh::current_profile_schema(),
            2,
            "skill manifest schema version changed; verify live coexistence and bump RUNTIME_COMPAT_EPOCH if breaking"
        );
        assert_eq!(RUNTIME_COMPAT_EPOCH, 1);
    }

    #[test]
    fn direction_distinguishes_fresh_upgrade_reinstall_and_downgrade() {
        let v1 = Version::new(0, 114, 0);
        let v2 = Version::new(0, 114, 1);
        assert_eq!(install_direction(None, v1), InstallDirection::FreshOrUpgrade);
        assert_eq!(install_direction(Some(v1), v1), InstallDirection::FreshOrUpgrade);
        assert_eq!(install_direction(Some(v1), v2), InstallDirection::FreshOrUpgrade);
        assert_eq!(install_direction(Some(v2), v1), InstallDirection::Downgrade);
    }

    #[test]
    fn epoch_one_is_compatible_with_legacy_zero_and_epoch_two_blocks_both() {
        assert!(instance_compatible_with(0, 1));
        assert!(instance_compatible_with(1, 1));
        assert!(!instance_compatible_with(0, 2));
        assert!(!instance_compatible_with(1, 2));
        assert!(instance_compatible_with(2, 2));
        assert!(instance_compatible_with(3, 2));
    }

    #[test]
    fn same_epoch_upgrade_applies_live_even_with_open_tuis() {
        let live = vec![subject("TUI brain (pid 10)", 1), subject("server (pid 20)", 1)];
        assert_eq!(
            decide_install_plan(InstallDirection::FreshOrUpgrade, 1, &live, None),
            InstallPlan::ApplyNow
        );
    }

    #[test]
    fn breaking_upgrade_defers_when_old_epoch_tui_is_live() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert_eq!(
            decide_install_plan(InstallDirection::FreshOrUpgrade, 2, &live, None),
            InstallPlan::DeferMigrationsAndPublish {
                blocking: vec![subject("TUI brain (pid 10)", 1)],
            }
        );
    }

    #[test]
    fn chained_upgrade_keeps_deferring_under_existing_pending_epoch() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert_eq!(
            decide_install_plan(
                InstallDirection::FreshOrUpgrade,
                1,
                &live,
                Some(("0.114.0".into(), "0.115.0".into(), 2)),
            ),
            InstallPlan::DeferMigrationsAndPublish {
                blocking: vec![subject("TUI brain (pid 10)", 1)],
            }
        );
    }

    #[test]
    fn downgrade_refuses_live_processes_and_unsettled_pending_migrations() {
        let live = vec![subject("TUI brain (pid 10)", 1)];
        assert!(matches!(
            decide_install_plan(InstallDirection::Downgrade, 1, &live, None),
            InstallPlan::RefuseDowngrade { .. }
        ));
        assert!(matches!(
            decide_install_plan(
                InstallDirection::Downgrade,
                1,
                &[],
                Some(("0.114.0".into(), "0.115.0".into(), 2)),
            ),
            InstallPlan::RefuseDowngrade { .. }
        ));
        assert_eq!(
            decide_install_plan(InstallDirection::Downgrade, 1, &[], None),
            InstallPlan::ApplyNow
        );
    }
}
```

In `src/startup_migration/mod.rs`, add `pub mod compat;`, add `compat_epoch: u32` to `struct Migration` (initializing all 18 entries with `compat_epoch: 1`), and add a unit test:

```rust
    #[test]
    fn every_migration_epoch_is_within_runtime_compat_epoch() {
        for migration in &MIGRATIONS {
            assert!(
                migration.compat_epoch <= compat::RUNTIME_COMPAT_EPOCH,
                "migration {} declares compat_epoch {} above RUNTIME_COMPAT_EPOCH {}",
                migration.introduced,
                migration.compat_epoch,
                compat::RUNTIME_COMPAT_EPOCH
            );
        }
    }
```

- [ ] **Step 2: Run RED test to verify failure before implementing the `compat.rs` function bodies**

Run: `cargo test --release startup_migration::compat::`
Expected: FAIL (`not yet implemented`)

- [ ] **Step 3: Implement the pure functions in `src/startup_migration/compat.rs` and expose `current_profile_schema()` in `src/startup_migration/skill_refresh.rs`, then run GREEN tests**

Replace the three `todo!()` bodies in `src/startup_migration/compat.rs`:

```rust
#[must_use]
pub(crate) fn install_direction(from: Option<Version>, to: Version) -> InstallDirection {
    match from {
        Some(from) if from > to => InstallDirection::Downgrade,
        _ => InstallDirection::FreshOrUpgrade,
    }
}

#[must_use]
pub(crate) const fn instance_compatible_with(instance_epoch: u32, target_epoch: u32) -> bool {
    target_epoch <= 1 || instance_epoch >= target_epoch
}

#[must_use]
pub(crate) fn decide_install_plan(
    direction: InstallDirection,
    required_epoch: u32,
    live_subjects: &[CompatSubject],
    existing_pending_epoch: Option<(String, String, u32)>,
) -> InstallPlan {
    match direction {
        InstallDirection::Downgrade => {
            if let Some((from, to, _)) = existing_pending_epoch {
                return InstallPlan::RefuseDowngrade {
                    reason: format!(
                        "pending migrations ({from} -> {to}) have not settled; close open Brain TUIs and run any Brain command to finish settling before downgrading"
                    ),
                };
            }
            if !live_subjects.is_empty() {
                let names: Vec<&str> = live_subjects.iter().map(|s| s.label.as_str()).collect();
                return InstallPlan::RefuseDowngrade {
                    reason: format!(
                        "Close Brain TUIs before downgrading ({})",
                        names.join(", ")
                    ),
                };
            }
            InstallPlan::ApplyNow
        }
        InstallDirection::FreshOrUpgrade => {
            let effective_epoch = existing_pending_epoch
                .map_or(required_epoch, |(_, _, pending_epoch)| {
                    pending_epoch.max(required_epoch)
                });
            let blocking: Vec<CompatSubject> = live_subjects
                .iter()
                .filter(|subject| !instance_compatible_with(subject.compat_epoch, effective_epoch))
                .cloned()
                .collect();
            if blocking.is_empty() {
                InstallPlan::ApplyNow
            } else {
                InstallPlan::DeferMigrationsAndPublish { blocking }
            }
        }
    }
}
```

In `src/startup_migration/skill_refresh.rs`, add `pub(super) const fn current_profile_schema() -> u32 { Profile::Current.schema() }`.

Run: `cargo test --release startup_migration::`
Expected: PASS (all `compat` and `startup_migration` tests green)

- [ ] **Step 4: Commit**

```bash
git add src/state/mod.rs src/startup_migration/compat.rs src/startup_migration/mod.rs
git commit -m "feat(install): add runtime compat epoch, contract guard, and install plan classifier"
```

---

### Task 2: Kernel-Locked Live Process Registry and Idle Background Server Stopping

help-me-pick: implement L2 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/startup_migration/live.rs`
- Modify: `src/startup_migration/mod.rs:1-35`

- [ ] **Step 1: Create `src/startup_migration/live.rs` with failing unit tests for live lock registration, crashed-process reaping, corrupt locked file fallback, and legacy PID deduplication**

Define the types and test suite in `src/startup_migration/live.rs` (initially with `todo!()` bodies for RED):

```rust
//! Kernel-locked live process records for long-running Brain TUIs and servers.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use fs2::FileExt as _;
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::compat::{CompatSubject, RUNTIME_COMPAT_EPOCH};
use crate::workspace::WorkspaceId;

const RECORD_SCHEMA_VERSION: u32 = 1;
const MAX_RECORD_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LiveKind {
    Tui,
    Server,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveRecord {
    pub schema_version: u32,
    pub kind: LiveKind,
    pub pid: u32,
    pub version: String,
    pub compat_epoch: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveInstance {
    pub kind: LiveKind,
    pub pid: u32,
    pub version: Option<String>,
    pub compat_epoch: u32,
    pub workspace_id: Option<WorkspaceId>,
    pub workspace_name: Option<String>,
}

impl LiveInstance {
    #[must_use]
    pub fn label(&self) -> String {
        match (self.kind, self.workspace_name.as_deref()) {
            (LiveKind::Tui, Some(name)) => format!("TUI {name} (pid {})", self.pid),
            (LiveKind::Tui, None) => format!("TUI (pid {})", self.pid),
            (LiveKind::Server, _) => format!("server (pid {})", self.pid),
        }
    }

    #[must_use]
    pub(crate) fn as_compat_subject(&self) -> CompatSubject {
        CompatSubject {
            label: self.label(),
            compat_epoch: self.compat_epoch,
        }
    }
}

/// Process-lifetime OS lock proving this TUI or shared server is alive.
pub struct LiveGuard {
    _file: File,
    path: PathBuf,
}

impl LiveGuard {
    pub fn register_tui(
        home: &Path,
        workspace_id: WorkspaceId,
        workspace_name: &str,
    ) -> Result<Self> {
        Self::register_at(
            home,
            LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Tui,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: Some(workspace_id),
                workspace_name: Some(workspace_name.to_owned()),
            },
        )
    }

    pub fn register_server(home: &Path) -> Result<Self> {
        Self::register_at(
            home,
            LiveRecord {
                schema_version: RECORD_SCHEMA_VERSION,
                kind: LiveKind::Server,
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                compat_epoch: RUNTIME_COMPAT_EPOCH,
                workspace_id: None,
                workspace_name: None,
            },
        )
    }

    pub fn register_at(home: &Path, record: LiveRecord) -> Result<Self> {
        let dir = prepare_live_dir(home)?;
        let prefix = match record.kind {
            LiveKind::Tui => "tui",
            LiveKind::Server => "server",
        };
        let path = dir.join(format!("{prefix}-{}-{}.lock", record.pid, Uuid::new_v4()));
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
            .open(&path)
            .with_context(|| format!("creating live record {}", path.display()))?;
        file.try_lock_exclusive()
            .with_context(|| format!("locking live record {}", path.display()))?;
        let bytes = serde_json::to_vec(&record).context("serializing live process record")?;
        file.write_all(&bytes)
            .with_context(|| format!("writing live record {}", path.display()))?;
        file.flush()
            .with_context(|| format!("flushing live record {}", path.display()))?;
        Ok(Self { _file: file, path })
    }
}

impl Drop for LiveGuard {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::logging::log(format!(
                "live guard removal failed path={} error={error}",
                self.path.display()
            ));
        }
    }
}

pub(crate) fn live_dir(home: &Path) -> PathBuf {
    home.join(".cache/brain/live")
}

pub(crate) fn prepare_live_dir(home: &Path) -> Result<PathBuf> {
    let cache = home.join(".cache/brain");
    crate::skills::install_transaction::prepare_cache_directory(&cache)?;
    let dir = live_dir(home);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))
        .with_context(|| format!("securing {}", dir.display()))?;
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.uid() == fs::metadata(home)?.uid(),
        "unsafe Brain live directory"
    );
    Ok(dir)
}

/// Scan kernel-flocked records in `~/.cache/brain/live/` (reaping unlocked crash
/// remnants) plus conservative legacy `tui.lock` / `server/process.json` fallback
/// for pre-`0.114.0` processes whose PID is not already represented.
pub fn scan_live_instances(home: &Path) -> Result<Vec<LiveInstance>> {
    let mut found = Vec::new();
    let mut seen_pids = HashSet::new();
    let dir = live_dir(home);
    if let Ok(meta) = fs::symlink_metadata(&dir) {
        ensure!(
            meta.is_dir() && meta.uid() == fs::metadata(home)?.uid(),
            "unsafe Brain live directory"
        );
        let mut entries: Vec<PathBuf> = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("lock"))
            .collect();
        entries.sort();
        for path in entries {
            let Ok(entry_meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !entry_meta.is_file() || entry_meta.uid() != fs::metadata(home)?.uid() {
                continue;
            }
            let Ok(file) = OpenOptions::new()
                .read(true)
                .write(true)
                .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                .open(&path)
            else {
                continue;
            };
            match file.try_lock_exclusive() {
                Ok(()) => {
                    // Owner exited or crashed; reap the stale record while locked.
                    let _ = fs::remove_file(&path);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    let instance = parse_locked_record(&path);
                    if instance.pid > 0 {
                        seen_pids.insert((instance.kind, instance.pid));
                    }
                    found.push(instance);
                }
                Err(_) => {
                    found.push(unknown_locked_instance(&path));
                }
            }
        }
    }
    append_legacy_instances(home, &seen_pids, &mut found)?;
    Ok(found)
}

fn parse_locked_record(path: &Path) -> LiveInstance {
    let Ok(bytes) = fs::read(path) else {
        return unknown_locked_instance(path);
    };
    if bytes.len() > MAX_RECORD_BYTES {
        return unknown_locked_instance(path);
    }
    match serde_json::from_slice::<LiveRecord>(&bytes) {
        Ok(record) if record.schema_version == RECORD_SCHEMA_VERSION && record.pid > 0 => {
            LiveInstance {
                kind: record.kind,
                pid: record.pid,
                version: Some(record.version),
                compat_epoch: record.compat_epoch,
                workspace_id: record.workspace_id,
                workspace_name: record.workspace_name,
            }
        }
        _ => unknown_locked_instance(path),
    }
}

fn unknown_locked_instance(path: &Path) -> LiveInstance {
    let kind = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("server-"))
        .then_some(LiveKind::Server)
        .unwrap_or(LiveKind::Tui);
    LiveInstance {
        kind,
        pid: 0,
        version: None,
        compat_epoch: 0,
        workspace_id: None,
        workspace_name: None,
    }
}

fn append_legacy_instances(
    home: &Path,
    seen: &HashSet<(LiveKind, u32)>,
    out: &mut Vec<LiveInstance>,
) -> Result<()> {
    let workspaces_dir = home.join(".cache/brain/workspaces");
    if let Ok(entries) = fs::read_dir(&workspaces_dir) {
        let mut locks: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("tui.lock"))
            .collect();
        locks.sort();
        for lock in locks {
            if let Ok(meta) = fs::symlink_metadata(&lock)
                && meta.is_file()
                && let Ok(text) = fs::read_to_string(&lock)
                && let Ok(pid) = text.trim().parse::<u32>()
                && pid > 0
                && !seen.contains(&(LiveKind::Tui, pid))
                && crate::server::lifecycle::pid_alive(pid)
            {
                out.push(LiveInstance {
                    kind: LiveKind::Tui,
                    pid,
                    version: None,
                    compat_epoch: 0,
                    workspace_id: None,
                    workspace_name: None,
                });
            }
        }
    }
    let server_record = home.join(".cache/brain/server/process.json");
    if let Ok(meta) = fs::symlink_metadata(&server_record)
        && meta.is_file()
        && let Ok(bytes) = fs::read(&server_record)
        && let Ok(record) = serde_json::from_slice::<crate::server::lifecycle::ProcessRecord>(&bytes)
        && record.pid > 0
        && !seen.contains(&(LiveKind::Server, record.pid))
        && crate::server::lifecycle::pid_alive(record.pid)
    {
        out.push(LiveInstance {
            kind: LiveKind::Server,
            pid: record.pid,
            version: None,
            compat_epoch: 0,
            workspace_id: None,
            workspace_name: None,
        });
    }
    Ok(())
}

/// Stop an idle background-only shared server (`live_leases == 0`, e.g. from
/// `brain habits`). Leaves any server with active TUI leases untouched.
pub fn stop_idle_background_server(home: &Path, timeout: Duration) -> Result<bool> {
    let paths = crate::server::lifecycle::ServerPaths::from_directory(
        home.join(".cache/brain/server"),
    );
    let client = crate::server::control::ServerClient::new(paths);
    let Ok((record, snapshot)) = client.snapshot() else {
        return Ok(false);
    };
    if snapshot.live_leases > 0 {
        return Ok(false);
    }
    eprintln!(
        "{}",
        crate::theme::Theme::active().info("Stopping idle background Brain server…")
    );
    crate::logging::log(format!(
        "startup migration: stopping idle background server pid={}",
        record.pid
    ));
    let raw_pid = i32::try_from(record.pid).context("server pid out of range")?;
    match kill(Pid::from_raw(raw_pid), Signal::SIGTERM) {
        Ok(()) | Err(nix::errno::Errno::ESRCH) => {}
        Err(error) => {
            return Err(error).with_context(|| {
                format!("sending SIGTERM to idle background server {}", record.pid)
            });
        }
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !crate::server::lifecycle::pid_alive(record.pid) {
            let _ = scan_live_instances(home);
            return Ok(true);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(!crate::server::lifecycle::pid_alive(record.pid))
}
```

Add focused unit tests inside `src/startup_migration/live.rs`:
- `live_guard_reports_active_instance_and_cleans_up_on_drop` (using a subprocess holding a flock or checking from a second open FD: note on macOS `flock` is per-open-file-description, so opening the same path twice in the same process ALREADY tests `WouldBlock` cleanly!)
- `stale_unlocked_record_is_reaped_on_scan`
- `corrupt_locked_record_falls_back_conservatively_to_epoch_zero`
- `legacy_tui_lock_and_server_record_are_reported_as_epoch_zero_and_deduplicated_against_live_guards`

- [ ] **Step 2: Run RED test (before implementing bodies) then implement and run GREEN tests**

Run: `cargo test --release startup_migration::live::`
Expected: PASS

- [ ] **Step 3: Commit**

```bash
git add src/startup_migration/live.rs src/startup_migration/mod.rs
git commit -m "feat(install): add kernel-locked live process registry and idle server helper"
```

---

### Task 3: Durable Installed-Version Metadata, Pending-Migration Marker, and `0.114.0` Reversible Migration

help-me-pick: implement L2 (hours=1.0 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `src/startup_migration/pending.rs`
- Create: `src/startup_migration/live_updates.rs`
- Modify: `src/startup_migration/mod.rs:1-170`

- [ ] **Step 1: Write failing tests and implementation for `src/startup_migration/pending.rs`**

Create `src/startup_migration/pending.rs`:

```rust
//! Installed-version metadata and deferred breaking-migration state.

use std::fmt::{Display, Formatter};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const PENDING_MIGRATION_EXIT_CODE: i32 = 75;
const METADATA_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InstalledVersion {
    pub schema_version: u32,
    pub version: String,
    pub compat_epoch: u32,
    pub binary_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingMigration {
    pub schema_version: u32,
    pub from_version: String,
    pub to_version: String,
    pub from_epoch: u32,
    pub required_epoch: u32,
    pub target_sha256: String,
    pub created_at: String,
}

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

#[must_use]
pub fn is_pending_migration_blocked(error: &anyhow::Error) -> bool {
    error
        .chain()
        .any(|cause| cause.downcast_ref::<PendingMigrationBlockedError>().is_some())
}

#[must_use]
pub fn installed_version_path(home: &Path) -> PathBuf {
    home.join(".cache/brain/installed-version.json")
}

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
    match existing {
        Some(prev) => PendingMigration {
            schema_version: METADATA_SCHEMA_VERSION,
            from_version: prev.from_version.clone(),
            to_version: to_version.to_owned(),
            from_epoch: prev.from_epoch,
            required_epoch: prev.required_epoch.max(required_epoch),
            target_sha256: target_sha256.to_owned(),
            created_at: prev.created_at.clone(),
        },
        None => PendingMigration {
            schema_version: METADATA_SCHEMA_VERSION,
            from_version: from_version.to_owned(),
            to_version: to_version.to_owned(),
            from_epoch,
            required_epoch,
            target_sha256: target_sha256.to_owned(),
            created_at: now_rfc3339.to_owned(),
        },
    }
}

pub fn read_installed_version(home: &Path) -> Result<Option<InstalledVersion>> {
    read_owned_json(home, &installed_version_path(home))
}

pub fn write_installed_version(home: &Path, record: &InstalledVersion) -> Result<()> {
    write_owned_json(home, &installed_version_path(home), record)
}

pub fn read_pending_migration(home: &Path) -> Result<Option<PendingMigration>> {
    read_owned_json(home, &pending_migration_path(home))
}

pub fn write_pending_migration(home: &Path, record: &PendingMigration) -> Result<()> {
    write_owned_json(home, &pending_migration_path(home), record)
}

pub fn remove_pending_migration(home: &Path) -> Result<()> {
    let path = pending_migration_path(home);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

fn read_owned_json<T: serde::de::DeserializeOwned>(home: &Path, path: &Path) -> Result<Option<T>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("inspecting {}", path.display())),
    };
    ensure!(
        meta.is_file() && meta.uid() == fs::metadata(home)?.uid(),
        "unsafe Brain metadata file {}",
        path.display()
    );
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed = serde_json::from_slice(&bytes)
        .with_context(|| format!("parsing {}", path.display()))?;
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
    let write_res = (|| -> Result<()> {
        file.write_all(&bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_res
}
```

Add unit tests in `pending.rs` covering:
- `installed_version_round_trips_atomically_with_owner_only_permissions`
- `chained_pending_record_preserves_earliest_from_version_and_max_epoch`
- `pending_migration_blocked_error_is_typed_and_actionable`

- [ ] **Step 2: Create `src/startup_migration/live_updates.rs` and register `LIVE_UPDATES_VERSION = Version::new(0, 114, 0)` in `src/startup_migration/mod.rs`**

```rust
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
```

Add unit test in `live_updates.rs`: `up_creates_live_dir_and_down_cleans_all_live_update_artifacts`.
Register `LIVE_UPDATES_VERSION: Version = Version::new(0, 114, 0)` in `MIGRATIONS` (array size `19`, `compat_epoch: 1`).

- [ ] **Step 3: Run tests**

Run: `cargo test --release startup_migration::`
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add src/startup_migration/pending.rs src/startup_migration/live_updates.rs src/startup_migration/mod.rs
git commit -m "feat(install): add installed-version metadata, pending migrations, and 0.114.0 migration"
```

---

### Task 4: Short-Lived `startup.lock`, Bounded Exclusive Wait, and Legacy Downgrade Guard

help-me-pick: implement L3 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Modify: `src/startup_migration/invocation.rs:1-158`
- Modify: `src/startup_migration/skill_refresh/replacement.rs:1-80`
- Modify: `src/startup_migration/skill_refresh/replacement/tests.rs:1-104`
- Modify: `tests/brain_skill_migration/invocations.rs:1-130`

- [ ] **Step 1: Update unit tests in `src/startup_migration/invocation.rs` and `replacement/tests.rs` for `startup.lock`, bounded exclusive wait, and `installed-version.json` write**

Add unit tests in `src/startup_migration/invocation.rs`:
- `exclusive_startup_waits_for_brief_shared_holder_and_succeeds` (spawn a thread holding shared `startup.lock` for 100ms, verify `Guard::exclusive_startup_at(home, Duration::from_secs(2))` succeeds instead of failing immediately).
- `exclusive_downgrade_requires_both_startup_and_legacy_invocation_locks` (hold shared `invocations.lock`, verify `exclusive_downgrade_at` fails).
- Update `process_loaded_before_replacement_refuses_the_new_disk_version` to acquire `startup.lock`.

- [ ] **Step 2: Implement `startup.lock` + `exclusive_startup` + `exclusive_downgrade` in `src/startup_migration/invocation.rs`**

Key methods on `Guard`:

```rust
pub(crate) const STARTUP_LOCK_NAME: &str = "startup.lock";
pub(crate) const LEGACY_INVOCATIONS_LOCK_NAME: &str = "invocations.lock";
pub(crate) const DEFAULT_EXCLUSIVE_WAIT: Duration = Duration::from_secs(5);

pub struct ExclusiveGuard {
    _startup: Guard,
    _legacy: Option<Guard>,
}
```

- `Guard::ordinary()` -> acquires shared `startup.lock` (non-blocking) + `verify_executable`.
- `Guard::exclusive_startup(wait: Duration)` -> polls `try_lock_exclusive` on `startup.lock` every `50ms` up to `wait` (logging and printing `Waiting for active Brain commands to finish…` once if contended past `250ms`), returning `ExclusiveGuard { _startup, _legacy: None }`.
- `Guard::exclusive_downgrade()` -> acquires exclusive `startup.lock` (bounded wait) AND non-blocking exclusive `invocations.lock`, then runs `quiescence::check(&home)`, returning `ExclusiveGuard { _startup, _legacy: Some(legacy) }`.
- `Guard::exclusive_for_test(home)` -> acquires exclusive `startup.lock` (for unit tests).

- [ ] **Step 3: Write `installed-version.json` inside `Replacement::publish`**

In `src/startup_migration/skill_refresh/replacement.rs`:
- Pass `home: &Path` and `compat_epoch: u32` into `Replacement::publish` (or construct `InstalledVersion` right after digest revalidation of `self.path` and before releasing `_ownership`), calling `super::super::pending::write_installed_version(home, &record)` (best-effort only if `home` is provided, or required in production where `home` is `super::home_dir()?`).
- Update `replacement/tests.rs` to probe `startup.lock` and assert `installed-version.json` matches the published binary digest and version.

- [ ] **Step 4: Update `tests/brain_skill_migration/invocations.rs`**

Update `lock(f)` to lock `startup.lock` for modern tests, verify `workspace list` and `__migrate` refuse an active installation on `startup.lock`, and keep the downgrade `invocations.lock` + legacy `tui.lock` refusal tests passing.

- [ ] **Step 5: Run tests**

Run: `cargo test --release startup_migration:: && cargo test --release --test brain_skill_migration invocations`
Expected: PASS

- [ ] **Step 6: Commit**

```bash
git add src/startup_migration/invocation.rs src/startup_migration/skill_refresh/replacement.rs src/startup_migration/skill_refresh/replacement/tests.rs tests/brain_skill_migration/invocations.rs
git commit -m "feat(install): switch startup fencing to short-lived startup.lock and record installed version"
```

---

### Task 5: Installer Coordinator Live-Upgrade and Deferred-Migration Path

help-me-pick: implement L3 (hours=2.0 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Modify: `src/startup_migration/skill_refresh.rs:1-218`
- Modify: `src/startup_migration/runner.rs:95-165`

- [ ] **Step 1: Wire `decide_install_plan` across `prepare`, `preflight`, and `apply` in `src/startup_migration/skill_refresh.rs`**

Inside `refresh_workspace_skills(args: &RefreshWorkspaceSkillsArgs)`:

```rust
pub fn refresh_workspace_skills(args: &RefreshWorkspaceSkillsArgs) -> Result<()> {
    let home = super::home_dir()?;
    super::sync_engine::stop_runners(&home)?;
    let target_ver = super::version::Version::parse(&args.target_version)?;
    let from_ver = args
        .from_version
        .as_deref()
        .map(super::version::Version::parse)
        .transpose()?;
    let direction = super::compat::install_direction(from_ver, target_ver);
    let installation = match direction {
        super::compat::InstallDirection::Downgrade => super::invocation::Guard::exclusive_downgrade()?,
        super::compat::InstallDirection::FreshOrUpgrade => {
            super::invocation::Guard::exclusive_startup(super::invocation::DEFAULT_EXCLUSIVE_WAIT)?
        }
    };

    let existing_pending = super::pending::read_pending_migration(&home)?;
    let required_epoch = super::compat::RUNTIME_COMPAT_EPOCH;
    let effective_required_epoch = existing_pending
        .as_ref()
        .map_or(required_epoch, |p| p.required_epoch.max(required_epoch));

    // Stop an idle background-only habits server only when downgrade or a
    // breaking epoch needs clean state (leaves habits tabs alive on same-epoch updates).
    let needs_idle_server_stop = direction == super::compat::InstallDirection::Downgrade
        || effective_required_epoch > 1;
    if needs_idle_server_stop {
        let live_before = super::live::scan_live_instances(&home)?;
        let has_incompatible_tui = live_before.iter().any(|inst| {
            inst.kind == super::live::LiveKind::Tui
                && (direction == super::compat::InstallDirection::Downgrade
                    || !super::compat::instance_compatible_with(
                        inst.compat_epoch,
                        effective_required_epoch,
                    ))
        });
        if !has_incompatible_tui {
            super::live::stop_idle_background_server(&home, std::time::Duration::from_secs(3))?;
        }
    }

    let live = super::live::scan_live_instances(&home)?;
    let subjects: Vec<_> = live.iter().map(super::live::LiveInstance::as_compat_subject).collect();
    let pending_tuple = existing_pending.as_ref().map(|p| {
        (p.from_version.clone(), p.to_version.clone(), p.required_epoch)
    });
    let plan = super::compat::decide_install_plan(
        direction,
        required_epoch,
        &subjects,
        pending_tuple,
    );

    match plan {
        super::compat::InstallPlan::RefuseDowngrade { reason } => anyhow::bail!("{reason}"),
        super::compat::InstallPlan::DeferMigrationsAndPublish { blocking } => {
            let target = Target::validate(args)?;
            if args.phase != RefreshPhase::Apply {
                crate::logging::log(format!(
                    "startup migration: installer phase={:?} deferred due to incompatible live processes",
                    args.phase
                ));
                return Ok(());
            }
            let replacement = replacement::Replacement::prepare(args, &target)?;
            let from_str = args.from_version.as_deref().unwrap_or(&target.version);
            let from_epoch = blocking.iter().map(|b| b.compat_epoch).min().unwrap_or(1);
            let pending = super::pending::build_pending_record(
                existing_pending.as_ref(),
                from_str,
                &target.version,
                from_epoch,
                effective_required_epoch,
                target.digest(),
                &chrono::Utc::now().to_rfc3339(),
            );
            super::pending::write_pending_migration(&home, &pending)?;
            if let Some(replacement) = replacement {
                replacement.publish(&home, &target, required_epoch, installation)?;
            }
            let labels: Vec<&str> = blocking.iter().map(|b| b.label.as_str()).collect();
            eprintln!(
                "{}",
                crate::theme::Theme::active().warning(&format!(
                    "Installed brain {}; breaking migrations deferred until open Brain TUIs restart ({}).",
                    target.version,
                    labels.join(", ")
                ))
            );
            Ok(())
        }
        super::compat::InstallPlan::ApplyNow => {
            let target = Target::validate(args)?;
            let replacement = replacement::Replacement::prepare(args, &target)?;
            if replacement.is_some() {
                let effective_from = existing_pending
                    .as_ref()
                    .map(|p| p.from_version.as_str())
                    .or(args.from_version.as_deref())
                    .unwrap_or(&target.version);
                super::run_explicit(effective_from, &target.version)?;
            }
            refresh_target(args, &target)?;
            if args.phase == RefreshPhase::Apply {
                super::pending::remove_pending_migration(&home)?;
            }
            if let Some(replacement) = replacement {
                replacement.publish(&home, &target, required_epoch, installation)?;
            }
            Ok(())
        }
    }
}
```

Also expose `pub(super) fn digest(&self) -> &str` on `Target` in `src/startup_migration/skill_refresh/target.rs`, and update `runner::run_installer` (`__migrate`) so upgrades use `Guard::exclusive_startup` and downgrades use `Guard::exclusive_downgrade`.

- [ ] **Step 2: Add `settle_pending_if_needed` in `src/startup_migration/runner.rs` with unit tests**

```rust
/// Settle deferred breaking migrations once all incompatible live TUIs/servers
/// have exited. Returns `Ok(guard)` with shared `startup.lock` ready for
/// ordinary dispatch, or `Err(PendingMigrationBlockedError)` if incompatible
/// processes are still running.
pub fn settle_pending_if_needed(
    guard: invocation::Guard,
) -> Result<invocation::Guard> {
    let home = home_dir()?;
    let Some(_) = super::pending::read_pending_migration(&home)? else {
        return Ok(guard);
    };
    drop(guard);
    let _exclusive = invocation::Guard::exclusive_startup(invocation::DEFAULT_EXCLUSIVE_WAIT)?;
    let Some(pending) = super::pending::read_pending_migration(&home)? else {
        drop(_exclusive);
        return invocation::Guard::ordinary();
    };
    sync_engine::stop_runners(&home)?;
    wait_for_exiting_old_server(&home, pending.required_epoch, std::time::Duration::from_secs(3))?;
    let live = super::live::scan_live_instances(&home)?;
    let blocking: Vec<String> = live
        .iter()
        .filter(|inst| !super::compat::instance_compatible_with(inst.compat_epoch, pending.required_epoch))
        .map(super::live::LiveInstance::label)
        .collect();
    if !blocking.is_empty() {
        return Err(anyhow::Error::new(super::pending::PendingMigrationBlockedError {
            to_version: pending.to_version,
            blocking_labels: blocking,
        }));
    }
    let current = env!("CARGO_PKG_VERSION");
    eprintln!(
        "{}",
        crate::theme::Theme::active().info(&format!(
            "Applying deferred Brain migrations ({} -> {current})…",
            pending.from_version
        ))
    );
    run_explicit(&pending.from_version, current)?;
    super::pending::remove_pending_migration(&home)?;
    drop(_exclusive);
    invocation::Guard::ordinary()
}
```

Helper `wait_for_exiting_old_server(home, required_epoch, timeout)`:
- If incompatible instances contain any `LiveKind::Tui`, return immediately (don't waste 3s waiting while a TUI is open).
- If only incompatible `LiveKind::Server` exists, poll every `50ms` up to `timeout`; if after `500ms` it's still alive, call `stop_idle_background_server(home, remaining)` so both mid-shutdown servers from `Restart brain` and forgotten background habits servers clear seamlessly!

Add unit tests in `runner.rs` covering:
- `settle_pending_blocks_when_incompatible_tui_is_alive`
- `settle_pending_applies_and_removes_marker_once_quiescent`

- [ ] **Step 3: Run tests**

Run: `cargo test --release startup_migration::`
Expected: PASS

- [ ] **Step 4: Commit**

```bash
git add src/startup_migration/skill_refresh.rs src/startup_migration/skill_refresh/target.rs src/startup_migration/runner.rs src/startup_migration/mod.rs
git commit -m "feat(install): support live upgrades and deferred breaking-migration settlement"
```

---

### Task 6: Startup Settlement, Escape-Hatch Routing, and Explicit `startup.lock` -> `LiveGuard` Handoff

help-me-pick: implement L3 (hours=2.0 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Modify: `src/main.rs:1-155`
- Modify: `src/command/dispatch.rs:1-240`
- Modify: `src/command/server/lifecycle.rs:1-29`
- Modify: `src/server/mod.rs:65-85`
- Modify: `src/server/lifecycle/process/run_loop.rs:19-60`
- Modify: `src/command/tasks.rs:10-210`
- Modify: `src/command/tasks/browse.rs:85-115`
- Modify: `src/tui/launch.rs:1-21`
- Modify: `src/tui/runtime/builder.rs:100-205`
- Modify: `src/tui/runtime/mod.rs:1-142`
- Modify: `src/tui/runtime/shutdown.rs:1-135`
- Modify: `src/tui/event_loop/setup/mod.rs:1-31`

- [ ] **Step 1: Add pure `is_pre_guard_escape_hatch(&Cli) -> bool` classifier and unit tests in `src/main.rs`**

```rust
fn is_pre_guard_escape_hatch(cli: &brain::cli::Cli) -> bool {
    matches!(
        &cli.command,
        Some(brain::cli::Cmd::Killall)
            | Some(brain::cli::Cmd::Server(brain::cli::ServerArgs {
                action: brain::cli::ServerAction::Status
            }))
    )
}
```

Unit tests in `src/main.rs`:
- `killall_and_server_status_bypass_pending_migration_gate`
- `server_run_and_ordinary_commands_do_not_bypass_gate`

- [ ] **Step 2: Wire escape-hatch dispatch, `settle_pending_if_needed`, exit code `75`, and `exec_restart` in `src/main.rs`**

1. Right after `InternalMigration` and `RefreshWorkspaceSkills`, handle `is_pre_guard_escape_hatch(&cli)` directly (`Cmd::Killall` -> `brain::command::server::killall()`; `ServerAction::Status` -> `brain::command::server::run_server(args, None)`), exiting cleanly without touching `startup.lock` or `run_current()`.
2. Acquire `let invocation = brain::startup_migration::invocation::Guard::ordinary()?;`.
3. Call `let invocation = match brain::startup_migration::settle_pending_if_needed(invocation) { Ok(g) => g, Err(err) => exit_with_error(&err, None, false) };`, where `exit_with_error` checks `brain::startup_migration::pending::is_pending_migration_blocked(error)` and exits with `PENDING_MIGRATION_EXIT_CODE` (`75`)!
4. Pass `invocation` into `brain::command::dispatch::run(cli, agent_kind, &bootstrap, invocation)` returning `Result<DispatchOutcome>`.
5. On `Ok(DispatchOutcome::RestartTui)`: drop `log_guard` explicitly, then call `exec_restart()?` (which resolves `std::env::current_exe()` with fallback to `argv[0]`/`~/.local/bin/brain`, preserves `std::env::args_os().skip(1)`, and calls safe `std::os::unix::process::CommandExt::exec`).

- [ ] **Step 3: Thread `invocation::Guard` cleanly to `LiveGuard` handoff in shared server and TUI runtime**

- **`brain server run` (`run_loop.rs`):**
  - Accept `startup_guard: Option<crate::startup_migration::invocation::Guard>` on `run_process` (and `server::run_with_guard` / `server::run_background_with_guard`).
  - Immediately after `ElectionGuard::adopt(paths, generation)?`, register `let _live = crate::startup_migration::live::LiveGuard::register_server(&runtime_home)?;` and immediately `drop(startup_guard);`!
  - `_live` stays alive until `run_process` exits (cleaning up on drop).
- **Brain TUI (`TuiLaunch` -> `RuntimeBuilder::start` -> `TuiRuntime`):**
  - Export `pub(crate) use runner::home_dir;` from `src/startup_migration/mod.rs` so `RuntimeBuilder` and `tick.rs` share the exact `HOME` resolution path.
  - Add `pub(crate) startup_guard: Option<crate::startup_migration::invocation::Guard>` to `TuiLaunch`.
  - Add `pub(crate) enum TuiExit { Quit, Restart }` returned by `event_loop`, `TuiRuntime::run`, `run_tui`, `tasks::browse`, `tasks::launch` (for interactive path), and mapped to `DispatchOutcome::Completed | DispatchOutcome::RestartTui` in `dispatch::run`.
  - In `RuntimeBuilder::start`, immediately after `acquire_workspace_boundary()` acquires `singleton`, register `let live = LiveGuard::register_tui(&crate::startup_migration::home_dir()?, workspace.id(), workspace.name().as_str())?;`, then `drop(startup_guard)` (taken from `self.launch`)!
  - Store `_live: LiveGuard` in `TuiRuntime` right above `singleton: Guard` so both outlive `TuiRuntime::shutdown()` and drop cleanly when `TuiRuntime` drops before `exec_restart()`.

- [ ] **Step 4: Run targeted tests across startup, server lifecycle, and TUI runtime**

Run: `cargo test --release startup_migration:: server::lifecycle:: tui::runtime::`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add src/main.rs src/command/dispatch.rs src/command/server/lifecycle.rs src/server/mod.rs src/server/lifecycle/process/run_loop.rs src/command/tasks.rs src/command/tasks/browse.rs src/tui/launch.rs src/tui/runtime/builder.rs src/tui/runtime/mod.rs src/tui/runtime/shutdown.rs src/tui/event_loop/setup/mod.rs
git commit -m "feat(runtime): hand off startup lock to live guards and add escape-hatch and restart plumbing"
```

---

### Task 7: Running-TUI Update Indicator and `Restart brain` Command-Palette Action

help-me-pick: implement L2 (hours=1.5 cause=known material=familiar stakes=medium verified=yes)

**Files:**
- Create: `src/tui/update_notice.rs`
- Modify: `src/tui/mod.rs:25-75`
- Modify: `src/tui/state/status.rs:15-90,260-285`
- Modify: `src/tui/runtime/tick.rs:10-195`
- Modify: `src/tui/draw/mod.rs:36-70`
- Modify: `src/tui/action/global.rs:75-138`
- Modify: `src/tui/palette/context.rs:55-96`
- Modify: `src/tui/palette/command/catalog.rs:90-105`
- Modify: `src/tui/palette/command/naming.rs:50-145`
- Modify: `src/tui/app_actions/targets.rs:20-36`
- Modify: `src/tui/app_actions/global.rs:95-110`
- Modify: `src/tui/state/shell.rs:14-35,90-125`
- Modify: `src/tui/event_loop/run.rs:35-115`
- Modify: `src/tui/tests/palette_sections/parent_set.rs:60-90`

- [ ] **Step 1: Create `src/tui/update_notice.rs` with failing unit tests, then implement**

```rust
//! Non-blocking detection and formatting of live Brain binary updates.

use std::path::Path;

use crate::startup_migration::pending::{
    InstalledVersion, PendingMigration, read_installed_version, read_pending_migration,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AvailableUpdate {
    pub(crate) installed_version: String,
    pub(crate) migration_pending: bool,
}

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

#[must_use]
pub(crate) fn format_restart_palette_label(update: Option<&AvailableUpdate>) -> String {
    match update {
        Some(u) if u.migration_pending => {
            format!("Restart brain (apply pending v{} migrations)", u.installed_version)
        }
        Some(u) => format!("Restart brain (update to v{})", u.installed_version),
        None => "Restart brain".to_owned(),
    }
}

#[must_use]
pub(crate) fn probe_available_update_at(home: &Path, running_version: &str) -> Option<AvailableUpdate> {
    let installed = read_installed_version(home).ok().flatten();
    let pending = read_pending_migration(home).ok().flatten();
    detect_available_update(running_version, installed.as_ref(), pending.as_ref())
}
```

Unit tests in `src/tui/update_notice.rs`:
- `detect_returns_none_when_running_matches_installed_and_no_pending`
- `detect_returns_compatible_update_when_installed_version_differs`
- `detect_prefers_pending_migration_flag_over_installed_version`
- `format_strip_and_palette_label_distinguish_compatible_vs_pending`

- [ ] **Step 2: Wire throttled update polling into `StatusState`, `tick.rs`, and `draw/mod.rs`**

- `StatusState`: add `available_update: Option<AvailableUpdate>` with `available_update(&self)` and `set_available_update(&mut self, update: Option<AvailableUpdate>)`.
- `tick.rs`: on the existing 5-second cadence in `tick_log_companions` (or a sibling 5-second helper `tick_available_update(&mut app)`), call `probe_available_update_at(&home, env!("CARGO_PKG_VERSION"))` and update `app.status.set_available_update(update)`.
- `draw/mod.rs`: directly below the `pending > 0` task-save strip block, if `let Some(update) = app.status.available_update()`, reserve 1 line from `area` (`Layout::vertical([Constraint::Min(0), Constraint::Length(1)])`) and render `format_update_strip(update)` using bright yellow (`Color::LightYellow`) when `update.migration_pending` and `crate::render::TEXT_DIM` otherwise.

- [ ] **Step 3: Wire `GlobalAction::RestartBrain` through palette, `ShellState`, and `event_loop`**

- `src/tui/action/global.rs`: add `RestartBrain` variant before `Quit` (`shortcut()` returns `None`).
- `src/tui/palette/context.rs`: add `pub(crate) available_update: Option<crate::tui::update_notice::AvailableUpdate>` (default `None`).
- `src/tui/app_actions/targets.rs`: populate `available_update: self.status.available_update().cloned()`.
- `src/tui/palette/command/catalog.rs`: add `Global(GlobalAction::RestartBrain)` right before `Global(GlobalAction::Quit)`.
- `src/tui/palette/command/naming.rs`: route `GlobalAction::RestartBrain` in `global_label` to `crate::tui::update_notice::format_restart_palette_label(context.available_update.as_ref())`.
- `src/tui/state/shell.rs`: add `restart_requested: bool`, `request_restart(&mut self)`, `take_restart_request(&mut self) -> bool`.
- `src/tui/app_actions/global.rs`: `GlobalAction::RestartBrain => self.shell.request_restart()`.
- `src/tui/event_loop/run.rs`: change `update_application` to return `Option<TuiExit>` (`None`, `Some(TuiExit::Quit)`, `Some(TuiExit::Restart)`), respecting `app.task_changes_allow_quit()` for both quit and restart so in-flight task mutations are never dropped!
- Update `src/tui/tests/palette_sections/parent_set.rs` (assert `GlobalAction::RestartBrain` is always listed and verify dynamic wording changes when `available_update` is set!).

- [ ] **Step 4: Run TUI and shortcut/palette guard tests**

Run: `cargo test --release tui:: tasks::shortcuts::`
Expected: PASS (including all palette completeness and shortcut parity guards)

- [ ] **Step 5: Commit**

```bash
git add src/tui/
git commit -m "feat(tui): add live update indicator and Restart brain command-palette action"
```

---

### Task 8: End-to-End Integration Tests, Version Bump (`0.114.0`), and Brain Docs

help-me-pick: implement L2 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Files:**
- Create: `tests/live_updates.rs`
- Modify: `Cargo.toml:1-15`
- Modify: `Cargo.lock`
- Modify: `docs/architecture.md`
- Modify: `docs/features.md`
- Modify: `docs/keybindings.md`
- Modify: `docs/decisions.md`
- Modify: `docs/testing.md`

- [ ] **Step 1: Write `tests/live_updates.rs` covering every live-update, deferral, escape-hatch, and downgrade scenario**

Include real-process integration tests using `env!("CARGO_BIN_EXE_brain")` and temporary `HOME`/`BIN_DIR`:
1. `same_epoch_refresh_succeeds_while_live_tui_and_server_guards_are_held`: register `LiveGuard::register_tui` + `LiveGuard::register_server` in `HOME/.cache/brain/live/`, run `__refresh-workspace-skills` (`prepare`, `preflight`, `apply --replace-binary`), assert exit `0`, installed binary updated, `installed-version.json` written, `pending.json` absent, and live guards undisturbed.
2. `pending_breaking_migration_blocks_ordinary_commands_with_exit_75_and_allows_escape_hatches`: write a `pending.json` with `required_epoch: 2` while a `LiveGuard` with `compat_epoch: 1` is held; assert `brain workspace list` and `brain skills sync` exit with status `75` and mention `Restart brain` / `killall`; assert `brain --version`, `brain server status`, and `brain killall` succeed; drop the `LiveGuard`; assert `brain workspace list` automatically settles `pending.json` (removes it) and exits `0`.
3. `chained_pending_updates_preserve_earliest_from_version`: verify `build_pending_record` + `write_pending_migration` + settlement across `0.113.0 -> 0.115.0 -> 0.116.0`.
4. `downgrade_refuses_when_live_tui_guard_or_pending_migration_exists`: verify downgrade `__refresh-workspace-skills` refuses while `LiveGuard` is held or `pending.json` exists, and succeeds once cleared.
5. `downgrade_migration_cleans_up_live_update_state`: invoke `__migrate --from-version 0.114.0 --to-version 0.113.4` and verify `live/`, `startup.lock`, `installed-version.json`, and `migrations/pending.json` are removed.

- [ ] **Step 2: Run new integration suite**

Run: `cargo test --release --test live_updates`
Expected: PASS

- [ ] **Step 3: Bump `Cargo.toml` (`0.113.4` -> `0.114.0`) + `Cargo.lock` and update all required Brain docs**

Update:
- `Cargo.toml` (`version = "0.114.0"`) and refresh `Cargo.lock` via `cargo check --release`.
- `docs/architecture.md`: Document `startup.lock`, `~/.cache/brain/live/`, `RUNTIME_COMPAT_EPOCH`, deferred migrations (`pending.json`), `installed-version.json`, and `TuiExit::Restart`.
- `docs/features.md`: Document live forward updates, running-TUI update indicator, `Restart brain` palette command, and pending-migration CLI behavior (`--version`, `server status`, `killall` escape hatches, exit `75`).
- `docs/keybindings.md`: Add `Restart brain` to the command-palette list.
- `docs/decisions.md`: Record design rationale for compat-epoch live upgrades, separating `startup.lock` from `invocations.lock`, deferred breaking migrations, idle background server stopping, and downgrade quiescence.
- `docs/testing.md`: Document `runtime_compat_epoch_contract_guard` and `tests/live_updates.rs`.

- [ ] **Step 4: Run full Brain release test suite and strict Clippy**

Run: `cargo test --release && cargo clippy --release --all-targets -- -D warnings`
Expected: PASS with zero warnings

- [ ] **Step 5: Commit**

```bash
git add tests/live_updates.rs Cargo.toml Cargo.lock docs/architecture.md docs/features.md docs/keybindings.md docs/decisions.md docs/testing.md
git commit -m "feat(install): ship live Brain updates (0.114.0) with tests and docs"
```

---

### Task 9: Companion `jpsyx-configs` Changes (Live Workstation Installs, Post-Install `avandarmini` Bounce, Deferred Skills Sync)

help-me-pick: implement L2 (hours=1.0 cause=known material=familiar stakes=medium verified=yes)

**Worktree:** Create `feat/live-brain-updates` in `jpsyx-configs` via `cd ~/src/jpsyx/jpsyx-configs && wt new feat live-brain-updates origin/main`.

**Files:**
- Modify: `jpsyx-cli/src/brain_receiver.rs:1-602`
- Modify: `jpsyx-cli/src/modules.rs:325-336`
- Modify: `jpsyx-cli/src/brain.rs:46-135`
- Modify: `jpsyx-cli/tests/brain_receiver_update.rs:1-570`
- Modify: `docs/modules.md`
- Modify: `docs/architecture.md`

- [ ] **Step 1: Update `jpsyx-cli/tests/brain_receiver_update.rs` and unit tests in `brain_receiver.rs` / `brain.rs` for RED**

Update and add tests:
- Non-receiver workstation install succeeds even when `~/.cache/brain/workspaces/ws-1/tui.lock` and `~/.cache/brain/server/process.json` contain the current process's live PID.
- Receiver host (`avandarmini`):
  - Active receivers stay running while `install.sh` executes (verify the stub `install.sh` sees `session-brain` and `session-family` STILL PRESENT during install!).
  - After a successful `install.sh`, only previously active receivers are stopped, quiescence wait checks `live/*.lock` + `startup.lock` + legacy files, and those receivers are restarted.
  - When `install.sh` fails, active receivers are NOT stopped or restarted.
- `brain::run`: when stub `run.sh skills sync` exits with code `75`, `Report` marks `deferred: true` (or prints a non-error yellow deferred notice) and does not emit `brain skills sync failed:`.

- [ ] **Step 2: Run RED tests in `jpsyx-cli`**

Run: `cargo test --manifest-path jpsyx-cli/Cargo.toml --test brain_receiver_update`
Expected: FAIL

- [ ] **Step 3: Implement `run_with_receiver_refresh` in `jpsyx-cli/src/brain_receiver.rs`, wire in `modules.rs`, and update `jpsyx-cli/src/brain.rs`**

In `jpsyx-cli/src/brain_receiver.rs`:
- Delete `ensure_local_brain_inactive`.
- Replace `run_with_receivers_paused` with `run_with_receiver_refresh`:

```rust
pub fn run_with_receiver_refresh<F>(ctx: &Ctx, name: &str, dir: &Path, action: F) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    if !is_brain_checkout(dir) || !is_receiver_host(ctx) {
        return action();
    }

    let local_bin = ctx.home.join(".local/bin");
    let stop_script = local_bin.join(STOP_BIN);
    let start_script = local_bin.join(START_BIN);
    if !is_runnable(&stop_script) || !is_runnable(&start_script) {
        return action();
    }

    let active = active_receiver_workspaces();
    action()?;

    if active.is_empty() {
        return Ok(());
    }

    println!(
        "{}",
        style::dim(&format!(
            "restarting brain receiver(s) ({}) to activate update …",
            active.join(", ")
        ))
    );

    let mut stopped = Vec::with_capacity(active.len());
    for &workspace in &active {
        if let Err(stop_error) = run_receiver_script(&stop_script, workspace, &ctx.home) {
            let restart_errors = restart_workspaces(&start_script, &stopped, &ctx.home);
            if restart_errors.is_empty() {
                bail!("installed {name}, but failed to restart brain receiver(s): {stop_error}");
            }
            bail!(
                "installed {name}, but {stop_error}; also failed to restart brain receiver(s): {} \
                 (run `start-brain-receiver` to recover)",
                restart_errors.join("; ")
            );
        }
        stopped.push(workspace);
    }

    if !wait_for_quiescence_with(&ctx.home, QUIESCENCE_TIMEOUT, QUIESCENCE_POLL_INTERVAL) {
        eprintln!(
            "{}",
            style::yellow(&format!(
                "⚠️ Brain is still active after stopping receiver(s) ({}); \
                 continuing to restart.",
                stopped.join(", ")
            ))
        );
    }

    let restart_errors = restart_workspaces(&start_script, &stopped, &ctx.home);
    combine_outcomes(Ok(()), name, &restart_errors)
}
```

Also extend `brain_processes_quiescent(home)` to check `startup.lock` (in addition to `invocations.lock`) and locked `.lock` files under `~/.cache/brain/live/`.

In `jpsyx-cli/src/brain.rs`:
- Handle `o.status.code() == Some(75)` by printing `style::yellow("brain skills sync deferred until open Brain TUIs restart")` and returning `Report::default()` (non-fatal).

Update `docs/modules.md` and `docs/architecture.md` in `jpsyx-configs`.

- [ ] **Step 4: Run full `jpsyx-cli` tests and strict Clippy**

Run: `cargo test --manifest-path jpsyx-cli/Cargo.toml && cargo clippy --manifest-path jpsyx-cli/Cargo.toml --all-targets -- -D warnings`
Expected: PASS with zero warnings

- [ ] **Step 5: Commit in `jpsyx-configs` worktree**

```bash
git add jpsyx-cli/src/brain_receiver.rs jpsyx-cli/src/modules.rs jpsyx-cli/src/brain.rs jpsyx-cli/tests/brain_receiver_update.rs docs/modules.md docs/architecture.md
git commit -m "feat(modules): allow live Brain updates and bounce avandarmini receivers post-install"
```

---

## Final Review

help-me-pick: bug-hunting-and-code-review L3 (hours=1.5 cause=unknown material=familiar stakes=high verified=yes)

- [ ] Run `/avandar-code-review` (Auto mode) across `brain` worktree (`feat/live-brain-updates`) and fix all findings.
- [ ] Run full `/review-prep` (walkthrough deliverable saved to `docs/code-walkthroughs/2026-12-09_live-brain-updates.md` and committed in worktree).
- [ ] Run `/avandar-code-review` (Auto mode) across `jpsyx-configs` worktree (`feat/live-brain-updates`) and fix all findings.
- [ ] Re-run `cargo test --release && cargo clippy --release --all-targets -- -D warnings` in `brain` and `cargo test && cargo clippy --all-targets -- -D warnings` in `jpsyx-configs`.
