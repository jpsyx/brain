# Sync Engine M7.6 Cut-over Path Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task, with the overrides in section 2 of [the sync engine plan](2026-11-18-sync-engine.md). Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close backlog items B3 (a second rollback restores the first-ever legacy manifest) and B2 (the TUI picks its sync engine once, at launch), so the cut-over runbook can be followed, repeated and paused safely.

**Architecture:** B3 changes both halves of the existing 0.112.0 `sync_engine` startup migration. `down` decides through one pure function, `restore/decide.rs`, that puts back only the saved minimum Brain version and only into a manifest that requires exactly the sync engine's Brain. The runner-time raise (`migrate/manifest.rs`) refreshes both saved copies at every raise, re-raises refreshing the store first and first raises keeping today's C21 order. B2 replaces the TUI's launch-time choice with one pure planner (`tui/sync_engine/mode.rs`) over a `Routing` the app re-derives from the registry at most every 500 ms (`tui/sync_engine/source.rs`). The app applies the planner's `Change`s (`tui/sync_engine/follow.rs`), and `TuiRuntime` owns and applies the legacy watcher and puller (`tui/runtime/legacy.rs`). Leaving the engine for legacy drains first: a non-blocking `Stop` request, then legacy services on the first poll with no runner.

**Tech Stack:** Rust 2024, the `brain` crate (startup migrations, `sync::v2`, the ratatui TUI), `brain_sync::testing::MemoryRemote`, the fake-`rclone` startup-migration fixture, the two-Mac `tests/sync_engine` harness and its PTY TUI driver.

