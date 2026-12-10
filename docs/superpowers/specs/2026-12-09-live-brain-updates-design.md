# Live Brain Updates Design

**Status:** Approved for implementation
**Date:** 2026-12-09
**Target versions:** `brain` `0.114.0` (additive live-update lifecycle, compat-epoch fencing, TUI update indicator, and `Restart brain` palette command); companion update in `jpsyx-configs` (`jpsyx-cli`)
**Repositories:** `jpsyx/brain` (primary), `jpsyx/jpsyx-configs` (companion)

---

## 1. Problem, Root Cause, and Goals

### Problem

Running `jpsyx update` (or `./install.sh`) regularly fails whenever Brain is running, reporting that a Brain TUI or Brain server is active. Because the Brain TUI is designed to stay open for days and `brain habits` keeps a shared background server running indefinitely, routine updates are routinely blocked and force the user to close Brain before updating.

### Root cause

Replacing an executable via atomic POSIX `rename` is already safe on macOS while processes run: existing processes continue executing their mapped old inode in memory. Updates block today because of two coupled gates:

1. **Machine-wide lifetime lock in `brain`:** When downgrade protection was added, `src/main.rs` began acquiring a shared flock on `~/.cache/brain/invocations.lock` and holding it for the entire lifetime of every process, including long-lived TUIs and the shared HTTP server. Every `install.sh` run calls `__refresh-workspace-skills` / `__migrate`, which requires an exclusive flock on `invocations.lock` plus zero live `tui.lock` or `~/.cache/brain/server/process.json` PIDs (`src/startup_migration/invocation.rs`, `quiescence.rs`), even on routine forward patch upgrades with zero schema or protocol changes.
2. **Pre-compile mirror check in `jpsyx-configs`:** On non-receiver hosts, `jpsyx-cli/src/brain_receiver.rs::ensure_local_brain_inactive()` mirrors Brain's gate and fails fast before compiling whenever any TUI or server PID is alive. On `avandarmini`, `jpsyx-cli` stops the `brain` and `family` tmux receivers before `cargo build --release`, keeping email/SMS receivers offline throughout compilation.

A naive lock removal is unsafe because `jpsyx update` immediately invokes `brain skills sync` (via `jpsyx-cli/src/brain.rs`) right after installation, launching the new binary and executing `startup_migration::run_current()` while an older TUI and shared server are still open.

### Goals

1. **Every forward upgrade and reinstall succeeds live** while Brain TUIs and/or the shared server are running, with zero disruption to open TUIs or habits browser tabs on compatible releases.
2. **Zero mixed-schema corruption:** Breaking changes to `state.db`, the shared-server control protocol, workspace registries, or skill manifest schemas are explicitly gated by a runtime compatibility epoch and deferred until older-epoch processes exit.
3. **Clear, conventional UX:** Running TUIs detect the updated binary without spawning subprocesses, display a subtle update indicator (escalating to amber when a breaking migration is pending), and provide a one-action `Restart brain` command-palette entry that cleanly restarts in place.
4. **Zero-compile-downtime receiver updates on `avandarmini`:** `jpsyx update` builds and installs Brain live while receivers keep serving, then bounces only the active receivers right after installation succeeds.
5. **Preserve full downgrade safety:** Explicit downgrades (`./install.sh --target-source ...`) keep strict quiescence guarantees and all existing rollback/replica safeguards.

### Non-goals

- Hot live downgrades while TUIs are running (downgrades remain rare, explicit, and quiescence-gated).
- Live hot-reloading of a TUI process's in-memory code without restarting the TUI.
- Versioned side-by-side binary launcher shims (atomic replacement at `$BIN_DIR/brain` stays intact so `jpsyx-cli` executable fingerprinting continues working unchanged).

---

## 2. Approach Selection & Recorded Decisions

| Decision | Chosen design | Rationale |
| --- | --- | --- |
| **A1: Live-update architecture** | **Compat-epoch live upgrades with deferred breaking migrations** | Lets `jpsyx update` succeed on 100% of forward upgrades while protecting `state.db`, IPC, and skills on rare breaking releases, without breaking `jpsyx-cli` SHA-256 executable ownership tracking. |
| **B1: Running-TUI UX** | **Subtle update indicator + `Restart brain` command-palette action** | Mirrors VS Code and Chrome: undisturbed work on compatible updates, clear visibility when a breaking migration awaits restart, and one-step clean in-place restart. |
| **C1: `avandarmini` receiver handling** | **Build and install live, then bounce active receivers after install** | Keeps email and SMS receivers online through the entire Rust build, avoids taking receivers down if a build fails, and ensures headless receivers promptly activate the new binary and settle any deferred migrations. |
| **D1: CLI behavior while breaking migration is pending** | **Fail fast on ordinary commands; keep `--help`, `--version`, `server status`, and `killall` working** | Guarantees new code never touches an unmigrated DB or mismatched server protocol, preserves `brain killall` as an escape hatch, and keeps `jpsyx update` exiting `0` because `brain skills sync` is non-fatal in `jpsyx sync`. |

