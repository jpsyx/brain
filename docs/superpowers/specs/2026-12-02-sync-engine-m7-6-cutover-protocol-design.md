# Sync engine M7.6: the cut-over path (TUI protocol switch, repeated rollback)

**Status:** Draft for the owner's approval.
**Date:** 2026-12-02
**Backlog items:** B2 (M7.4 review Minor M2) and B3 (M7.4 review Minor M3).
**Builds on:** [Sync engine design](2026-11-18-sync-engine-design.md) (4.10, 4.12, 5),
[plan](../plans/2026-11-18-sync-engine.md) sections 3 (C16, C21) and 5 (5.10),
[docs/sync-engine.md](../../sync-engine.md) (Migration: Binding, Genesis, Rollout order),
[cut-over runbook](../../sync-engine-cutover.md) (sections 6 and 7).
**Order:** B2 and B3 are independent; B3 first, because the runbook depends on it.

## 1. Problem

### B2: the TUI decides its sync engine once, at launch

`RuntimeBuilder::start_sync_services` (`src/tui/runtime/builder.rs:297`) asks
`binds_sync_engine` once. On protocol 2 it calls `App::start_sync_engine`
(`src/tui/sync_engine/app.rs:20`), which sets `SyncEngineService::bound`
(`src/tui/state/services/sync_engine.rs:49`), takes the frontend lease and
submits one `Discover`. Otherwise it spawns the legacy startup pull, the
watcher and the periodic puller, whose handles `TuiRuntime` owns
(`src/tui/runtime/mod.rs:25`). Nothing looks again.

So when the binding changes while the TUI is open (`brain sync setup` in
another terminal, the startup migration's `up` run by any other `brain`
invocation, `brain env set sync.protocol=...`, `sync.enabled=false`, or a
rollback's `down`):

- **Legacy or off to protocol 2:** the TUI holds no lease, so the runner may
  exit idle under an open TUI. Every receiver message takes the legacy gate
  (`execute_receiver_sync_freshness_effect`, `src/tui/app_sync.rs:137`): the
  legacy journal never advances under v2, so the gate retries three detached
  pulls (about 15 s) and ends with the error flash "receiver sync could not
  start". The footer, "Sync brain now", conflicts and protect keep the
  legacy routing because they all ask `sync_engine_bound()`. The legacy
  watcher and puller keep spawning `brain sync` children; those route
  themselves to v2 (`command/sync.rs` reads the protocol per invocation), so
  they are only noise.
- **Protocol 2 to legacy or off:** the TUI keeps a lease that keeps a runner
  alive, keeps routing to the engine, and starts no legacy services. A pinned
  workspace (runbook section 7) then runs the new engine's runner beside
  legacy syncs from other commands.

### B3: a second rollback restores the first-ever manifest

`manifest::ensure_raised` (`src/sync/v2/migrate/manifest.rs:56`) runs at every
runner start. When the legacy remote manifest (`.config/workspace.json`) is
below `SYNC_ENGINE_VERSION`, it keeps the current bytes at
`<state_dir>/legacy-manifest.json` **only when no copy is kept yet** (line 77),
raises the remote, and saves the kept copy as the store's
`legacy-manifest.json` **only when the store has none**, immutably
(`save_in_store`, line 111). `down` (`src/startup_migration/sync_engine/restore.rs`)
writes the saved copy back whenever the remote differs from it.

Sequence: upgrade (copies = M0) → rollback (remote = M0) → the remote manifest
changes in the legacy interval (M1: for example a raised minimum, a hand edit,
a restore) → upgrade (remote = M1 raised; copies still M0) → rollback writes
M0. M1's change is silently undone. A second, related defect: the second
Mac's `down` writes the saved copy whenever the remote "differs", so it would
also undo a change made after the first Mac restored. Today no older Brain
rewrites an owned remote manifest, so the realistic sources are a hand edit, a
restore from backup, or a later Brain that raises the minimum for a reason of
its own; the copy must be right whatever the source.

## 2. Design: B3, the kept and saved copies

### 2.1 What the copies mean

Both copies hold **the legacy remote manifest's bytes exactly as they were
just before this workspace's most recent raise** (the "pre-raise manifest"),
no longer the first one ever seen.

| Copy | Where | Written | Read by |
| --- | --- | --- | --- |
| Saved | `<store>/legacy-manifest.json` | By the Mac that raises, at every raise | `down` first; genesis's recovery when the remote is already raised |
| Kept | `<state_dir>/legacy-manifest.json` (mode 0600) | By the Mac that raises, at every raise | `down` when the store has no saved copy (a first raise that stopped before it saved one) |

### 2.2 When they refresh: the raise

`ensure_raised` becomes (steps 1, 2 and 6 unchanged):

1. `stat_legacy(.config/workspace.json)`: absent → `Raise::Absent`.
2. Fetch and parse it. Already at or above `SYNC_ENGINE_VERSION` →
   `Raise::Already`: **nothing is written**, neither copy.
3. `pre` = the fetched bytes.
4. **Re-raise:** when the store already holds `legacy-manifest.json`
   (`stat`), put `pre` there with `PutMode::Overwrite` and read it back.
5. Write `pre` to the kept copy (atomic rename, 0600), replacing it.
6. Raise the remote and read it back.
7. **First raise:** when step 4 found no saved copy, save `pre` in the store
   now (Overwrite, read back). C21 forbids writing under the store's prefix
   before the first raise, so the first raise keeps today's order.

Crash and race analysis:

| Stopped after | State | A `down` then | The next runner start |
| --- | --- | --- | --- |
| Re-raise step 4 | Saved = remote = `pre`, unraised | Nothing to restore (2.3, remote below the engine) | Raises again; same bytes |
| Re-raise step 5 | Same | Same | Same |
| First raise step 6 | Kept = `pre`, remote raised, store has no copy | Writes the kept copy (store absent) | Genesis's `Already` path saves the kept copy in the store (unchanged) |
| Two Macs raising at once | Each fetched the same unraised `pre` before either raised | Copies equal | A Mac that fetches after the raise sees `Already` and writes nothing |

A Mac's kept copy can be older than the saved copy (the other Mac raised
last). `down` keeps preferring the saved copy, so a stale kept copy is read
only in the first-raise window above, where it is the freshest.

