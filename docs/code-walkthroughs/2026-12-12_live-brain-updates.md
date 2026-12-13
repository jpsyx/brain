# Live Brain updates

<small>

> <table border="0">
> <tr><th colspan="2">Files</th><th colspan="2">Lines</th></tr>
> <tr><td>Changed (total)</td><td>57</td><td>Insertions (+)</td><td>3,168</td></tr>
> <tr><td>Added</td><td>15</td><td>Deletions (-)</td><td>262</td></tr>
> <tr><td>Deleted</td><td>0</td><td>Net change</td><td>+2,906</td></tr>
> </table>

</small>

## 1. Purpose

Installing a new Brain binary failed whenever any Brain terminal interface or the shared background HTTP server was running, because every Brain process acquired a shared lock at startup and held it until exit while the installer demanded an exclusive lock and zero active processes. Because users keep Brain terminal sessions open across days and `brain habits` can leave a shared HTTP server<sup>G11</sup> running in the background with no terminal attached, routine patch updates forced users to close their active workspaces before upgrading.

This change:

- Replaces Brain's process-lifetime lock with a short-lived startup lock<sup>G12</sup> and per-process live tracking so open sessions do not block installs (§4).
- Applies compatible upgrades live while Brain is open, defers migrations on breaking upgrades, and still requires closing Brain before downgrading (§5).
- Runs deferred breaking migrations automatically once older Brain sessions exit, while keeping diagnostic and recovery commands usable (§6).
- Shows a bottom update notice strip<sup>G15</sup> inside running terminal sessions when a newer binary is installed and adds an in-place **Restart brain** command (§7).

## 2. Background technical context

```text
install.sh
src/
├── main.rs               (changed)
├── command/dispatch/     (changed)
├── startup_migration/
│   ├── invocation.rs     (changed)
│   ├── live/             (new)
│   ├── compat.rs         (new)
│   ├── pending.rs        (new)
│   ├── runner/           (changed)
│   └── skill_refresh.rs  (changed)
├── server/lifecycle/     (changed)
└── tui/
    ├── runtime/          (changed)
    ├── event_loop/       (changed)
    └── palette/          (changed)
```

<small>

| Unit | What it is |
| --- | --- |
| `install.sh` | Shell script users run to build and install or downgrade `brain` in `$BIN_DIR`. It delegates migration, skill refresh, and binary replacement to a coordinator binary<sup>G3</sup> (the newly built binary on upgrades, or the currently installed binary on downgrades) through the three-phase (`prepare`, `preflight`, `apply`) `__refresh-workspace-skills` command. |
| `main.rs` | Entry point for every `brain` CLI, terminal, and server process. It acquires the startup lock<sup>G12</sup>, settles deferred migrations, routes commands through `command/dispatch`, and calls `exec` on the installed binary when a terminal session restarts. |
| `command/dispatch` | Routes parsed CLI subcommands to task, server, workspace, and terminal handlers. Its `escape_hatch.rs` submodule defines the escape-hatch predicate (`brain killall` and `brain server status`) and the conditional startup bypass that keeps `brain server status` usable during installs or pending migrations<sup>G8</sup>. |
| `invocation.rs` | Acquires Brain's machine-wide file locks (`startup.lock` and legacy `invocations.lock`) to serialize startup work against installer runs. Downgrades also call `invocation/quiescence.rs` to verify no terminal session or server (including pre-`0.114.0` binaries) is running. |
| `live` | Manages per-process kernel-locked files under `~/.cache/brain/live/` that track running terminal sessions and the shared HTTP server<sup>G11</sup>. The installer and startup settler scan these files (plus legacy lockfiles) and check idle background servers through `server/control` before stopping them. |
| `compat.rs` | Defines the monotonic compatibility number (`RUNTIME_COMPAT_EPOCH`) that tracks whether running processes share on-disk file schemas and IPC protocol versions with a new binary, pinned against seven subsystem version constants in a unit test. Its `decide_install_plan` function chooses immediate apply, deferred migration, or downgrade refusal. |
| `pending.rs` | Reads and writes `~/.cache/brain/migrations/pending.json` for deferred migrations and `~/.cache/brain/installed-version.json` for the installed binary's version and digest. Also defines `PendingMigrationBlockedError`, which exits blocked CLI commands with code `75`. |
| `runner` | Runs Brain's versioned machine migrations<sup>G7</sup> and records the applied version in `~/.config/brain/migrations/version`. Its `settle.rs` submodule runs at process startup to apply deferred migrations from `pending.json` once incompatible processes exit. |
| `skill_refresh.rs` | Coordinates the three-phase `__refresh-workspace-skills` installer pipeline called by `install.sh` (with submodules under `skill_refresh/`). It plans the install, runs or defers migrations, refreshes workspace skills<sup>G18</sup>, and atomically replaces the installed binary. |
| `server/lifecycle` | Runs the single machine-wide background HTTP server that serves `/habits` and receiver webhooks, tracking active terminal sessions as workspace leases<sup>G16</sup> over `server/control`. On startup, `process/run_loop.rs` registers a server live record<sup>G6</sup> before releasing `startup.lock`. |
| `tui/runtime` | Owns a terminal session's startup stages (`builder.rs`, including per-workspace `tui.lock`), 5-second background polling (`tick.rs`), and 8-stage teardown (`shutdown.rs`). It registers the session's live record<sup>G6</sup> before dropping `startup.lock` and polls update files through `tui/update_notice.rs`. |
| `tui/event_loop` | Runs the terminal interface's keyboard input and rendering loop (drawing frames through `tui/draw`). It checks pending task saves before quitting or restarting and drives `TuiRuntime` teardown and lock release before returning to `main.rs`. |
| `tui/palette` | Implements the global `Ctrl+P` command palette<sup>G1</sup> listing every Brain command across all views. Its catalog and naming modules expose **Restart brain** and update its label when an installed update or pending migration<sup>G8</sup> is detected. |

</small>

## 3. Shape of the solution

This change (shipping in Brain `0.114.0`) separates two concerns that previously shared one file lock: serializing startup migrations against atomic binary replacement, and knowing which long-running Brain processes are currently alive and which on-disk schemas and IPC protocol versions they expect. Four strands build on each other in order: Strand 1 (§4) establishes the short-lived startup lock<sup>G12</sup> and per-process kernel-locked live records<sup>G6</sup>, Strand 2 (§5) uses those live records and a compatibility epoch<sup>G2</sup> inside the installer coordinator<sup>G3</sup> binary to apply or defer migrations, Strand 3 (§6) settles deferred migrations at process startup while keeping diagnostic and recovery escape hatches<sup>G5</sup> reachable, and Strand 4 (§7) surfaces installed updates inside running terminal sessions and restarts them cleanly in place.

```mermaid
%%{init: {'themeVariables': {'fontSize': '18px'}, 'flowchart': {'wrappingWidth': 360, 'nodeSpacing': 45, 'rankSpacing': 45}}}%%
flowchart TD
  Start["CLI, TUI, or server starts<br/>acquires shared startup.lock"]
  Pending{"pending.json<br/>present?"}
  Settle["Upgrade to exclusive startup.lock<br/>settle migrations if live processes<br/>match required epoch, else exit 75"]
  Handoff["TUI or server creates kernel-flocked<br/>~/.cache/brain/live/*.lock<br/>then drops startup.lock"]

  Start --> Pending
  Pending -->|yes| Settle
  Pending -->|no| Handoff
  Settle -->|settled| Handoff
```

> *Every long-running process holds either `startup.lock` or a kernel-flocked file in `~/.cache/brain/live/`, never neither, and settles any pending breaking migrations before taking its steady-state lock.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **`startup.lock`** | Short-lived flock file at `~/.cache/brain/startup.lock` that serializes startup migrations and installer runs. |
> | **`pending.json`** | Marker at `~/.cache/brain/migrations/pending.json` recording breaking migrations deferred until older processes exit. |
> | **epoch** | Monotonic integer (`RUNTIME_COMPAT_EPOCH`) tracking schema and IPC compatibility between running sessions and a new binary. |
> | **`exit 75`** | Temporary failure exit code (`EX_TEMPFAIL`) returned to ordinary CLI commands while breaking migrations remain deferred. |