---

## 3. Compatibility Epoch, Short-Lived Startup Lock, and Live Process Registry

### 3.1 Runtime Compatibility Epoch (`src/startup_migration/compat.rs`)

Introduce a single machine-local compatibility epoch constant:

```rust
/// Monotonic compatibility epoch for coexisting live Brain TUIs, shared servers,
/// and newly launched CLI invocations.
///
/// Bump ONLY when an older live TUI or shared server cannot safely coexist with
/// the new binary's on-disk migrations, `state.db` schema, control socket
/// protocol, workspace/user registry schemas, or managed skill package format.
pub const RUNTIME_COMPAT_EPOCH: u32 = 1;
```

- **Initial epoch compatibility:** Epoch `1` is wire-compatible and schema-compatible with `0.112.x` and `0.113.x` binaries (`CONTROL_PROTOCOL_VERSION == 2`, `state.db` `user_version == 14`, `REGISTRY_SCHEMA_VERSION == 4`, `USERS_SCHEMA_VERSION == 1`, `TASK_SCHEMA_VERSION == 2`, skill install `schema_version == 2`, `compatibility_revision == 2`). Consequently, even the very first live upgrade onto `0.114.0` introduces zero breaking changes.
- **Migration tagging and epoch invariant:** Extend `Migration` in `src/startup_migration/mod.rs` with `compat_epoch: u32` (all 18 historical migrations plus the new `0.114.0` live-updates migration carry `compat_epoch: 1`). Every forward upgrade to the current binary requires `RUNTIME_COMPAT_EPOCH` directly (handling single-version upgrades, multi-version jumps, and non-migration IPC bumps uniformly), and a unit test asserts that every entry in `MIGRATIONS` satisfies `migration.compat_epoch <= RUNTIME_COMPAT_EPOCH`.
- **Contract guard test:** Add a dedicated unit test `runtime_compat_epoch_contract_guard` pinning:
  - `crate::server::control::CONTROL_PROTOCOL_VERSION == 2`
  - `crate::state::CURRENT_SCHEMA_VERSION == 14` (exposed `pub(crate)` from `src/state/manual_session/schema.rs::VERSION`)
  - `crate::workspace::REGISTRY_SCHEMA_VERSION == 4`
  - `crate::users::USERS_SCHEMA_VERSION == 1`
  - `crate::tasks::schema::TASK_SCHEMA_VERSION == 2`
  - `crate::skills::install_transaction::InstallVersion::current().compatibility_revision == 2`
  - `Profile::Current.schema() == 2`
  - `RUNTIME_COMPAT_EPOCH == 1`
  When any pinned contract changes in the future, the test fails with an explicit prompt to verify live coexistence and bump `RUNTIME_COMPAT_EPOCH` if breaking.

### 3.2 Short-Lived Startup Lock (`~/.cache/brain/startup.lock`)

Split process lifetime tracking from startup/install serialization:

- **New lock file:** `~/.cache/brain/startup.lock` (mode `0o600`, `O_NOFOLLOW | O_NONBLOCK`, owner-verified just like `invocations.lock`).
- **Ordinary short-lived CLI commands:** Acquire a **shared** flock on `startup.lock` at entry (via `Guard::ordinary()`) and hold it for the command's duration. Still runs `verify_executable(current_exe(), CARGO_PKG_VERSION)` after acquisition so a binary spawned immediately before an atomic rename fails fast and asks the caller to retry.
- **Long-lived processes (`brain` TUI and `brain server run`):**
  1. Acquire shared `startup.lock` at `main.rs` entry.
  2. Complete startup migrations, pending-migration checks, and bootstrap while holding shared `startup.lock`.
  3. **Handoff invariant (race-free):** Before releasing `startup.lock`, acquire and flock a per-process live-instance record in `~/.cache/brain/live/`. Only AFTER that per-process lock is acquired and written does the process drop `startup.lock`.
  4. **Never gap-visible:** At every instant, a live TUI or server holds either shared `startup.lock` or its own flocked record in `~/.cache/brain/live/`.
- **Installer exclusive lock (`Guard::exclusive_startup(wait)`):**
  - Acquires an exclusive flock on `startup.lock` with a bounded retry loop (default `5 seconds`, polling every `50 ms`), printing a themed progress line (`Waiting for active Brain commands to finish…`) only if contended past `250 ms`.
  - Transient short-lived CLI commands (`brain tasks`, `brain sync --if-idle`, hooks) drain in milliseconds instead of spuriously failing installation.
- **Legacy `invocations.lock` retention for downgrades:**
  - New binaries (`>= 0.114.0`) do not hold `invocations.lock` during ordinary runs.
  - Explicit **downgrades** still acquire an exclusive flock on BOTH `startup.lock` AND `invocations.lock` and run legacy `quiescence::check()` so pre-`0.114.0` binaries and legacy installers remain strictly fenced.