`genesis::prepare`'s recovery path (`Raise::Already` with a kept copy) keeps
"save only when the store has none": it must never replace a fresh saved
copy with this Mac's possibly stale kept one. The function is split into
`refresh_in_store` (steps 4 and 7) and `save_if_absent` (recovery). The
immutability error message about "a different legacy-manifest.json" goes
away with the immutable put.

### 2.3 The down rule

`restore::plan` keeps its reads (saved copy from the store, else the kept
copy; the remote manifest; the "set up by the new engine" listing) and its
refusals for an unreachable remote and an invalid or foreign copy. The
decision moves into one pure function on parsed JSON:

```rust
// startup_migration/sync_engine/restore/decide.rs
pub(super) enum Decision { Nothing, Write(Vec<u8>), NewEngineOnly, Refuse(String) }
pub(super) fn decide(current: Option<&Value>, saved: Option<(&Value, &[u8])>,
                     set_up_by_new_engine: impl FnOnce() -> Result<bool>) -> Result<Decision>;
```

| Remote manifest's `minimum_brain_version` | Decision |
| --- | --- |
| Absent or blank manifest | `Nothing` (unchanged) |
| Below `SYNC_ENGINE_VERSION` | `Nothing`. The remote is not raised: already restored by the other Mac, never raised, or changed after a restore. It is never overwritten. (Today: written back whenever it differs.) |
| Equal to `SYNC_ENGINE_VERSION`, no saved copy | Today's rules: `NewEngineOnly` for a bucket only `.config/` and the store occupy, otherwise refuse with the existing message |
| Equal, saved copy's own minimum at or above `SYNC_ENGINE_VERSION` | Refuse: "the saved copy is itself raised" (a corrupt copy; `ensure_raised` never keeps one) |
| Equal, saved copy present | `target` = the remote's JSON object with only `minimum_brain_version` replaced by the saved copy's. If `target` equals the saved copy as JSON (the common case) → `Write(saved bytes)`, byte for byte. Otherwise → `Write(target)` serialized like the raise (pretty JSON and a newline), validated with `WorkspaceManifest::parse` and the workspace id check first, and `down` prints one `theme.info` line: "kept the manifest's other changes since the upgrade". |
| Above `SYNC_ENGINE_VERSION` | Refuse that workspace (open question Q2): "the remote workspace manifest of <name> requires Brain <v>, newer than the sync engine; no older Brain can sync it, so it stays on the new engine". |

This is the design's own wording for `down` (design 5: "restores the
manifest's previous minimum version"). Everything else the remote holds,
including any field changed while the new engine ran, is kept. `apply` keeps
its `copyto --ignore-times` and read-back.

