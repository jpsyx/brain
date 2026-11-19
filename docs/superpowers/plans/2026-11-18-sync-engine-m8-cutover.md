# Sync Engine M8: Cut-over and Retirement Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Both of the owner's Macs run the new engine. After a clean period the legacy engine and everything that existed only to serve it are deleted.

**Architecture:** Two parts separated in time. Part A is the cut-over, led by the owner with the runbook. Part B is the retirement, ordinary development on a new branch once the owner says the clean period is over.

**Tech Stack:** `install.sh`, the runbook, `wt`.

**Budget:** 6 h of agent work: 1 h for part A, 5 h for part B. **Gate:** see the end of each part.

Nothing in this milestone starts without the owner's explicit request. Merging and pushing each need their own explicit authorization.

---

## Part A: Cut-over

### M8.1: Merge and cut over

**Kind:** controller and owner. No implementer unless a problem appears.

- [ ] **Step 1: Confirm readiness.** The M7 gate passed. Read its progress entry to the owner in one paragraph.
- [ ] **Step 2: Ask for authorization** to merge `feat/sync-engine` into `main` and to push. Name both actions. Wait.
- [ ] **Step 3: Merge.** Merge `main` into the branch first if it moved and run `cargo test --release --workspace` and the Clippy gate. Then merge into `main` and push, as authorized.
- [ ] **Step 4: The owner follows `docs/sync-engine-cutover.md`** sections 1 to 5 on both Macs. The controller stays available: for each problem the owner reports, reproduce it in the system test harness, fix it on a `fix/` branch with a test, and hand back a new install.
- [ ] **Step 5: Record the outcome** in the progress file: the date each Mac cut over, genesis duration, files copied and uploaded, join summary. Numbers only.
- [ ] **Step 6: Branch cleanup,** as the owner's rules require once work is merged: verify the merge, remove the `feat/sync-engine` worktree and branch with `wt rm`, and trash the `brain_sync-engine` folder in the owner's downloads directory. Keep the worktree's `.env` by moving it to the main checkout first, where it is already ignored.

**Gate for part A:**

- [ ] Both Macs report protocol 2, no pending paths and no unexplained conflicts in `brain sync status`.
- [ ] A note edited on one Mac reached the other.
- [ ] The owner confirms.

---

## Part B: Retirement

Starts when the owner says the clean period is over. New worktree: `cd "$(wt new refactor retire-legacy-sync)"`, after loading the `using-wt` skill.

Every unit follows the five steps stated at the top of the M1 plan.

### M8.2: Find everything that only served the legacy engine

**Kind:** ordinary. **Unit review:** no.

Produce the deletion list before deleting, so the next unit is mechanical where it can be.

- [ ] **Step 1:** For each module under `src/sync/` other than `v2`, list its callers outside itself with `grep`. Sort each into: deleted, kept because v2 uses it, or kept for the rollback path.
- [ ] **Step 2:** Write the list into the progress file under "M8 retirement list". The expected result:

| Kept | Why |
| --- | --- |
| `sync/config.rs`, `sync/remote.rs` | The `sync` block and the remote for the daemon |
| `sync/identity/` | Workspace manifest, claims and adoption used by setup |
| `sync/setup/` | Credential and identity stages |
| `sync/csv_merge/` | Domain rules the table adapter calls |
| `sync/counters.rs` (`reconcile_counter_value` only) | The counter floor |
| `sync/skill_outputs.rs` (`DIRECTORIES`, `is_skill_output` only) | Excludes |
| `sync/conflicts/` (name parsing only) | Legacy copy cleanup for a Mac that migrates late |
| `startup_migration/sync_engine.rs` including `down` | Rollback stays possible while the legacy files are in the bucket |