### 3.3 Kernel-Locked Live Process Registry (`src/startup_migration/live.rs`)

Directory: `~/.cache/brain/live/` (mode `0o700`, owner-verified).

Each live long-running process owns one mode-`0600` file named:
- `tui-<pid>-<uuid>.lock` for a Brain TUI
- `server-<pid>-<uuid>.lock` for the shared HTTP server

File contents (JSON, `#[serde(deny_unknown_fields)]`):

```json
{
  "schema_version": 1,
  "kind": "tui",
  "pid": 48210,
  "version": "0.114.0",
  "compat_epoch": 1,
  "workspace_id": "2c84d628-9f5b-4a30-b96f-5c9b047cb50c",
  "workspace_name": "brain"
}
```

For `kind = "server"`, `workspace_id` and `workspace_name` are `None` (omitted).

#### Liveness probing and cleanup

- **Acquire (`LiveGuard::register`):** Create the file with `O_CREAT | O_EXCL | O_NOFOLLOW` mode `0o600`, take a non-blocking exclusive `flock` on the FD, write JSON + `flush`, and retain the `File` in `LiveGuard` until process exit (`Drop` removes the file while still holding the lock, then closes the FD).
- **Scan (`scan_live_instances(home)`):**
  1. Verify directory ownership (`open_verified_owned_directory_beneath`).
  2. For each regular `.lock` file in `~/.cache/brain/live/`:
     - Attempt non-blocking `try_lock_exclusive()`.
     - **`WouldBlock`:** The owner process is guaranteed alive by the kernel (immune to PID reuse). Parse JSON and include it in the returned `Vec<LiveInstance>` (if unreadable/corrupt while locked, conservatively report an unknown-epoch `LiveInstance` with `compat_epoch: 0` so breaking migrations defer safely).
     - **`Ok(())`:** The owner died without cleanup (e.g. `SIGKILL`). Unlink the stale lockfile immediately and skip it.
  3. **Conservative legacy fallback:** Also inspect legacy `~/.cache/brain/workspaces/*/tui.lock` and `~/.cache/brain/server/process.json` for PIDs that are alive via `pid_alive(pid)` and not already represented in `live/*.lock`. Report every such pre-live-update process conservatively as `compat_epoch: 0`.
     - **Bootstrap upgrade rule (`0.112.x`/`0.113.x` -> `0.114.0`):** Because `0.114.0` has `RUNTIME_COMPAT_EPOCH == 1` and introduces zero breaking schema or IPC changes relative to `0.112.x` and `0.113.x`, pure predicate `instance_compatible_with(instance_epoch: u32, target_epoch: u32) -> bool` returns `true` when `target_epoch == 1` or `instance_epoch >= target_epoch`. When a future breaking release bumps `RUNTIME_COMPAT_EPOCH` to `2`, any epoch-`0` or epoch-`1` live process has `instance_epoch < 2` and triggers deferred migration.

#### Placement of `LiveGuard`

- **TUI (`src/tui/runtime/`):** `TuiRuntime` acquires `LiveGuard::register(LiveKind::Tui, ...)` inside `RuntimeBuilder::start()` right after `WorkspaceSingleton` and before dropping the startup `Guard` passed in from `main.rs`, and stores `_live: LiveGuard` right beside `singleton` so both are released only after `TuiRuntime::shutdown()` completes.
- **Shared server (`src/server/lifecycle/process/run_loop.rs`):** `run_process` acquires `LiveGuard::register(LiveKind::Server, ...)` right after `ElectionGuard::adopt` and before dropping the startup `Guard` passed in from `main.rs`, retaining it until `run_process` returns.

---

## 4. Installer Protocol, Installed-Version Metadata, and Deferred Migrations

### 4.1 Durable Metadata Files (`src/startup_migration/pending.rs`)

Both files live in `~/.cache/brain/` (mode `0o600`, written via atomic temp-file + `sync_all` + `rename`):

1. **Installed-version metadata (`~/.cache/brain/installed-version.json`):**
   Written on every successful binary publication by the installer coordinator (`replacement.rs`):
   ```json
   {
     "schema_version": 1,
     "version": "0.114.1",
     "compat_epoch": 1,
     "binary_sha256": "<64-char hex>"
   }
   ```
   Used by running TUIs to detect newly installed versions in O(1) without spawning subprocesses.

2. **Pending-migration marker (`~/.cache/brain/migrations/pending.json`):**
   Written ONLY when a breaking-epoch forward upgrade installs the new binary while at least one incompatible live TUI or leased server is still running:
   ```json
   {
     "schema_version": 1,
     "from_version": "0.114.0",
     "to_version": "0.115.0",
     "from_epoch": 1,
     "required_epoch": 2,
     "target_sha256": "<64-char hex>",
     "created_at": "2026-12-09T20:15:00Z"
   }
   ```
   **Chained live updates:** If `pending.json` already exists when another forward upgrade runs while the old TUI is still open, preserve `existing.from_version`, `existing.from_epoch`, and `existing.created_at`; update `to_version` to the newly installed version, `required_epoch = existing.required_epoch.max(new_required_epoch)`, and `target_sha256` to the new binary's digest. The version stamp `~/.config/brain/migrations/version` remains at `from_version` until settlement completes.