**Spec:** [M7.6 cut-over path design](../specs/2026-12-02-sync-engine-m7-6-cutover-protocol-design.md), approved by the owner with **Q1 yes** (the TUI stops the runner and starts the legacy services itself when protocol 2 is switched off or pinned to 1 mid-session) and **Q2 refuse** (a rollback refuses a workspace whose remote minimum is above the engine's version).

**Order:** B3 first (Tasks 1 to 3), because the runbook depends on it, then B2 (Tasks 4 to 8). Task 9 verifies the whole spec. Run them in this order; each task assumes the previous ones landed.

---

## 1. Rules for every task

Read these once. Each task refers back to them instead of repeating them.

| Rule | What it means here |
| --- | --- |
| Red/green TDD (AGENTS.md "iron law") | Write the task's failing test(s) first, run them, and see the stated failure before writing production code. For a brand new item the red is a compile error naming it. A test that pins behavior the code already has is made red by the mutation the task names, then the mutation is reverted. |
| What is binding | The contracts, rules, tests and the code shown for types, signatures and pure functions. Glue bodies the plan describes in words are the implementer's. If a contract cannot be met as written, change the contract text in the same commit and say so in the commit message. |
| No elapsed time | No test asserts on wall-clock time. Every wait is `wait_until_or` / `World::wait_until` (30 s, `tests/sync_engine/support.rs`) or a `recv_timeout` of a local `LIVENESS` of 30 s used only as a liveness bound. A red test that waits on a condition fails with a timeout naming the condition; that is expected. App-level tests drive time with `TestReceiverSyncRuntime::advance`. |
| One cargo at a time | Never run two cargo commands (build, test, clippy, `cargo metadata`) at once in this worktree. |
| File budget | About 400 lines of production code per `.rs` file (inline `#[cfg(test)]` does not count, but test files are split by behavior too). Every new module in this plan is sized to stay well under it. |
| Docs contract | Each task names its docs. `docs/sync-engine.md` is the engine document (design 8, rule 10). B2 is the AGENTS.md row "The auto-sync triggers" (`docs/features.md`, `docs/architecture.md`, `docs/integrations.md`, `docs/decisions.md`); B3 is the row "Remote sync identity" plus the startup-migration docs (`docs/config.md`, `docs/data-model.md`). No keybinding, palette row or shortcut hint changes (spec 3.3), so `docs/keybindings.md` is untouched. |
| Automatic migrations (AGENTS.md) | B3 changes the existing 0.112.0 `sync_engine` migration, not a new one. Its `up` keeps binding at every invocation; the raise stays runner work (the runner-time half of `up`), `restore` stays `down`. Both stay idempotent and self-healing. Help and version stay side-effect free. |
| Writing | No em dashes in code, comments or docs. Before each commit run `git diff --cached -U0 \| grep '^+' \| grep -c $'\xe2\x80\x94'` and expect `0`. A backticked `` `brain sync ...` `` string in `src/` must carry `-w` (`tests/workspace_suggestion_selector.rs`). |
| Version | Every commit bumps the patch `version` in the root `Cargo.toml` by one (0.112.62 at plan time, so Task 1 makes 0.112.63 if nothing else landed first), then runs `cargo metadata --format-version 1 > /dev/null` so `Cargo.lock` follows. `crates/brain-sync/Cargo.toml` keeps `0.0.0`. |
| Commits | One commit per task, subject `fix(sync): ...`, body naming the backlog item and any contract change, ending with the line `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`. No push, merge or pull request. No session or chat links. |
| Gate per task | The task's focused tests, then `cargo test --lib`, then every integration test binary the task touched (named in the task), then `cargo clippy --all-targets -- -D warnings`, one after another. The whole release suite runs in Task 9. |
| Safety | Every manual run of the binary sets `HOME` and `XDG_CONFIG_HOME` to a scratch directory (plan 2.9). Tests that need `rclone` skip without it. |
| Unit review | Tasks 1 and 2 are **Unit review: yes** (plan 2.4: migration `up` and `down`). The others follow the executing workflow; all are sync work and so high risk. |

Commit template (replace the subject and body):

```bash
git add <the task's files> Cargo.toml Cargo.lock
git commit -F - <<'EOF'
fix(sync): <subject>

<body: backlog item, what changed, contract text changed>

Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>
EOF
```

## 2. File structure

| File | Task | Responsibility after this plan |
| --- | --- | --- |
| `src/startup_migration/sync_engine/restore/mod.rs` (moved from `restore.rs`) | 1 | `down`'s reads (saved copy, kept copy, remote manifest, the "set up by the new engine" listing), `Restore`, `apply` |
| `src/startup_migration/sync_engine/restore/decide.rs` (new) | 1 | `Facts`, `Decision`, the pure `decide` (spec 2.3) |
| `src/startup_migration/sync_engine.rs` | 1 | One `theme.info` line when `down` keeps the manifest's other changes |
| `src/sync/v2/migrate/manifest.rs` | 2 | `ensure_raised` (spec 2.2), `refresh_in_store`, `save_if_absent` |
| `src/sync/v2/migrate/genesis.rs` | 2 | Recovery calls `save_if_absent` |
| `src/sync/v2/migrate/tests/recording.rs` (new) | 2 | A `Remote` wrapper logging each write with the kept copy and the legacy manifest at that moment |
| `src/sync/v2/migrate/tests/raise.rs` (new) | 2 | The raise's order, refresh and failure tests |
| `tests/sync_engine/rollback_repeat.rs` (new) | 1, 2 | Two-Mac tests of a second Mac's rollback and a second rollback |
| `docs/sync-engine-cutover.md` (+ Downloads PDF) | 3 | The runbook (spec 2.6) |
| `src/sync/v2/client.rs` | 4 | `ask_stop`: one `Stop` request, no wait |
| `src/tui/sync_engine/mode.rs` (new) | 5, 7, 8 | `SyncMode`, `Routing`, `Change`, `LegacyRequest`, the pure `plan` |
| `src/tui/sync_engine/follow.rs` (new) | 5 to 8 | `App::start_sync_routing`, `follow_sync_mode`, `route_sync_to`, `apply_sync_changes`, `take_legacy_request` |
| `src/tui/sync_engine/source.rs` (new) | 6 | `SyncModeSource`, `RegistrySyncModeSource`, `mode_in` |
| `src/tui/runtime/legacy.rs` (new) | 5, 7 | `LegacyServices`: the watcher and puller handles, start and stop |
| `src/tui/state/services/sync_engine.rs` | 5, 6, 8 | `routing` replaces `bound`; the mode source, its check deadline, the pending `LegacyRequest`, `ask_sync_runner_to_stop` |
| `src/tui/app_brain/tests/sync_mode.rs` (new) | 5 to 8 | App-level transition tests with a fake engine, a fake source and the injected clock |
| `tests/sync_engine/follow.rs` (new) | 6 | The PTY test of a TUI opened before setup |

## 3. Deviations from the spec (all recorded here so the reviewer can check them)

| # | Spec says | This plan does | Why |
| --- | --- | --- | --- |
| D1 | 2.5: both halves of B3 "change in the same commit" | `down` lands in Task 1, the raise in Task 2, each its own commit | One commit would be a 4-hour unit. Each commit alone leaves a valid `up`/`down` pair that is no worse than before it: after Task 1, `down` restores only the minimum of the first-ever copy and never writes an unraised manifest; Task 2 then refreshes the copy. Nothing is released or cut over between them (M8 has not run), and the runbook names Task 2's version as the minimum (Task 3). |
| D2 | 2.3 row "Above `SYNC_ENGINE_VERSION`: refuse" | The Q2 refusal applies when a saved copy exists. With no saved copy, today's rules apply to every raised minimum, equal or above | `WorkspaceManifest::new` writes the running Brain's own version, so a bucket `brain sync setup` created under the new engine has a minimum above 0.112.0 and no saved copy. Refusing it would break `down_unbinds_a_workspace_the_new_engine_set_up_and_leaves_its_remote` and the rollback of every workspace created after the upgrade. Q2 chose between "lower to the saved minimum" and "refuse"; without a saved copy there is nothing to lower to, and today's rule already leaves that remote untouched. |
| D3 | `decide(current, saved, set_up_by_new_engine) -> Result<Decision>`, `Decision::Write(Vec<u8>)` | `decide(&Facts, set_up_by_new_engine)`, `Facts { name, id, state, v2_path, current, saved }`, `Decision::Write { bytes, merged }` | The refusal texts need the workspace's name, state directory and store prefix (`v2_path`, added in Task 3 so the unreadable-minimum refusal names its remedy), the target's validation needs its id, and `merged` drives the spec's `theme.info` line. |
| D4 | (silent) | A remote manifest whose minimum cannot be read is refused, with or without a saved copy | Today it was overwritten with the saved copy when one existed. The new rule writes only into a manifest known to be raised to exactly the engine's Brain; an unreadable one is left for the owner, as today's no-copy path already does. |
| D5 | (silent) | The startup-migration test fixtures that model a raised remote with `env!("CARGO_PKG_VERSION")` beside a saved copy use `SYNC_ENGINE_VERSION`, what genesis writes | With a saved copy, a minimum above the engine's Brain is now refused (Q2). The no-copy fixtures keep `CARGO_PKG_VERSION` (D2). |
| D6 | `the_second_mac_down_writes_nothing`: after the first Mac restored, the second Mac's `down` writes nothing | The test edits the remote minimum to 0.111.0 by hand between the two downgrades, and a fake-`rclone` twin `down_never_writes_a_remote_manifest_below_the_engine` runs in the fast suite | Without the edit the second Mac finds the remote equal to its copy and already writes nothing today, so the test could not fail first. |
| D7 | Two-Mac tests in `tests/sync_engine/rollback.rs` | In a new `tests/sync_engine/rollback_repeat.rs`, with the helpers of `rollback.rs` made `pub(super)` | `rollback.rs` is already 363 lines. |
| D8 | `save_if_absent`: save only when the store has none | It keeps an `Immutable` put and treats "different bytes already there" as success | Closes the race where another Mac re-raises between this Mac's `stat` and its put: the fresher copy is never replaced. |
| D9 | `Change` variants without data; `plan(.., startup)` | `Change::StartEngine { startup }` and `Change::StartLegacy { startup }` | The applier needs `startup` per change (triage arming at launch only). |
| D10 | One B2 change | Four tasks: startup through the planner (5), Off to anything (6), leaving Legacy (7), leaving Engine with the drain (8) | Task size. Until Tasks 7 and 8, a change away from Legacy or Engine keeps today's routing, so no intermediate commit is worse than before. |
| D11 | The source gives no answer for an unreadable or unparseable registry | Also for a registry that does not hold this workspace (by name and UUID) and for a `sync` block that does not parse | Each would otherwise read as `Off` and stop sync on a transient or hand-made error, the case the spec rules out. A registry with no `sync` block is a real answer: `Off`. |
| D12 | (silent) | While draining, the receiver answer cleanup starts no legacy push; it logs one line | A legacy push beside the stopping runner is the side-by-side case the drain exists to avoid. The drain's `StartLegacy` pull is a bisync and uploads the answer's files once the runner is gone. |
| D13 | `engine_to_off_and_legacy_to_off` (one test); receiver checks inside the `tui/app_brain/tests/sync_engine.rs` tests | `legacy_to_off_releases_the_receiver_wait` (Task 7) and `engine_to_off_stops_the_engine_and_starts_nothing` (Task 8) in `sync_mode.rs`; the receiver halves in `receiver_sync_engine.rs`, where the claimed-job fixtures live | Each half lands with the task that makes it true; `sync_engine.rs` is at 339 lines. |
| D14 | PTY test in `tests/sync_engine/tui.rs` | In a new `tests/sync_engine/follow.rs`; `tui.rs` gains `Tui::log()`, which reads the TUI process's own log `/tmp/<timestamp>-<pid>.log` written after it opened | `tui.rs` is the PTY support module; `crate::logging` writes there. |
| D15 | `dropping_the_legacy_handles_returns_after_stop` (one test) | One test of that name in each of `src/sync/periodic.rs` and `src/sync/watch/tests.rs`, made red by removing the handle's stop send | Each handle has its own module; the behavior exists today, so the mutation is the red. |
| D16 | `StopEngine`: drop the lease, clear any engine freshness request | Also clears the engine footer's activity and warning slots | Otherwise a stale "⚠ 2 sync conflicts" from the engine stays on a legacy or switched-off shell. |

---

### Task 1: `down` restores only the minimum, and never an unraised manifest (B3, `down` half)

help-me-pick: implement L4 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B3, spec 2.3, owner answer Q2. Deviations D1 to D7. **Unit review: yes.**

**Files:**
- Move: `src/startup_migration/sync_engine/restore.rs` to `src/startup_migration/sync_engine/restore/mod.rs` (`git mv`)
- Create: `src/startup_migration/sync_engine/restore/decide.rs`
- Modify: `src/startup_migration/sync_engine/restore/mod.rs` (`plan`, `Write`), `src/startup_migration/sync_engine.rs` (`return_one`, module doc)
- Test: `tests/startup_migration/sync_engine/{fixture,down,refusals}.rs`, `tests/sync_engine/rollback.rs` (helpers `pub(super)`), `tests/sync_engine/rollback_repeat.rs` (new), `tests/sync_engine.rs` (module line)
- Docs: `docs/config.md`, `docs/sync-engine.md` (Binding), `docs/architecture.md` (0.112.0 paragraph), `docs/features.md` (downgrade paragraph), `docs/decisions.md` (new section), `docs/superpowers/plans/2026-11-18-sync-engine.md` section 4

- [ ] **Step 1: Move the module**

Run `git mv src/startup_migration/sync_engine/restore.rs src/startup_migration/sync_engine/restore/mod.rs` (create the directory first). No other change yet (`mod decide;` comes with the file in Step 5). Run `cargo test --test startup_migration sync_engine::` and expect PASS; record the count.

- [ ] **Step 2: Adjust the fixtures that model a raise (D5), still green**

In `tests/startup_migration/sync_engine/fixture.rs` add:

```rust
/// The minimum genesis raises a legacy manifest to.
const RAISED: &str = brain::startup_migration::SYNC_ENGINE_VERSION;
/// An ingress the remote manifest gained while the new engine ran.
const NEW_INGRESS: &str = "1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b";

/// `manifest` with its receiver ingress replaced by `ingress`.
fn with_ingress(manifest: &[u8], ingress: &str) -> Vec<u8> {
    String::from_utf8(manifest.to_vec())
        .expect("UTF-8")
        .replace("9a8b7c6d-5e4f-4a3b-8c2d-1e0f9a8b7c6d", ingress)
        .into_bytes()
}
```

Then replace `env!("CARGO_PKG_VERSION")` with `RAISED` in exactly these remote manifests, each of which sits beside a saved copy:

| File | Test | Which manifest |
| --- | --- | --- |
| `down.rs` | `down_restores_the_saved_manifest` | `fixture/.config/workspace.json` |
| `down.rs` | `down_restores_the_manifest_of_a_disabled_workspace` | `fixture/.config/workspace.json` |
| `down.rs` | `down_restores_the_copy_kept_in_the_state_directory` | `fixture/.config/workspace.json` |
| `down.rs` | `down_unbinds_a_workspace_the_new_engine_set_up_and_leaves_its_remote` | `older/.config/workspace.json` only (north keeps `CARGO_PKG_VERSION`: no copy, D2) |
| `refusals.rs` | `a_failed_write_keeps_its_workspace_bound_and_names_the_ones_returned` | both buckets' `.config/workspace.json` |
| `refusals.rs` | `a_workspace_that_cannot_return_does_not_hold_back_the_others` | `older/.config/workspace.json` only |

Run `cargo test --test startup_migration sync_engine::`. Expected: PASS, same count (today any differing remote is overwritten).

- [ ] **Step 3: Write the failing fixture tests**

Append to `tests/startup_migration/sync_engine/down.rs`:

```rust
/// A manifest below the sync engine's Brain was never raised, was already
/// restored by the other Mac, or was changed since: a rollback never writes
/// it (M7.6 B3).
#[test]
fn down_never_writes_a_remote_manifest_below_the_engine() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    let changed = manifest(NORTH, "0.111.0");
    machine.put("fixture/.config/workspace.json", &changed);

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    assert_eq!(machine.get("fixture/.config/workspace.json"), changed);
    let calls = machine.calls();
    assert!(
        calls.iter().all(|call| !call.starts_with("copyto ")),
        "{calls:?}"
    );
    assert!(!String::from_utf8_lossy(&output.stderr).contains("Restoring"));
    assert!(machine.sync("north").get("protocol").is_none());
}

/// Fields changed while the new engine ran stay; only the saved minimum
/// goes back (design 5, M7.6 B3).
#[test]
fn down_puts_back_only_the_minimum() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    machine.put(
        "fixture/.config/workspace.json",
        &with_ingress(&manifest(NORTH, RAISED), NEW_INGRESS),
    );

    let output = machine.downgrade(&[]);

    assert_ok(&output, "the downgrade");
    let restored: Value = serde_json::from_slice(&machine.get("fixture/.config/workspace.json"))
        .expect("JSON");
    let expected: Value =
        serde_json::from_slice(&with_ingress(&manifest(NORTH, "0.105.0"), NEW_INGRESS))
            .expect("JSON");
    assert_eq!(restored, expected);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("only its minimum Brain version goes back"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
```

Append to `tests/startup_migration/sync_engine/refusals.rs`:

```rust
/// A Brain newer than the sync engine raised the manifest further: no older
/// Brain can sync it, so its rollback is refused (M7.6 B3, owner answer Q2).
#[test]
fn down_refuses_a_remote_manifest_raised_above_the_engine() {
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &json!({}))))]);
    assert_ok(&machine.upgrade(), "the upgrade");
    machine.put(
        "fixture/brain-sync-v2/legacy-manifest.json",
        &manifest(NORTH, "0.105.0"),
    );
    let newer = manifest(NORTH, "0.200.0");
    machine.put("fixture/.config/workspace.json", &newer);

    let output = machine.downgrade(&[]);

    assert!(!output.status.success(), "the downgrade must refuse");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(
            "the remote workspace manifest of north requires Brain 0.200.0, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("north stays on the new sync engine"), "{stderr}");
    assert_eq!(machine.get("fixture/.config/workspace.json"), newer);
    assert_eq!(machine.sync("north")["protocol"], 2);
}
```

- [ ] **Step 4: Write the failing two-Mac test**

In `tests/sync_engine/rollback.rs` make `OLD`, `NEW`, `legacy`, `legacy_sync`, `sync`, `synced_on_legacy`, `upgrade`, `downgrade`, `RoundTrip` (and its fields) and `round_trip` `pub(super)`. Register the new file in `tests/sync_engine.rs` after `rollback`:

```rust
#[path = "sync_engine/rollback_repeat.rs"]
mod rollback_repeat;
```

Create `tests/sync_engine/rollback_repeat.rs`:

```rust
//! Rolling back more than once, and the second Mac's rollback (M7.6 B3,
//! spec 2.3 and 5): a rollback puts back only the minimum Brain version the
//! bucket's manifest had before the most recent upgrade, and never writes a
//! manifest the sync engine does not require.

use super::legacy::{MANIFEST, legacy_manifest, legacy_root};
use super::rollback::{NEW, OLD, downgrade, synced_on_legacy, upgrade};
use super::support::{World, assert_success, stderr};

/// The legacy manifest with its minimum moved to `OLD` by hand.
fn interval_manifest() -> Vec<u8> {
    String::from_utf8(legacy_manifest())
        .expect("UTF-8")
        .replace("0.108.3", OLD)
        .into_bytes()
}

#[test]
fn the_second_mac_down_writes_nothing() {
    let Some(world) = World::new() else { return };
    let (a, b) = synced_on_legacy(&world);
    upgrade(&world, &a, &b);
    downgrade(&world, &a);
    let manifest = legacy_root(&world).join(MANIFEST);
    assert_eq!(
        std::fs::read(&manifest).expect("the remote manifest"),
        legacy_manifest(),
        "the first Mac restored it"
    );
    // A change made after the first Mac restored: it must survive.
    let changed = interval_manifest();
    std::fs::write(&manifest, &changed).expect("a hand edit");

    let output = world.migrate(&b, NEW, OLD);

    assert_success(&output, "b's downgrade");
    assert!(!stderr(&output).contains("Restoring"), "{}", stderr(&output));
    assert_eq!(std::fs::read(&manifest).expect("the remote manifest"), changed);
}
```

- [ ] **Step 5: Write the failing unit tests of `decide`**

Create `src/startup_migration/sync_engine/restore/decide.rs` with only the module doc and this test module, and add `mod decide;` under the module doc of `restore/mod.rs` (the red is a compile error naming `Facts`, `Decision` and `decide`):

```rust
#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::*;

    const ID: &str = "e806258e-491a-436d-9db4-a5ca9903e0d4";
    const INGRESS: &str = "7a0c1d2e-3f40-4152-8637-48596a7b8c9d";
    const OTHER_INGRESS: &str = "1b2c3d4e-5f60-4718-9a2b-3c4d5e6f7a8b";

    fn manifest(minimum: &str, ingress: &str) -> Value {
        json!({
            "schema_version": 1,
            "workspace_id": ID,
            "receiver_ingress_id": ingress,
            "minimum_brain_version": minimum,
        })
    }

    fn pretty(value: &Value) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(value).expect("JSON");
        bytes.push(b'\n');
        bytes
    }

    /// `decide` for `current` and `saved`, with `new_engine_only` as the
    /// bucket listing's answer.
    fn run(current: Option<&Value>, saved: Option<&Value>, new_engine_only: bool) -> Decision {
        let saved_bytes = saved.map(pretty);
        let facts = Facts {
            name: "family",
            id: WorkspaceId::parse(ID).expect("a UUID"),
            state: Path::new("/cache/sync-v2"),
            current,
            saved: saved.zip(saved_bytes.as_deref()),
        };
        decide(&facts, || Ok(new_engine_only)).expect("a decision")
    }

    fn refusal(decision: Decision) -> String {
        match decision {
            Decision::Refuse(text) => text,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn decide_an_absent_or_blank_manifest_writes_nothing() {
        let saved = manifest("0.108.3", INGRESS);
        assert_eq!(run(None, Some(&saved), false), Decision::Nothing);
        assert_eq!(run(None, None, false), Decision::Nothing);
    }

    #[test]
    fn decide_a_manifest_below_the_engine_is_never_written() {
        let saved = manifest("0.108.3", INGRESS);
        for minimum in ["0.108.3", "0.111.0", "0.111.99"] {
            let current = manifest(minimum, OTHER_INGRESS);
            assert_eq!(run(Some(&current), Some(&saved), false), Decision::Nothing, "{minimum}");
            assert_eq!(run(Some(&current), None, false), Decision::Nothing, "{minimum}");
        }
    }

    #[test]
    fn decide_a_raised_manifest_without_a_saved_copy_keeps_the_earlier_rules() {
        // D2: equal or above, with no copy, is today's rule.
        for minimum in ["0.112.0", "0.112.62", "0.200.0"] {
            let current = manifest(minimum, INGRESS);
            assert_eq!(run(Some(&current), None, true), Decision::NewEngineOnly, "{minimum}");
            let text = refusal(run(Some(&current), None, false));
            assert!(text.contains("no saved copy"), "{text}");
            assert!(text.contains("/cache/sync-v2"), "{text}");
        }
    }

    #[test]
    fn decide_restores_the_saved_copy_byte_for_byte() {
        let current = manifest("0.112.0", INGRESS);
        let saved = manifest("0.108.3", INGRESS);
        // Compact bytes: the write must be these, not a reformatting.
        let saved_bytes = serde_json::to_vec(&saved).expect("JSON");
        let facts = Facts {
            name: "family",
            id: WorkspaceId::parse(ID).expect("a UUID"),
            state: Path::new("/cache/sync-v2"),
            current: Some(&current),
            saved: Some((&saved, &saved_bytes)),
        };

        let decision = decide(&facts, || panic!("no listing with a saved copy")).expect("a decision");

        assert_eq!(decision, Decision::Write { bytes: saved_bytes, merged: false });
    }

    #[test]
    fn decide_keeps_the_fields_changed_since_the_upgrade() {
        let current = manifest("0.112.0", OTHER_INGRESS);
        let saved = manifest("0.108.3", INGRESS);

        let Decision::Write { bytes, merged } = run(Some(&current), Some(&saved), false) else {
            panic!("expected a write");
        };

        assert!(merged);
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).expect("JSON"),
            manifest("0.108.3", OTHER_INGRESS)
        );
        assert!(bytes.ends_with(b"}\n"), "serialized like the raise");
    }

    #[test]
    fn decide_refuses_a_target_the_manifest_schema_rejects() {
        let mut current = manifest("0.112.0", INGRESS);
        current["note"] = json!("a hand edit");
        let saved = manifest("0.108.3", INGRESS);

        let text = refusal(run(Some(&current), Some(&saved), false));

        assert!(text.contains("nothing was written"), "{text}");
    }

    #[test]
    fn decide_refuses_a_saved_copy_that_is_itself_raised() {
        let current = manifest("0.112.0", INGRESS);
        let saved = manifest("0.112.0", OTHER_INGRESS);

        let text = refusal(run(Some(&current), Some(&saved), false));

        assert!(text.contains("is itself raised"), "{text}");
    }

    #[test]
    fn decide_refuses_a_manifest_raised_above_the_engine() {
        let current = manifest("0.200.0", INGRESS);
        let saved = manifest("0.108.3", INGRESS);

        assert_eq!(
            refusal(run(Some(&current), Some(&saved), false)),
            "the remote workspace manifest of family requires Brain 0.200.0, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        );
    }

    #[test]
    fn decide_refuses_a_manifest_without_a_readable_minimum() {
        for current in [json!({"schema_version": 1}), Value::Null, json!({"minimum_brain_version": "v1"})] {
            let saved = manifest("0.108.3", INGRESS);
            let text = refusal(run(Some(&current), Some(&saved), false));
            assert!(text.contains("no readable minimum Brain version"), "{text}");
        }
    }
}
```

- [ ] **Step 6: Run the new tests and see them fail**

Run: `cargo test --lib startup_migration::sync_engine::restore::decide::`
Expected: FAIL to compile, `cannot find type Facts` / `Decision` / function `decide`.
Run: `cargo test --test startup_migration sync_engine::`
Expected: FAIL in `down_never_writes_a_remote_manifest_below_the_engine` (a `copyto` call), `down_puts_back_only_the_minimum` (ingress differs), `down_refuses_a_remote_manifest_raised_above_the_engine` (the downgrade succeeded).
Run: `cargo test --test sync_engine rollback_repeat::the_second_mac_down_writes_nothing`
Expected: FAIL, stderr contains `Restoring the remote workspace manifest of family…`.

- [ ] **Step 7: Implement `decide`**

Above the test module in `decide.rs`:

```rust
//! The `down` rule for one workspace's remote manifest (M7.6 B3, spec 2.3):
//! a pure decision on the parsed remote manifest and the saved copy. Only a
//! manifest that requires exactly the sync engine's Brain is ever written,
//! and only its minimum changes: the design's `down` "restores the
//! manifest's previous minimum version", and every other field, including
//! one changed while the new engine ran, stays.

use std::path::Path;

use anyhow::Result;
use serde_json::Value;

use crate::startup_migration::SYNC_ENGINE;
use crate::startup_migration::version::Version;
use crate::sync::v2::remote::LEGACY_MANIFEST;
use crate::workspace::{WorkspaceId, WorkspaceManifest};

/// What `down` does to one workspace's remote manifest.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    /// The remote holds no manifest, or one the engine does not require:
    /// it is never written.
    Nothing,
    /// Put `bytes` back. `merged` when the remote's other fields changed
    /// since the upgrade and are kept.
    Write { bytes: Vec<u8>, merged: bool },
    /// The new engine set the workspace up and the legacy engine never
    /// synced it: the remote stays as it is.
    NewEngineOnly,
    /// The workspace stays on the new engine, for this reason.
    Refuse(String),
}

/// What `down` read of one workspace.
pub(super) struct Facts<'a> {
    pub(super) name: &'a str,
    pub(super) id: WorkspaceId,
    /// The state directory, named in the no-copy refusal.
    pub(super) state: &'a Path,
    /// The remote manifest; `None` when absent or blank, `Value::Null`
    /// when it is not JSON.
    pub(super) current: Option<&'a Value>,
    /// The saved copy as JSON and as its bytes, already checked to be a
    /// valid manifest of `id`.
    pub(super) saved: Option<(&'a Value, &'a [u8])>,
}

/// The decision for `facts`. `set_up_by_new_engine` lists the bucket, and
/// is asked only for a raised manifest with no saved copy.
///
/// # Errors
///
/// Only when `set_up_by_new_engine` fails.
pub(super) fn decide(
    facts: &Facts<'_>,
    set_up_by_new_engine: impl FnOnce() -> Result<bool>,
) -> Result<Decision> {
    let name = facts.name;
    let Some(current) = facts.current else {
        return Ok(Decision::Nothing);
    };
    let Some((minimum, minimum_text)) = minimum_of(current) else {
        return Ok(Decision::Refuse(format!(
            "{name}: the remote workspace manifest has no readable minimum Brain version"
        )));
    };
    if minimum < SYNC_ENGINE {
        return Ok(Decision::Nothing);
    }
    let Some((saved, saved_bytes)) = facts.saved else {
        return Ok(if set_up_by_new_engine()? {
            Decision::NewEngineOnly
        } else {
            Decision::Refuse(no_saved_copy(name, facts.state))
        });
    };
    if minimum > SYNC_ENGINE {
        return Ok(Decision::Refuse(format!(
            "the remote workspace manifest of {name} requires Brain {minimum_text}, newer than the sync engine; no older Brain can sync it, so it stays on the new engine"
        )));
    }
    let restored = match minimum_of(saved) {
        Some((saved_minimum, text)) if saved_minimum < SYNC_ENGINE => text,
        other => {
            let text = other.map_or("an unreadable version", |(_, text)| text);
            return Ok(Decision::Refuse(format!(
                "{name}: the saved copy of the legacy workspace manifest is itself raised (it requires Brain {text}); Brain never keeps such a copy, so it cannot be put back"
            )));
        }
    };
    let mut target = current.clone();
    target["minimum_brain_version"] = Value::String(restored.to_owned());
    if target == *saved {
        return Ok(Decision::Write {
            bytes: saved_bytes.to_vec(),
            merged: false,
        });
    }
    Ok(match rewrite(&target, facts.id) {
        Ok(bytes) => Decision::Write { bytes, merged: true },
        Err(reason) => Decision::Refuse(format!(
            "{name}: the remote workspace manifest with its saved minimum Brain version put back is not a valid manifest of this workspace ({reason}); nothing was written"
        )),
    })
}

/// A manifest's minimum Brain version, parsed and as written.
fn minimum_of(manifest: &Value) -> Option<(Version, &str)> {
    let text = manifest.get("minimum_brain_version")?.as_str()?;
    Some((Version::parse(text).ok()?, text))
}

/// `target` as the raise writes a manifest: validated, pretty JSON and a
/// newline.
fn rewrite(target: &Value, id: WorkspaceId) -> std::result::Result<Vec<u8>, String> {
    let manifest = WorkspaceManifest::parse(target.to_string().as_bytes(), env!("CARGO_PKG_VERSION"))
        .map_err(|error| error.to_string())?;
    if manifest.workspace_id() != id {
        return Err(format!("it names workspace {}", manifest.workspace_id()));
    }
    let mut bytes = serde_json::to_vec_pretty(&manifest).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

fn no_saved_copy(name: &str, state: &Path) -> String {
    format!(
        "{name}: the remote workspace manifest requires the new sync engine's Brain, and there is no saved copy of the legacy one to put back (neither {LEGACY_MANIFEST} in the sync store nor in {}). The Mac that built the store keeps it as sync-v2/{LEGACY_MANIFEST} in that workspace's cache directory; copy it into the sync store as {LEGACY_MANIFEST}",
        state.display()
    )
}
```

- [ ] **Step 8: Wire `plan` to `decide`**

In `restore/mod.rs`: update the module doc to say what `down` decides (the rule of `decide.rs`); add `merged: bool` to `struct Write` with

```rust
impl Write {
    /// True when the remote's other fields changed since the upgrade and
    /// are kept.
    pub(super) const fn merged(&self) -> bool {
        self.merged
    }
}
```

Replace the body of `plan` after `let env = roots.remote.env;` with:

```rust
    let saved = match read_saved(name, &env, &roots.store)? {
        Some(bytes) => Some(bytes),
        None => read_kept(state)?,
    };
    let saved_value = saved
        .as_deref()
        .map(|bytes| parse_saved(name, id, bytes))
        .transpose()?;
    let target = join(&roots.legacy, WORKSPACE_MANIFEST);
    let current = rclone(&env, &["cat", &target]);
    if !current.success && !current.not_found() {
        return Err(unreachable(name, &current.stderr));
    }
    let current = (current.success && !blank(&current.stdout))
        .then(|| serde_json::from_slice::<Value>(&current.stdout).unwrap_or(Value::Null));
    let facts = Facts {
        name: name.as_str(),
        id,
        state,
        current: current.as_ref(),
        saved: saved_value.as_ref().zip(saved.as_deref()),
    };
    match decide(&facts, || {
        set_up_by_new_engine(name, &env, &roots.legacy, &v2_path(sync))
    })? {
        Decision::Nothing => Ok(Restore::Nothing),
        Decision::NewEngineOnly => Ok(Restore::NewEngineOnly),
        Decision::Refuse(reason) => bail!("{reason}"),
        Decision::Write { bytes, merged } => Ok(Restore::Write(Write {
            env,
            target,
            bytes,
            merged,
        })),
    }
```

Add `parse_saved` (today's validation, moved) and delete `raised` and the `Version` import:

```rust
/// The saved copy as JSON, once it is a valid manifest of workspace `id`.
fn parse_saved(name: &WorkspaceName, id: WorkspaceId, saved: &[u8]) -> Result<Value> {
    let manifest = WorkspaceManifest::parse(saved, env!("CARGO_PKG_VERSION")).with_context(|| {
        format!(
            "{}: the saved copy of the legacy workspace manifest is invalid",
            name.as_str()
        )
    })?;
    ensure!(
        manifest.workspace_id() == id,
        "{}: the saved copy of the legacy workspace manifest belongs to workspace {}, not {id}",
        name.as_str(),
        manifest.workspace_id()
    );
    serde_json::from_slice(saved).context("the saved copy of the legacy workspace manifest is not JSON")
}
```

Imports: `use serde_json::Value;` and `use decide::{Decision, Facts, decide};`.

- [ ] **Step 9: Print the merge line**

In `src/startup_migration/sync_engine.rs`, `return_one`, `Restore::Write` arm, after the `Restoring …` line and before `restore::apply`:

```rust
            if write.merged() {
                eprintln!(
                    "{}",
                    theme.info(&format!(
                        "Keeping the other changes to the remote workspace manifest of {name} since the upgrade; only its minimum Brain version goes back."
                    ))
                );
            }
```

In the module doc replace "puts back the legacy workspace manifest genesis saved (in the store, or else in the state directory)" with "puts back the minimum Brain version of the legacy workspace manifest saved at the last raise (in the store, or else in the state directory), and only into a manifest that requires exactly the sync engine's Brain".

- [ ] **Step 10: Run the focused tests, then the gate**

Run, one after another: `cargo test --lib startup_migration::sync_engine::`, `cargo test --test startup_migration sync_engine::`, `cargo test --test sync_engine rollback_repeat::`, `cargo test --test sync_engine rollback::` (the existing round trips: `legacy_manifest()` is restored byte for byte), then the gate (section 1) with the binaries `startup_migration` and `sync_engine`.
Expected: all PASS, clippy clean.

- [ ] **Step 11: Docs**

`docs/config.md` (around line 585): replace "writes the saved legacy workspace manifest (`<v2_path>/legacy-manifest.json` in the store, or else `<workspace-cache>/sync-v2/legacy-manifest.json`) back to `.config/workspace.json` in the bucket unless it is already there, and" with:

> puts the minimum Brain version of the saved legacy workspace manifest (`<v2_path>/legacy-manifest.json` in the store, or else `<workspace-cache>/sync-v2/legacy-manifest.json`) back into `.config/workspace.json` in the bucket, keeping the manifest's other fields, but only while that manifest requires exactly Brain 0.112.0: one below it is never written, and one a newer Brain raised further refuses that workspace's downgrade. It then

`docs/sync-engine.md`, Binding table, `down` row: replace "writes the saved copy back when the remote differs (`copyto --ignore-times`, then a read-back);" with "decides with `restore/decide.rs` (below) and writes what it decided (`copyto --ignore-times`, then a read-back);". After the paragraph that starts "`<state_dir>/legacy-manifest.json` is the unchanged copy", insert:

```markdown
**What `down` writes (M7.6 B3).** `restore/decide.rs` decides from the
remote manifest's `minimum_brain_version`:

| Remote minimum | `down` |
| --- | --- |
| No manifest, or a blank one | Writes nothing |
| Unreadable | Refuses that workspace |
| Below `SYNC_ENGINE_VERSION` | Writes nothing: never raised, already restored by the other Mac, or changed since a restore |
| `SYNC_ENGINE_VERSION`, a saved copy | Puts the copy's minimum back and keeps every other field: the copy's exact bytes when nothing else changed, otherwise the remote's fields with that minimum, validated and written like the raise, with one line saying the other changes were kept |
| Above it, a saved copy | Refuses: a newer Brain raised it, and every rollback target is older (owner answer Q2) |
| Raised, no saved copy | The rules above: unbound with its remote untouched when the bucket holds only `.config/` and the store, otherwise refused |

A saved copy whose own minimum is the engine's Brain or later is refused as
corrupt; Brain never keeps one.
```

`docs/architecture.md`, the 0.112.0 paragraph (around lines 626 to 640): replace the text from "Its `down` stops each bound workspace's runner" up to "registry transaction removing `protocol` and `v2_path`," with:

> Its `down` stops each bound workspace's runner, then reads every bound workspace's saved manifest (`sync_engine/restore/`) before it writes any: the store's `legacy-manifest.json`, or else the copy kept at `<sync-v2>/legacy-manifest.json`, and the legacy root's `.config/workspace.json`. The pure `restore/decide.rs` then decides (M7.6 B3): a manifest absent, blank or below `SYNC_ENGINE_VERSION` is never written; one at exactly that version gets the saved copy's minimum back with its other fields kept; one above it with a saved copy is refused; with no saved copy a raised one is refused unless the bucket holds nothing but `.config/` and the store. Absence is concluded only from a listing that succeeded. A read failure, a saved copy that is invalid or names another workspace, and a bound block without a bucket or credentials (a disabled one with them is restored like any other) all fail the downgrade with nothing changed. Then each workspace in turn gets its manifest written (`rclone copyto --ignore-times` and a read-back) and its own registry transaction removing `protocol` and `v2_path`,

`docs/features.md`, the paragraph "Downgrading Brain below 0.112.0 reverses the binding." (around line 1153): replace its second sentence with "The installer stops each runner, puts back the minimum Brain version the bucket's workspace manifest had before the upgrade, keeping its other fields, and removes `protocol` and `v2_path`. A manifest that no longer requires the new engine's Brain is left alone, so the second Mac's downgrade writes nothing, and one a newer Brain raised further refuses that workspace's downgrade."

`docs/decisions.md`: append at the end:

```markdown
## A rollback can be repeated

M7.6 B3. A rollback wrote the first manifest Brain ever saved back over the
bucket's, whatever had happened since: a second rollback undid a change made
between the two upgrades, and the second Mac's rollback undid a change made
after the first Mac's.

| Choice | Why |
| --- | --- |
| `down` puts back only the minimum Brain version, and only into a manifest that requires exactly the sync engine's Brain | The design's `down` restores the manifest's previous minimum. Every other field, including one changed while the new engine ran, is the bucket's current truth. A manifest below the engine's Brain was never raised, was restored already by the other Mac, or was changed since a restore: writing it can only undo someone's change. |
| A manifest raised above the engine's Brain, with a saved copy, refuses that workspace's rollback | A newer Brain raised it on purpose. Every rollback target is older than that minimum, so lowering it would let an older Brain sync a workspace a newer one declared it cannot (owner answer Q2). Without a saved copy the earlier rules stand: a bucket `brain sync setup` created carries the setup Brain's own version and is unbound with its remote untouched. |
```

`docs/superpowers/plans/2026-11-18-sync-engine.md` section 4, Brain file map: replace `src/startup_migration/sync_engine.rs                     (M6)` with `src/startup_migration/sync_engine.rs  sync_engine/restore/{mod,decide}.rs   (M6; decide M7.6)`.

- [ ] **Step 12: Bump the version and commit**

Bump and run `cargo metadata --format-version 1 > /dev/null` (section 1). Subject: `fix(sync): restore only the minimum on a rollback, and never an unraised manifest`. Body: "M7.6 B3, down half (spec 2.3, owner answer Q2; deviations D1 to D7 of the plan). down writes only into a manifest that requires exactly SYNC_ENGINE_VERSION, puts back only the saved minimum, and refuses one raised above it beside a saved copy. Test fixtures that modelled a raise with the running version now use SYNC_ENGINE_VERSION."

**Risk:** high (migration `down`). A wrong rule either leaves an older Brain refused (a raised manifest not restored) or undoes a real change (an unraised one written). The decision is one pure function with one test per row, the fake-`rclone` tests pin each path end to end, and the two-Mac round trips (`rollback::*`) still prove the common case byte for byte. The behavior change for an absent remote manifest beside a saved copy (now: nothing written) is intended by the spec's row and covered by `decide_an_absent_or_blank_manifest_writes_nothing`.

---

### Task 2: Each raise saves the manifest it found, so a rollback can be repeated (B3, raise half)

help-me-pick: implement L4 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B3, spec 2.2 and 2.4 to 2.7. Deviations D1, D8. **Unit review: yes.**

**Files:**
- Modify: `src/sync/v2/migrate/manifest.rs`, `src/sync/v2/migrate/genesis.rs`, `src/sync/v2/migrate/tests/mod.rs` (two module lines)
- Create: `src/sync/v2/migrate/tests/recording.rs`, `src/sync/v2/migrate/tests/raise.rs`
- Test: `tests/sync_engine/rollback_repeat.rs`
- Docs: `docs/data-model.md`, `docs/integrations.md`, `docs/sync-engine.md` (Genesis), `docs/architecture.md` (`migrate/` bullet), `docs/features.md` (migration paragraph), `docs/decisions.md` (a row, and one sentence of the M6.2 section), `docs/superpowers/specs/2026-11-18-sync-engine-design.md` section 5

- [ ] **Step 1: Write the recording remote**

In `src/sync/v2/migrate/tests/mod.rs` add `mod raise;` and `mod recording;` beside `mod rollback;`. Create `src/sync/v2/migrate/tests/recording.rs`:

```rust
//! A remote that records each write it starts, with the kept copy and the
//! legacy manifest as they were at that moment, so a test can check the
//! order of a raise's writes (M7.6 B3).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use brain_sync::remote::{JobId, JobState, PutMode, Remote, RemoteEntry, RemoteError};
use brain_sync::testing::MemoryRemote;

use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};

/// One write a `Recording` remote started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Written {
    /// `legacy:<key>` in the legacy tree, the store key otherwise.
    pub(super) key: String,
    /// The kept copy's bytes when the write started.
    pub(super) kept: Option<Vec<u8>>,
    /// The legacy remote manifest's bytes when the write started.
    pub(super) manifest: Vec<u8>,
}

pub(super) struct Recording {
    inner: MemoryRemote,
    kept: PathBuf,
    writes: Arc<Mutex<Vec<Written>>>,
    fail_raise: bool,
}

impl Recording {
    /// Records the writes made to `inner` by a runner whose state
    /// directory is `state`.
    pub(super) fn new(inner: &MemoryRemote, state: &Path) -> Self {
        Self {
            inner: inner.clone(),
            kept: state.join(LEGACY_MANIFEST),
            writes: Arc::default(),
            fail_raise: false,
        }
    }

    /// Refuses every write to the legacy tree, as an unreachable bucket
    /// would.
    pub(super) const fn failing_raise(mut self) -> Self {
        self.fail_raise = true;
        self
    }

    pub(super) fn writes(&self) -> Vec<Written> {
        self.writes.lock().expect("the log").clone()
    }

    fn record(&self, key: String) {
        let written = Written {
            key,
            kept: std::fs::read(&self.kept).ok(),
            manifest: self
                .inner
                .legacy()
                .get(WORKSPACE_MANIFEST)
                .cloned()
                .unwrap_or_default(),
        };
        self.writes.lock().expect("the log").push(written);
    }
}

impl Remote for Recording {
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError> {
        Remote::list(&self.inner, prefix)
    }
    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        Remote::stat(&self.inner, key)
    }
    fn delete(&self, key: &str) -> Result<(), RemoteError> {
        self.record(format!("delete {key}"));
        Remote::delete(&self.inner, key)
    }
    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError> {
        self.record(key.to_owned());
        Remote::start_put(&self.inner, src, key, mode)
    }
    fn start_put_objects(&self, staging: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        self.record("objects".to_owned());
        Remote::start_put_objects(&self.inner, staging, names)
    }
    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        Remote::start_get(&self.inner, key, dest)
    }
    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError> {
        Remote::start_get_objects(&self.inner, dest, names)
    }
    fn job(&self, id: JobId) -> Result<JobState, RemoteError> {
        Remote::job(&self.inner, id)
    }
    fn cancel(&self, id: JobId) -> Result<(), RemoteError> {
        Remote::cancel(&self.inner, id)
    }
    fn generation(&self) -> Result<String, RemoteError> {
        Remote::generation(&self.inner)
    }
    fn stat_legacy(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError> {
        Remote::stat_legacy(&self.inner, key)
    }
    fn start_get_legacy(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError> {
        Remote::start_get_legacy(&self.inner, key, dest)
    }
    fn start_put_legacy(&self, src: &Path, key: &str) -> Result<JobId, RemoteError> {
        if self.fail_raise {
            return Err(RemoteError::Unavailable("the bucket refuses the write".to_owned()));
        }
        self.record(format!("legacy:{key}"));
        Remote::start_put_legacy(&self.inner, src, key)
    }
    fn start_list_legacy(&self) -> Result<JobId, RemoteError> {
        Remote::start_list_legacy(&self.inner)
    }
    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError> {
        Remote::legacy_listing(&self.inner, job)
    }
}
```

- [ ] **Step 2: Write the failing unit tests**

Create `src/sync/v2/migrate/tests/raise.rs`:

```rust
//! Each raise keeps the manifest it found (M7.6 B3, spec 2.2): a first
//! raise keeps a copy, raises, then saves it in the store (C21); a re-raise
//! refreshes the store's copy and the kept copy before it raises.

use brain_sync::testing::MemoryRemote;

use super::recording::Recording;
use super::{ID, id, legacy_manifest, legacy_remote, put, remote_manifest, store_copy};
use crate::startup_migration::SYNC_ENGINE_VERSION;
use crate::sync::v2::migrate::manifest::{Raise, ensure_raised, save_if_absent};
use crate::sync::v2::remote::{LEGACY_MANIFEST, WORKSPACE_MANIFEST};

const RAISE: &str = "legacy:.config/workspace.json";

/// The fixture's legacy manifest with its minimum set to `minimum`.
fn with_minimum(minimum: &str) -> Vec<u8> {
    String::from_utf8(legacy_manifest(ID))
        .expect("UTF-8")
        .replace("0.108.3", minimum)
        .into_bytes()
}

fn requires_engine(bytes: &[u8]) -> bool {
    crate::workspace::WorkspaceManifest::parse(bytes, env!("CARGO_PKG_VERSION"))
        .is_ok_and(|manifest| manifest.requires_at_least(SYNC_ENGINE_VERSION))
}

/// A remote raised once from the fixture's manifest, then lowered to
/// minimum 0.111.0 as a downgrade and a hand edit would leave it.
fn raised_then_lowered(state: &std::path::Path) -> (MemoryRemote, Vec<u8>) {
    let memory = legacy_remote(&legacy_manifest(ID));
    assert_eq!(ensure_raised(&memory, state, id()).expect("the first raise"), Raise::Raised);
    let lowered = with_minimum("0.111.0");
    memory.seed_legacy(WORKSPACE_MANIFEST, &lowered, 1_763_500_000_000);
    (memory, lowered)
}

#[test]
fn a_first_raise_saves_the_copy_after_raising() {
    let original = legacy_manifest(ID);
    let memory = legacy_remote(&original);
    let state = tempfile::tempdir().expect("a state directory");
    let remote = Recording::new(&memory, state.path());

    assert_eq!(ensure_raised(&remote, state.path(), id()).expect("raised"), Raise::Raised);

    let writes = remote.writes();
    let keys: Vec<&str> = writes.iter().map(|written| written.key.as_str()).collect();
    assert_eq!(keys, [RAISE, LEGACY_MANIFEST]);
    assert_eq!(writes[0].kept.as_deref(), Some(original.as_slice()), "kept before the raise");
    assert!(requires_engine(&writes[1].manifest), "nothing under the store before the raise (C21)");
    assert_eq!(store_copy(&memory), Some(original));
}

#[test]
fn a_re_raise_refreshes_both_copies_before_raising() {
    let state = tempfile::tempdir().expect("a state directory");
    let (memory, lowered) = raised_then_lowered(state.path());
    let remote = Recording::new(&memory, state.path());

    assert_eq!(ensure_raised(&remote, state.path(), id()).expect("raised again"), Raise::Raised);

    let writes = remote.writes();
    let keys: Vec<&str> = writes.iter().map(|written| written.key.as_str()).collect();
    assert_eq!(keys, [LEGACY_MANIFEST, RAISE], "the store's copy first");
    assert_eq!(writes[0].manifest, lowered, "saved while the remote was still unraised");
    assert_eq!(writes[1].kept.as_deref(), Some(lowered.as_slice()), "kept before the raise");
    assert_eq!(store_copy(&memory), Some(lowered.clone()));
    assert_eq!(std::fs::read(state.path().join(LEGACY_MANIFEST)).expect("the kept copy"), lowered);
    assert_eq!(remote_manifest(&memory).minimum_brain_version(), SYNC_ENGINE_VERSION);
}

#[test]
fn a_re_raise_that_fails_leaves_nothing_to_restore() {
    let state = tempfile::tempdir().expect("a state directory");
    let (memory, lowered) = raised_then_lowered(state.path());
    let remote = Recording::new(&memory, state.path()).failing_raise();

    ensure_raised(&remote, state.path(), id()).expect_err("the raise is refused");

    // The saved copy equals the unraised remote, which `down` never writes.
    assert_eq!(store_copy(&memory), Some(lowered.clone()));
    assert_eq!(memory.legacy()[WORKSPACE_MANIFEST], lowered);
    assert!(!requires_engine(&lowered));
}

#[test]
fn an_already_raised_manifest_writes_no_copy() {
    let memory = legacy_remote(&with_minimum(SYNC_ENGINE_VERSION));
    let state = tempfile::tempdir().expect("a state directory");
    let remote = Recording::new(&memory, state.path());

    let raise = ensure_raised(&remote, state.path(), id()).expect("checked");

    assert!(matches!(raise, Raise::Already { .. }), "{raise:?}");
    assert_eq!(remote.writes(), Vec::new());
    assert!(!state.path().join(LEGACY_MANIFEST).exists());
}

#[test]
fn genesis_recovery_never_replaces_a_saved_copy() {
    let state = tempfile::tempdir().expect("a state directory");
    let memory = legacy_remote(&legacy_manifest(ID));
    ensure_raised(&memory, state.path(), id()).expect("the first raise");
    // Another Mac raised since and saved a fresher copy; this Mac's kept
    // copy is the older one.
    let fresher = with_minimum("0.111.0");
    put(&memory, LEGACY_MANIFEST, &fresher);

    save_if_absent(&memory, &state.path().join(LEGACY_MANIFEST)).expect("nothing to save");

    assert_eq!(store_copy(&memory), Some(fresher));
}
```

`migrate/mod.rs` declares `pub mod manifest`, and `save_if_absent` is `pub(super)`, so `tests` (a child of `migrate`) reaches both.

- [ ] **Step 3: Write the failing two-Mac test**

Append to `tests/sync_engine/rollback_repeat.rs` (extend the `use` lines with `RoundTrip`, `round_trip`, `sync` from `super::rollback`):

```rust
/// True when the remote manifest at `path` requires the sync engine's Brain.
fn raised(path: &std::path::Path) -> bool {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .is_some_and(|value| {
            value["minimum_brain_version"] == brain::startup_migration::SYNC_ENGINE_VERSION
        })
}

#[test]
fn a_second_rollback_keeps_a_legacy_interval_change() {
    let Some(world) = World::new() else { return };
    let RoundTrip { a, b, .. } = round_trip(&world, |_, _| {});
    let manifest = legacy_root(&world).join(MANIFEST);
    // While both Macs are on the legacy engine, the minimum changes.
    let changed = interval_manifest();
    std::fs::write(&manifest, &changed).expect("a hand edit in the legacy interval");

    for mac in [&a, &b] {
        assert_success(&world.migrate(mac, OLD, NEW), "the second upgrade");
    }
    for mac in [&a, &b, &a] {
        sync(&world, mac);
    }
    world.wait_until("the manifest is raised again", || raised(&manifest));
    for mac in [&a, &b] {
        downgrade(&world, mac);
    }

    assert_eq!(
        std::fs::read(&manifest).expect("the remote manifest"),
        changed,
        "the minimum set in the legacy interval is back, every other field as it was"
    );
}
```

- [ ] **Step 4: Run them and see them fail**

Run: `cargo test --lib sync::v2::migrate::tests::raise::`
Expected: FAIL to compile, `cannot find function save_if_absent`.
Then rename `save_in_store` to `save_if_absent` (its definition and its two callers, nothing else) and run the same command again.
Expected: FAIL in `a_re_raise_refreshes_both_copies_before_raising` (keys `[RAISE, ...]`, the store keeps the original) and `a_re_raise_that_fails_leaves_nothing_to_restore` (the store's copy is the original). The other three pin behavior that already holds (their red was the compile error).
Run: `cargo test --test sync_engine rollback_repeat::a_second_rollback_keeps_a_legacy_interval_change`
Expected: FAIL, the remote manifest holds minimum `0.108.3` (the first-ever copy's), not `0.111.0`.

- [ ] **Step 5: Implement the raise**

In `src/sync/v2/migrate/manifest.rs` replace the module doc's numbered list (and "a later one undoes a downgrade's restore when Brain is upgraded again") with:

```rust
//! The Mac that raises keeps the manifest exactly as it found it, the
//! pre-raise manifest, in two copies a downgrade reads; both are refreshed
//! at every raise (M7.6 B3), so a rollback can be repeated:
//!
//! 1. A manifest that already requires the new engine is left alone, and
//!    no copy is written.
//! 2. A re-raise (the store holds a copy: a downgrade restored the manifest
//!    since) overwrites the store's copy with the pre-raise manifest first,
//!    and reads it back.
//! 3. The kept copy, `<state_dir>/legacy-manifest.json`, is replaced with
//!    the pre-raise manifest.
//! 4. The manifest is written back with its minimum raised, then read back.
//! 5. A first raise saves the pre-raise manifest in the store only now:
//!    nothing is written under the store's prefix before it (C21).
```

Replace the body of `ensure_raised` after the `Raise::Already` return with:

```rust
    let re_raise = remote
        .stat(LEGACY_MANIFEST)
        .context("looking for the saved legacy workspace manifest")?
        .is_some();
    if re_raise {
        refresh_in_store(remote, state_dir, &current)?;
    }
    write_private(&state_dir.join(LEGACY_MANIFEST), &current)?;
    raise(remote, state_dir, &manifest)?;
    if !re_raise {
        refresh_in_store(remote, state_dir, &current)?;
    }
    Ok(Raise::Raised)
```

Replace `save_if_absent` (the renamed `save_in_store`) with these two functions:

```rust
/// Puts `bytes` in the store as `legacy-manifest.json`, replacing what it
/// holds, and reads it back.
fn refresh_in_store(remote: &dyn Remote, state_dir: &Path, bytes: &[u8]) -> Result<()> {
    let file = scratch(state_dir, "saving");
    write_private(&file, bytes)?;
    let saved = remote
        .start_put(&file, LEGACY_MANIFEST, PutMode::Overwrite)
        .map_err(anyhow::Error::from)
        .and_then(|job| finish(remote, job, "saving the legacy workspace manifest in the sync store"));
    let _ = fs::remove_file(&file);
    saved?;
    ensure!(
        fetch_saved(remote, state_dir)?.as_deref() == Some(bytes),
        "the sync store's {LEGACY_MANIFEST} differs from the copy just saved"
    );
    Ok(())
}

/// Saves the kept copy as the store's `legacy-manifest.json` when the store
/// holds none: genesis's recovery after a first raise that stopped before
/// saving. A copy already there is never replaced, since this Mac's kept
/// copy can be older than one another Mac saved since; a put that finds one
/// written meanwhile keeps it.
pub(super) fn save_if_absent(remote: &dyn Remote, kept: &Path) -> Result<()> {
    if remote.stat(LEGACY_MANIFEST)?.is_some() {
        return Ok(());
    }
    let saved = remote
        .start_put(kept, LEGACY_MANIFEST, PutMode::Immutable)
        .map_err(anyhow::Error::from)
        .and_then(|job| finish(remote, job, "saving the legacy workspace manifest in the sync store"));
    match saved {
        Err(error) if matches!(error.downcast_ref(), Some(RemoteError::Immutable(_))) => Ok(()),
        result => result,
    }
}
```

`Raise::Raised`'s doc becomes "It was lower and is raised now; the manifest found is kept and saved." `genesis.rs` already calls `save_if_absent` after the rename; update its module doc's "keeping its original" to "keeping the manifest it found".

- [ ] **Step 6: Run the focused tests, then the gate**

Run, one after another: `cargo test --lib sync::v2::migrate::`, `cargo test --test sync_engine rollback_repeat::`, `cargo test --test sync_engine rollback::`, `cargo test --test sync_engine migration::`, `cargo test --test startup_migration sync_engine::`, then the gate with the binaries `sync_engine` and `startup_migration`.
Expected: all PASS (the M6.2 tests `every_start_raises_a_lowered_manifest_again`, `a_raised_manifest_resumes_from_the_kept_copy`, `a_lost_kept_copy_is_taken_from_the_store` included), clippy clean.

- [ ] **Step 7: Docs**

`docs/data-model.md`: in the "Migration state" paragraph (around line 2519) replace "Genesis keeps the legacy remote workspace manifest it found, unchanged, at `legacy-manifest.json` (mode 0600) before it raises the remote copy's minimum Brain version" with "The Mac that raises the legacy remote workspace manifest keeps it as it was just before that raise at `legacy-manifest.json` (mode 0600), replaced at every raise (M7.6 B3)". In the store key table (around line 2578) the row becomes:

```markdown
| `legacy-manifest.json` | The legacy workspace manifest as it was just before the most recent raise, for a downgrade | By the Mac that raises the manifest, at every raise |
```

`docs/integrations.md` (around line 2243): replace "A genesis also keeps the original legacy manifest as `legacy-manifest.json` in the store, so a downgrade can put it back." with "The Mac that raises the legacy workspace manifest also keeps it, as it was just before that raise, as `legacy-manifest.json` in the store, overwritten at every raise, so a downgrade can put its minimum back."

`docs/sync-engine.md`, Genesis (M6.2): replace the paragraph "**Every runner start** ..." and its numbered list (steps 1 to 4) with:

```markdown
**Every runner start** (`migrate/manifest.rs`), whatever the mode and
before the engine opens, makes the legacy remote manifest require the new
engine (C21). A downgrade puts back the minimum it had, and the store
remains, so upgrading again is a join or an ordinary start, not a genesis:
without this a Mac left on an older Brain could sync with the legacy engine
beside a Mac on the new one. The Mac that raises keeps the manifest exactly
as it found it, the pre-raise manifest, in two copies a downgrade reads;
both are refreshed at every raise (M7.6 B3), so a rollback can be repeated:

1. The legacy remote manifest is fetched (`start_get_legacy`) and checked
   to belong to this workspace. One whose minimum is `SYNC_ENGINE_VERSION`
   or later is left alone and no copy is written: an older Brain refuses it
   already.
2. A re-raise, where the store already holds `legacy-manifest.json` (a
   downgrade restored the manifest since), overwrites it with the pre-raise
   manifest and reads it back. A raise that then fails leaves a copy equal
   to the unraised remote, which `down` leaves alone.
3. The pre-raise manifest replaces `<state_dir>/legacy-manifest.json`, mode
   0600.
4. It is written back with `minimum_brain_version` raised to
   `SYNC_ENGINE_VERSION` (`start_put_legacy`), then read back. On a first
   contact nothing is under the store's prefix yet.
5. A first raise saves the pre-raise manifest in the store only now, and
   reads it back (C21).
```

In the next paragraph "**Genesis, Brain's part**" replace "needs its original: the copy this Mac kept, or else the store's `legacy-manifest.json`, taken back into the state directory." with "needs a saved copy: the copy this Mac kept, saved in the store only when the store holds none (this Mac's copy can be older than one another Mac saved since), or else the store's `legacy-manifest.json`, taken back into the state directory.", and "(a state directory lost between steps 3 and 4)" with "(a state directory lost between steps 4 and 5)". In the Binding section, the paragraph "`<state_dir>/legacy-manifest.json` is the unchanged copy genesis keeps before it raises the remote manifest (M6.2)" becomes "`<state_dir>/legacy-manifest.json` is the copy the raising Mac keeps of the manifest as it was before its most recent raise (M6.2, M7.6 B3)".

`docs/architecture.md`, the `migrate/` bullet (around line 1587): "`manifest.rs` keeps the original legacy manifest" becomes "`manifest.rs` keeps the legacy manifest as it was before the most recent raise".

`docs/features.md` (around line 1145): replace "and the original manifest is kept for a downgrade." with "and the manifest as it was before that raise is kept, so a downgrade can put its minimum back. Each upgrade keeps it afresh, so a rollback can be repeated."

`docs/decisions.md`, in "## A rollback can be repeated", append the row:

```markdown
| Both copies hold the manifest as it was just before the most recent raise, refreshed by the Mac that raises | The copy is what the next rollback restores, so it must describe the latest state before an upgrade, not the first. A re-raise refreshes the store's copy before it raises, so a raise that fails leaves a copy equal to the bucket, which `down` then leaves alone. A first raise still saves it only after raising (C21). Genesis's recovery saves this Mac's kept copy only when the store has none, since the kept copy can be older than another Mac's. Copies written before this change hold the first-ever manifest; no Mac has cut over yet, so no data step is added and the runbook requires a binary with this change (spec 2.4). |
```

In the section "## A genesis without its original manifest refuses a populated bucket", replace "then saves the kept copy in the store; a downgrade puts that copy back." with "then saves the kept copy in the store (refreshed at every raise, M7.6 B3); a downgrade puts its minimum back."

`docs/superpowers/specs/2026-11-18-sync-engine-design.md` section 5, genesis step 1: "The original manifest is saved in the store for rollback." becomes "The manifest as it was before the most recent raise is saved in the store for rollback."

- [ ] **Step 8: Bump the version and commit**

Subject: `fix(sync): save the manifest found at each raise, so a rollback can be repeated`. Body: "M7.6 B3, raise half (spec 2.2; deviations D1 and D8 of the plan). A re-raise refreshes the store's legacy-manifest.json and the kept copy before it raises; a first raise keeps the C21 order; genesis recovery saves only when the store has none. The store key is now overwritten by the Mac that raises (docs/data-model.md)."

**Risk:** high (the runner-time half of migration `up`, writes under the store). The two dangers are writing under the store before a first raise (C21) and replacing a fresher copy with a stale one. The op-order tests pin C21 for a first raise and the store-first order for a re-raise; `genesis_recovery_never_replaces_a_saved_copy` and the immutable put in `save_if_absent` cover the stale copy; the failing-raise test proves a crash between the refresh and the raise leaves nothing for `down` to write. B2 bucket versioning keeps older copies hidden, which is harmless.

---

### Task 3: The cut-over runbook describes a repeatable rollback (B3, runbook)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B3, spec 2.6.

**Files:**
- Modify: `docs/sync-engine-cutover.md`, `docs/sync-engine.md` (Rollout order)
- Outside the repository (not committed): `~/Library/Mobile Documents/com~apple~CloudDocs/Downloads/brain_sync-engine/sync-engine-cutover/sync-engine-cutover.md` and `.pdf`

- [ ] **Step 1: Read the version that carries both halves**

Run: `git show <Task 2's commit>:Cargo.toml | grep '^version'` (find the commit with `git log --oneline -3`). Call it `<V>` below, for example `0.112.64`.

- [ ] **Step 2: Section 1, the version check**

Append a row to the section 1 table:

```markdown
| 1.8 | A | In the Brain checkout you will install from (the cut-over commit): `grep '^version' Cargo.toml` | `version = "0.112.<n>"`, `<V>` or later. An older checkout must not be installed: before `<V>` a second rollback restored the first manifest ever saved. |
```

In section 2, step 2.2's "Expect" replace "(0.112.0 or later)" with "(`<V>` or later, as step 1.8)". Write `<V>`'s real value in both places.

- [ ] **Step 3: Section 6, what a rollback restores**

Replace the "**What it needs.**" paragraph's first sentence with "The network: the rollback reads the workspace manifest saved in the store at the last upgrade and puts its minimum Brain version back into the bucket's manifest." After the "**What is kept.**" paragraph add:

```markdown
**What it restores.** The bucket's workspace manifest gets back the minimum
Brain version it had just before the most recent upgrade, and keeps every
other field as it is now. A rollback can be repeated any number of times:
each upgrade saves the manifest as it is then.
```

In step 6.3's "Expect" replace "on the first Mac `Restoring the remote workspace manifest of <workspace>…`," with "on the first Mac only `Restoring the remote workspace manifest of <workspace>…` (the second Mac finds the manifest restored and writes nothing), and, when the manifest changed while the new engine ran, `Keeping the other changes to the remote workspace manifest of <workspace> since the upgrade; only its minimum Brain version goes back.`,".

After the paragraph "If step 6.3 fails it names each workspace ..." add:

```markdown
**If step 6.3 refuses with** `the remote workspace manifest of <workspace>
requires Brain <v>, newer than the sync engine; no older Brain can sync it,
so it stays on the new engine`: a Brain newer than the cut-over version
raised the bucket's minimum on purpose, and no rollback target can sync that
workspace. Step 6.3 then fails for it and the new binary stays, as above;
the other workspaces return as usual. Do not change the manifest by hand and
do not go on to step 6.4: that workspace cannot return to the legacy engine.
Ask before going further.
```

- [ ] **Step 4: Upgrading again after a rollback**

Add a subsection at the end of section 6:

```markdown
### Upgrading again after a rollback

Both Macs on the legacy engine, after a rollback. The order of
`docs/sync-engine.md`, "Rollout order", applies again.

| Step | Mac | Action | Expect |
| --- | --- | --- | --- |
| 6.9 | A and B | Section 1 again, steps 1.1 and 1.4 to 1.8. | Both legacy syncs report nothing to do. |
| 6.10 | A | `./install.sh` in the checkout of step 1.8, then `brain sync -w <workspace>` | `Sync complete: …`. It rejoins the kept store, with no new genesis, and publishes what changed while on the legacy engine. Its runner start saves the bucket's manifest as it is now, so a change made on the legacy engine (for example a minimum raised by hand) survives the next rollback. |
| 6.11 | A | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`. |
| 6.12 | B | `./install.sh`, then `brain sync -w <workspace>` | `Sync complete: …` |
| 6.13 | A | `brain sync -w <workspace>` | `Sync complete: …, 0 conflicts.` |
| 6.14 | A and B | `brain sync status -w <workspace>` | `Not syncing nothing`, `Conflicts none`, `Waiting 0 revisions to publish`. |
```

Section 7 stays as it is (a pin never runs `down`).

- [ ] **Step 5: The verification table**

In "How each command was checked", row 6, append to the "Checked by" cell: "Repeated rollbacks: `tests/sync_engine/rollback_repeat.rs` (`a_second_rollback_keeps_a_legacy_interval_change`, `the_second_mac_down_writes_nothing`); the refusal and the kept fields: `tests/startup_migration/sync_engine/` (`down_refuses_a_remote_manifest_raised_above_the_engine`, `down_puts_back_only_the_minimum`). Upgrading again: `tests/sync_engine/rollback.rs` (`upgrading_again_after_a_rollback_converges`)."

- [ ] **Step 6: Rollout order**

In `docs/sync-engine.md`, "Rollout order", append:

```markdown
6. Upgrading again after a rollback follows the same order: Mac A first,
   then Mac B once A's `brain sync -w <workspace>` completes. A's first
   runner start saves the bucket's manifest as it is then (M7.6 B3), so a
   change made on the legacy engine survives the next rollback. The kept
   store is rejoined, with no new genesis.
```

- [ ] **Step 7: Regenerate the runbook PDF (owner-visible)**

The PDF the owner reads lives outside the repository, beside its Markdown copy (progress file, M7.3). Run:

```sh
dest="$HOME/Library/Mobile Documents/com~apple~CloudDocs/Downloads/brain_sync-engine/sync-engine-cutover"
cp docs/sync-engine-cutover.md "$dest/sync-engine-cutover.md"
markdown-to-pdf "$dest/sync-engine-cutover.md" "$dest/sync-engine-cutover.pdf"
cmp docs/sync-engine-cutover.md "$dest/sync-engine-cutover.md"
```

Expected: `cmp` prints nothing and the PDF's modification time is now. Report the PDF's path in the task report so the controller tells the owner the runbook changed and where to read it. If `markdown-to-pdf` is missing, do not install anything: report it as an owner action with the two commands above.

- [ ] **Step 8: Check and commit**

Run: `grep -c $'\xe2\x80\x94' docs/sync-engine-cutover.md` and expect `0`. No cargo test is needed (docs only), but the version bump and `cargo metadata --format-version 1 > /dev/null` are. Subject: `fix(sync): document the repeatable rollback in the cut-over runbook`. Body: "M7.6 B3, spec 2.6. Version check line (<V>), what a rollback restores, the new refusal, upgrading again after a rollback, verification rows. The Downloads PDF was regenerated (not in the repository)."

**Risk:** the runbook is what the owner follows during the cut-over: a wrong expected line makes a good run look failed, or a failed one look good. Every new expected line quotes text the code prints (Task 1 Step 9, the refusal of Step 7 of Task 1) and every new step names the test that ran it.

---

### Task 4: A runner stop request that waits for nothing (B2 groundwork)

help-me-pick: implement L4 (hours=1 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B2, spec 3.2 (`AskRunnerToStop`, and the pinned handle drop). Deviation D15.

**Files:**
- Modify: `src/sync/v2/client.rs`, `src/sync/periodic.rs` (tests), `src/sync/watch/tests.rs`
- Docs: `docs/superpowers/plans/2026-11-18-sync-engine.md` section 5.10

- [ ] **Step 1: Write the failing client test**

Append to the test module of `src/sync/v2/client.rs`:

```rust
    #[test]
    fn ask_stop_enqueues_one_stop_naming_the_runner_and_waits_for_nothing() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        assert!(!ask_stop(&workspace).expect("no runner"), "nothing to ask");
        assert!(!state_dir(&workspace).exists(), "asking created nothing");

        let lock = try_lock(&state_dir(&workspace), "test")
            .expect("the lock")
            .expect("free");

        assert!(ask_stop(&workspace).expect("asked"));
        let rows = Board::open(&state_dir(&workspace))
            .expect("the ledger")
            .open_requests(0)
            .expect("the requests");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].kind, "stop");
        let args: RequestArgs = serde_json::from_str(&rows[0].args).expect("the arguments");
        assert_eq!(args.runner, Some(lock.info().started_ms));
        assert!(
            owner(&state_dir(&workspace)).expect("the owner").is_some(),
            "the runner still holds the lock: nothing waited for it to go"
        );
    }
```

- [ ] **Step 2: Write the handle tests**

Append to the test module of `src/sync/periodic.rs`:

```rust
    /// The TUI drops these handles on its UI thread when the binding
    /// changes (M7.6 B2): the drop returns once the stop is sent, without
    /// waiting for the interval.
    #[test]
    fn dropping_the_legacy_handles_returns_after_stop() {
        const LIVENESS: Duration = Duration::from_secs(30);
        let handle = super::spawn_periodic_puller_with(Duration::from_secs(3600), || {});
        let (dropped_tx, dropped_rx) = mpsc::channel();
        std::thread::spawn(move || {
            drop(handle);
            let _ = dropped_tx.send(());
        });
        dropped_rx
            .recv_timeout(LIVENESS)
            .expect("dropping the puller returned");
    }
```

Append to `src/sync/watch/tests.rs`:

```rust
/// The TUI drops the watcher on its UI thread when the binding changes
/// (M7.6 B2): the drop returns once the stop is sent, without waiting for
/// the debounce window.
#[test]
fn dropping_the_legacy_handles_returns_after_stop() {
    const LIVENESS: Duration = Duration::from_secs(30);
    let root = tempfile::tempdir().expect("a root");
    let handle =
        spawn_watcher_with(root.path(), Duration::from_secs(3600), || {}).expect("a watcher");
    let (dropped_tx, dropped_rx) = mpsc::channel();
    std::thread::spawn(move || {
        drop(handle);
        let _ = dropped_tx.send(());
    });
    dropped_rx
        .recv_timeout(LIVENESS)
        .expect("dropping the watcher returned");
}
```

If `WatcherHandle` is not `Send`, drop it on the test thread instead and keep the channel and the `recv_timeout` on a watchdog thread that panics the process with `std::process::abort()` after `LIVENESS`; record which form was used in the commit body.

- [ ] **Step 3: See them fail**

Run: `cargo test --lib sync::v2::client::tests::ask_stop`
Expected: FAIL to compile, `cannot find function ask_stop`.
The two handle tests pin behavior that exists. Make each red by mutation: comment out `let _ = self.stop.send(());` in `PeriodicPullHandle::drop`, run `cargo test --lib sync::periodic::tests::dropping_the_legacy_handles_returns_after_stop`, expect FAIL `dropping the puller returned` after 30 s; restore the line. Do the same with `let _ = self.stop.send(WatchInput::Stop);` in `WatcherHandle::drop` and `cargo test --lib sync::watch::tests::dropping_the_legacy_handles_returns_after_stop`. Restore it.

- [ ] **Step 4: Implement `ask_stop`**

In `src/sync/v2/client.rs`, after `stop`:

```rust
/// Asks `workspace`'s runner to stop and returns at once: one `Stop`
/// request naming the runner that holds the lock now, the request
/// `stop_runner` makes first, with no wait and no signal. Returns whether a
/// runner was asked. The TUI calls it on its UI thread when the binding
/// leaves the engine (M7.6 B2), and reads the status to see it go.
///
/// # Errors
///
/// When the lock cannot be probed or the request cannot be recorded.
pub fn ask_stop(workspace: &WorkspaceContext) -> Result<bool> {
    let state = state_dir(workspace);
    let Some(runner) = owner(&state)? else {
        return Ok(false);
    };
    let args = RequestArgs {
        runner: Some(runner.started_ms),
        ..RequestArgs::default()
    };
    client::enqueue(&state, RequestKind::Stop, &args).context("recording a stop request")?;
    Ok(true)
}
```

Add `owner` to the test module's imports if it is not reached through `super::*`.

- [ ] **Step 5: Run the focused tests, then the gate**

Run: `cargo test --lib sync::v2::client::`, `cargo test --lib sync::periodic::`, `cargo test --lib sync::watch::`, then the gate (no integration binary touched), then `cargo test --test sync_never_blocks` (the runner-lock guard: `ask_stop` lives under `src/sync/`).
Expected: all PASS, clippy clean.

- [ ] **Step 6: Docs**

In `docs/superpowers/plans/2026-11-18-sync-engine.md` 5.10, after the line `// M5.1: Brain's \`submit\` never calls ...` paragraph's last comment line, add:

```rust
// M7.6 B2: Brain's `v2::client::ask_stop(workspace) -> Result<bool>` enqueues one `Stop` naming
// the owner's started_ms and returns at once (no wait, no signal); `false` when no runner holds
// the lock. The TUI uses it when the binding leaves the engine and polls the status for the exit.
```

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): add a stop request for the runner that waits for nothing`. Body: "M7.6 B2 groundwork (spec 3.2, AskRunnerToStop). v2::client::ask_stop enqueues the same Stop request stop_runner makes and returns. Tests pin that dropping the legacy watcher and puller returns once the stop is sent. Contract 5.10 gains ask_stop."

**Risk:** low. A `Stop` naming the wrong runner is ignored by the runner, and a runner that started after the probe keeps running, which the TUI's drain (Task 8) sees in the status and keeps waiting for; it never starts legacy services beside it.

---

### Task 5: The TUI's sync startup goes through one planner (B2, startup)

help-me-pick: implement L4 (hours=1.5 cause=known material=unfamiliar stakes=high verified=yes)

**Backlog:** B2, spec 3.1 and 3.2 ("Startup is the same planner"). Deviations D9, D10. No behavior change at startup.

**Files:**
- Create: `src/tui/sync_engine/mode.rs`, `src/tui/sync_engine/follow.rs`, `src/tui/runtime/legacy.rs`, `src/tui/app_brain/tests/sync_mode.rs`
- Modify: `src/tui/sync_engine/mod.rs`, `src/tui/sync_engine/app.rs`, `src/tui/state/services/sync_engine.rs`, `src/tui/runtime/builder.rs`, `src/tui/runtime/mod.rs`, `src/tui/event_loop/setup/tests.rs`, `src/tui/app_brain/tests/mod.rs`
- Docs: `docs/architecture.md` (TUI sync section), `docs/superpowers/plans/2026-11-18-sync-engine.md` section 4

- [ ] **Step 1: Write the failing pure tests**

Create `src/tui/sync_engine/mode.rs` with only this test module (red: compile error), and declare `mod mode;` plus `pub(crate) use mode::{LegacyRequest, Routing, SyncMode};` in `src/tui/sync_engine/mod.rs` (re-export only what code outside `tui/sync_engine/` uses; `follow.rs` reaches `Change` and `plan` through `super::mode`):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn block(enabled: bool, protocol: Option<u32>, bucket: &str) -> SyncConfig {
        SyncConfig {
            enabled,
            b2_bucket: bucket.to_owned(),
            protocol,
            ..SyncConfig::default()
        }
    }

    #[test]
    fn the_mode_comes_from_the_sync_block() {
        assert_eq!(SyncMode::of(&block(true, Some(2), "fixture")), SyncMode::Engine);
        assert_eq!(SyncMode::of(&block(true, Some(1), "fixture")), SyncMode::Legacy);
        assert_eq!(SyncMode::of(&block(true, None, "fixture")), SyncMode::Legacy);
        assert_eq!(
            SyncMode::of(&block(false, Some(2), "fixture")),
            SyncMode::Off,
            "a switched-off protocol 2 block binds nothing"
        );
        assert_eq!(SyncMode::of(&block(true, Some(2), " ")), SyncMode::Off, "no bucket");
        assert_eq!(SyncMode::of(&SyncConfig::default()), SyncMode::Off);
    }

    #[test]
    fn plan_off_starts_the_mode_it_is_given() {
        for startup in [true, false] {
            assert_eq!(
                plan(Routing::Steady(SyncMode::Off), SyncMode::Engine, false, startup),
                (Routing::Steady(SyncMode::Engine), vec![Change::StartEngine { startup }])
            );
            assert_eq!(
                plan(Routing::Steady(SyncMode::Off), SyncMode::Legacy, false, startup),
                (Routing::Steady(SyncMode::Legacy), vec![Change::StartLegacy { startup }])
            );
        }
    }

    #[test]
    fn plan_the_same_mode_changes_nothing() {
        for mode in [SyncMode::Off, SyncMode::Legacy, SyncMode::Engine] {
            assert_eq!(
                plan(Routing::Steady(mode), mode, false, false),
                (Routing::Steady(mode), Vec::new())
            );
        }
    }
}
```