### 2.4 State written by older builds

Copies written before this change hold the first-ever pre-raise manifest.
Under the new rule a stale copy can only matter through its minimum: other
fields are taken from the remote, and an unraised remote is never touched.
The one unrecoverable case is a minimum that changed in a legacy interval
while an older build re-raised, because the older build discarded that
value. No real Mac has cut over yet (M8 has not run; the rehearsal used
clones against a local remote), so the runbook requires the cut-over binary
to carry this fix, and no data step is added.

### 2.5 Migration framing (AGENTS.md "Automatic migrations")

B3 changes the existing `sync_engine` startup migration (0.112.0), not a new
one. Its `up` binds at every invocation and leaves the raise to the runner
(design 5, genesis step 1); its `down` restores. Both halves change in the
same commit: the raise is the runner-time half of `up` (2.2) and `restore` is
`down` (2.3). The pair stays `up` and `down`, and both stay idempotent and
self-healing: `ensure_raised` runs at every runner start, so a remote lowered
by hand or by a half-finished `down` is raised again and the copies refreshed
from what was found. Help and version stay side-effect free.

### 2.6 What the runbook needs

`docs/sync-engine-cutover.md`, and its PDF copy from M7.3:

- **Section 1 (before the cut-over):** the new-version binary must be one
  with this change (a version check line).
- **Section 6 (rollback):** a rollback restores the manifest's minimum as it
  was just before the most recent upgrade and keeps every other field; it can
  be repeated any number of times. Step 6.3's expected output stays, with
  "Restoring the remote workspace manifest of <workspace>…" only on the first
  Mac, now guaranteed (the second Mac finds the remote below the engine and
  writes nothing). Add the new refusal text of 2.3 with what to do (stay on
  the new engine).
- **New subsection "Upgrading again after a rollback":** the rollout order of
  `docs/sync-engine.md` applies again (Mac A first, wait for its status, then
  Mac B); Mac A's first runner start saves the manifest as it is then, so a
  change made while on the legacy engine survives the next rollback.
- **Section 7 (pin):** unchanged; a pin never runs `down`.
- **Verification table, row 6:** add the two-rollback test of 3.3.

### 2.7 Contracts

No wire format change, no ledger schema change. The store's
`legacy-manifest.json` is a Brain-side key, not in plan 5.5; its "written
once" rule in `docs/data-model.md` becomes "overwritten by the Mac that
raises the manifest". B2 bucket versioning keeps older versions hidden, which
is harmless (the B2 lifecycle rule covers only `heads/`). C21 is unchanged:
the first raise still precedes every write under the store's prefix.

## 3. Design: B2, the TUI follows the binding

### 3.1 One mode, re-read on the sync poll

```rust
// src/tui/sync_engine/mode.rs (pure)
pub(crate) enum SyncMode { Off, Legacy, Engine }
impl SyncMode {
    pub fn of(config: &SyncConfig) -> Self;   // Engine: engine_active; Legacy: is_configured
}                                             // and Protocol::Legacy; Off: otherwise
pub(crate) enum Routing { Steady(SyncMode), Draining { then: SyncMode } }
pub(crate) enum Change { StartEngine, StopEngine, AskRunnerToStop, StartLegacy, StopLegacy,
                         RouteReceiverToEngine, ReleaseReceiverWait }
pub(crate) fn plan(from: Routing, to: SyncMode, runner_alive: bool, startup: bool)
    -> (Routing, Vec<Change>);
```

`SyncEngineService::bound` becomes `routing: Routing`; `sync_engine_bound()`
returns `routing == Steady(Engine)`, so every caller that routes by it (the
footer, "Sync brain now", conflicts, protect and unprotect, receiver answer
cleanup) follows a change with no edit.

**Re-check.** `tick_sync_status` asks an injectable `SyncModeSource` (in
`AppServices`) at most every `STATUS_POLL` (500 ms) in every mode; the
legacy footer's own 250 ms poll is unchanged. The real source `stat`s the
machine registry file and re-reads the workspace's `sync` block only when its
`(mtime, size, inode)` changed. A registry that cannot be read or parsed
yields **no answer**, and the mode stays: today `SyncConfig::load` turns any
read failure into the default block, which would read as `Off` and stop sync
on a transient error.

### 3.2 The transitions