```mermaid
%%{init: {'themeVariables': {'fontSize': '18px'}, 'flowchart': {'wrappingWidth': 380, 'nodeSpacing': 35, 'rankSpacing': 45}}}%%
flowchart TD
  Install["install.sh calls __refresh-workspace-skills<br/>acquires exclusive startup.lock (5s wait)<br/>scans ~/.cache/brain/live/"]
  Plan{"decide_install_plan:<br/>same epoch vs breaking<br/>vs downgrade"}
  ApplyNow["ApplyNow: run migrations,<br/>refresh workspace skills, rename binary,<br/>write installed-version.json"]
  Defer["DeferMigrationsAndPublish:<br/>write pending.json, rename binary,<br/>write installed-version.json"]
  Refuse["RefuseDowngrade:<br/>fail before migration or swap"]
  Poll["Running TUI polls installed-version.json<br/>and pending.json every 5 seconds"]
  Restart["User runs Restart brain:<br/>shuts down, drops LiveGuard,<br/>execs installed binary"]

  Install --> Plan
  Plan -->|compatible upgrade or<br/>quiescent downgrade| ApplyNow
  Plan -->|breaking with<br/>old-epoch process| Defer
  Plan -->|downgrade with active<br/>session or pending.json| Refuse
  ApplyNow --> Poll
  Defer --> Poll
  Poll --> Restart
```

> *Compatible upgrades apply and publish immediately while breaking upgrades defer migrations into `pending.json`; in both cases, running TUIs detect the published files and re-enter the startup flow via **Restart brain**.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **`installed-version.json`** | Metadata at `~/.cache/brain/installed-version.json` recording the newly published binary version, compatibility epoch<sup>G2</sup>, and SHA-256 digest. |
> | **`pending.json`** | Marker at `~/.cache/brain/migrations/pending.json` recording breaking migrations deferred until older processes exit. |
> | **`LiveGuard`** | Kernel-flocked file under `~/.cache/brain/live/` held for the steady-state lifetime of a TUI or shared HTTP server<sup>G11</sup>. |
> | **quiescent<sup>G9</sup>** | Machine state with zero active Brain terminal sessions, zero running shared HTTP servers<sup>G11</sup>, and no unsettled `pending.json`. |

## 4. Running Brain sessions hold per-process kernel locks instead of the startup lock

This section covers Strand 1: how Brain replaces its process-lifetime lock on `~/.cache/brain/invocations.lock` with a short-lived startup lock<sup>G12</sup> on `~/.cache/brain/startup.lock` and per-process kernel-locked live records<sup>G6</sup> under `~/.cache/brain/live/`.

### 4.1 Ordinary commands hold `startup.lock` only during startup so open sessions do not block installs

To keep open terminal sessions and the shared HTTP server<sup>G11</sup> from blocking installs, ordinary Brain invocations in `src/startup_migration/invocation.rs` now lock `~/.cache/brain/startup.lock` (`Guard::ordinary()`) only during startup, replacing the process-lifetime shared lock on `~/.cache/brain/invocations.lock`. The existing `verify_executable` probe (which runs `<exe> --version` and verifies its device and inode have not changed) stays in place, so a process launched immediately before an installer swaps the binary still fails fast and asks the caller to retry.

For forward upgrades and fresh installs, `Guard::exclusive_startup` retries `try_lock_exclusive()` on `startup.lock` every 50 ms up to `DEFAULT_EXCLUSIVE_WAIT` (5 seconds). If contention lasts past 250 ms, it prints one status line (`Waiting for active Brain commands to finish…`) to stderr. Short-lived CLI commands such as `brain workspace list` or `brain tasks today --no-tui` hold shared `startup.lock` for their brief run and drain within milliseconds instead of failing an installation. Explicit downgrades call `Guard::exclusive_downgrade()`, which takes exclusive locks on both `startup.lock` and legacy `invocations.lock` and runs `quiescence::check` (scanning per-workspace `tui.lock` files and `server/process.json` for live PIDs) so pre-`0.114.0` binaries cannot run concurrently with a downgrade.

### 4.2 Terminal sessions and the shared server acquire a per-process live lock before releasing `startup.lock`

This subsection establishes the concurrency invariant that prevents an installer from missing a starting terminal session or shared HTTP server<sup>G11</sup>. A long-lived process must never drop `startup.lock` before its kernel-flocked live record<sup>G6</sup> is durably locked on disk.

In the terminal interface, `src/main.rs` threads the `invocation::Guard` through `command/dispatch/mod.rs`, `command/tasks.rs`, `command/tasks/browse.rs`, and `tui/launch.rs` into `RuntimeBuilder::start`. Right after acquiring the per-workspace singleton lock (`tui.lock`), the builder registers the TUI's `LiveGuard` and only then drops `startup_guard`:

**File: `src/tui/runtime/builder.rs`**

```rust {8-12,16-20}
impl RuntimeBuilder {
    ...
    fn register_live_tui_and_handoff_guard(
        &mut self,
    ) -> Result<crate::startup_migration::live::LiveGuard> {
        let live = timed_stage("register_live_tui", || {
            let workspace = &self.launch()?.command_context.workspace;
            crate::startup_migration::live::LiveGuard::register_tui(
                &crate::startup_migration::home_dir()?,
                workspace.id(),
                workspace.name().as_str(),
            )
        })?;
        // Hand off startup.lock only after the kernel-flocked live record is
        // durably published on disk so there is never an invisible window.
        let startup_guard = self
            .launch
            .as_mut()
            .and_then(|launch| launch.startup_guard.take());
        drop(startup_guard);
        Ok(live)
    }
}
```

The shared HTTP server<sup>G11</sup> performs the identical handoff in `src/server/lifecycle/process/run_loop.rs`. `src/command/dispatch/mod.rs` passes `startup_guard` through `command/server/lifecycle.rs` and `server/mod.rs` into `run_process_with_guard`, which adopts its `ElectionGuard` (taking exclusive ownership of the server election guard<sup>G4</sup> for this generation), calls `register_server_live_guard`, and drops `startup_guard` immediately afterward:

**File: `src/server/lifecycle/process/run_loop.rs`**

```rust {8,10-11}
pub fn run_process_with_guard(
    paths: &ServerPaths,
    generation: ServerGeneration,
    port: u16,
    background: bool,
    startup_guard: Option<crate::startup_migration::invocation::Guard>,
) -> Result<()> {
    let election = ElectionGuard::adopt(paths, generation)?;
    let runtime_home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
    let _live = register_server_live_guard(&runtime_home, startup_guard.is_some())?;
    drop(startup_guard);
    ...
}
```

When `startup_guard` is `Some` (a real CLI launch through `main.rs`), `register_server_live_guard` propagates any registration error; when `startup_guard` is `None` (direct in-process library or test callers), a failure is logged and skipped so isolated test harnesses without a writable `HOME` continue working.

```mermaid
%%{init: {'themeVariables': {'fontSize': '18px'}}}%%
stateDiagram-v2
  [*] --> Starting: main acquires shared<br/>startup.lock
  Starting --> HandingOff: TUI acquires tui.lock<br/>or server adopts election lock
  HandingOff --> SteadyState: LiveGuard locks<br/>~/.cache/brain/live/*.lock,<br/>then drops startup.lock
  SteadyState --> ShuttingDown: Quit, Restart brain,<br/>SIGTERM,<br/>or lease expiry
  ShuttingDown --> Exited: LiveGuard Drop unlinks<br/>lock file and closes FD
  SteadyState --> Crashed: SIGKILL kills process<br/>without running Drop
  Crashed --> Exited: Kernel releases flock<br/>next scan_live_instances<br/>reaps file
  Exited --> [*]
```

> *Because `LiveGuard` acquires its kernel flock before `startup.lock` drops, an installer holding exclusive `startup.lock` is guaranteed to see every live TUI and server in `~/.cache/brain/live/`.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **`startup.lock`** | Short-lived flock file at `~/.cache/brain/startup.lock` serializing startup migrations against installer runs. |
> | **`tui.lock`** | Per-workspace singleton lock ensuring only one terminal session opens a given workspace at a time. |
> | **`LiveGuard`** | Rust guard owning an open exclusively flocked file descriptor under `~/.cache/brain/live/` until process exit. |
> | **`FD`** | OS file descriptor whose advisory `flock` the kernel automatically releases if the process terminates on `SIGKILL`. |
> | **`scan_live_instances`** | Scanner that attempts a non-blocking exclusive flock on each file in `~/.cache/brain/live/` and removes unlocked remnants. |

### 4.3 Per-process kernel locks in `~/.cache/brain/live/` prove liveness across crashes, unreadable metadata, and pre-`0.114.0` binaries