Delete `a_switched_off_protocol_2_block_does_not_bind_the_sync_engine` and the `binds_sync_engine` import from `src/tui/event_loop/setup/tests.rs` (the first assertion block above replaces it).

- [ ] **Step 2: Write the failing app tests**

Register `mod sync_mode;` in `src/tui/app_brain/tests/mod.rs` and create `src/tui/app_brain/tests/sync_mode.rs`:

```rust
//! The TUI follows its workspace's sync binding (M7.6 B2): startup and
//! every change go through one planner. With a fake engine.

use brain_sync::client::RequestKind;

use super::sync_engine::v2_app;
use super::*;
use crate::tui::sync_engine::{LegacyRequest, SyncMode};

/// Writes `block` as the selected workspace's `sync` block.
pub(super) fn configure_sync(app: &App, block: serde_json::Value) {
    let name = app.context.workspace().name().clone();
    let store = &app.context.command().registry_store;
    let mut registry = RegistryStore::load_from(store.path()).unwrap();
    registry
        .workspaces
        .get_mut(&name)
        .unwrap()
        .env
        .insert("sync".to_owned(), block);
    store.replace(&registry).unwrap();
}

#[test]
fn a_legacy_startup_asks_the_runtime_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    configure_sync(&app, serde_json::json!({"enabled": true, "b2_bucket": "fixture"}));

    assert_eq!(app.start_sync_routing(), SyncMode::Legacy);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(app.take_legacy_request(), None, "taken once");
    assert!(!app.services.sync_engine_bound());
    assert!(app.status.triage_gate_is_armed(), "the nudge waits for the startup pull");
    assert!(engine.kinds().is_empty());
}

#[test]
fn an_engine_startup_takes_the_lease_and_starts_nothing_legacy() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);
    configure_sync(
        &app,
        serde_json::json!({"enabled": true, "b2_bucket": "fixture", "protocol": 2}),
    );

    assert_eq!(app.start_sync_routing(), SyncMode::Engine);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(app.take_legacy_request(), None);
    assert!(app.status.triage_gate_is_armed());
}

#[test]
fn an_unconfigured_startup_starts_nothing() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    assert_eq!(app.start_sync_routing(), SyncMode::Off);

    assert!(!app.services.sync_engine_bound());
    assert_eq!(app.take_legacy_request(), None);
    assert!(engine.kinds().is_empty());
}

#[test]
fn a_mid_session_start_arms_no_triage() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine) = v2_app(&temporary);

    app.route_sync_to(SyncMode::Engine, false);
    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(!app.status.triage_gate_is_armed(), "only startup arms the nudge");

    let other = tempfile::tempdir().unwrap();
    let (mut app, _engine) = v2_app(&other);
    app.route_sync_to(SyncMode::Legacy, false);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(!app.status.triage_gate_is_armed());
}
```