| From | To | Changes, in order |
| --- | --- | --- |
| Off | Legacy | `StartLegacy` |
| Off | Engine | `StartEngine` |
| Legacy | Off | `StopLegacy`, `ReleaseReceiverWait` |
| Legacy | Engine | `StopLegacy`, `RouteReceiverToEngine`, `StartEngine` |
| Engine | Off | `StopEngine`, `AskRunnerToStop` |
| Engine | Legacy | `StopEngine`, `AskRunnerToStop`, then `Draining { then: Legacy }`; `StartLegacy` on the first poll whose status shows no runner |
| Draining | anything | A new target replaces `then`; `Engine` cancels the drain and runs `StartEngine` |

- **`StartEngine`:** as `start_sync_engine` today: route to the engine, take
  the lease, submit one `Discover`. At startup it also arms the daily-triage
  gate on `TriageGateBasis::Engine` (today's behavior). Mid-session it arms
  nothing; a gate still armed on the legacy journal basis is re-armed on the
  engine basis, because the legacy journal never advances under v2.
- **`StopEngine`:** drop the lease, clear any engine freshness request.
- **`AskRunnerToStop`:** a new non-blocking helper in `src/sync/v2/client.rs`
  enqueues one `Stop` request naming the current runner's `started_ms` (the
  same request `stop_runner` makes) and returns: no wait, no signal. It uses
  only `src/sync/v2` and the crate's public client API, so the guard that
  nothing outside `brain::sync` names the runner lock still holds.
- **`StartLegacy` / `StopLegacy`:** `App` records a request that `TuiRuntime`
  applies right after `tick::tick`, since the runtime owns the handles. Start:
  the watcher (when `watch_effective`) and the periodic puller; at startup
  also today's detached pull and triage arming, mid-session one detached pull
  and no triage arming. Stop: drop both handles. Each handle's drop sends a
  stop and joins a worker that only waits on its channel (each fire spawns a
  detached child), so the join returns promptly; a test pins that.
- **Receiver:** `RouteReceiverToEngine` disarms an armed legacy gate (new
  `ReceiverRuntime::disarm_sync_gate`); the claimed job's next freshness tick
  takes the engine path (request a check, start within 3 s), with no error
  flash. `ReleaseReceiverWait` disarms the legacy gate or clears the engine
  request, and the waiting job starts on local state at its next tick, as the
  receiver already does when freshness cannot be had.
- **While draining:** receiver freshness completes at once on local state (a
  legacy pull must not start while the new engine's runner may still write
  the tree), "Sync brain now" flashes "waiting for the new engine's runner to
  stop", and the footer shows the same. Nothing waits: each poll reads the
  status, which is a read-only call.
- **Startup** is the same planner, from `Steady(Off)` with `startup: true`,
  so launch and mid-session share one path; `start_sync_services` becomes a
  thin caller.

### 3.3 The CLI to palette parity rule

Not triggered. No new toggle exists: the mode is derived from the `sync`
block, whose startup and runtime surface is already the CLI (`brain sync
setup`, `brain env set sync.protocol=...`, `sync.enabled`), and no palette
command flips it. This change makes the running TUI follow that state
instead of a launch-time copy. No keybinding, palette row or shortcut hint
changes.

## 4. Invariants

| Invariant | B2 | B3 |
| --- | --- | --- |
| Nothing waits for sync (4.12) | The UI thread makes one `stat` per 500 ms and a registry read only on change; the runner stop is enqueued, never awaited; draining is polled. No sync lock is taken (guard `tests/sync_never_blocks.rs`). | Runs in the runner and in `down`, as today; nothing in Brain waits on it. |
| C16 first contact | The TUI only takes a lease and submits `Discover`; the runner owns first contact. Every portable-file writer consults `contact::awaiting` per call, so a mid-session binding is honored; the transition writes no portable file. | Unchanged. |
| C21 | Not involved. | The first raise precedes any write under the store's prefix (2.2 step 7). |
| Two engines never sync one tree | Legacy services start only once no runner holds the lock (draining). | `down` still stops runners first (unchanged). |
| Durability | No new state; the mode is re-derived. | Each copy is written atomically and read back before the next step; the crash table in 2.2 covers every stop. |
| Wire format, ledger schema | No change. | No change (2.7). |
| Automatic migrations | Not a migration. | `up` and `down` of the existing migration change together (2.5). |

## 5. Tests

No test asserts elapsed time; waits use a liveness timeout of at least 30 s
(`wait_until_or` in `tests/sync_engine/support.rs`, `LIVENESS` in the crate).
Red first.