| Deleted | Notes |
| --- | --- |
| `sync/{args,check,check_access,command,csv_sync,current,follow,freshness,journal,lock,periodic,progress,run,trigger,verify,watch}` and their directories | Move `EXCLUDES` into `sync/v2/config.rs` first |
| `sync::skill_outputs::{reconcile_baselines, preview_baselines}` | Bisync listings |
| `v2::Protocol::Legacy` and every `match` arm for it | A block whose `protocol` is not 2 gets a clear error |
| `v2::quiet`, `InstallIdentity::{acquire_sync, sync_active, receive_phase, clear_receive}` and their call sites | The eight sites of M5.6 |
| `skills::reconcile::after_receive`'s receive-phase handling, `Journal` receive rows, `startup_migration/receive.rs`, `skill_refresh/recovery.rs`'s receive branch | |
| `AgentError::{WorkspaceSyncBusy, WorkspaceSyncInterrupted}`, their mapping in `agent/frontend.rs`, the messages in `tui/app_manual_session/launch.rs`, the deferred skill-start queue in `tui/app_skill_session/lifecycle.rs` and `state/brain/pending_skills.rs` | |
| The receiver gate: `tui/receiver/runtime/sync.rs`, the legacy branch of `execute_receiver_sync_freshness_effect`, the "re-syncing" reply in `server/reply/receipt.rs` | |
| The legacy branches in `tui/runtime/builder.rs`, `tui/app_sync.rs`, `tui/app_actions/global.rs`, the log-tail overlay | |
| `migration::run_legacy_migration_sync` and the legacy branch of `with_activation_lock` | Review `brain workspace migrate` end to end, as Appendix B of the design requires |
| Tests: `tests/sync_local*`, `tests/sync_repro*`, `tests/sync_trigger_workspace.rs`, `tests/watch_local*`, legacy cases in `tests/sync_cli.rs` | |
| Guards that pin legacy shapes: the `src/sync/command/mod.rs`, `sync_counters` and `sync_csvs` rows in `tests/triage_habits_config_sections/module_structure.rs` | Replace each with the v2 fact it protected, or remove it |

- [ ] **Step 3:** Commit the progress file only: `docs(sync): list what the legacy engine retirement removes`

---

### M8.3: Delete the legacy engine

**Kind:** ordinary. **Unit review:** yes (large deletion touching agent launch, the receiver and locking).

**Rules:**
- Delete in the order of the list, compiling between groups.
- No behavior of a v2 workspace changes. The system tests of M5 and M6 are the proof and must pass untouched, apart from removing the "legacy workspace still behaves as before" cases.
- The guard test `tests/sync_never_blocks.rs` changes: its allow-list is emptied, and it now also fails if `src/` contains `sync::lock`, `acquire_sync`, `receive_phase`, `WorkspaceSyncBusy` or `is syncing. Wait`.
- `Cargo.toml`: remove dependencies nothing uses any more, and correct the `notify` comment, which still describes the poll watcher.
- Docs, in the same commits: remove the sections M7.2 marked legacy-only from `docs/features.md`, `docs/integrations.md`, `docs/data-model.md`, `docs/config.md` and `docs/architecture.md`. In `docs/decisions.md` keep the superseded entries and add one entry recording the retirement and its version.
- The bundled skills drop their legacy branch.

**Tests:**

| Test | Asserts |
| --- | --- |
| `tests/sync_never_blocks.rs` | The stricter scan passes |
| `v2::tests::a_block_without_protocol_2_is_a_clear_error` | Names `brain sync setup -w <workspace>` |
| All of `tests/sync_engine.rs` | Pass |
| `cargo test --release --workspace` | Passes |

**Commits:** one per group, for example `refactor(sync): remove the bisync transport`, `refactor(sync): remove the workspace sync lock`, `refactor(sync): remove the receiver sync gate`.

---

### M8.4: Command to delete the legacy files from the bucket

**Kind:** ordinary. **Unit review:** yes (irreversible deletion of remote data).

**Files:**
- Create: `src/sync/v2/command/retire_legacy.rs`
- Modify: `src/cli/sync.rs`, `crates/brain-sync/src/remote/mod.rs` and `daemon/` (`start_delete_legacy(keep: &[String])`), `docs/features.md`, `docs/sync-engine-cutover.md`

**Rules:**
- `brain sync retire-legacy-remote -w <workspace> [--yes]`.
- It refuses unless a `brain sync repair` passed within the last 24 hours with nothing missing.
- Without `--yes` it prints how many files and bytes it would delete and what it keeps: everything under `brain-sync-v2/` and under `.config/`. On a terminal it then asks the user to type the workspace name. Without a terminal and without `--yes` it deletes nothing.
- It deletes through the daemon as a job, with B2 hard delete on, so the storage is freed. It narrates progress.
- It says plainly that after it runs, a downgrade can no longer return to the legacy engine.
- It never touches `brain-sync-v2/`.

**Tests:**

| Test | Asserts |
| --- | --- |
| `retire_refuses_without_a_recent_clean_repair` | |
| `retire_without_yes_and_without_a_terminal_deletes_nothing` | |
| `retire_deletes_the_legacy_tree_and_keeps_the_store` | On the alias remote: the store's keys and bytes are unchanged, and both Macs still sync |
| `crates/brain-sync/tests/genesis.rs::delete_legacy_keeps_the_named_prefixes` | On `MemoryRemote` |

**Commit:** `feat(sync): add an explicit command to delete the legacy remote files`

---

**Gate for part B:**

- [ ] `cargo test --release --workspace` passes, with rclone installed.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] `grep -rn "bisync" src/` finds nothing.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
- [ ] Stop. Merging and pushing wait for the owner's explicit request. So does running `retire-legacy-remote` on the real bucket, which only the owner does.