Once a TUI or shared HTTP server<sup>G11</sup> holds a live record<sup>G6</sup>, the installer and startup settler need to discover active processes reliably even after crashes, file corruption, or upgrades from pre-`0.114.0` binaries. Each live process creates an owner-only (`0o600`, `O_NOFOLLOW | O_NONBLOCK`, `create_new(true)`) file under `~/.cache/brain/live/` (directory mode `0o700`, owner-UID verified) named `<kind>-<pid>-<uuid>.lock`, takes an exclusive advisory `flock` on that file descriptor, writes a `LiveRecord` JSON payload (`schema_version`, `kind` as `"tui"` or `"server"`, `pid`, `version`, `compat_epoch`, and optional `workspace_id` and `workspace_name`), flushes it, and keeps the `File` open inside `LiveGuard` until exit.

When an installer or startup settler calls `scan_live_instances(home)` in `src/startup_migration/live/scan.rs`, liveness is proven by the OS kernel rather than PID tables:

**File: `src/startup_migration/live/scan.rs`**

```rust {12-21}
fn inspect_live_lock_file(path: &Path, home_uid: u32) -> Option<LiveInstance> {
    let entry_metadata = fs::symlink_metadata(path).ok()?;
    if !entry_metadata.is_file() || entry_metadata.uid() != home_uid {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    match file.try_lock_exclusive() {
        Ok(()) => {
            let _ = fs::remove_file(path);
            None
        }
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
            Some(parse_locked_record(path))
        }
        Err(_) => Some(unknown_locked_instance(path)),
    }
}
```

Three edge cases are handled by `inspect_live_lock_file` and `scan_live_instances`:

- **Stale lock cleanup after crashes without PID reuse hazards:** If a process was terminated by `SIGKILL`, the kernel already released its `flock`. `try_lock_exclusive()` succeeds, the scanner deletes the stale file, and no live instance is reported even if another OS process recycled the old PID.
- **Corrupt or unreadable lock files default to compatibility epoch<sup>G2</sup> `0`:** If `try_lock_exclusive()` returns `WouldBlock` (or another error) and `parse_locked_record` cannot read or deserialize a valid `schema_version == 1` record within `MAX_RECORD_BYTES` (4096 bytes), `unknown_locked_instance` reports a live instance with `compat_epoch: 0`. Treating an unreadable lock conservatively as compatibility epoch `0` (the lowest possible epoch in §5.1) prevents any future breaking migration from running under an active process whose metadata could not be read.
- **Pre-`0.114.0` processes are detected from legacy lockfiles at compatibility epoch<sup>G2</sup> `0`:** After scanning `~/.cache/brain/live/`, `scan_live_instances` scans `~/.cache/brain/workspaces/*/tui.lock` (`append_legacy_tui_locks`) and `~/.cache/brain/server/process.json` (`append_legacy_server_record`), checks liveness via `server::lifecycle::pid_alive(pid)` for PIDs not already present in the `(LiveKind, pid)` set, and appends them with `compat_epoch: 0`. That deduplication avoids double-counting `0.114.0+` processes (which write both `tui.lock` and `live/tui-*.lock`) while still detecting older running binaries.

## 5. The installer compares running sessions against a compatibility counter before migrating or swapping the binary

This section covers Strand 2: how the installer coordinator<sup>G3</sup> decides whether an install applies immediately, defers breaking migrations, or refuses a downgrade, and how it publishes the binary and metadata atomically.

### 5.1 A single compatibility integer is pinned by a unit test to seven on-disk and IPC version constants

To decide whether an incoming upgrade can run while older Brain sessions remain open, Brain tracks schema and IPC compatibility with a single monotonic integer. `src/startup_migration/compat.rs` defines `pub const RUNTIME_COMPAT_EPOCH: u32 = 1`, which the installer reads as the target's `required_epoch`. Every entry in Brain's ordered list of versioned machine migrations<sup>G7</sup> (`MIGRATIONS` in `src/startup_migration/mod.rs`) also declares a `compat_epoch: u32` field (all 19 entries are currently `1`), and unit test `every_migration_epoch_is_within_runtime_compat_epoch` asserts that no registered migration exceeds `RUNTIME_COMPAT_EPOCH`.

Because an epoch constant alone could be forgotten when a future change modifies an on-disk or IPC schema, `src/startup_migration/compat.rs` adds `runtime_compat_epoch_matches_pinned_subsystem_contract_versions`, which pins seven shared subsystem contract<sup>G13</sup> constants alongside `RUNTIME_COMPAT_EPOCH`:

| Pinned constant | Current value | Subsystem contract guarded |
| --- | --- | --- |
| `server::control::CONTROL_PROTOCOL_VERSION` | `2` | Unix control-socket protocol between TUI and shared HTTP server<sup>G11</sup> |
| `state::CURRENT_SCHEMA_VERSION` | `14` | Per-workspace SQLite `state.db` schema (re-exported `pub(crate)` for tests) |
| `workspace::REGISTRY_SCHEMA_VERSION` | `4` | Machine workspace registry<sup>G17</sup> `~/.config/brain/env.json` |
| `users::USERS_SCHEMA_VERSION` | `1` | Machine user identity registry |
| `tasks::schema::TASK_SCHEMA_VERSION` | `2` | Workspace `tasks/SCHEMA.json` task-store version |
| `InstallVersion::current().compatibility_revision` | `2` | Managed bundled-skill package compatibility revision |
| `skill_refresh::current_profile_schema()` | `2` | Current release's managed workspace skill<sup>G18</sup> install manifest schema (`Profile::Current.schema()`) |

Any change to one of those constants fails the unit test with a message instructing the author to verify live coexistence and bump `RUNTIME_COMPAT_EPOCH` if breaking.

### 5.2 Pure install planning classifies each install as immediate, deferred, or refused based on running sessions and earlier pending migrations