**B3** (unit review: yes, per plan 2.4, migration `up` and `down`):

| Test | Where | Checks |
| --- | --- | --- |
| `decide_*`, one per row of 2.3 | `restore/decide.rs` | Each decision; byte-exact write in the common case; other fields kept; a target that `WorkspaceManifest::parse` (strict, `deny_unknown_fields`) rejects is refused, never written; the refusal texts. |
| `a_first_raise_saves_the_copy_after_raising` | `src/sync/v2/migrate/tests/` (MemoryRemote op log) | Order: kept, raise, store; nothing under the store before the raise (C21). |
| `a_re_raise_refreshes_both_copies_before_raising` | same | Remote lowered to a manifest with minimum 0.111.0: store and kept copies equal it, written before the raise. |
| `a_re_raise_that_fails_leaves_nothing_to_restore` | same, fault on the raise write | Saved equals the remote; `decide` returns `Nothing`. |
| `an_already_raised_manifest_writes_no_copy` | same | No put at all. |
| `genesis_recovery_never_replaces_a_saved_copy` | same | `save_if_absent` with a stale kept copy leaves the store's copy. |
| `a_second_rollback_keeps_a_legacy_interval_change` | `tests/sync_engine/rollback.rs` (two Macs, binary) | Upgrade, rollback, set the remote minimum to 0.111.0 by hand, upgrade, rollback: the remote minimum is 0.111.0 and the other fields are as before. |
| `the_second_mac_down_writes_nothing` | same | After the first Mac restored, the second Mac's `down` prints no "Restoring" line and leaves the remote bytes unchanged. |
| Existing `rollback.rs` tests | same | Stay green (`upgrading_again_after_a_rollback_converges` included). |

**B2:**

| Test | Where | Checks |
| --- | --- | --- |
| `plan_*`, every pair of the table in 3.2, startup and mid-session | `tui/sync_engine/mode.rs` | Exact change lists; draining until the runner is gone; Engine cancels a drain. |
| `an_unreadable_registry_keeps_the_mode` | `tui/sync_engine/mode.rs` source tests | No answer, no change; an unchanged stamp reads nothing. |
| `legacy_to_engine_mid_session` | `src/tui/app_brain/tests/sync_engine.rs` (fake `SyncEngine`, fake source) | Lease held, one `Discover`, legacy stop requested, an armed legacy receiver gate disarmed, the job completes on the engine path with no error flash, the triage gate re-based. |
| `engine_to_legacy_drains_first` | same | Lease dropped, one `Stop` enqueued, no legacy start while the fake status shows a runner, start on the first poll without one; receiver freshness completes at once meanwhile. |
| `engine_to_off_and_legacy_to_off` | same | Nothing started; waits released. |
| `dropping_the_legacy_handles_returns_after_stop` | `src/sync/{watch,periodic}.rs` | Drop returns once the stop is sent (a liveness wait, no timing assert). |
| `a_tui_opened_before_setup_takes_the_engine` | `tests/sync_engine/tui.rs` with `receiver.rs` helpers (PTY, real binary) | TUI opened on an unconfigured workspace; `brain sync setup` with flags in another process; wait until the TUI's frontend row is live in the ledger; a receiver message then logs the engine freshness line, never "receiver freshness pull did not start after three attempts". |

`tests/sync_never_blocks.rs` and the M5.10 never-blocks system tests stay
green.

## 6. Docs impact

The AGENTS.md docs-contract rows that apply: "The auto-sync triggers (...
receiver freshness pull, the `notify` watcher ...; seams in
`src/tui/{app_sync,event_loop/setup}.rs`)" for B2, and "Remote sync identity
..." (the restored object is the remote identity manifest) for B3, plus the
engine document (design 8, rule 10).