- [ ] **Step 3: See them fail**

Run: `cargo test --lib tui::sync_engine::mode::` and `cargo test --lib tui::app_brain::tests::sync_mode::`
Expected: FAIL to compile, naming `SyncMode`, `Routing`, `Change`, `plan`, `start_sync_routing`, `route_sync_to`, `take_legacy_request`.

- [ ] **Step 4: Implement the pure planner**

Above the tests in `mode.rs`:

```rust
//! Which engine the TUI routes sync to, and what changing it takes (M7.6
//! B2, spec 3.1 and 3.2). Pure: `follow.rs` applies the changes, and the
//! runtime applies the legacy requests.

use crate::sync::config::SyncConfig;
use crate::sync::v2::{Protocol, engine_active};

/// The engine a workspace's `sync` block asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncMode {
    /// Not configured or switched off: nothing syncs.
    Off,
    /// Configured on protocol 1: the legacy watcher, puller and pulls.
    Legacy,
    /// Switched on, configured, protocol 2: the runner.
    Engine,
}

impl SyncMode {
    #[must_use]
    pub(crate) fn of(config: &SyncConfig) -> Self {
        if engine_active(config) {
            Self::Engine
        } else if config.is_configured() && Protocol::of(config) == Protocol::Legacy {
            Self::Legacy
        } else {
            Self::Off
        }
    }
}

/// Where the TUI routes sync now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Routing {
    Steady(SyncMode),
}

/// One step of a change of routing, in the order `plan` gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// Route to the engine, hold the runner open, ask for one check; at
    /// startup also defer the daily-triage nudge on the engine.
    StartEngine { startup: bool },
    /// Ask the runtime for the legacy services; at startup also defer the
    /// nudge on the sync journal.
    StartLegacy { startup: bool },
}

/// What the app asks the runtime to do with the legacy services, which the
/// runtime owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LegacyRequest {
    Start,
}

/// The routing after a move from `from` to `to`, and the changes it takes.
/// `runner_alive` is the status's answer while a drain waits (M7.6 Task 8).
#[must_use]
pub(crate) fn plan(
    from: Routing,
    to: SyncMode,
    _runner_alive: bool,
    startup: bool,
) -> (Routing, Vec<Change>) {
    match from {
        Routing::Steady(SyncMode::Off) => (Routing::Steady(to), start(to, startup)),
        // Leaving Legacy or Engine (M7.6 Tasks 7 and 8): until then the
        // routing stays, as before M7.6.
        Routing::Steady(_) => (from, Vec::new()),
    }
}

fn start(mode: SyncMode, startup: bool) -> Vec<Change> {
    match mode {
        SyncMode::Off => Vec::new(),
        SyncMode::Legacy => vec![Change::StartLegacy { startup }],
        SyncMode::Engine => vec![Change::StartEngine { startup }],
    }
}
```