Given the install direction, the target compatibility epoch<sup>G2</sup>, the live processes found on disk, and any existing `pending.json`, the installer must choose one of three plans: apply immediately, defer breaking migrations, or refuse a downgrade. That decision lives in three pure functions in `src/startup_migration/compat.rs` (`install_direction`, `instance_compatible_with`, `decide_install_plan`, where each `CompatSubject` holds a live process's display label and `compat_epoch` and `existing_pending_epoch` holds `(from_version, to_version, required_epoch)` from `pending.json`) plus `pending::build_pending_record` in `src/startup_migration/pending.rs`.

**File: `src/startup_migration/compat.rs`**

```rust {2,32-38}
pub(crate) const fn instance_compatible_with(instance_epoch: u32, target_epoch: u32) -> bool {
    target_epoch <= 1 || instance_epoch >= target_epoch
}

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
                let names: Vec<&str> = live_subjects
                    .iter()
                    .map(|subject| subject.label.as_str())
                    .collect();
                return InstallPlan::RefuseDowngrade {
                    reason: format!("Close Brain TUIs before downgrading ({})", names.join(", ")),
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

Two rules in this logic prevent upgrade deadlocks and lost migration ranges:

- **Target compatibility epoch<sup>G2</sup> `1` allows legacy processes to stay open during the first live upgrade:** `instance_compatible_with` returns `true` whenever `target_epoch <= 1`. Because `0.114.0` (`RUNTIME_COMPAT_EPOCH == 1`) makes zero breaking schema or IPC changes relative to `0.112.x` and `0.113.x`, legacy processes reported at epoch `0` do not block the first live upgrade onto `0.114.0`. Once a future release bumps `RUNTIME_COMPAT_EPOCH` to `2`, both epoch-`0` and epoch-`1` processes return `false` and trigger deferral.
- **Consecutive deferred upgrades preserve the earliest unmigrated version and highest required epoch:** If a user leaves a TUI open across two consecutive upgrades, the second install must neither overwrite the pending breaking requirement nor lose the original starting version. `decide_install_plan` computes `effective_epoch = pending_epoch.max(required_epoch)` (which also protects against an unbumped hotfix branch or test fixture passing a lower `required_epoch`), and `build_pending_record` keeps `previous.from_version`, `previous.from_epoch`, and `previous.created_at` while advancing `to_version`, `required_epoch` (`max`), and `target_sha256`.

**Worked example (consecutive breaking then patch upgrade):** Suppose a machine starts at `0.114.0` with an epoch-`1` TUI open (`alpha`, PID 4200), and `~/.config/brain/migrations/version` reads `0.114.0`:

1. Upgrade 1 installs `0.115.0` with `required_epoch = 2` (breaking release). `existing_pending_epoch` is `None`, so `effective_epoch = 2`. `instance_compatible_with(1, 2)` is `false`, so `decide_install_plan` returns `DeferMigrationsAndPublish { blocking: ["TUI alpha (pid 4200)"] }`. The installer writes `pending.json` with `from_version: "0.114.0"`, `to_version: "0.115.0"`, `from_epoch: 1`, `required_epoch: 2`, replaces the binary, writes `installed-version.json` (`0.115.0`), and leaves `migrations/version` at `0.114.0`.
2. Upgrade 2 installs `0.115.1` with `required_epoch = 2` (or even a hypothetical lower `required_epoch = 1`) while the same `alpha` TUI is still open. `existing_pending_epoch` is `Some(("0.114.0", "0.115.0", 2))`, so `effective_epoch = max(2, required_epoch) = 2`. `alpha` still fails `instance_compatible_with(1, 2)`, so Upgrade 2 also returns `DeferMigrationsAndPublish`. `build_pending_record` updates `pending.json` to `from_version: "0.114.0"`, `to_version: "0.115.1"`, `required_epoch: 2`, keeping `from_version` and `created_at` from Upgrade 1. `migrations/version` remains `0.114.0`.
3. Without preserving `from_version` and `max(pending_epoch, required_epoch)`, Upgrade 2 could either apply `0.115.0 -> 0.115.1` underneath the epoch-`1` TUI or drop `0.114.0 -> 0.115.0` on later settlement, corrupting state.
4. When the `alpha` TUI finally exits, the next `brain` command settles `pending.json` by calling `runner::run_explicit` (Brain's migration runner between two explicit versions) from `"0.114.0"` to `"0.115.1"` in one pass and advancing `migrations/version` directly to `0.115.1`.

### 5.3 All live-update planning, idle-server cleanup, and atomic binary publication run inside `__refresh-workspace-skills`

`install.sh` itself is unchanged by this branch: on upgrades and fresh installs it runs the newly built binary as the coordinator binary<sup>G3</sup>, and on downgrades it runs the currently installed (newer) binary as the coordinator binary, invoking `__refresh-workspace-skills` across three phases (`prepare` for interrupted receive recovery<sup>G10</sup>, `preflight` for workspace and skill ownership validation, and `apply --replace-binary <installed>` for migrations, skill installation, and atomic binary replacement) with `--target-version`, `--from-version`, and SHA-256 digests. A reader assuming `install.sh` decides live vs deferred installs would look in the wrong place: all direction, quiescence<sup>G9</sup>, idle-server, and deferral logic runs inside `src/startup_migration/skill_refresh.rs` and `src/startup_migration/skill_refresh/install_plan.rs` on every phase.

| Phase | `InstallPlan::ApplyNow` | `InstallPlan::DeferMigrationsAndPublish` |
| --- | --- | --- |
| `prepare` | Validates target; runs interrupted sync receive recovery<sup>G10</sup> (`recovery::prepare`). | Validates target; logs deferral and returns `Ok(())` without mutating receive state. |
| `preflight` | Validates target; checks workspace schemas, skill rendering, and ownership without mutating. | Validates target; logs deferral and returns `Ok(())` without touching workspace skills<sup>G18</sup>. |
| `apply` | Validates target and installed binary; runs `run_explicit`, installs workspace skills<sup>G18</sup>, removes `pending.json`, swaps binary, writes `installed-version.json`. | Validates target and installed binary; writes or updates `pending.json`, swaps binary, writes `installed-version.json`, prints warning; skips migrations and skill install. |

```mermaid
%%{init: {'themeVariables': {'fontSize': '18px'}, 'flowchart': {'wrappingWidth': 460, 'nodeSpacing': 30, 'rankSpacing': 35}}}%%
flowchart TD
  S1["Step 1. stop_runners + install_direction_from_args<br/>stops sync-v2 runners;<br/>infers FreshOrUpgrade vs Downgrade"]
  S2["Step 2. acquire_install_guard<br/>exclusive startup.lock (5s wait) for upgrades;<br/>startup.lock + invocations.lock<br/>+ quiescence for downgrades"]
  S3["Step 3. stop_idle_server_if_needed<br/>if downgrade or effective_required_epoch > 1<br/>and no incompatible TUI is open,<br/>stops server with live_leases == 0"]
  S4["Step 4. plan_install<br/>scans ~/.cache/brain/live/ and legacy fallbacks;<br/>calls decide_install_plan"]
  Apply["Step 5a. apply_install_now<br/>Target::validate, Replacement::prepare,<br/>run_explicit, refresh_target,<br/>remove pending.json, atomic publish"]
  Defer["Step 5b. defer_migrations_and_publish<br/>Target::validate; in apply phase:<br/>Replacement::prepare, write pending.json,<br/>atomic publish, print warning"]
  Refuse["Step 5c. RefuseDowngrade<br/>returns error before<br/>migration or binary swap"]

  S1 --> S2 --> S3 --> S4
  S4 -->|ApplyNow| Apply
  S4 -->|DeferMigrationsAndPublish| Defer
  S4 -->|RefuseDowngrade| Refuse
```

> *Idle background servers are stopped before `plan_install` scans live processes, and only when the install is a downgrade or breaking upgrade with zero incompatible TUIs open, so same-epoch upgrades never drop open `/habits` browser tabs.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **`sync-v2` runners** | Per-workspace sync daemons (`brain sync __runner`) holding shared `startup.lock`. |
> | **`startup.lock` / `invocations.lock`** | Flock files serializing upgrades and pre-`0.114.0` downgrades. |
> | **`effective_required_epoch`** | Max of the target binary's epoch and any existing `pending.json` epoch. |
> | **`live_leases == 0`** | Idle shared HTTP server<sup>G11</sup> with zero attached TUI leases (e.g. from `brain habits`). |
> | **`Target::validate`** | Verifies the staged binary's path, version, and SHA-256 digest. |
> | **`Replacement::prepare`** | Confirms the installed binary's pre-swap digest and version in `apply`. |
> | **`run_explicit` / `refresh_target`** | Runs versioned machine migrations<sup>G7</sup> and receive recovery<sup>G10</sup>, skill preflight, or skill install. |

#### Step 1. `sync_engine::stop_runners` and `install_plan::install_direction_from_args`

Every phase stops running `sync-v2` sync runners<sup>G14</sup> (per-workspace background sync daemons) first, because those runners hold shared `startup.lock` like ordinary CLI processes. `install_direction_from_args` compares `--target-version`, `--from-version`, and the coordinator binary's<sup>G3</sup> `CARGO_PKG_VERSION`: if `to < coordinator` (which happens on downgrades, where the installed newer binary is the coordinator) or `from > to`, direction is `InstallDirection::Downgrade`; otherwise `FreshOrUpgrade`. Without stopping sync runners first, `acquire_install_guard` would wait the full 5 seconds and fail whenever a sync daemon is running.

#### Step 2. `install_plan::acquire_install_guard`

For `FreshOrUpgrade`, this calls `Guard::exclusive_startup(DEFAULT_EXCLUSIVE_WAIT)` on `startup.lock` so transient CLI invocations finish cleanly. For `Downgrade`, this calls `Guard::exclusive_downgrade()`, requiring exclusive locks on both `startup.lock` and legacy `invocations.lock` plus `quiescence::check`. This step must precede `stop_idle_server_if_needed` and `plan_install` so no new TUI or server can start and race with the live-instance scan.

#### Step 3. `install_plan::stop_idle_server_if_needed`

`refresh_workspace_skills` reads `pending.json` to compute `effective_required_epoch` and passes it to `stop_idle_server_if_needed`. When `direction == FreshOrUpgrade` and `effective_required_epoch <= 1`, this step returns immediately without touching the shared HTTP server<sup>G11</sup>, keeping open `/habits` browser tabs alive across routine upgrades. On a downgrade or breaking upgrade (`effective_required_epoch > 1`), it scans live instances: if no incompatible TUI is open, it calls `live::stop_idle_background_server(home, 3s)`, which queries the shared HTTP server over its Unix control socket (`ServerClient::snapshot()`) and sends `SIGTERM` only when `snapshot.live_leases == 0` (no workspace lease<sup>G16</sup> is attached, as with a background server left running by `brain habits`). If an incompatible TUI is already open, this step deliberately skips stopping the server because the upgrade will defer anyway (or the downgrade will be refused).

#### Step 4. `install_plan::plan_install`

Calls `live::scan_live_instances(home)` (reaping any dead lockfiles and appending conservative epoch-`0` legacy fallbacks) and feeds the resulting `CompatSubject` list plus any existing `pending.json` tuple into `compat::decide_install_plan`.

#### Step 5a. `apply_install_now` (on `InstallPlan::ApplyNow`)

Validates the staged target binary's path, version, and SHA-256 digest (`Target::validate`), and in `apply` phase with `--replace-binary` prepares `Replacement` (confirming the currently installed binary's pre-swap digest and version) and runs `run_explicit(effective_from, target.version)` where `effective_from` prefers `existing_pending.from_version` so an upgrade after all old TUIs closed settles prior deferred migrations in one step. Next, `refresh_target` runs interrupted sync receive recovery<sup>G10</sup> in `prepare`, validates skill ownership in `preflight`, or installs updated workspace skills<sup>G18</sup> in `apply`. In `apply` phase it then deletes `pending.json` and consumes the exclusive `startup.lock` guard in `replacement.publish(home, &target, required_epoch, installation)`, which (`src/startup_migration/skill_refresh/replacement.rs`) re-verifies both target and installed digests, atomically renames the staged binary into place, syncs the parent directory, confirms the post-rename digest, and atomically writes `~/.cache/brain/installed-version.json` with mode `0o600` (`pending::write_installed_version`) before releasing `startup.lock`.

#### Step 5b. `install_plan::defer_migrations_and_publish` (on `InstallPlan::DeferMigrationsAndPublish`)

Always calls `Target::validate(args)` so corrupt staged binaries still fail in every phase. In `prepare` and `preflight` phases it logs the deferral and returns `Ok(())` without running interrupted sync receive recovery<sup>G10</sup> or touching workspace skills<sup>G18</sup>. In `apply` phase it prepares `Replacement`, writes or updates `~/.cache/brain/migrations/pending.json` via `build_pending_record` (using the minimum blocking `compat_epoch` as `from_epoch` and `target.digest()` exposed by `src/startup_migration/skill_refresh/target.rs`), calls `replacement.publish` to atomically swap the binary and write `installed-version.json`, and prints a themed warning naming the blocking processes. It deliberately skips `run_explicit` and `refresh_target` so running old-epoch TUIs never see mutated database schemas or refreshed workspace skill packages.

#### Step 5c. `RefuseDowngrade`

Bails immediately in whichever phase runs first (`prepare` or `preflight`), before any migration, interrupted sync receive recovery<sup>G10</sup>, or binary mutation occurs.

### 5.4 A breaking upgrade never publishes a new binary before `pending.json` is on disk

Because Step 5b calls `write_pending_migration` (`sync_all` plus atomic `rename`) before `replacement.publish` renames the staged binary into `$BIN_DIR/brain`, and both run while holding exclusive `startup.lock`, no process launched after the swap can observe the new binary without also observing `pending.json`. Any newly launched CLI command or server therefore enters the deferred-migration gate before touching workspace state.

### 5.5 Downgrading below `0.114.0` removes live-update locks and directories only when no Brain process is running

`src/startup_migration/live_updates.rs` registers a reversible machine migration<sup>G7</sup> at `0.114.0` (`compat_epoch: 1`): `up` creates `~/.cache/brain/live/` (`0o700`), and `down` removes `startup.lock`, `installed-version.json`, `pending.json`, and `live/` (ignoring `NotFound`). In the `__refresh-workspace-skills` installer path, `plan_install` refuses downgrades while any live process or `pending.json` exists, so `down` only executes on a quiescent<sup>G9</sup> machine. In `apply_install_now` (`src/startup_migration/skill_refresh.rs`), `replacement.publish` runs after `run_explicit` and unconditionally writes `~/.cache/brain/installed-version.json` for the target version (which pre-`0.114.0` binaries ignore; see §11). For legacy pre-`0.106.14` installer handoffs or direct `__migrate` invocations, `run_installer` (`src/startup_migration/runner/mod.rs`) routes downgrades (`from > to`) through `exclusive_downgrade` (enforcing quiescence without calling `plan_install` or `replacement.publish`) and upgrades (`from <= to`) through `exclusive_startup`, so direct `__migrate` downgrades leave all four artifacts removed.

## 6. Running deferred migrations automatically at startup while keeping diagnostic and recovery commands usable

This section covers Strand 3: what happens when a user or script runs a `brain` command after a breaking upgrade has written `~/.cache/brain/migrations/pending.json`.

### 6.1 Version, `killall`, and blocked server-status commands bypass deferred migrations while ordinary commands exit with code `75`

A reader scanning `src/main.rs` might assume that those diagnostic and recovery commands always skip startup migrations. Among user-facing commands, only `brain --help` (exiting inside `cli::parse()`), `brain --version` / `brain version`, and `brain killall` (which stops all running Brain TUIs and the shared HTTP server<sup>G11</sup>) exit unconditionally before lock acquisition. `brain server status` takes a conditional path controlled by `is_pre_guard_escape_hatch` and `should_bypass_startup_for_status(has_pending_migration, guard_acquired)` in `src/command/dispatch/escape_hatch.rs`, bypassing startup only when `has_pending_migration` is `true` or `guard_acquired` is `false`:

**File: `src/main.rs`**

```rust {3-10,13-18,23-28}
fn acquire_startup_invocation(cli: &brain::cli::Cli) -> Result<StartupGate> {
    let is_status_escape = brain::command::dispatch::is_pre_guard_escape_hatch(cli);
    if is_status_escape
        && brain::command::dispatch::should_bypass_startup_for_status(
            brain::startup_migration::pending::has_pending_migration(),
            true,
        )
    {
        return Ok(StartupGate::RunStatusEscapeHatch);
    }
    let invocation = match brain::startup_migration::invocation::Guard::ordinary() {
        Ok(guard) => guard,
        Err(_)
            if is_status_escape
                && brain::command::dispatch::should_bypass_startup_for_status(false, false) =>
        {
            return Ok(StartupGate::RunStatusEscapeHatch);
        }
        Err(error) => return Err(error),
    };
    match brain::startup_migration::settle_pending_if_needed(invocation) {
        Ok(guard) => Ok(StartupGate::Proceed(guard)),
        Err(error)
            if is_status_escape
                && brain::startup_migration::pending::is_pending_migration_blocked(&error) =>
        {
            Ok(StartupGate::RunStatusEscapeHatch)
        }
        Err(error) => exit_with_error(&error, None, false),
    }
}
```

| Machine condition when `brain server status` runs | Behavior | Why |
| --- | --- | --- |
| Healthy machine (no `pending.json`, `startup.lock` available) | Acquires shared `startup.lock`, runs `startup_migration::run_current()` (reconciling the current binary's migrations), dispatches normally | Preserves Brain's rule that ordinary invocations reconcile startup migrations on healthy machines |
| `pending.json` exists, installer holds exclusive `startup.lock`, or `settle_pending_if_needed` hits `PendingMigrationBlockedError` | Returns `StartupGate::RunStatusEscapeHatch` and calls `command::server::run_server` read-only | Keeps server diagnostics reachable during installs and pending breaking migrations |

`brain server run` is deliberately excluded from `is_pre_guard_escape_hatch` so a new-epoch shared server<sup>G11</sup> never launches while an old-epoch TUI is still blocking `pending.json` from settling. When any non-escape-hatch command receives `PendingMigrationBlockedError`, `exit_with_error` prints the themed error naming the blocking processes plus both recovery paths (`Ctrl+P -> "Restart brain"` and `brain killall`) and exits with `PENDING_MIGRATION_EXIT_CODE` (`75`, BSD `EX_TEMPFAIL` [1]).

### 6.2 The first command after older sessions exit upgrades its startup lock, waits for an exiting server, and runs deferred migrations

`src/startup_migration/runner/settle.rs` turns the first ordinary command (or restarted TUI) after all incompatible TUIs exit into the automatic settler, without requiring a manual migration command.

**File: `src/startup_migration/runner/settle.rs`**

```rust {9-12,17,36-37}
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
```

#### Step 1. `pending::read_pending_migration` fast path

Reads `pending.json` under the already-held shared `startup.lock`. When absent (the common case), it returns `Ok(guard)` with zero extra lock operations.

#### Step 2. `invocation::Guard::exclusive_startup_at` lock upgrade and re-check

Drops the shared `startup.lock` and calls `exclusive_startup_at(home, 5s)`. Immediately re-reads `pending.json` under the exclusive lock: if a concurrent invocation already settled and deleted `pending.json` during the drop window, this process drops the exclusive lock, re-acquires shared `startup.lock`, and proceeds without re-running migrations.

#### Step 3. `sync_engine::stop_runners` and `wait_for_exiting_old_server`

Stops sync runners<sup>G14</sup>, then polls `incompatible_live_instances` every 50 ms for up to 3 seconds only when the sole remaining incompatible process is a `LiveKind::Server` (zero incompatible TUIs). After 500 ms it also invokes `live::stop_idle_background_server` for the remaining timeout. This step prevents races during the single-TUI **Restart brain** handoff across a breaking upgrade (where the shared HTTP server<sup>G11</sup> begins exiting asynchronously after the last TUI unregisters its workspace lease<sup>G16</sup> while the TUI immediately `exec`s the new binary) and also stops any idle zero-lease background server left behind by `brain habits`. If any incompatible TUI is present, `wait_for_exiting_old_server` returns immediately without waiting.

#### Step 4. `run_explicit` and `pending::remove_pending_migration`

If any incompatible live instance still remains after Step 3, `settle_pending_at` returns `PendingMigrationBlockedError` (leaving `pending.json` untouched). Otherwise it prints `Applying deferred Brain migrations (<from_version> -> <current>)…`, invokes `run_explicit(from_version, CARGO_PKG_VERSION)` (which runs forward migrations, refreshes workspace skills<sup>G18</sup> via Brain's existing skill-refresh migration step `task_deletion_skills::up_with_attempt`, and stamps `~/.config/brain/migrations/version`), deletes `pending.json`, releases exclusive `startup.lock`, and re-acquires shared `startup.lock` so the caller proceeds directly into ordinary dispatch.

```mermaid
%%{init: {'layout': 'elk', 'themeVariables': {'fontSize': '16px'}}}%%
stateDiagram-v2
  [*] --> Clean
  Clean --> [*]
  Clean --> Deferred: Breaking upgrade with<br/>old-epoch process<br/>writes pending.json
  Deferred --> Deferred: Another upgrade updates<br/>to_version and<br/>max(required_epoch),<br/>keeps from_version
  Deferred --> Blocked75: Ordinary CLI command<br/>sees old-epoch process
  Blocked75 --> Deferred: Exits 75<br/>pending.json stays intact
  Deferred --> Settling: Last old-epoch TUI exits<br/>next command acquires<br/>exclusive startup.lock
  Settling --> Clean: Waits up to 3s<br/>for old server,<br/>runs run_explicit,<br/>removes pending.json
```

> *`pending.json` is deleted only after `run_explicit` succeeds and updates `~/.config/brain/migrations/version`, so a failed or interrupted settlement retries cleanly on the next invocation.*
>
> **Diagram key**
>
> | | |
> | --- | --- |
> | **`pending.json`** | Marker at `~/.cache/brain/migrations/pending.json` storing `from_version`, `to_version`, and `required_epoch` while migrations are deferred. |
> | **`Blocked75`** | Temporary failure state where ordinary CLI commands exit with code `75` (`EX_TEMPFAIL`) while older processes remain open. |
> | **`startup.lock`** | Short-lived flock file at `~/.cache/brain/startup.lock` upgraded to exclusive mode before settling migrations. |
> | **`run_explicit`** | Forward migration runner applying `from_version -> current` migrations, refreshing workspace skills<sup>G18</sup>, and stamping `migrations/version`. |
> | **`required_epoch`** | Compatibility epoch<sup>G2</sup> required before deferred breaking migrations can run safely. |

### 6.3 `pending.json` is removed only after forward migrations and the version stamp succeed

Because Step 4 runs `apply_migrations` (`run_explicit`) to completion before calling `pending::remove_pending_migration` under exclusive `startup.lock`, an error or interruption mid-migration leaves `pending.json` in place. The next Brain command re-enters Step 2 and retries the exact `from_version -> current` migration range instead of letting ordinary commands run against half-migrated state.

## 7. Running terminal sessions detect installed updates on disk and restart cleanly in place

This section covers Strand 4: how a running terminal session discovers that a new binary was installed without spawning subprocesses, and how **Restart brain** shuts down and re-execs safely.

### 7.1 Running terminal sessions poll `installed-version.json` and `pending.json` every five seconds without blocking input

To alert users inside an already-open terminal session without spawning subprocesses or blocking input, the TUI checks two small cache files on a 5-second timer. `src/tui/update_notice.rs` holds the pure classification and formatting functions plus a non-throwing file probe (`probe_available_update_at`). `detect_available_update` checks `pending.json` before `installed-version.json`: if `pending.json` is present, it always reports `AvailableUpdate { installed_version: pending.to_version, migration_pending: true }`, regardless of what `installed-version.json` reports. Otherwise, if `installed-version.json` is present and `installed.version != running_version`, it reports `migration_pending: false`.

In `src/tui/runtime/tick.rs`, `tick_log_companions` (the TUI's existing 5-second background poller that adopts shared-server and sync-runner companion log files) already runs on `COMPANION_CHECK_INTERVAL` inside the 50 ms event loop. It now calls `probe_update_if_changed`, which reads at most two small JSON files under `~/.cache/brain/`, caches the last `Option<AvailableUpdate>` inside the module's `CompanionState`, and returns `UpdateProbe::Changed(update)` only when the value changes. `tick` writes that update into `app.status.set_available_update(update)` (`src/tui/state/status.rs`), which feeds both `draw` (`src/tui/draw/mod.rs`) and `PaletteContext` (`src/tui/app_actions/targets.rs`, `src/tui/palette/context.rs`).

### 7.2 The Restart brain command-palette action waits for pending task saves and drops live and workspace locks before `exec`

Once a user sees the update notice strip<sup>G15</sup> (or wants to reload Brain at any time), they need a clean way to shut down the current session and launch the newly installed binary in the same terminal pane. `GlobalAction::RestartBrain` (`src/tui/action/global.rs`) returns `None` from `shortcut()` (palette-only, no direct keybinding) and sits directly above `GlobalAction::Quit` in `src/tui/palette/command/catalog.rs`. Following Brain's rule that the command palette<sup>G1</sup> lists every command in every view (adjusting wording rather than hiding rows), `src/tui/palette/command/naming.rs` delegates its label to `format_restart_palette_label`.

Selecting **Restart brain** calls `self.shell.request_restart()` (`src/tui/state/shell.rs`). In `src/tui/event_loop/run.rs`, `update_application_exit` checks both `palette_quit` and `palette_restart` through the same `app.task_changes_allow_quit()` gate used by `Ctrl+Q`, preventing a restart from dropping accepted in-flight task edits:

**File: `src/tui/event_loop/run.rs`**

```rust {5-7,13}
pub(crate) fn update_application_exit(app: &mut App, event: &Event) -> Option<TuiExit> {
    ...
    let requested_quit = dispatch_key(app, &k);
    let palette_quit = app.shell.take_quit_request();
    let palette_restart = app.shell.take_restart_request();
    let disposition = if palette_restart {
        Some(TuiExit::Restart)
    } else if requested_quit || palette_quit {
        Some(TuiExit::Quit)
    } else {
        None
    };
    disposition.filter(|_| app.task_changes_allow_quit())
}
```

When `event_loop` returns `Ok(TuiExit::Restart)`, `run_tui` in `src/tui/event_loop/setup/mod.rs` runs the full 8-stage `runtime.shutdown()` (unregistering the workspace lease<sup>G16</sup>, stopping background sync, receiver, and agent subsystems, releasing sync leases and session locks, and restoring `/dev/tty`) and then **explicitly calls `drop(runtime)`** before logging any errors and returning. Inside `TuiRuntime` (`src/tui/runtime/mod.rs`), `_live: LiveGuard` and `singleton: Guard` (`tui.lock`) are declared as the final two fields so Rust drops them last (after orderly teardown, with `singleton` released last) and both locks are guaranteed gone before control unwinds to `main.rs`.

In `src/main.rs`, `DispatchOutcome::RestartTui` drops `log_guard` and calls `exec_restart()`, which uses safe `std::os::unix::process::CommandExt::exec` (respecting the crate's `unsafe_code = "forbid"` lint in `Cargo.toml`) with the original CLI arguments (`std::env::args_os().skip(1)`). `restart_executable_path()` checks `std::env::current_exe()` first (if it is an existing regular file, which on macOS resolves to the newly renamed binary at the original path), then `$HOME/.local/bin/brain` if it is an existing regular file (handling platforms such as Linux where an unlinked `/proc/self/exe` path no longer passes `.is_file()`), and otherwise falls back unconditionally to `argv[0]` (defaulting to `"brain"`). Because `LiveGuard` and `tui.lock` are already gone when `exec` replaces the process image, the newly launched binary starts cleanly, settles `pending.json` if this was the last old-epoch TUI, and reopens in the same terminal or tmux pane.

## 8. Interface changes

Two surfaces in the terminal interface changed: the 1-line bottom update notice strip<sup>G15</sup> (`src/tui/draw/mod.rs::render_update_notice`) and the **Restart brain** row in the `Ctrl+P` command palette<sup>G1</sup> (`src/tui/palette/command/naming.rs`). Live screenshots of these terminal surfaces are blocked in this headless environment because Brain renders directly to `/dev/tty` with no interactive terminal window or GUI screenshot harness attached.

```text
+-----------------------------------------------------------------------------------+
|  Tasks panel (left 50%)                 |  Brain panel (right 50%)                |
|  ...                                    |  ...                                    |
+-----------------------------------------------------------------------------------+
|  Update ready: v0.114.1 · Ctrl+P -> Restart brain                                 |  (A)
|  Saving 2 task changes...                                                         |  (B)
+-----------------------------------------------------------------------------------+

+-----------------------------------------------------------------------------------+
|  Tasks panel (left 50%)                 |  Brain panel (right 50%)                |
|  ...                                    |  ...                                    |
+-----------------------------------------------------------------------------------+
|  ⚠ Restart required for v0.115.0 (migrations pending) · Ctrl+P -> Restart brain   |  (C)
+-----------------------------------------------------------------------------------+

Key:
  (A) Compatible update strip: rendered in TEXT_DIM when installed-version.json
      differs from CARGO_PKG_VERSION and pending.json is absent.
  (B) Existing pending task-save strip: when both appear, render_update_notice
      carves its 1-line row from the area above the task-save strip.
  (C) Breaking update strip: rendered in Color::LightYellow whenever pending.json
      is present on disk.
```

```text
+----------------------------------------------------------------------+
|  Command palette (Ctrl+P)                                            |
|  ...                                                                 |
|  Show keyboard shortcuts                                       [⌥S]  |
|  Restart brain                                                       |  (D)
|  Quit brain                                                    [^Q]  |
+----------------------------------------------------------------------+

Label states for row (D) (always present, never carries a shortcut hint):
  No update detected:      Restart brain
  Compatible update ready: Restart brain (update to v0.114.1)
  Pending breaking update: Restart brain (apply pending v0.115.0 migrations)
```

## 9. Decisions

- **A single integer compatibility counter, pinned by a unit test to seven on-disk and IPC version constants, decides whether running Brain sessions can coexist with an upgrade, rather than comparing semantic versions or applying every upgrade live.** Version numbers alone cannot distinguish a UI patch from a SQLite or control-socket schema change, and unconditional live updates would corrupt state on breaking releases. This choice would be reversed if Brain adopted versioned side-by-side binary shims or dual-schema backward-compatible storage for every subsystem.
- **Brain replaces its process-lifetime lock with a short-lived startup lock<sup>G12</sup> (5-second exclusive wait) handed off to per-process kernel-locked files under `~/.cache/brain/live/`, rather than holding one lock until exit or tracking processes with PID-only files.** Holding one lock for a process's entire lifetime blocked every update while Brain was open, whereas PID-only files suffer from stale crash remnants and OS PID reuse. This choice would be reversed only if Brain needed to run on an OS without advisory file locking.
- **Breaking forward upgrades publish the new binary and defer migrations in `~/.cache/brain/migrations/pending.json` while returning exit code `75` (`EX_TEMPFAIL`) to ordinary CLI commands, rather than killing active terminal sessions or failing the installation.** Killing active user sessions mid-thought loses unsaved context, and failing installation leaves scripts and updaters wedged whenever a user forgets an open tab; exit code `75` lets callers distinguish temporary deferral from hard failures [1]. This choice would be reversed if Brain added an IPC protocol that cooperatively drains and hot-reloads running terminal sessions.
- **The installer stops an idle background HTTP server (zero attached terminal leases) only on breaking upgrades and downgrades when no incompatible terminal session is open, and downgrades still require all Brain processes to exit first, rather than stopping the server on every install or permitting live downgrades.** Skipping server stop on same-epoch upgrades keeps open `/habits` browser tabs alive, while stopping a forgotten `live_leases == 0` background server avoids deferring a breaking upgrade unnecessarily; downgrades remain rare and destructive, so strict quiescence<sup>G9</sup> protects reverse migrations. This choice would be reversed if the shared server<sup>G11</sup> became stateless across restarts or downgrades became routine.
- **In-place restart is exposed as a command-palette-only "Restart brain" command backed by safe `CommandExt::exec`, rather than claiming a global keyboard shortcut or wrapping `brain` in an external restart loop script.** A palette-only entry avoids taking a global chord for an occasional action, passes cleanly through `task_changes_allow_quit()`, and keeps the binary self-contained with zero `unsafe` code. This choice would be reversed if restarts became frequent enough to justify a direct shortcut.

## 10. Deliberately not handled

- **Live downgrades:** Running `./install.sh --target-source` to an older version still refuses whenever any live TUI, active server, or unsettled `pending.json` exists.
- **In-memory hot reloading:** Running terminal sessions keep executing their mapped old binary inode until the user runs **Restart brain** or closes and reopens Brain.
- **Changes to `install.sh`:** The shell installer keeps its existing three-phase `__refresh-workspace-skills` protocol and SHA-256 verification unchanged; all live-update logic lives inside the Rust coordinator binary<sup>G3</sup>.
- **Companion updater wrapper changes:** Updating the separate external `jpsyx-configs` (`jpsyx-cli`) wrapper (which runs `install.sh`, bounces active receiver sessions after installation, and treats exit code `75` from `brain skills sync` as non-fatal) lives in that repository rather than here.
- **Child commands spawned by an older terminal session during a breaking upgrade:** Subcommands spawned from an open old-epoch TUI via `current_exe()` after a breaking binary swap run the new binary and fail fast with exit code `75` until the TUI restarts; the TUI itself stays alive and keeps displaying the yellow restart strip.

## 11. Open questions

1. **Doc-to-code naming mismatches on this branch:** `docs/decisions.md` and `docs/testing.md` refer to the contract-guard test as `runtime_compat_epoch_contract_guard`, whereas `src/startup_migration/compat.rs` defines it as `runtime_compat_epoch_matches_pinned_subsystem_contract_versions`; `docs/testing.md` describes `Profile::Current.schema()` as the sync-v2 schema version, whereas `src/startup_migration/compat.rs` and `src/startup_migration/skill_refresh/target.rs` define it as the skill manifest schema version; and `docs/decisions.md` writes `~/.cache/brain/live/<kind>-<pid>.lock` instead of `<kind>-<pid>-<uuid>.lock`. Should those three doc strings be updated to match the code before merging?
2. **Signaling `record.pid` directly in `stop_idle_background_server`:** `src/startup_migration/live/scan.rs` probes `ServerClient::snapshot()` over the Unix control socket, confirms `live_leases == 0`, and sends `SIGTERM` to `record.pid` without checking the OS process command line (unlike `src/command/server/killall.rs`) or sending a control-socket shutdown request. Because the snapshot was just returned by that live process, PID reuse requires the server to exit and the OS to recycle the exact PID in the window between the socket reply and `kill()`. Is that window acceptable, or should `stop_idle_background_server` stop the server through the control socket instead?
3. **Version inequality check in `detect_available_update`:** `src/tui/update_notice.rs` triggers the compatible update strip on `installed.version != running_version` without comparing semantic version order or `binary_sha256`. Consequently, a same-version reinstall (new `binary_sha256`, same `version`) shows no notice, while a lower version string written to `installed-version.json` would still display `Update ready: v<older>`. Is exact version-string inequality intentional so same-version developer rebuilds stay quiet?
4. **`Replacement::publish` rewriting `installed-version.json` on downgrades below `0.114.0`:** In `src/startup_migration/skill_refresh.rs::apply_install_now`, `run_explicit` executes `live_updates::down` (removing `~/.cache/brain/installed-version.json` along with `startup.lock`, `pending.json`, and `live/`), and then `replacement.publish` (`src/startup_migration/skill_refresh/replacement.rs`) unconditionally writes `~/.cache/brain/installed-version.json` again for the target version. Should `Replacement::publish` skip writing `installed-version.json` when downgrading below `0.114.0` so the reverse migration leaves no `0.114.0+` metadata behind?

## 12. Sources

[1] FreeBSD Project, `sysexits(3)` manual page (`EX_TEMPFAIL = 75`, temporary failure, user is invited to retry). https://man.freebsd.org/cgi/man.cgi?query=sysexits&sektion=3

<div style="page-break-before: always"></div>

## Appendix A. Manual testing

<small>

1. Build the release binary and run the live-update unit and integration test suites to verify the compatibility contract guard, kernel-locked live records<sup>G6</sup>, deferred settlement, and `0.114.0 -> 0.113.4` rollback cleanup.

   ```sh
   cargo build --release --bin brain
   ```

   ```sh
   cargo test --release startup_migration::
   ```

   ```sh
   cargo test --release tui::update_notice::
   ```

   ```sh
   cargo test --release --test live_updates
   ```

   Confirm every test passes with zero failures.

2. Verify a live same-epoch upgrade while a Brain TUI is open. In terminal 1, open Brain against a test or live workspace:

   ```sh
   brain
   ```

   In terminal 2, run the installer from this checkout:

   ```sh
   ./install.sh
   ```

   - **Before this change:** `./install.sh` failed because the open TUI held `~/.cache/brain/invocations.lock`, forcing you to close Brain before updating.
   - **Now:** `./install.sh` prints `installed brain -> ...`, exits `0`, writes `~/.cache/brain/installed-version.json` with `"version": "0.114.0"`, and leaves the running TUI undisturbed (with its `~/.cache/brain/live/tui-*.lock` file intact when running `0.114.0+`).

3. Test the compatible update indicator and in-place restart in an isolated `HOME` (so your live cache is untouched). Create a temporary `HOME` and workspace, launch Brain in terminal 1, then write or update `~/.cache/brain/installed-version.json` in terminal 2 with `"schema_version": 1`, `"version": "0.114.1"`, `"compat_epoch": 1`, and a `"binary_sha256"` string while keeping the TUI open. Wait up to 5 seconds and confirm the dim 1-line bottom strip appears:

   > Update ready: v0.114.1 · Ctrl+P -> Restart brain

4. In terminal 1 (with focus on the main view, not the brain panel), press `Ctrl+P`, type:

   > Restart brain

   Confirm the row reads **Restart brain (update to v0.114.1)** directly above **Quit brain** with no shortcut hint, then press `Enter`. Confirm the terminal resets cleanly, releases the old `live/tui-*.lock` and `tui.lock`, and reopens Brain in the same terminal pane.

5. Test the deferred breaking-migration banner, exit code `75`, escape hatches<sup>G5</sup>, and automatic settlement in the same isolated `HOME`. With the TUI open in terminal 1, write `~/.cache/brain/migrations/pending.json` with `"from_version": "0.113.4"`, `"to_version": "0.115.0"`, `"from_epoch": 1`, `"required_epoch": 2`, `"schema_version": 1`, a 64-character hex `"target_sha256"`, and an RFC 3339 `"created_at"`. Wait up to 5 seconds and confirm the bottom strip turns yellow:

   > ⚠ Restart required for v0.115.0 (migrations pending) · Ctrl+P -> Restart brain

   Open `Ctrl+P` and confirm the row reads **Restart brain (apply pending v0.115.0 migrations)**.

6. In terminal 2 (using the same isolated `HOME`), verify that ordinary commands fail fast with exit code `75` while `--version` and `server status` still succeed:

   ```sh
   brain workspace list; echo "exit=$?"
   ```

   ```sh
   brain --version
   ```

   ```sh
   brain server status
   ```

   Confirm `brain workspace list` prints `exit=75` and names the open TUI plus both recovery actions, while `--version` and `server status` exit `0`.

7. Quit the TUI in terminal 1 with `Ctrl+Q`, then re-run `brain workspace list` in terminal 2. Confirm stderr prints `Applying deferred Brain migrations (0.113.4 -> 0.114.0)…`, `~/.cache/brain/migrations/pending.json` is removed, and the command exits `0`.

</small>

<div style="page-break-before: always"></div>

## Appendix B. Glossary

<small>

| Term | Meaning |
| --- | --- |
| **G1** Command palette | The global `Ctrl+P` filterable list of every Brain command across all views. Every command stays listed in every state; only a row's wording changes when an update or target is detected. |
| **G2** Compatibility epoch | A single monotonic integer (`RUNTIME_COMPAT_EPOCH`) that tracks whether running Brain sessions share on-disk file schemas and IPC protocol versions with a newly installed binary. Upgrades within the same epoch apply live; upgrades that raise the epoch defer migrations until older sessions exit. |
| **G3** Coordinator binary (installer coordinator) | The Brain executable that `install.sh` copies into its staging directory and invokes for `__refresh-workspace-skills`. On fresh installs and upgrades it is the newly built binary; on downgrades it is the currently installed newer binary, which knows how to reverse newer migrations. |
| **G4** Election guard | The exclusive lock (`ElectionGuard`) proving one shared HTTP server<sup>G11</sup> process won startup election for its generation, so competing terminal launches never spawn two servers at once. |
| **G5** Escape hatch | A diagnostic or recovery CLI command (`brain --version`, `brain killall`, and `brain server status` when blocked) that remains usable even while an install holds `startup.lock` or breaking migrations are pending. |
| **G6** Live record | A per-process JSON file (`LiveRecord`) inside `~/.cache/brain/live/` held open under an exclusive OS `flock` (`LiveGuard`) for the steady-state lifetime of a running terminal session or shared HTTP server<sup>G11</sup>. |
| **G7** Machine migration (startup migration) | An automatic, versioned transformation in `MIGRATIONS` that updates machine-wide or workspace cache and config state when Brain upgrades or downgrades, stamped in `~/.config/brain/migrations/version`. |
| **G8** Pending migration | A deferred breaking machine migration<sup>G7</sup> recorded in `~/.cache/brain/migrations/pending.json` when an upgrade raises the compatibility epoch<sup>G2</sup> while an older-epoch terminal session or shared server<sup>G11</sup> is still running. It stays on disk until all older sessions exit and a later Brain invocation applies it. |
| **G9** Quiescent (quiescence) | A machine state with zero running Brain terminal sessions, zero active shared HTTP servers<sup>G11</sup>, and no unsettled `pending.json`. Downgrades require quiescence before running reverse migrations. |
| **G10** Receive recovery | The installer's `prepare`-phase step that finishes or reconciles an interrupted workspace sync pull before preflight and binary replacement run. |
| **G11** Shared HTTP server (shared server) | The single machine-wide background HTTP process that serves `/habits` and inbound receiver webhooks for open Brain workspaces. It tracks attached terminal sessions through workspace leases<sup>G16</sup> and exits once all attached terminal leases expire (unless started in background mode by `brain habits`). |
| **G12** Startup lock | The short-lived advisory file lock (`~/.cache/brain/startup.lock`) that Brain commands acquire in shared mode at startup and installers acquire in exclusive mode to serialize migrations and binary replacement. Long-lived terminal sessions and the shared server<sup>G11</sup> release it right after acquiring their live record<sup>G6</sup>. |
| **G13** Subsystem contract | One of the seven shared on-disk file schemas or IPC protocol version constants pinned to `RUNTIME_COMPAT_EPOCH` in unit tests so a breaking format change cannot ship without checking live coexistence. |
| **G14** Sync runner (workspace runner) | The per-workspace background daemon (`brain sync __runner`) that synchronizes workspace changes with remote storage. Because it holds shared `startup.lock`, the installer and migration settler stop running sync runners before taking an exclusive startup lock<sup>G12</sup>. |
| **G15** Update notice strip (bottom notice strip) | The 1-line bar rendered at the bottom of a running Brain terminal session when a newer binary is installed on disk: dim text for a compatible update, or yellow text with a warning icon when breaking migrations are pending. |
| **G16** Workspace lease (server lease) | A renewable claim held by an open Brain terminal session against the shared HTTP server<sup>G11</sup> (`live_leases`). A server with zero leases (such as one started by `brain habits`) is considered idle and can be stopped automatically during breaking upgrades or downgrades. |
| **G17** Workspace registry | The machine-local file (`~/.config/brain/env.json`) mapping canonical workspace names and aliases to their workspace UUIDs, root paths, and machine-local settings. |
| **G18** Workspace skill | A Brain-managed agent skill package installed from the binary into each registered workspace's configured agent directories and refreshed during compatible upgrades or settled breaking migrations. |

</small>