### 4.2 Stopping Idle Background-Only Servers (`src/startup_migration/live.rs`)

Helper `stop_idle_background_server(home: &Path, timeout: Duration) -> Result<bool>`:

1. Probe the shared server via `ServerClient::default().snapshot()`.
2. If no server is running, return `Ok(false)`.
3. If `snapshot.live_leases > 0`, a TUI is actively attached: do NOT stop the server; return `Ok(false)`.
4. If `snapshot.live_leases == 0`, the server is a browser-only background server (e.g., started by `brain habits` with no open TUI):
   - Log and print a concise themed progress line (`Stopping idle background Brain server…`).
   - Send `SIGTERM` to `record.pid` (only after verifying the live record / `process.json` matches a live `brain server run` generation).
   - Poll up to `timeout` (default `3 seconds`) until `!pid_alive(record.pid)` and no `live/server-*.lock` holds that PID.
   - Return `Ok(true)`.

**When called:**
- **NOT called** on same-epoch forward upgrades (so open `brain habits` browser tabs stay completely uninterrupted!).
- **Called** on breaking-epoch forward upgrades (when zero live old-epoch TUIs are running, this clears a forgotten habits server so the breaking migration runs immediately with zero deferral!), during explicit downgrades, and during deferred-migration settlement at startup.