`plan_the_same_mode_changes_nothing` holds for `Off` through `start(Off)` and for the others through the second arm.

- [ ] **Step 5: Routing in the service**

In `src/tui/state/services/sync_engine.rs`: replace `bound: bool` with `routing: Routing` (initially `Routing::Steady(SyncMode::Off)`) and add `legacy_request: Option<LegacyRequest>`. Then:

```rust
    /// True while the TUI routes sync to the engine.
    #[must_use]
    pub(crate) fn sync_engine_bound(&self) -> bool {
        self.sync_engine.routing == Routing::Steady(SyncMode::Engine)
    }

    pub(crate) fn bind_sync_engine(&mut self) {
        self.sync_engine.routing = Routing::Steady(SyncMode::Engine);
    }

    #[must_use]
    pub(crate) const fn sync_routing(&self) -> Routing {
        self.sync_engine.routing
    }

    pub(crate) const fn set_sync_routing(&mut self, routing: Routing) {
        self.sync_engine.routing = routing;
    }

    /// Leaves `request` for the runtime, which owns the legacy handles.
    pub(crate) const fn request_legacy(&mut self, request: LegacyRequest) {
        self.sync_engine.legacy_request = Some(request);
    }

    pub(crate) const fn take_legacy_request(&mut self) -> Option<LegacyRequest> {
        self.sync_engine.legacy_request.take()
    }
```