| File | B2 | B3 |
| --- | --- | --- |
| `docs/features.md` | The TUI follows a binding change made while it is open, both ways; what the footer shows while draining | Rollback can be repeated; what it restores |
| `docs/architecture.md` | The TUI sync section (around line 2194): routing, the mode source, the planner, `TuiRuntime` applying legacy start and stop | The 0.112.0 migration paragraph (around line 620): copies refreshed per raise, the down rule |
| `docs/integrations.md` | Receiver freshness after a mid-session switch | Store key `legacy-manifest.json` (around line 2239) |
| `docs/config.md` | Not affected | The `down` description (around line 585) |
| `docs/data-model.md` | Not affected | Store table row "Written: Once" becomes "by the Mac that raises, at every raise"; the migration-state paragraph |
| `docs/sync-engine.md` | Note in "Binding": the TUI re-reads the binding every 500 ms | Binding table `down` row and the paragraph after it; Genesis's copy text; Rollout order: upgrading again |
| `docs/decisions.md` | Why the TUI re-reads instead of asking for a restart, and why it drains the runner before legacy services | Why the copies mean "before the most recent raise" and why `down` restores only the minimum |
| `docs/sync-engine-cutover.md` (+ PDF) | Not affected | Section 2.6 of this spec |
| `docs/keybindings.md` | No change (no new command or key) | No change |
| Design file section 5 | None | "The original manifest is saved in the store for rollback" becomes "the manifest as it was before the most recent raise" |

## 7. Alternatives rejected

| Alternative | Why not |
| --- | --- |
| B2: tell the user to restart Brain after setup | A wait the owner did not ask for, and the receiver gate failure happens before anyone reads a hint. |
| B2: a file watcher on the registry | A thread and a dependency path for what one `stat` per poll already answers. |
| B2: start legacy services at once on Engine to Legacy | The runner may still install files while a legacy bisync lists the tree; that is the side-by-side case the runbook forbids. |
| B2: stop the runner with `stop_runner` from the TUI | It waits up to its timeout on the UI thread. |
| B3: keep the first-ever copy and refuse a second rollback when the remote changed | Blocks a rollback, the owner's safety net, for a case the copy can describe exactly. |
| B3: name copies by raise (`legacy-manifest-<n>.json`) | More keys and a choice rule for `down`, for the same information the latest copy holds. |
| B3: byte-level restore only | Undoes any field changed while the new engine ran; the design's own `down` restores only the minimum. |

## 8. Open questions for the owner

| ID | Question | Options | Recommendation |
| --- | --- | --- | --- |
| Q1 | When the TUI sees protocol 2 switched off or pinned to 1 while it is open, should it stop the runner and switch to the legacy services itself? | Yes: enqueue a stop, wait for the runner to go, then start legacy services (this spec) / No: release the lease and show "restart Brain" | Yes. The runbook asks to quit Brain first, but a TUI that keeps the new engine's runner alive beside legacy syncs is the unsafe state; draining avoids it with no wait. |
| Q2 | A rollback finds the remote minimum above the engine's version (a newer Brain raised it). Refuse that workspace's rollback, or lower it to the saved minimum anyway? | Refuse (this spec) / Lower anyway | Refuse. The rollback target is older than that minimum either way, so lowering would let an older Brain sync a workspace a newer one declared it cannot. |

## 9. Self-review

Checked against the design and plan sections 3 and 5:

- Design 5 (`up` cheap and offline; genesis raise first; `down` "restores the manifest's previous minimum version"; rollback applies to every Mac): B3's down rule now matches the wording; the raise order keeps C21.
- C9 and C21: unchanged; `down` still stops runners first; the store exclude stays.
- Design 4.10 receiver row and 4.12: the receiver never replies about sync, never waits more than 3 s on the engine path, and the drain is polled, not awaited.
- 5.10 client: `stop_runner` unchanged; the new helper only composes the public owner read and `enqueue(Stop)` inside `src/sync/v2`, matching the rule that nothing outside the crate and `src/sync/v2/` names the runner lock.
- 5.4, 5.1, 5.5: no ledger, wire or store layout change; `legacy-manifest.json` is not a 5.5 key.
- `docs/sync-engine.md` Binding table: `Protocol::of` still routes `down`; `engine_active` still gates the TUI, now continuously.
- AGENTS.md: CLI to palette parity rule not triggered (3.3); automatic-migrations rule addressed (2.5); docs table rows named (6).
- Contradiction found and resolved: a default-on-error registry read would have switched sync off on a transient error; the source returns no answer instead.
- Contradiction found and resolved: the second Mac's `down` rewrote an unraised remote that differed from its copy; the "below the engine: Nothing" row fixes it.
- Checked `WorkspaceManifest` is strict (`deny_unknown_fields`): a remote with unknown keys could never have been raised, so the field-level target needs no unknown-key handling, only validation before it is written.
- Checked `brain_sync::runner::owner` is public (`runner/mod.rs:32`), so the non-blocking stop helper needs no crate change.
- Tests: none asserts elapsed time; waits use at least 30 s.
- No em dashes.