### 4.3 Pure Install Mode Classifier (`src/startup_migration/compat.rs`)

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallDirection {
    FreshOrUpgrade,
    Downgrade,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallPlan {
    /// Run migrations, refresh workspace skills, and publish binary now.
    ApplyNow,
    /// Breaking forward upgrade with incompatible live TUI(s): skip live state
    /// mutations, write/update pending.json, and publish the binary now.
    DeferMigrationsAndPublish { blocking: Vec<LiveInstance> },
    /// Downgrade refused because live TUIs/servers exist or pending migrations
    /// have not settled.
    RefuseDowngrade { reason: String },
}
```

Pure function `decide_install_plan(direction, from_version, to_version, required_epoch, live_instances, existing_pending) -> InstallPlan`:

1. **`Downgrade`:**
   - If `existing_pending.is_some()` -> `RefuseDowngrade` naming the unsettled pending migration and instructing the user to close open TUIs and run any Brain command (or reinstall the current version) to settle before downgrading.
   - If any `live_instances` remain (after stopping sync runners and idle background servers) -> `RefuseDowngrade` naming the active TUIs/servers (`Close Brain TUIs before downgrading`).
   - Otherwise -> `ApplyNow`.
2. **`FreshOrUpgrade`:**
   - Compute `effective_required_epoch = existing_pending.map_or(required_epoch, |p| p.required_epoch.max(required_epoch))`.
   - Filter `live_instances` to `blocking`: instances where `!instance_compatible_with(inst.compat_epoch, effective_required_epoch)`.
   - If `blocking.is_empty()` -> `ApplyNow` (which also clears any `existing_pending` once `effective_from -> to_version` succeeds!).
   - Otherwise -> `DeferMigrationsAndPublish { blocking }`.

### 4.4 End-to-End `install.sh` & Coordinator Flow

`install.sh` keeps its exact staged-target SHA-256 verification and 3-phase helper invocation (`prepare`, `preflight`, `apply`), with zero weakening of integrity checks:

1. **Determine `direction` deterministically from existing flags:** `install.sh` already passes `--target-version "$BUILT_VERSION"` and (when an existing binary is installed) `--from-version "$INSTALLED_VERSION"` to all three phases (`prepare`, `preflight`, `apply`). Inside `RefreshWorkspaceSkillsArgs`, infer `InstallDirection::Downgrade` iff `from_version` is `Some(from)` and `Version::parse(from) > Version::parse(target_version)`; otherwise `InstallDirection::FreshOrUpgrade`. No new `install.sh` CLI flags are needed.
2. **Phase `prepare` (`__refresh-workspace-skills --phase prepare`):**
   - Stop sync runners (`stop_runners`).
   - Acquire exclusive `startup.lock` (plus `invocations.lock` if downgrade).
   - If downgrade or breaking upgrade with no live TUIs: `stop_idle_background_server`.
   - Evaluate `decide_install_plan(...)`:
     - `RefuseDowngrade` -> return error immediately (fail fast before touching anything).
     - `DeferMigrationsAndPublish` -> log `"installer prepare: breaking upgrade deferred due to live incompatible processes"` and return `Ok(())` without mutating workspace receive state.
     - `ApplyNow` -> run existing `recovery::prepare(...)`.
3. **Phase `preflight` (`__refresh-workspace-skills --phase preflight`):**
   - Same lock + `decide_install_plan(...)` check.
   - Always run `Target::validate(args)` (digest, `--version`, `--help` probes).
   - If `DeferMigrationsAndPublish`: skip workspace skill preflight and return `Ok(())`.
   - If `ApplyNow`: run existing workspace skill preflight.
4. **Phase `apply` (`__refresh-workspace-skills --phase apply --replace-binary <installed>`):**
   - Stop sync runners, acquire exclusive `startup.lock` (plus `invocations.lock` on downgrade), stop idle background server if needed, evaluate `decide_install_plan(...)`.
   - **If `ApplyNow`:**
     - `effective_from = existing_pending.map(|p| p.from_version).unwrap_or(from_version_or_target)`.
     - Run `run_explicit(effective_from, target.version)` (executes migrations and updates `~/.config/brain/migrations/version`).
     - Run `refresh_target(apply)` (serialized per workspace by `LockedInstall` + `identity.acquire_sync()`).
     - Remove `pending.json` if present.
     - Atomically rename staged binary into `$INSTALLED_BINARY` via `replacement.publish(...)`.
     - Atomically write `~/.cache/brain/installed-version.json`.
   - **If `DeferMigrationsAndPublish { blocking }`:**
     - Validate `Target::validate` and `Replacement::prepare` (existing digest + installed-binary verification).
     - Do **not** run `run_explicit` or `refresh_target(apply)` (existing DB, hooks, and skills stay 100% intact for open TUIs).
     - Atomically write/update `~/.cache/brain/migrations/pending.json` (preserving earliest `from_version` if chaining).
     - Atomically rename staged binary into `$INSTALLED_BINARY` via `replacement.publish(...)`.
     - Atomically write `~/.cache/brain/installed-version.json`.
     - Print a clear themed warning to stderr:
       `⚠️  Installed brain <to_version>; breaking migrations deferred until open Brain TUIs restart (<blocking summary>).`
5. **`install.sh` final verification:** Verifies regular executable, SHA-256 digest, and `brain --version` output, then prints `installed brain -> <path>` and exits `0`.

### 4.5 Startup Migration `0.114.0` (`src/startup_migration/live_updates.rs`)

Add a reversible migration entry at `Version::new(0, 114, 0)` (`compat_epoch: 1`):
- `up(home)`: ensures `~/.cache/brain/live` exists with mode `0o700`.
- `down(home)`: removes `~/.cache/brain/live`, `~/.cache/brain/startup.lock`, `~/.cache/brain/installed-version.json`, and `~/.cache/brain/migrations/pending.json` if present (ignoring `NotFound`), leaving clean state for `0.113.x` binaries.

---

## 5. Startup Settlement and CLI Behavior During Pending Migrations

### 5.1 Pre-Guard Escape Hatch Commands in `src/main.rs`

Per decision **D1**, these commands must remain usable even when `pending.json` is waiting on older running TUIs:

- `--help` / `-h` (handled by clap before `main.rs` logic)
- `--version` / `brain version` (already runs before locks)
- `brain killall` (stops stuck/forgotten old-epoch TUIs and servers)
- `brain server status` (read-only diagnostic probe)

In `src/main.rs`, route `Cmd::Killall` and `Cmd::Server(ServerArgs { action: ServerAction::Status })` (keeping `server status` read-only with no run log file) ahead of the pending-migration gate without invoking `startup_migration::run_current()`. All other server subcommands (including `brain server run`) remain subject to the pending-migration gate so a new-epoch shared server never launches alongside an old-epoch TUI.

### 5.2 Settlement & Gate Flow for All Other Commands (`src/startup_migration/pending.rs`)

When any ordinary command enters `src/main.rs`:

1. Acquire shared `startup.lock` (`Guard::ordinary()`).
2. Check for `~/.cache/brain/migrations/pending.json`:
   - **Absent:** Proceed normally into `run_current()` -> dispatch (identical to today, except `TUI` and `server run` hand off `startup.lock` to `LiveGuard`).
   - **Present:** Attempt settlement:
     1. Drop shared `startup.lock` and acquire exclusive `startup.lock` (bounded 5s wait).
     2. Re-read `pending.json` (another concurrent process may have just settled it; if gone, downgrade back to shared `startup.lock` and continue!).
     3. Stop sync runners (`stop_runners`) and check `scan_live_instances(home)`:
        - Filter to incompatible live instances (`!instance_compatible_with(inst.compat_epoch, pending.required_epoch)`).
        - If the **only** incompatible live instance is a `server` (no incompatible TUIs): wait up to `3 seconds` polling every `50 ms` for a mid-shutdown server to exit (handles the `Restart brain` last-TUI handoff!), and if it still has `live_leases == 0`, call `stop_idle_background_server`.
        - Re-scan incompatible live instances.
     4. **If incompatible live instances remain:**
        - Release exclusive `startup.lock`.
        - Return a typed `PendingMigrationBlockedError` (dedicated exit code `75`, `EX_TEMPFAIL`, so `jpsyx-cli` and scripts can distinguish deferred migration from hard failures without fragile string scraping, plus a themed human message):
          `🔴 Brain <to_version> is installed with pending migrations waiting for older running Brain process(es) (<list of workspace/PID>). Restart open Brain TUIs (Ctrl+P -> "Restart brain") or run \`brain killall\`, then retry.`
     5. **If zero incompatible live instances remain:**
        - Print a concise themed progress line: `Applying deferred Brain migrations (<from_version> -> <current>)…`
        - Run `run_explicit(pending.from_version, current_version)` and refresh workspace skills via `task_deletion_skills::up_with_attempt` (and `write_state` to `current_version`).
        - Remove `pending.json`.
        - Release exclusive `startup.lock`, re-acquire shared `startup.lock`, and continue straight into normal dispatch!

---

## 6. Running-TUI Update Indicator & `Restart brain`

### 6.1 Update Detection Module (`src/tui/update_notice.rs`)

Pure model + thin throttled reader:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AvailableUpdate {
    pub(crate) installed_version: String,
    pub(crate) migration_pending: bool,
}
```

- **Pure classifier (`detect_available_update`):** Takes `(running_version, running_epoch, installed_meta: Option<&InstalledVersion>, pending: Option<&PendingMigration>) -> Option<AvailableUpdate>`:
  - If `pending` is `Some(p)` -> `Some(AvailableUpdate { installed_version: p.to_version.clone(), migration_pending: true })`.
  - Else if `installed_meta` is `Some(m)` and `m.version != running_version` -> `Some(AvailableUpdate { installed_version: m.version.clone(), migration_pending: false })`.
  - Otherwise -> `None`.
- **Throttled check in `src/tui/runtime/tick.rs`:** Runs on the existing 5-second cadence alongside `tick_log_companions` (zero subprocess spawns; reads at most two tiny JSON files in `~/.cache/brain/`). Updates `app.status.set_available_update(...)`.

### 6.2 Compact UI Indicator (`src/tui/draw/mod.rs`)

Rendered right alongside the existing 1-line bottom status strip (`Saving N task changes…`) whenever `app.status.available_update()` is `Some(update)`:

- **Compatible update (`migration_pending == false`):**
  - Dim/accent info line (`TEXT_DIM` / info style): ` Update ready: v<version> · Ctrl+P -> Restart brain`
- **Breaking update (`migration_pending == true`):**
  - Prominent amber warning line (high-contrast bright yellow on dark terminal per `Theme` dark-terminal rule): ` ⚠ Restart required for v<version> (migrations pending) · Ctrl+P -> Restart brain`
- When both pending task saves and an available update exist simultaneously, stack the 1-line update strip directly below the 1-line task-save strip by reserving each line from `area` before splitting `main_area` and `brain_area`, so overlays and panels never overlap.

### 6.3 `Restart brain` Command-Palette Action

Follow Brain's palette rules (`AGENTS.md`):

- **Action enum (`src/tui/action/global.rs`):** Add `GlobalAction::RestartBrain` with `shortcut() => None` (palette-only, no forced hotkey; not a toggleable config setting, so no CLI startup toggle parity is needed).
- **Catalog (`src/tui/palette/command/catalog.rs`):** Place `Command::Global(GlobalAction::RestartBrain)` right before `Command::Global(GlobalAction::Quit)`.
- **Dynamic naming (`src/tui/palette/command/naming.rs`):**
  - When `available_update` is `Some(u)` with `migration_pending == true`: `"Restart brain (apply pending v<version> migrations)"`
  - When `available_update` is `Some(u)` with `migration_pending == false`: `"Restart brain (update to v<version>)"`
  - When no update is detected: `"Restart brain"` (always present in the palette per the parent-set rule!).
- **Execution & clean `exec` lifecycle:**
  1. `App::execute_global_action(GlobalAction::RestartBrain)` calls `self.shell.request_restart()`.
  2. `event_loop` exits cleanly with `TuiExit::Restart` (distinct from `TuiExit::Quit`).
  3. `TuiRuntime::run()` returns `Ok(TuiExit::Restart)`.
  4. `run_tui` calls `runtime.shutdown()` (unregisters server lease, stops receiver runtime, agent controllers, watcher, puller, releases sync & session locks, restores `/dev/tty`), drops `runtime` completely (releasing `tui.lock` and `LiveGuard`), and returns `Ok(TuiExit::Restart)` up to `main.rs`.
  5. `main.rs` drops `log_guard` and any remaining RAII guards, then calls `exec_restart()`:
     - Resolves executable path: `std::env::current_exe()` (on macOS, returns the path `~/.local/bin/brain` which now points to the newly renamed binary); if that path does not exist or is not executable, falls back to resolving `argv[0]` via `$PATH` or `~/.local/bin/brain`.
     - Preserves exact original CLI arguments (`std::env::args_os().skip(1)`).
     - Invokes safe `std::os::unix::process::CommandExt::exec` (zero `unsafe` code, replaces the process in-place inside the same terminal or tmux pane).
     - On `exec` error, prints a clear themed error to stderr (terminal is already restored!) and exits non-zero.

---

## 7. `jpsyx-configs` Companion Changes

All companion changes stay minimal and localized in `jpsyx-cli`:

### 7.1 `jpsyx-cli/src/brain_receiver.rs`

1. **Remove local preflight block:** Delete `ensure_local_brain_inactive()` and its call on non-receiver hosts. Non-receiver hosts (`!is_receiver_host(ctx)`) proceed directly to `action()` (`install.sh` + ownership recording).
2. **Switch `avandarmini` from pre-build pause/resume to live install + post-install bounce:**
   - Rename/refactor `run_with_receivers_paused` (e.g., `run_with_receiver_refresh`):
     1. If `!is_brain_checkout(dir)` or `!is_receiver_host(ctx)` or stop/start scripts are not runnable: return `action()`.
     2. Snapshot `active = active_receiver_workspaces()` before installation (so we know which of `brain` / `family` were running).
     3. Run `action()` **while receivers remain live** (`install.sh` compiles and installs with zero receiver downtime).
     4. If `action()` fails, return the error immediately without disturbing the running receivers.
     5. If `action()` succeeds and `!active.is_empty()`:
        - Print `restarting brain receiver(s) (<list>) to activate update …`
        - Stop each active workspace via `stop-brain-receiver`.
        - Wait up to `QUIESCENCE_TIMEOUT` (`8 s`) for Brain's `live/*.lock` (plus legacy `tui.lock` / `process.json` / `invocations.lock`) to clear.
        - Start each stopped workspace via `start-brain-receiver` (which launches the new binary, settles any deferred migrations cleanly, and verifies readiness).
        - Surface any stop/restart error clearly with `start-brain-receiver` recovery guidance via `combine_outcomes`.

### 7.2 `jpsyx-cli/src/brain.rs`

- In `brain::run(ctx, dry_run)` (which invokes `jpsyx_modules/brain/run.sh skills sync` during `jpsyx sync`, executing the newly built `target/release/brain` binary):
  - If the child exits with status code `75` (Brain's `PENDING_MIGRATION_EXIT_CODE`), print a concise yellow note (`brain skills sync deferred until open Brain TUIs restart`) instead of an error-styled `brain skills sync failed:` line, and continue `jpsyx sync` cleanly so `jpsyx update` exits `0`.

### 7.3 `jpsyx-configs` Docs

- Update `docs/modules.md` (remove the "fail fast when local Brain is alive" note; document live updates and post-install receiver bounce on `avandarmini`).
- Update `docs/architecture.md` (update the `brain_receiver.rs` module description).

---

## 8. Failure Modes, Edge Cases, and Security Invariants

| Scenario | Behavior |
| --- | --- |
| **Running TUI crashes (`SIGKILL`) while update is pending** | OS kernel immediately releases `flock` on its `live/tui-*.lock`. Next scan detects `try_lock_exclusive() == Ok(())`, removes the stale file, and settles `pending.json` automatically. |
| **Chained updates while a TUI stays open for days (`V1 -> V2 -> V3`)** | If `V1 -> V2` wrote `pending.json` (`from: V1, to: V2`), installing `V3` preserves `from: V1`, advances `to: V3` and `required_epoch = max(e2, e3)`, and keeps `~/.config/brain/migrations/version` at `V1`. When the `V1` TUI finally restarts, `V3` migrates `V1 -> V3` in one pass. |
| **Two TUIs open (`brain` and `family`) during a breaking upgrade; user restarts only the first** | First TUI shuts down cleanly and `exec`s `V_new`. `V_new` checks `live/*.lock`, sees `family` still open at the old epoch, exits with code `75` naming `family` and its PID so the user knows to restart/close `family` too. |
| **Single TUI restarts across a breaking upgrade while its shared server is still exiting** | TUI shutdown sends `Unregister` -> server begins exiting. Newly `exec`ed `V_new` sees 0 incompatible TUIs and only an exiting server, polls up to 3s (and stops if `live_leases == 0`), settles `pending.json`, and opens straight into the new TUI. |
| **Old TUI spawns child (`brain sync`, `brain share`, `brain server run`) via `current_exe()` after swap** | On same-epoch upgrade: child runs `V_new`, fully compatible with the old TUI and server. On breaking-epoch upgrade: child exits cleanly with code `75` (`PendingMigrationBlockedError`); old TUI stays alive and keeps displaying the amber restart banner. |
| **Transient CLI command running when `install.sh` starts** | `Guard::exclusive_startup` waits up to 5 seconds for `startup.lock` to clear instead of failing immediately. |
| **Forgotten `brain habits` background server with 0 TUIs open** | Same-epoch upgrade leaves it running (habits tab stays alive). Breaking-epoch upgrade or downgrade detects `live_leases == 0`, stops it cleanly, and proceeds with zero user friction. |
| **Explicit downgrade while `pending.json` exists** | Refused cleanly with exact recovery guidance (close open TUIs and let pending migrations settle before downgrading) so `down` migrations never run against unmigrated state. |
| **Symlink / ownership safety** | All new paths (`startup.lock`, `live/`, `live/*.lock`, `installed-version.json`, `migrations/pending.json`) use `0o700` dirs / `0o600` files, `O_NOFOLLOW`, and owner-UID verification consistent with existing `invocation.rs` and `workspace` security helpers. |

---

## 9. Verification and Testing Strategy

Follow Red/Green TDD across both repositories; keep all decision logic in pure functions with unit tests and add end-to-end integration tests for the real binary/script seams.

### `brain` tests

1. **Pure unit tests:**
   - `compat.rs`: `runtime_compat_epoch_contract_guard` (pins protocol/DB/registry/user/task/skill versions to `RUNTIME_COMPAT_EPOCH`), `instance_compatible_with`, `required_compat_epoch`, `decide_install_plan` across all 4 matrix rows + chained pending upgrades + downgrade-with-pending refusal.
   - `live.rs`: `LiveGuard` lock acquisition, live vs crashed-process reaping (`flock` release), corrupt locked file conservative fallback (`epoch 0`), legacy `tui.lock`/`process.json` fallback deduplication.
   - `pending.rs`: `PendingMigration` atomic read/write, chained-update `from_version` preservation, corrupt-file handling.
   - `update_notice.rs`: `detect_available_update` (same version -> `None`, newer compatible -> `migration_pending: false`, pending breaking -> `migration_pending: true`), dynamic palette naming for `GlobalAction::RestartBrain`.
   - `tui/runtime/shutdown.rs` + `event_loop`: `TuiExit::Restart` runs full 8-stage shutdown order and drops `singleton` + `LiveGuard` before returning restart disposition.
   - `main.rs` command classifier: `--version`, `killall`, and `server status` bypass pending-migration gate; ordinary commands do not.
2. **Process & installer integration tests (`tests/`):**
   - Live same-epoch `install.sh` upgrade succeeds while a simulated live TUI + server hold `LiveGuard` (epoch 1), writes `installed-version.json`, leaves live guards running, and updates `$BIN_DIR/brain`.
   - Live breaking-epoch upgrade with only an idle background server (`live_leases == 0`) stops the server and applies migrations immediately (no `pending.json`).
   - Live breaking-epoch upgrade with a live old-epoch TUI installs `$BIN_DIR/brain`, writes `pending.json`, preserves old `migrations/version`, blocks ordinary CLI commands with exit code `75`, allows `server status` and `killall`, and automatically settles `pending.json` on the next command after the old TUI lock drops.
   - Chained live breaking upgrades preserve earliest `from_version` and migrate end-to-end on settlement.
   - Explicit `--target-source` downgrade still refuses while any live TUI holds `LiveGuard` (or `pending.json` exists) and succeeds cleanly once quiescent, removing `live/`, `startup.lock`, `installed-version.json`, and `pending.json` on `down`.
   - Release verification: `cargo test --release` and `cargo clippy --release --all-targets -- -D warnings`.

### `jpsyx-configs` tests

- Update `jpsyx-cli/tests/brain_receiver_update.rs` and unit tests in `jpsyx-cli/src/brain_receiver.rs` and `jpsyx-cli/src/brain.rs`:
  - Non-receiver host installs Brain cleanly even when local `tui.lock` and `server/process.json` contain live PIDs.
  - Receiver host (`avandarmini`) runs `install.sh` while receivers are still active, bounces only previously active receivers after a successful install, and does NOT stop active receivers when `install.sh` fails.
  - `brain::run` handles exit code `75` from `brain skills sync` cleanly as a non-fatal deferred notice.
- Full verification: `cargo test` and `cargo clippy --all-targets -- -D warnings` in `jpsyx-cli`.

---

## 10. Documentation Updates (Same Change)

- **`brain`:**
  - `docs/architecture.md`: Document `startup.lock`, `~/.cache/brain/live/`, `RUNTIME_COMPAT_EPOCH`, deferred migrations (`pending.json`), `installed-version.json`, and `TuiExit::Restart`.
  - `docs/features.md`: Document live forward upgrades, running-TUI update indicator, `Restart brain` command-palette entry, and pending-migration CLI behavior (`--version`, `server status`, `killall` escape hatches).
  - `docs/keybindings.md`: Document `Restart brain` in the command-palette catalog.
  - `docs/decisions.md`: Record rationale for compat-epoch live upgrades, separating `startup.lock` from `invocations.lock`, deferred breaking migrations, idle background server handling, and keeping strict quiescence for downgrades.
  - `docs/testing.md`: Document the `runtime_compat_epoch_contract_guard` and live-install integration suites.
- **`jpsyx-configs`:**
  - `docs/modules.md` and `docs/architecture.md`: Document live Brain installs on workstations and live-install + post-install receiver bounce on `avandarmini`.