(`sync_engine_bound` loses `const` if `PartialEq` on `Routing` is not const-callable; keep clippy's `missing_const_for_fn` quiet either way.) Update the `SyncEngineService` doc: it owns "the engine, the routing and the lease".

- [ ] **Step 6: Split `start_sync_engine`**

In `src/tui/sync_engine/app.rs`:

```rust
    /// Startup for a v2 workspace: [`Self::engage_sync_engine`], then defer
    /// the daily-triage nudge until that check lands or five seconds pass.
    pub(crate) fn start_sync_engine(&mut self) {
        self.engage_sync_engine();
        let armed_at = self.services.monotonic_now();
        let armed_ms = self.services.utc_now().timestamp_millis();
        self.status
            .arm_triage_gate_on(TriageGateBasis::Engine { armed_ms, armed_at }, armed_at);
    }

    /// Routes sync to the engine: hold the runner open and ask for one
    /// remote check. Starts no legacy watcher, puller or pull, and arms
    /// nothing.
    pub(crate) fn engage_sync_engine(&mut self) {
        // today's body of start_sync_engine without the arming
    }
```

- [ ] **Step 7: The applier**

Create `src/tui/sync_engine/follow.rs` (declare `mod follow;` in `mod.rs`):

```rust
//! The app's side of a routing change (M7.6 B2): it applies the planner's
//! changes. Legacy services are left as a request the runtime applies,
//! since the runtime owns their handles.

use super::mode::{Change, LegacyRequest, SyncMode, plan};
use crate::tui::App;
use crate::tui::runtime::builder::startup_sync_plan;

impl App {
    /// Startup: the workspace's mode, routed from `Off` with `startup` set,
    /// and today's immediate nudge check when nothing syncs. Returns the
    /// mode.
    pub(crate) fn start_sync_routing(&mut self) -> SyncMode {
        let mode = SyncMode::of(&crate::sync::config::SyncConfig::load(self.context.command()));
        self.route_sync_to(mode, true);
        if mode == SyncMode::Off
            && startup_sync_plan(false, self.status.daily_triage_check_disabled()).check_now
        {
            self.check_daily_triage();
        }
        mode
    }

    /// Routes sync to `to` and applies what the planner says it takes.
    pub(crate) fn route_sync_to(&mut self, to: SyncMode, startup: bool) {
        let from = self.services.sync_routing();
        let (next, changes) = plan(from, to, false, startup);
        if next != from || !changes.is_empty() {
            crate::logging::log(format!("sync routing {from:?} -> {next:?}: {changes:?}"));
        }
        self.services.set_sync_routing(next);
        self.apply_sync_changes(&changes);
    }

    /// The legacy request the runtime has not applied yet.
    pub(crate) fn take_legacy_request(&mut self) -> Option<LegacyRequest> {
        self.services.take_legacy_request()
    }

    fn apply_sync_changes(&mut self, changes: &[Change]) {
        for change in changes {
            match *change {
                Change::StartEngine { startup: true } => self.start_sync_engine(),
                Change::StartEngine { startup: false } => self.engage_sync_engine(),
                Change::StartLegacy { startup } => self.start_legacy_sync(startup),
            }
        }
    }

    /// At startup the nudge waits for a journal row newer than the one seen
    /// before the startup pull (read here, before the runtime spawns it).
    fn start_legacy_sync(&mut self, startup: bool) {
        if startup
            && startup_sync_plan(true, self.status.daily_triage_check_disabled()).arm_refresh
        {
            let seen = self
                .services
                .latest_successful_downstream_id(self.context.workspace().paths());
            self.arm_triage_gate(seen, std::time::Instant::now());
        }
        self.services.request_legacy(LegacyRequest::Start);
    }
}
```

Task 8 imports `Routing` here when the drain needs it. `startup_sync_plan` is `pub(in crate::tui)` in `runtime/builder.rs`, and `runtime::builder` is `pub(super)` inside `crate::tui`, so the path resolves.

- [ ] **Step 8: The runtime owns the legacy handles**

Create `src/tui/runtime/legacy.rs` (declare `mod legacy;` in `runtime/mod.rs`):

```rust
//! The legacy sync services of a shell on a protocol 1 workspace: the
//! watcher, the periodic puller and the pull each start makes. The app
//! decides when they run (`tui/sync_engine/mode.rs`); this owns the handles
//! and applies the app's requests (M7.6 B2).

use std::sync::Arc;

use crate::sync::periodic::PeriodicPullHandle;
use crate::sync::watch::WatcherHandle;
use crate::tui::sync_engine::LegacyRequest;
use crate::workspace::CommandContext;

#[derive(Default)]
pub(super) struct LegacyServices {
    watcher: Option<WatcherHandle>,
    puller: Option<PeriodicPullHandle>,
}

impl LegacyServices {
    pub(super) fn apply(&mut self, request: LegacyRequest, command: &CommandContext) {
        match request {
            LegacyRequest::Start => self.start(command),
        }
    }

    /// One detached pull, the watcher when `watch_effective`, and the
    /// periodic puller, replacing any that run.
    fn start(&mut self, command: &CommandContext) {
        self.stop_watcher();
        self.stop_puller();
        let config = crate::sync::config::SyncConfig::load(command);
        let workspace = Arc::clone(&command.workspace);
        let _ = crate::sync::trigger::spawn_detached_sync(
            &workspace,
            crate::sync::args::Direction::Pull,
        );
        self.watcher = if config.watch_effective() {
            crate::sync::watch::spawn_watcher(Arc::clone(&workspace), &config).ok()
        } else {
            None
        };
        self.puller = super::builder::periodic_pull_enabled(config.is_configured())
            .then(|| crate::sync::periodic::spawn_periodic_puller(workspace));
        crate::logging::log("legacy sync services started");
    }

    /// Each drop sends its worker a stop and joins it; the worker only
    /// waits on its channel, so this returns promptly.
    pub(super) fn stop_puller(&mut self) {
        drop(self.puller.take());
    }

    pub(super) fn stop_watcher(&mut self) {
        drop(self.watcher.take());
    }
}
```

In `runtime/mod.rs` replace the `watcher` and `periodic_puller` fields with `legacy: LegacyServices`; `ShutdownStage::StopPeriodicPuller => self.legacy.stop_puller()`, `ShutdownStage::StopWatcher => self.legacy.stop_watcher()` (stage order unchanged).

In `runtime/builder.rs`: delete `binds_sync_engine`; `PreparedRuntime` carries `legacy: LegacyServices`; `start_sync_services` becomes:

```rust
    fn start_sync_services(&mut self, app: &mut App) -> Result<LegacyServices> {
        app.start_sync_routing();
        let mut legacy = LegacyServices::default();
        if let Some(request) = app.take_legacy_request() {
            legacy.apply(request, app.context.command());
        }
        app.seed_triage_day(chrono::Local::now().naive_local());
        self.lifecycle
            .record_acquired(AcquisitionStage::BackgroundServices)?;
        Ok(legacy)
    }
```

Order check against today: the journal id is read (in `start_legacy_sync`) before the pull is spawned (in `apply`), as today.

- [ ] **Step 9: Run the focused tests, then the gate**

Run: `cargo test --lib tui::sync_engine::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::sync_engine::`, `cargo test --lib tui::event_loop::`, then the gate, then `cargo test --test sync_engine never_blocks::the_tui_opens_and_starts_its_agent_during_a_transfer` (the real startup path, engine mode).
Expected: all PASS, clippy clean.

- [ ] **Step 10: Docs**

`docs/architecture.md`, TUI sync section (around line 2194): replace "On a protocol 2 workspace the sync-services stage instead calls `App::start_sync_engine` (`tui/sync_engine/app.rs`): it takes a" with:

> The sync-services stage calls `App::start_sync_routing` (`tui/sync_engine/follow.rs`, M7.6 B2). It derives the workspace's `SyncMode` (`Off`, `Legacy` or `Engine`; `SyncMode::of` in `tui/sync_engine/mode.rs`, `Engine` exactly when `sync::v2::engine_active`) and runs the pure planner `mode::plan` from `Routing::Steady(Off)` with `startup` set; the app applies its `Change`s. `StartLegacy` defers the nudge on the sync journal and leaves a `LegacyRequest::Start` that the runtime applies through `tui/runtime/legacy.rs`, which owns the watcher and periodic-puller handles and spawns the pull. `StartEngine` calls `App::start_sync_engine` (`tui/sync_engine/app.rs`): it takes a

and, in the same paragraph, "owns the engine, the bound flag and the held lease together" becomes "owns the engine, the routing and the held lease together".

`docs/superpowers/plans/2026-11-18-sync-engine.md` section 4: the `src/tui/sync_engine/` line becomes `src/tui/sync_engine/   TUI service seam, v2 actions, pure footer/gate (M5.4); mode, follow, source (M7.6)` and add `src/tui/runtime/legacy.rs                                legacy watcher and puller handles (M7.6)`.

- [ ] **Step 11: Bump the version and commit**

Subject: `fix(sync): route the TUI's sync startup through one planner`. Body: "M7.6 B2, startup (spec 3.1, 3.2 'Startup is the same planner'; deviations D9, D10). No behavior change: the startup mode is planned from Off, the app applies the changes, and TuiRuntime owns the legacy handles through runtime/legacy.rs."

**Risk:** a startup regression would leave sync unstarted on one protocol. The three startup tests cover each mode, the never-blocks PTY test covers the real engine path, and the journal read still precedes the startup pull.

---

### Task 6: An open TUI takes the engine when sync is set up (B2, Off to anything)

help-me-pick: implement L4 (hours=2 cause=known material=unfamiliar stakes=high verified=yes)

**Backlog:** B2, spec 1 ("legacy or off to protocol 2"), 3.1 (re-check), 3.2 (Off rows). Deviations D11, D14.

**Files:**
- Create: `src/tui/sync_engine/source.rs`, `tests/sync_engine/follow.rs`
- Modify: `src/tui/sync_engine/{mod,follow}.rs`, `src/tui/state/services/sync_engine.rs`, `src/tui/app_sync.rs`, `src/tui/runtime/mod.rs`, `src/tui/app_brain/tests/{sync_engine,sync_mode}.rs`, `tests/sync_engine/tui.rs`, `tests/sync_engine.rs`
- Docs: `docs/features.md`, `docs/sync-engine.md`, `docs/architecture.md`, `docs/decisions.md`

- [ ] **Step 1: Write the failing source tests**

Create `src/tui/sync_engine/source.rs` with only a test module (red: compile error), declare `mod source;` and `pub(crate) use source::{RegistrySyncModeSource, SyncModeSource};`:

```rust
#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use super::*;
    use crate::workspace::{
        MachineRegistry, REGISTRY_SCHEMA_VERSION, RegistryStore, WorkspaceId, WorkspaceName,
        WorkspaceRecord,
    };

    fn workspace(home: &Path) -> WorkspaceContext {
        WorkspaceContext::new(
            home,
            WorkspaceId::parse("e806258e-491a-436d-9db4-a5ca9903e0d4").expect("a UUID"),
            WorkspaceName::parse("family").expect("a name"),
            &home.join("family"),
            "pablo",
            home,
        )
        .expect("a context")
    }

    fn write_registry(path: &Path, workspace: &WorkspaceContext, sync: Option<serde_json::Value>) {
        let mut env = serde_json::Map::new();
        if let Some(sync) = sync {
            env.insert("sync".to_owned(), sync);
        }
        RegistryStore::from_path(path.to_path_buf())
            .replace(&MachineRegistry {
                schema_version: REGISTRY_SCHEMA_VERSION,
                default_workspace: workspace.name().clone(),
                workspaces: BTreeMap::from([(
                    workspace.name().clone(),
                    WorkspaceRecord {
                        workspace_id: workspace.id(),
                        root: workspace.root().to_path_buf(),
                        aliases: BTreeSet::new(),
                        local_user_id: "pablo".to_owned(),
                        receiver_enabled: false,
                        env,
                    },
                )]),
                env: serde_json::Map::new(),
            })
            .expect("the registry");
    }

    fn legacy() -> serde_json::Value {
        serde_json::json!({"enabled": true, "b2_bucket": "fixture"})
    }

    fn engine() -> serde_json::Value {
        serde_json::json!({"enabled": true, "b2_bucket": "fixture", "protocol": 2})
    }

    #[test]
    fn the_registry_source_answers_once_per_change() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let path = home.path().join("env.json");
        let mut source = RegistrySyncModeSource::default();
        write_registry(&path, &workspace, Some(legacy()));

        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Legacy));
        assert_eq!(source.read(&path, &workspace), None, "an unchanged stamp reads nothing");

        write_registry(&path, &workspace, Some(engine()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Engine));
        write_registry(&path, &workspace, None);
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Off), "no block is Off");
    }

    #[test]
    fn an_unreadable_registry_keeps_the_mode() {
        let home = tempfile::tempdir().expect("a home");
        let workspace = workspace(home.path());
        let path = home.path().join("env.json");
        let mut source = RegistrySyncModeSource::default();
        assert_eq!(source.read(&path, &workspace), None, "a missing registry");

        write_registry(&path, &workspace, Some(engine()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Engine));

        std::fs::write(&path, b"{ not json").expect("a broken registry");
        assert_eq!(source.read(&path, &workspace), None, "no answer, so no change");
        assert_eq!(source.read(&path, &workspace), None, "still none");

        write_registry(&path, &workspace, Some(serde_json::json!({"enabled": "yes"})));
        assert_eq!(source.read(&path, &workspace), None, "a block that does not parse (D11)");

        write_registry(&path, &workspace, Some(legacy()));
        assert_eq!(source.read(&path, &workspace), Some(SyncMode::Legacy), "read again once fixed");
    }
}
```

- [ ] **Step 2: Write the failing app tests**

In `src/tui/app_brain/tests/sync_engine.rs` add the fake source and accessors, and install the fake in `v2_app` so every engine test stays deterministic:

```rust
/// A binding source a test answers by hand: each answer is read once, as
/// the registry source answers once per change.
#[derive(Clone, Default)]
pub(super) struct FakeModeSource(Arc<Mutex<Option<SyncMode>>>);

impl FakeModeSource {
    pub(super) fn answer(&self, mode: SyncMode) {
        *self.0.lock().unwrap() = Some(mode);
    }
}

impl SyncModeSource for FakeModeSource {
    fn read(&mut self, _registry: &std::path::Path, _workspace: &WorkspaceContext) -> Option<SyncMode> {
        self.0.lock().unwrap().take()
    }
}

impl FakeEngine {
    pub(super) fn holds(&self) -> usize {
        self.0.lock().unwrap().holds
    }

    pub(super) fn released(&self) -> usize {
        self.0.lock().unwrap().released
    }
}
```

`v2_app` gains `app.services.replace_sync_mode_source(Box::new(FakeModeSource::default()));` and returns as before; add a second constructor:

```rust
/// [`v2_app`] with the fake source and the injected clock exposed.
pub(super) fn following_app(
    temporary: &tempfile::TempDir,
) -> (App, FakeEngine, FakeModeSource, super::receiver_sync::TestReceiverSyncRuntime) {
    let (mut app, engine) = v2_app(temporary);
    let source = FakeModeSource::default();
    app.services.replace_sync_mode_source(Box::new(source.clone()));
    let clock = super::receiver_sync::TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    engine.set_status(idle_status());
    (app, engine, source, clock)
}
```

In `sync_mode.rs` (import `following_app` beside `v2_app`, which `a_mid_session_start_arms_no_triage` still uses), rewrite the three startup tests of Task 5 to use `following_app` and `source.answer(<mode>)` before `start_sync_routing()`, and delete `configure_sync` (the fake source now decides the mode; an unused test helper fails clippy). Import `SyncMode` and `SyncModeSource` from `crate::tui::sync_engine` in `sync_engine.rs`. Then add:

```rust
/// One sync poll: the clock moves by the status poll and the tick runs.
pub(super) fn poll(app: &mut App, clock: &super::receiver_sync::TestReceiverSyncRuntime) {
    clock.advance(crate::tui::sync_engine::STATUS_POLL);
    app.status.set_sync_poll_deadline(app.services.monotonic_now());
    app.tick_sync_status();
}

#[test]
fn off_to_engine_mid_session_takes_the_lease_and_asks_for_one_check() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert!(!app.status.triage_gate_is_armed(), "mid-session arms nothing");
    assert_eq!(app.take_legacy_request(), None);
}

#[test]
fn off_to_legacy_mid_session_asks_for_the_legacy_services() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(!app.services.sync_engine_bound());
    assert!(engine.kinds().is_empty());
}

#[test]
fn the_binding_is_read_at_most_once_per_status_poll() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Off);
    app.start_sync_routing();
    source.answer(SyncMode::Engine);

    app.status.set_sync_poll_deadline(app.services.monotonic_now());
    app.tick_sync_status();
    assert!(!app.services.sync_engine_bound(), "startup just read it; the next read is a poll away");

    poll(&mut app, &clock);
    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
}
```

- [ ] **Step 3: Write the failing PTY test**

In `tests/sync_engine/tui.rs`, give `Tui` an `opened: std::time::SystemTime` field set in `open_with`, and add:

```rust
    /// The TUI process's own log, `/tmp/<timestamp>-<pid>.log` written since
    /// it opened (`crate::logging`); empty until it exists.
    pub fn log(&self) -> String {
        let Some(pid) = self.child.process_id() else {
            return String::new();
        };
        let suffix = format!("-{pid}.log");
        std::fs::read_dir("/tmp")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().ends_with(&suffix))
            .filter(|entry| {
                entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|modified| modified >= self.opened)
            })
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .collect()
    }
```

Register `#[path = "sync_engine/follow.rs"] mod follow;` in `tests/sync_engine.rs` and create `tests/sync_engine/follow.rs`:

```rust
//! An open TUI follows a binding change made in another process (M7.6 B2),
//! through the binary in a pseudoterminal.

use brain_sync::ledger::Board;

use super::receiver;
use super::setup::{empty_bucket, setup};
use super::support::{Mac, World, assert_success, edit_record, sync_block, wait_until_or};
use super::tui::{Stub, Tui};

const PROMPT: &str = "What changed while I was away";

/// How many frontends hold `mac`'s runner open.
fn live_frontends(mac: &Mac) -> usize {
    Board::open(&mac.state)
        .and_then(|board| board.live_frontends(0))
        .unwrap_or(0)
}

#[test]
fn a_tui_opened_before_setup_takes_the_engine() {
    let Some(world) = World::new() else { return };
    empty_bucket(&world);
    let a = world.mac("a");
    // Unconfigured: setup writes a fresh block, as on a first setup.
    edit_record(&a, |record| {
        record.env.remove("sync");
    });
    let stub = Stub::install(&a);
    receiver::enable(&a);
    let tui = Tui::open(&world, &a, &[]);
    wait_until_or("the stub agent starts", || !stub.starts().is_empty(), || tui.screen());
    wait_until_or(
        "the TUI elects the shared server",
        || receiver::server_port(&a).is_some(),
        || tui.screen(),
    );

    assert_success(&setup(&world, &a, &[]), "setup in another process");
    assert_eq!(sync_block(&a)["protocol"], 2, "setup bound the workspace");

    wait_until_or("the TUI holds the runner open", || live_frontends(&a) > 0, || tui.log());
    let port = receiver::server_port(&a).expect("a port");
    let response = receiver::post_sms(port, "SM0123456789abcdef0123456789abcdee", PROMPT);
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    wait_until_or(
        "the receiver run's agent starts",
        || stub.started_with(PROMPT) > 0,
        || tui.screen(),
    );
    let log = tui.log();
    assert!(log.contains("receiver freshness job="), "{log}");
    assert!(!log.contains("did not start after three attempts"), "{log}");
    assert!(
        !tui.screen().contains("receiver sync could not start"),
        "{}",
        tui.screen()
    );
    tui.quit();
}
```

- [ ] **Step 4: See them fail**

Run: `cargo test --lib tui::sync_engine::source::` (FAIL to compile: `RegistrySyncModeSource`, `SyncModeSource`), `cargo test --lib tui::app_brain::tests::sync_mode::` (FAIL to compile: `replace_sync_mode_source`), `cargo test --test sync_engine follow::` (FAIL: `the TUI holds the runner open` not met in 30 s, because today the TUI never looks again).

- [ ] **Step 5: Implement the source**

Above the tests in `source.rs`:

```rust
//! Where the TUI reads its workspace's sync binding (M7.6 B2, spec 3.1).
//! One `stat` per poll; the registry is read only when its modification
//! time, size or inode changed. Anything that cannot be read is no answer,
//! so a transient error never switches sync off.

use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::SystemTime;

use super::mode::SyncMode;
use crate::sync::config::SyncConfig;
use crate::workspace::{RegistryStore, WorkspaceContext};

/// What the TUI asks about its workspace's binding.
pub(crate) trait SyncModeSource: Send {
    /// The workspace's mode in the registry at `registry`, when it changed
    /// since the last answer. `None` when it did not change, or cannot be
    /// read, parsed or found.
    fn read(&mut self, registry: &Path, workspace: &WorkspaceContext) -> Option<SyncMode>;
}

/// The machine registry on disk.
#[derive(Default)]
pub(crate) struct RegistrySyncModeSource {
    seen: Option<Stamp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
    inode: u64,
}

impl SyncModeSource for RegistrySyncModeSource {
    fn read(&mut self, registry: &Path, workspace: &WorkspaceContext) -> Option<SyncMode> {
        let metadata = std::fs::metadata(registry).ok()?;
        let stamp = Stamp {
            modified: metadata.modified().ok(),
            len: metadata.len(),
            inode: metadata.ino(),
        };
        if self.seen == Some(stamp) {
            return None;
        }
        let mode = mode_in(registry, workspace)?;
        self.seen = Some(stamp);
        Some(mode)
    }
}

/// `workspace`'s mode in the registry at `path`: `Off` without a `sync`
/// block; `None` when the registry cannot be read or parsed, does not hold
/// this workspace by name and UUID, or its `sync` block does not parse.
fn mode_in(path: &Path, workspace: &WorkspaceContext) -> Option<SyncMode> {
    let registry = RegistryStore::load_from(path).ok()?;
    let selected = registry.select(Some(workspace.name().as_str())).ok()?;
    if selected.record().workspace_id != workspace.id() {
        return None;
    }
    match selected.record().env.get("sync") {
        None => Some(SyncMode::Off),
        Some(block) => serde_json::from_value::<SyncConfig>(block.clone())
            .ok()
            .map(|config| SyncMode::of(&config)),
    }
}
```

The stamp is recorded only after a successful read, so a failed read is retried at the next poll.

- [ ] **Step 6: The re-check**

In `services/sync_engine.rs` add the fields `mode_source: Box<dyn SyncModeSource>` (`RegistrySyncModeSource::default()` in `system()`) and `mode_check_at: Option<Instant>`, and:

```rust
    pub(crate) fn read_sync_mode(&mut self, command: &CommandContext) -> Option<SyncMode> {
        self.sync_engine
            .mode_source
            .read(command.registry_store.path(), &command.workspace)
    }

    /// True when the binding may be read again (at most every `STATUS_POLL`).
    pub(crate) fn sync_mode_check_due(&self, now: Instant) -> bool {
        self.sync_engine.mode_check_at.is_none_or(|at| now >= at)
    }

    pub(crate) const fn schedule_sync_mode_check(&mut self, at: Instant) {
        self.sync_engine.mode_check_at = Some(at);
    }

    #[cfg(test)]
    pub(crate) fn replace_sync_mode_source(&mut self, source: Box<dyn SyncModeSource>) {
        self.sync_engine.mode_source = source;
    }
```

In `follow.rs`: `start_sync_routing` reads `self.services.read_sync_mode(self.context.command()).unwrap_or(SyncMode::Off)` instead of `SyncConfig::load`, and schedules the next check at `monotonic_now() + STATUS_POLL` before routing. Add:

```rust
    /// One look at the binding, at most every `STATUS_POLL`, and the
    /// planner's changes when it moved (M7.6 B2).
    pub(crate) fn follow_sync_mode(&mut self) {
        let now = self.services.monotonic_now();
        if !self.services.sync_mode_check_due(now) {
            return;
        }
        self.services.schedule_sync_mode_check(now + super::STATUS_POLL);
        let Some(to) = self.services.read_sync_mode(self.context.command()) else {
            return;
        };
        self.route_sync_to(to, false);
    }
```

In `src/tui/app_sync.rs`, `tick_sync_status` calls `self.follow_sync_mode();` first. In `src/tui/runtime/mod.rs`:

```rust
    pub(super) fn tick(&mut self) {
        if let Some(server_lease) = self.server_lease.as_ref() {
            tick::tick(&mut self.app, server_lease);
        }
        if let Some(request) = self.app.take_legacy_request() {
            self.legacy.apply(request, self.app.context.command());
        }
    }
```

- [ ] **Step 7: Run the focused tests, then the gate**

Run: `cargo test --lib tui::sync_engine::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::sync_engine::`, `cargo test --lib tui::app_brain::tests::receiver_sync`, `cargo test --test sync_engine follow::`, `cargo test --test sync_never_blocks`, then the gate with the binary `sync_engine` (its `never_blocks::` and `tui`-driven tests included).
Expected: all PASS, clippy clean.

- [ ] **Step 8: Docs**

`docs/features.md`, "When sync runs", after the "**On open.**" bullet add:

> - **When the binding changes.** An open shell re-reads its workspace's `sync` block about every half second: one file check, and a read only when the registry changed. A workspace set up, or switched to protocol 2, while the shell is open moves to the new engine at once: the shell holds the runner open and asks for one remote check, and a receiver message takes the new engine's 3-second check. One that gains a legacy block starts the legacy watcher, puller and one pull. A registry that cannot be read leaves sync as it was.

`docs/sync-engine.md`, Binding: after the `enabled: false` row's table, add:

> **The TUI follows the binding (M7.6 B2).** A running shell re-reads its workspace's `sync` block at most every 500 ms (`tui/sync_engine/source.rs`: a `stat` of the machine registry, a read only when its modification time, size or inode changed) and moves to what `engine_active` and `Protocol::of` now say, through the same planner as at launch (`tui/sync_engine/mode.rs`). A registry that cannot be read is no answer.

`docs/architecture.md`, after the text Task 5 added, add: "`tick_sync_status` runs the same planner mid-session: it re-reads the binding at most every 500 ms through the injectable `SyncModeSource` (`tui/sync_engine/source.rs`; `RegistrySyncModeSource` stats the machine registry, re-reads the workspace's `sync` block only when its modification time, size or inode changed, and gives no answer when it cannot read, parse or find it). `TuiRuntime::tick` applies the `LegacyRequest` the app left, right after `tick::tick`."

`docs/decisions.md`: append at the end:

```markdown
## The TUI follows its workspace's sync binding

M7.6 B2. The TUI chose its sync engine once, at launch. A binding changed
while it was open (`brain sync setup` in another terminal, the startup
migration run by any other command, `brain env set sync.protocol=...`,
`sync.enabled`, a rollback) left it routing to the wrong engine: a receiver
message waited about 15 s on legacy pulls that could never land, and a
pinned workspace kept the new engine's runner alive beside legacy syncs.

| Choice | Why |
| --- | --- |
| The shell re-reads the binding at most every 500 ms and follows it, instead of asking for a restart | A restart hint is a wait the owner did not ask for, and the receiver's failure happens before anyone reads it. One `stat` per poll, and a registry read only on change, is cheaper than a file watcher and needs no thread. Launch and every later change go through one planner, so the two cannot drift. |
| A registry that cannot be read, parsed or found is no answer, and the mode stays | The registry loader turns any failure into an empty `sync` block, which would read as "sync off" and stop sync on a transient error or a half-written file. |
```

- [ ] **Step 9: Bump the version and commit**

Subject: `fix(sync): let an open TUI take the engine when sync is set up`. Body: "M7.6 B2, Off to Legacy or Engine mid-session (spec 3.1, 3.2; deviations D11, D14). The TUI re-reads the binding at most every 500 ms through a registry stamp; TuiRuntime applies legacy requests after each tick. Leaving Legacy or Engine keeps today's routing until the next tasks."

**Risk:** a source that answered wrongly would start or stop sync on its own. Only a successful, changed read answers; startup reads through the same source, so its stamp is recorded once. The PTY test proves the motivating case end to end; C16 needs nothing new, since every portable-file writer asks `contact::awaiting` per call and the transition writes no portable file. The UI thread adds one `stat` per 500 ms (never-blocks guard green).

---

### Task 7: An open TUI leaves the legacy engine when the binding changes (B2, leaving Legacy)

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B2, spec 3.2 rows Legacy to Off and Legacy to Engine, the receiver and triage bullets. Deviation D13.

**Files:**
- Modify: `src/tui/sync_engine/mode.rs`, `src/tui/sync_engine/follow.rs`, `src/tui/runtime/legacy.rs`, `src/tui/receiver/runtime/sync.rs`
- Test: `src/tui/sync_engine/mode.rs` (tests), `src/tui/app_brain/tests/sync_mode.rs`, `src/tui/app_brain/tests/receiver_sync_engine.rs`
- Docs: `docs/features.md`, `docs/integrations.md`, `docs/architecture.md`

- [ ] **Step 1: Write the failing pure tests**

Append to `mode.rs` tests:

```rust
    #[test]
    fn plan_legacy_to_off_stops_legacy_and_releases_the_receiver() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Legacy), SyncMode::Off, false, false),
            (
                Routing::Steady(SyncMode::Off),
                vec![Change::StopLegacy, Change::ReleaseReceiverWait]
            )
        );
    }

    #[test]
    fn plan_legacy_to_engine_hands_the_receiver_to_the_engine() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Legacy), SyncMode::Engine, false, false),
            (
                Routing::Steady(SyncMode::Engine),
                vec![
                    Change::StopLegacy,
                    Change::RouteReceiverToEngine,
                    Change::StartEngine { startup: false }
                ]
            )
        );
    }
```

- [ ] **Step 2: Write the failing app tests**

Append to `sync_mode.rs`:

```rust
#[test]
fn legacy_to_engine_mid_session() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert!(matches!(
        app.status.triage_gate_observation().map(|gate| gate.basis),
        Some(TriageGateBasis::Journal(_))
    ));
    app.receiver.arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);

    assert!(app.services.sync_engine_bound());
    assert_eq!(engine.holds(), 1);
    assert_eq!(engine.kinds(), [RequestKind::Discover]);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(!app.receiver.sync_gate_is_armed(), "the legacy gate is disarmed");
    assert!(
        matches!(
            app.status.triage_gate_observation().map(|gate| gate.basis),
            Some(TriageGateBasis::Engine { .. })
        ),
        "the journal never advances under v2, so the nudge waits on the engine"
    );
    assert!(!matches!(app.status.flash(), Some(FlashKind::Error(_))));
}

#[test]
fn legacy_to_off_releases_the_receiver_wait() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    let _ = app.take_legacy_request();
    app.receiver.arm_sync_gate(app.services.monotonic_now(), None, 1);

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Stop));
    assert!(!app.receiver.sync_gate_is_armed());
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Off));
    assert!(engine.kinds().is_empty(), "nothing started");
}
```

(`TriageGateBasis` is `crate::tui::state::TriageGateBasis`; `Routing` and `FlashKind` imports as needed.)

Append to `receiver_sync_engine.rs` (with `use super::sync_engine::FakeModeSource; use super::sync_mode::poll; use crate::tui::sync_engine::SyncMode;`):

```rust
/// A job waiting on the legacy gate when protocol 2 arrives takes the
/// engine's check instead, with no error flash (M7.6 B2).
#[test]
fn a_legacy_wait_moves_to_the_engine_when_protocol_2_arrives() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine) = v2_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    let clock = TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    let source = FakeModeSource::default();
    app.services.replace_sync_mode_source(Box::new(source.clone()));
    source.answer(SyncMode::Legacy);
    app.start_sync_routing();
    engine.set_status(checked_at(1_000));
    let (_db, accepted, _transport) = accept(&mut app, "work on fresh state");
    app.tick_receiver();
    assert!(app.receiver.sync_gate_is_armed(), "the legacy gate waits for its pull");
    assert_eq!(clock.launches(), [crate::sync::args::Direction::Pull]);

    source.answer(SyncMode::Engine);
    poll(&mut app, &clock);
    clock.advance(TICK);
    app.tick_receiver();
    engine.set_status(checked_at(2_000));
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert_eq!(engine.kinds(), [RequestKind::Discover, RequestKind::Discover]);
    assert_eq!(clock.launches().len(), 1, "no second legacy pull");
    assert!(app.status.flash().is_none());
}
```

`configure_receiver_sync` writes the legacy block the legacy gate reads; the fake source decides the routing.

- [ ] **Step 3: See them fail**

Run: `cargo test --lib tui::sync_engine::mode::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::receiver_sync_engine::`
Expected: FAIL to compile (`Change::StopLegacy`, `LegacyRequest::Stop`, ...). After Step 4's enum variants alone, the app tests fail on the unchanged routing.

- [ ] **Step 4: Implement**

`mode.rs`: add `Change::StopLegacy`, `Change::RouteReceiverToEngine`, `Change::ReleaseReceiverWait` (doc each from spec 3.2) and `LegacyRequest::Stop`; replace the second arm of `plan` with:

```rust
        Routing::Steady(now) if now == to => (from, Vec::new()),
        Routing::Steady(SyncMode::Legacy) => {
            let mut changes = vec![Change::StopLegacy];
            if to == SyncMode::Engine {
                changes.extend([Change::RouteReceiverToEngine, Change::StartEngine { startup }]);
            } else {
                changes.push(Change::ReleaseReceiverWait);
            }
            (Routing::Steady(to), changes)
        }
        // Leaving Engine (M7.6 Task 8): until then the routing stays.
        Routing::Steady(_) => (from, Vec::new()),
```

Put the `Steady(now) if now == to` arm first so the `Off` arm handles only real moves (the same-mode test stays green).

`receiver/runtime/sync.rs`:

```rust
    /// Forgets an armed legacy gate; true when one was armed. The claimed
    /// job's next freshness tick takes whatever route the TUI has now.
    pub(crate) const fn disarm_sync_gate(&mut self) -> bool {
        self.sync_gate.take().is_some()
    }
```

`follow.rs`, `apply_sync_changes` gains these arms (the first replaces Task 5's `StartEngine { startup: false }` arm):

```rust
                Change::StartEngine { startup: false } => self.engage_sync_engine_mid_session(),
                Change::StopLegacy => self.services.request_legacy(LegacyRequest::Stop),
                Change::RouteReceiverToEngine => {
                    if self.receiver.disarm_sync_gate() {
                        crate::logging::log("receiver freshness: the legacy wait moves to the new engine");
                    }
                }
                Change::ReleaseReceiverWait => {
                    self.receiver.disarm_sync_gate();
                    self.receiver.clear_engine_freshness_request();
                    self.status.set_sync_status(None);
                }
```

and:

```rust
    /// The engine mid-session: arms nothing, but a nudge still waiting on
    /// the legacy journal waits on the engine instead, since that journal
    /// never advances under protocol 2.
    fn engage_sync_engine_mid_session(&mut self) {
        self.engage_sync_engine();
        let on_journal = self
            .status
            .triage_gate_observation()
            .is_some_and(|gate| matches!(gate.basis, TriageGateBasis::Journal(_)));
        if on_journal {
            let armed_at = self.services.monotonic_now();
            let armed_ms = self.services.utc_now().timestamp_millis();
            self.status
                .arm_triage_gate_on(TriageGateBasis::Engine { armed_ms, armed_at }, armed_at);
        }
    }
```

`runtime/legacy.rs`, `apply`: `LegacyRequest::Stop => { self.stop_puller(); self.stop_watcher(); crate::logging::log("legacy sync services stopped"); }`.

- [ ] **Step 5: Run the focused tests, then the gate**

Run: `cargo test --lib tui::sync_engine::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::receiver_sync_engine::`, `cargo test --lib tui::app_brain::tests::receiver_sync::`, `cargo test --lib tui::receiver::`, then the gate.
Expected: all PASS, clippy clean.

- [ ] **Step 6: Docs**

`docs/features.md`, the "**When the binding changes.**" bullet: replace "One that gains a legacy block starts the legacy watcher, puller and one pull." with "One that gains a legacy block starts the legacy watcher, puller and one pull; one that leaves the legacy engine stops them, and a receiver message waiting for a legacy pull takes the new engine's check instead, or starts on local state when sync was switched off."

`docs/integrations.md`, after the "Auto-sync triggers" table, add:

> **A binding change while a shell is open (M7.6 B2).** A receiver message waiting on the legacy freshness pull when the workspace moves to protocol 2 has that wait dropped; its next freshness tick asks the runner for one check and starts within 3 s, with no error flash. When sync is switched off instead, the wait is dropped and the message starts on local state.

`docs/architecture.md`, append to the text of Task 6: "Leaving the legacy engine stops the watcher and puller (`LegacyRequest::Stop`), drops an armed receiver sync gate (`ReceiverRuntime::disarm_sync_gate`), and moves a daily-triage gate still waiting on the journal to `TriageGateBasis::Engine`."

- [ ] **Step 7: Bump the version and commit**

Subject: `fix(sync): move an open TUI off the legacy engine when the binding changes`. Body: "M7.6 B2, Legacy to Off and Legacy to Engine (spec 3.2; deviation D13). StopLegacy, RouteReceiverToEngine and ReleaseReceiverWait; the triage gate waits on the engine when the journal basis can no longer resolve."

**Risk:** a legacy `brain sync` child already running when the binding moves to protocol 2 finishes its bisync beside the new runner; children spawned after the change route themselves to v2 (spec 1). The watcher and puller are dropped on the UI thread; Task 4's tests pin that the drop returns once the stop is sent.

---

### Task 8: Drain the runner before an open TUI returns to the legacy engine (B2, leaving Engine)

help-me-pick: implement L4 (hours=2 cause=known material=familiar stakes=high verified=yes)

**Backlog:** B2, spec 3.2 rows Engine to Off, Engine to Legacy, Draining, "While draining", owner answer Q1. Deviations D12, D13, D16.

**Files:**
- Modify: `src/tui/sync_engine/{mode,follow,mod}.rs`, `src/tui/state/services/sync_engine.rs`, `src/tui/app_sync.rs`, `src/tui/app_actions/global.rs`, `src/tui/app_brain/receiver/answer_cleanup.rs`
- Test: `mode.rs` (tests), `src/tui/app_brain/tests/{sync_engine,sync_mode,receiver_sync_engine}.rs`
- Docs: `docs/features.md`, `docs/sync-engine.md`, `docs/architecture.md`, `docs/integrations.md`, `docs/decisions.md`

- [ ] **Step 1: Write the failing pure tests**

Append to `mode.rs` tests:

```rust
    #[test]
    fn plan_engine_to_off_stops_the_engine_and_asks_the_runner_to_stop() {
        assert_eq!(
            plan(Routing::Steady(SyncMode::Engine), SyncMode::Off, true, false),
            (
                Routing::Steady(SyncMode::Off),
                vec![Change::StopEngine, Change::AskRunnerToStop]
            )
        );
    }

    #[test]
    fn plan_engine_to_legacy_drains_first() {
        for runner_alive in [true, false] {
            assert_eq!(
                plan(Routing::Steady(SyncMode::Engine), SyncMode::Legacy, runner_alive, false),
                (
                    Routing::Draining { then: SyncMode::Legacy },
                    vec![Change::StopEngine, Change::AskRunnerToStop]
                )
            );
        }
    }

    #[test]
    fn plan_a_drain_waits_while_the_runner_lives_then_starts_its_target() {
        let draining = Routing::Draining { then: SyncMode::Legacy };
        assert_eq!(plan(draining, SyncMode::Legacy, true, false), (draining, Vec::new()));
        assert_eq!(
            plan(draining, SyncMode::Legacy, false, false),
            (
                Routing::Steady(SyncMode::Legacy),
                vec![Change::StartLegacy { startup: false }]
            )
        );
    }

    #[test]
    fn plan_a_new_target_replaces_the_drain_target() {
        let draining = Routing::Draining { then: SyncMode::Legacy };
        assert_eq!(
            plan(draining, SyncMode::Off, true, false),
            (Routing::Draining { then: SyncMode::Off }, Vec::new())
        );
        assert_eq!(
            plan(Routing::Draining { then: SyncMode::Off }, SyncMode::Off, false, false),
            (Routing::Steady(SyncMode::Off), Vec::new())
        );
    }

    #[test]
    fn plan_the_engine_cancels_a_drain() {
        for runner_alive in [true, false] {
            assert_eq!(
                plan(Routing::Draining { then: SyncMode::Legacy }, SyncMode::Engine, runner_alive, false),
                (
                    Routing::Steady(SyncMode::Engine),
                    vec![Change::StartEngine { startup: false }]
                )
            );
        }
    }
```

- [ ] **Step 2: Write the failing app tests**

In `src/tui/app_brain/tests/sync_engine.rs`: add `stops: usize` to `FakeState`, `fn stops(&self) -> usize` on `FakeEngine`, and implement the new trait method on `FakeEngine`:

```rust
    fn ask_stop(&self, _workspace: &WorkspaceContext) -> anyhow::Result<bool> {
        let mut state = self.0.lock().unwrap();
        state.stops += 1;
        Ok(state.status.as_ref().is_some_and(|status| status.runner.is_some()))
    }
```

and a status helper:

```rust
/// An idle status whose runner holds the lock.
pub(super) fn running_status() -> Status {
    let mut status = idle_status();
    status.runner = Some(brain_sync::runner::RunnerInfo {
        pid: 4242,
        started_ms: 1,
        version: "test".to_owned(),
    });
    status
}
```

Append to `sync_mode.rs` (extend its imports with `super::sync_engine::running_status`, `crate::tui::action::GlobalAction` and `crate::tui::modal_state::FlashKind` where not already there):

```rust
#[test]
fn engine_to_legacy_drains_first() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(running_status());

    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1, "the lease is dropped");
    assert_eq!(engine.stops(), 1, "one stop request");
    assert_eq!(app.take_legacy_request(), None, "nothing legacy while the runner lives");
    assert_eq!(
        app.status.sync_status(),
        Some("↻ waiting for the new engine's runner to stop")
    );
    app.execute_global_action(GlobalAction::SyncBrainNow);
    assert!(matches!(
        app.status.flash(),
        Some(FlashKind::Info(text)) if text == "waiting for the new engine's runner to stop"
    ));
    assert_eq!(engine.kinds(), [RequestKind::Discover], "no request while draining");

    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), None, "still draining");
    assert_eq!(engine.stops(), 1, "asked once");

    engine.set_status(idle_status());
    poll(&mut app, &clock);
    assert_eq!(app.take_legacy_request(), Some(LegacyRequest::Start));
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Legacy));
}

#[test]
fn engine_to_off_stops_the_engine_and_starts_nothing() {
    let temporary = tempfile::tempdir().unwrap();
    let (mut app, engine, source, clock) = following_app(&temporary);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    let mut status = running_status();
    status.conflicts = 2;
    engine.set_status(status);
    poll(&mut app, &clock);
    assert!(app.status.persistent_warning().is_some(), "the engine's warning shows");

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);

    assert_eq!(engine.released(), 1);
    assert_eq!(engine.stops(), 1);
    assert_eq!(app.services.sync_routing(), Routing::Steady(SyncMode::Off));
    assert_eq!(app.take_legacy_request(), None);
    assert!(app.status.persistent_warning().is_none(), "D16: the engine's warning goes");
}
```

(If `persistent_warning` also reflects the receiver warning, assert on the sync warning slot through whatever getter `StatusState` offers; the point is the engine's `⚠ 2 sync conflicts` text is gone.)

Append to `receiver_sync_engine.rs`:

```rust
/// While the runner drains, a claimed run starts at once on local state:
/// no legacy pull may start while the runner can still write the tree, and
/// the engine is no longer asked (M7.6 B2).
#[test]
fn a_claimed_run_starts_at_once_while_the_runner_drains() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, source, clock) = super::sync_engine::following_app(&temporary);
    app.receiver.record_intent(true);
    configure_receiver_sync(&app);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(super::sync_engine::running_status());
    source.answer(SyncMode::Legacy);
    poll(&mut app, &clock);
    let (_db, accepted, _transport) = accept(&mut app, "start without waiting");

    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert_eq!(engine.kinds(), [RequestKind::Discover], "only the startup check");
    assert!(clock.launches().is_empty(), "no legacy pull while draining");
    assert!(app.status.flash().is_none());
}

/// A job waiting for the engine's check when sync is switched off starts
/// on local state at its next tick (M7.6 B2).
#[test]
fn a_claimed_run_starts_on_local_state_when_sync_is_switched_off() {
    let temporary = tempfile::tempdir().expect("temporary directory");
    let (mut app, engine, source, clock) = super::sync_engine::following_app(&temporary);
    app.receiver.record_intent(true);
    source.answer(SyncMode::Engine);
    app.start_sync_routing();
    engine.set_status(checked_at(1_000));
    let (_db, accepted, _transport) = accept(&mut app, "wait for the engine");
    app.tick_receiver();
    assert!(launched(&app).is_empty(), "waiting for the check");

    source.answer(SyncMode::Off);
    poll(&mut app, &clock);
    clock.advance(TICK);
    app.tick_receiver();

    assert_eq!(launched(&app), [accepted.job_id()]);
    assert!(app.status.flash().is_none());
}

/// While the runner drains, a finished answer starts no legacy push beside
/// it; the drain's own pull carries the answer's files (deviation D12).
#[test]
fn cleanup_starts_no_sync_while_the_runner_drains() {
    let (_temporary, mut app, _db, _first, _second, _transport) = answer_fixture();
    configure_receiver_sync(&app);
    let clock = TestReceiverSyncRuntime::new();
    app.services
        .replace_receiver_sync_runtime(Box::new(clock.clone()));
    app.services
        .set_sync_routing(Routing::Draining { then: SyncMode::Legacy });
    publish_valid_completion(&app, "answer while draining");

    app.tick_receiver();

    assert!(
        !clock.launches().contains(&crate::sync::args::Direction::Push),
        "{:?}",
        clock.launches()
    );
}
```

Adjust the fixture calls to whatever `answer_fixture` returns and to how `receiver_durable_answer_cleanup.rs` drives a cleanup to its sync step (its test at line 463 checks a `Push` launch the same way); the assertion is the binding part.

- [ ] **Step 3: See them fail**

Run: `cargo test --lib tui::sync_engine::mode::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::receiver_sync_engine::`
Expected: FAIL to compile (`Routing::Draining`, `Change::StopEngine`, `ask_stop`), then, once compiled, on the unchanged routing (lease never released, no `Stop`, a `Push` launch in the cleanup test).

- [ ] **Step 4: Implement the planner**

`mode.rs`: add `Routing::Draining { then: SyncMode }` (doc: "the engine was switched off; the runner was asked to stop, and `then` starts on the first poll whose status shows no runner") and `Change::StopEngine`, `Change::AskRunnerToStop`. Rename `_runner_alive` to `runner_alive`. The final `plan`:

```rust
pub(crate) fn plan(
    from: Routing,
    to: SyncMode,
    runner_alive: bool,
    startup: bool,
) -> (Routing, Vec<Change>) {
    match from {
        Routing::Draining { .. } if to == SyncMode::Engine => (
            Routing::Steady(SyncMode::Engine),
            vec![Change::StartEngine { startup }],
        ),
        Routing::Draining { .. } if runner_alive => (Routing::Draining { then: to }, Vec::new()),
        Routing::Draining { .. } => (Routing::Steady(to), start(to, startup)),
        Routing::Steady(now) if now == to => (from, Vec::new()),
        Routing::Steady(SyncMode::Off) => (Routing::Steady(to), start(to, startup)),
        Routing::Steady(SyncMode::Legacy) => {
            let mut changes = vec![Change::StopLegacy];
            if to == SyncMode::Engine {
                changes.extend([Change::RouteReceiverToEngine, Change::StartEngine { startup }]);
            } else {
                changes.push(Change::ReleaseReceiverWait);
            }
            (Routing::Steady(to), changes)
        }
        Routing::Steady(SyncMode::Engine) => {
            let changes = vec![Change::StopEngine, Change::AskRunnerToStop];
            if to == SyncMode::Legacy {
                (Routing::Draining { then: SyncMode::Legacy }, changes)
            } else {
                (Routing::Steady(SyncMode::Off), changes)
            }
        }
    }
}
```

- [ ] **Step 5: Implement the app side**

`src/tui/sync_engine/mod.rs`: add to `trait SyncEngine`

```rust
    /// Asks the runner to stop and returns at once; whether one was asked.
    fn ask_stop(&self, workspace: &WorkspaceContext) -> Result<bool>;
```

and to `SystemSyncEngine`: `crate::sync::v2::client::ask_stop(workspace)`.

`services/sync_engine.rs`:

```rust
    /// True while the runner drains before the legacy services start.
    #[must_use]
    pub(crate) const fn sync_draining(&self) -> bool {
        matches!(self.sync_engine.routing, Routing::Draining { .. })
    }

    pub(crate) fn ask_sync_runner_to_stop(&self, workspace: &WorkspaceContext) -> Result<bool> {
        self.sync_engine.engine.ask_stop(workspace)
    }
```

`follow.rs` (import `Routing` from `super::mode`): `follow_sync_mode` now polls the status while draining even without a new answer:

```rust
        let routing = self.services.sync_routing();
        let draining = matches!(routing, Routing::Draining { .. });
        let answer = self.services.read_sync_mode(self.context.command());
        let Some(to) = answer.or_else(|| match routing {
            Routing::Draining { then } => Some(then),
            Routing::Steady(_) => None,
        }) else {
            return;
        };
        let runner_alive = draining && self.sync_runner_alive();
        self.route_sync_to_with(to, runner_alive, false);
```

`route_sync_to(to, startup)` becomes a thin call of `route_sync_to_with(to, false, startup)`, which passes `runner_alive` to `plan`. Add:

```rust
    /// Read-only: true unless a status shows no runner. An unreadable
    /// status keeps a drain waiting, never starts legacy services.
    fn sync_runner_alive(&self) -> bool {
        self.services
            .sync_engine_status(self.context.workspace())
            .map_or(true, |status| status.runner.is_some())
    }
```

`apply_sync_changes` gains:

```rust
                Change::StopEngine => {
                    self.release_sync_lease();
                    self.receiver.clear_engine_freshness_request();
                    self.status.set_sync_status(None);
                    self.status.set_sync_warning(None);
                }
                Change::AskRunnerToStop => {
                    let workspace = std::sync::Arc::clone(&self.context.command().workspace);
                    match self.services.ask_sync_runner_to_stop(&workspace) {
                        Ok(true) => crate::logging::log("sync v2: asked the runner to stop"),
                        Ok(false) => crate::logging::log("sync v2: no runner to stop"),
                        Err(error) => crate::logging::log(format!(
                            "sync v2: the stop request could not be recorded: {error:#}"
                        )),
                    }
                }
```

A drain whose stop could not be recorded keeps waiting for the runner's own idle exit (60 s with no frontend); the log says so.

`src/tui/app_sync.rs`:

```rust
/// The footer and the "Sync brain now" flash while the runner drains.
const DRAINING: &str = "waiting for the new engine's runner to stop";
```

In `tick_sync_status`, after `follow_sync_mode()` and before the bound check:

```rust
        if self.services.sync_draining() {
            self.status.set_sync_status(Some(format!("↻ {DRAINING}")));
            return;
        }
```

In `execute_receiver_freshness_effect`, before the bound check:

```rust
        if self.services.sync_draining() {
            crate::logging::log(format!(
                "receiver freshness job={job}: the new engine's runner is stopping; starting on local state"
            ));
            return ReceiverEffectOutcome::Completed;
        }
```

Make `DRAINING` `pub(crate)` and use it in `src/tui/app_actions/global.rs`, `run_sync_now`, before the bound check:

```rust
        if self.services.sync_draining() {
            self.status
                .set_flash(FlashKind::Info(crate::tui::app_sync::DRAINING.to_owned()));
            return;
        }
```

`src/tui/app_brain/receiver/answer_cleanup.rs` (around line 185): `let sync_configured = !engine && !self.services.sync_draining() && SyncConfig::load(...).is_configured();`, and when draining log `receiver answer cleanup job={}: the new engine's runner is stopping; the legacy services' first pull carries the answer`.

- [ ] **Step 6: Run the focused tests, then the gate**

Run: `cargo test --lib tui::sync_engine::`, `cargo test --lib tui::app_brain::tests::sync_mode::`, `cargo test --lib tui::app_brain::tests::sync_engine::`, `cargo test --lib tui::app_brain::tests::receiver_sync_engine::`, `cargo test --lib tui::app_brain::tests::receiver_durable_answer_cleanup::`, `cargo test --lib tui::app_brain::tests::sync_conflicts::`, `cargo test --lib tui::app_brain::tests::sync_protect::`, `cargo test --test sync_never_blocks`, then the gate with the binary `sync_engine` (`follow::`, `never_blocks::`).
Expected: all PASS, clippy clean.

- [ ] **Step 7: Docs**

`docs/features.md`, the "**When the binding changes.**" bullet: append "A workspace switched off or pinned to protocol 1 while the shell is open releases the runner and asks it to stop, without waiting. For a pin, the legacy watcher, puller and one pull start only once the runner is gone, so the two engines never sync the tree at once; meanwhile the footer and \"Sync brain now\" say `waiting for the new engine's runner to stop`, and a receiver message starts at once on local state."

`docs/sync-engine.md`, the "**The TUI follows the binding (M7.6 B2).**" paragraph: append "Leaving the engine drops the frontend lease and enqueues one `Stop` naming the runner (`client::ask_stop`), never waiting; a move to protocol 1 then drains: the legacy services start on the first status poll that shows no runner. Section 7 of the cut-over runbook still asks to quit Brain before a pin; an open TUI is now safe either way."

`docs/architecture.md`, append: "Leaving the engine releases the lease and calls the `SyncEngine`'s `ask_stop` (`v2::client::ask_stop`: one `Stop` request, no wait); a move to `Legacy` goes through `Routing::Draining`, during which `tick_sync_status` reads the status each poll, shows the drain in the footer, `run_sync_now` flashes it, receiver freshness completes on local state and the answer cleanup starts no push, and `StartLegacy` follows the first status without a runner."

`docs/integrations.md`, the paragraph Task 7 added: append "While the runner drains after a pin to protocol 1, a claimed message starts at once on local state, and an answer's files wait for the legacy services' first pull."

`docs/decisions.md`, in "## The TUI follows its workspace's sync binding", append the rows:

```markdown
| Leaving the engine for the legacy services drains first: the runner is asked to stop, and the watcher and puller start on the first poll whose status shows no runner (owner answer Q1) | The runner may still install files while a legacy bisync lists the tree, the side-by-side case the runbook forbids. `stop_runner` would wait up to its timeout on the UI thread; a request plus a polled read-only status waits for nothing. A status that cannot be read keeps the drain waiting rather than risk two engines. |
| While draining, a receiver message starts on local state and an answer starts no push | Both would otherwise start legacy work beside the stopping runner. The drain's first pull is a bisync, so the answer's files still go up. |
```

- [ ] **Step 8: Bump the version and commit**

Subject: `fix(sync): drain the runner before an open TUI returns to the legacy engine`. Body: "M7.6 B2, Engine to Off and Engine to Legacy (spec 3.2, owner answer Q1; deviations D12, D13, D16). StopEngine, AskRunnerToStop through v2::client::ask_stop, Routing::Draining polled through the read-only status; the footer, Sync brain now, receiver freshness and the answer cleanup wait for nothing while draining."

**Risk:** high: this is the two-engines boundary. Legacy services start only from `plan` with `runner_alive` false, which only a readable status without a runner gives; every drain test holds the runner in the fake status first. A runner that never exits (another frontend holding it) keeps the drain and the footer line; that is visible, never silent, and the runbook's quit-first step avoids it.

---

### Task 9: Verify the whole spec and record it

help-me-pick: implement L4 (hours=1.5 cause=known material=familiar stakes=high verified=yes)

**Backlog:** closes B2 and B3 (spec 5 gate).

**Files:**
- Modify: `docs/superpowers/plans/2026-11-18-sync-engine-progress.md`, `docs/superpowers/specs/2026-12-02-sync-engine-m7-6-cutover-protocol-design.md` (status line, section 8)

- [ ] **Step 1: Full suite**

Run: `cargo test --release --workspace --no-fail-fast`
Expected: PASS. Known load flakes (progress file backlog): `join::join_with_different_task_fields_keeps_both`, `never_blocks::opening_the_tui_starts_a_genesis_while_its_agent_stays_usable`, `commands::repair_reuploads_an_object_that_went_missing`, `migration::genesis_of_a_legacy_synced_mac_uploads_nothing`, `setup_serializes_identical_after_images_across_rollback_ownership`, `agent::registry claude_compatibility_rejects_malformed_version_output`, `agent::pi::probe output_from_some_other_program_is_not_a_pi_version`, `server_lifecycle process::elected_starter_exit_after_token_removal_retries_within_original_deadline`. Rerun each failure alone three times and record the results. Any other failure is a defect: stop and fix it through the task that introduced it.

- [ ] **Step 2: Lint**

Run: `cargo clippy --release --workspace --all-targets -- -D warnings`
Expected: clean.

- [ ] **Step 3: The guards and the new system tests, alone**

Run, one after another: `cargo test --release --test sync_never_blocks`, `cargo test --release --test sync_engine never_blocks::`, `cargo test --release --test sync_engine follow::`, `cargo test --release --test sync_engine rollback_repeat::`, `cargo test --release --test sync_engine rollback::`, `cargo test --release --test startup_migration sync_engine::`.
Expected: all PASS. No engine-crate code changed, so the simulation soak and the scale harness are not rerun (say so in the record).

- [ ] **Step 4: Confirm the docs**

Run: `grep -n 'first-ever\|immutably, unless\|unchanged copy genesis keeps\|bound flag' docs/*.md docs/superpowers/plans/2026-11-18-sync-engine.md`
Expected: no stale description of the old copy rule or the launch-time bound flag (the decisions entry's history sentence may say "first manifest Brain ever saved").
Run: `git diff <commit before Task 1>..HEAD -U0 -- docs src tests | grep '^+' | grep -c $'\xe2\x80\x94'`
Expected: `0`.
Run: `cmp docs/sync-engine-cutover.md "$HOME/Library/Mobile Documents/com~apple~CloudDocs/Downloads/brain_sync-engine/sync-engine-cutover/sync-engine-cutover.md"`
Expected: no output (Task 3's PDF regeneration is current). If it differs, repeat Task 3 Step 7 and tell the owner.

- [ ] **Step 5: Record the result**

Progress file, section "## M7.6 Pre-cut-over fixes": add `| B3 | <shas of Tasks 1 to 3> | down restores only the minimum, copies refreshed per raise, runbook and PDF |` and `| B2 | <shas of Tasks 4 to 8> | TUI follows the binding: 500 ms re-read, one planner, drain before legacy |`, then one "Cut-over gate:" line with Steps 1 to 3's results. In "## Backlog", on the line "M7.4 review Minor: ...", mark "M2 TUI picks v1/v2 once at launch" and "M3 a second rollback restores the first-ever manifest" as `DONE (M7.6)`. Add one backlog line: "M7.6 B2: a legacy bisync child already running when the binding moves to protocol 2 finishes beside the new runner (found in M7.6 planning)".

Spec: change "**Status:** Draft for the owner's approval." to "**Status:** Approved by the owner on 2026-12-02 (Q1 yes, Q2 refuse); implemented in M7.6 (plan deviations D1 to D16)." and add an "Answer" column to section 8 with "Yes" for Q1 and "Refuse" for Q2.

- [ ] **Step 6: Bump the version and commit**

Subject: `fix(sync): record the M7.6 cut-over verification`. Body: "Closes backlog B2 and B3. Full suite, clippy and the new system tests' results in the progress file."

**Risk:** load flakes in the full suite can hide a real failure; each failure is rerun alone and only the listed flakes are accepted.

---

## Final review

help-me-pick: bug-hunting-and-code-review L4 (hours=3 cause=known material=unfamiliar stakes=high verified=no)

After Task 9, review every commit of this plan from its base (the commit before Task 1; `9f53cab4` at plan time if nothing else landed) against the spec, with the master plan's milestone review template (section 2.4: product defects only, one fix round, repeated only after a Critical finding). Focus: `down` never writing an unraised manifest and never lowering one a newer Brain raised beside a saved copy (D2's no-copy rule included); C21 on a first raise and the store-first order of a re-raise; a stale kept copy never replacing a saved one; the two-engines boundary (no legacy start while a status shows a runner, an unreadable status, a drain cancelled by the engine); a registry error never switching sync off; nothing on the UI thread that waits (the drop of the legacy handles, `ask_stop`); the receiver gate and the triage gate across every transition. Findings return through the task that owns the code; rerun Task 9's Steps 1 to 3 after the fix round.

## Spec coverage

| Spec item | Task |
| --- | --- |
| 1 B3 problem: second rollback, second Mac's `down` | 2 (copies), 1 (`down` rule) |
| 2.1 meaning of the copies | 2 |
| 2.2 `ensure_raised` steps 1 to 7, crash table, `refresh_in_store` / `save_if_absent` | 2 |
| 2.3 `decide` and every row, the info line, byte-exact write, validated target | 1 |
| 2.4 state written by older builds (no data step, runbook version line) | 2 (decision row), 3 (version line) |
| 2.5 migration framing | 1 and 2 (D1) |
| 2.6 runbook sections 1, 6, new subsection, 7 unchanged, verification row; PDF | 3 |
| 2.7 contracts: store key "written once" becomes "by the Mac that raises" | 2 |
| 1 B2 problem: legacy or off to protocol 2; protocol 2 to legacy or off | 6, 7 (to the engine); 8 (away from it) |
| 3.1 `SyncMode`, `Routing`, `Change`, `plan`; `sync_engine_bound` from the routing; the 500 ms re-check; no answer on an unreadable registry | 5, 6 |
| 3.2 transitions: Off rows | 5, 6 |
| 3.2 transitions: Legacy rows, receiver hand-over, triage re-base | 7 |
| 3.2 transitions: Engine rows, Draining, `AskRunnerToStop`, "While draining" | 4, 8 |
| 3.2 `StartLegacy` / `StopLegacy` applied by `TuiRuntime`, handle drop pinned | 4, 5, 6, 7 |
| 3.2 startup through the same planner | 5 |
| 3.3 CLI and palette parity: not triggered | no task (no palette or key change) |
| 4 invariants | guarded by `sync_never_blocks`, the never-blocks system tests, the C21 order test, the drain tests |
| 5 tests, B3 | 1, 2 |
| 5 tests, B2 | 4, 5, 6, 7, 8 |
| 6 docs impact | each task's Docs step; 9 confirms |
| 8 Q1 (TUI drains and starts legacy itself), Q2 (refuse above the engine) | 8, 1 |
