# Sync Engine M6: Migration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Installing this version moves a legacy-synced workspace to the new store on its own: the first Mac builds the store without uploading bytes the bucket already holds, the second Mac joins with no conflicts and no downloads, and a downgrade returns both Macs to the legacy engine with nothing lost.

**Architecture:** A startup migration binds each sync-configured workspace to protocol 2 offline. The heavy work is ordinary runner work: the first runner sees no `format.json` beside a legacy tree and runs genesis, a later runner sees `format.json` and joins. Genesis copies matching legacy objects server-side into `objects/`. The legacy tree is never modified apart from its manifest's minimum version.

**Tech Stack:** Brain's startup migration framework, the rclone daemon's server-side copy, sha1.

**Budget:** 9 h. **Gate:** see the end of this file.

Every unit follows the five steps stated at the top of the M1 plan. From this milestone on, section 2.9 of the master plan is critical: the built binary now migrates every sync-configured workspace it can see. Never run it with the real home directory.

M6.1's commit bumps the minor version. That version is `SYNC_ENGINE_VERSION`.

---

### M6.1: Binding migration and installer coordination

**Kind:** ordinary. **Unit review:** yes (migration `up` and `down`, installer). **Design:** 5 (binding, `up`, `down`), 4.7 (installer), clarification C9.

**Files:**
- Create: `src/startup_migration/sync_engine.rs`, `tests/startup_migration/sync_engine.rs`, `tests/sync_engine/migration.rs`
- Modify: `src/startup_migration/mod.rs` (module, `SYNC_ENGINE_VERSION`, the `MIGRATIONS` array and its length, `run_installer`), `src/startup_migration/skill_refresh.rs` (before its exclusive guard), `src/workspace/manifest.rs`
- Docs: `docs/architecture.md` (`startup_migration/`), `docs/features.md` ("Migrating a machine to sync"), `docs/config.md`, `docs/decisions.md` (new entry: one-owner cut-over with rollback, no mixed-version operation)

**Port from:** `git show ec0489f7:src/workspace/manifest.rs` for the minimum-version setter on `WorkspaceManifest`. Nothing else from that commit.

**Rules:**
- **`up(home)`**, offline and idempotent: for each registered workspace whose `sync` block is enabled and complete and has no `protocol` key, set `protocol = 2` and `v2_path = "brain-sync-v2"` through the registry transaction. A block that already has a `protocol` key, of any value, is left alone. `protocol = 1` is therefore a way to stay on the legacy engine by hand.
- `up` also makes sure `sync.exclude` contains `/<v2_path>/**`, for every sync-configured workspace whatever its `protocol` (clarification C21). The store lives inside the legacy sync root, and this is what keeps any legacy sync, by any version, from treating it as files. `down` does not remove it.
- **`down(home)`**, for each workspace with `protocol = 2`:
  1. Stop its runner with `brain_sync::client::stop_runner`.
  2. Read `legacy-manifest.json` from the v2 store. If it exists, write it back to `.config/workspace.json` at the legacy root, unless the remote manifest already equals it.
  3. Remove `protocol` and `v2_path` from the block.

  If step 2 cannot reach the remote, `down` fails with a message that the downgrade needs the network to restore the remote workspace manifest, and changes nothing for that workspace. The local v2 state directory is kept.

  As built after the milestone review: each workspace returns on its own, so one that fails stays bound while the others return, and the error names each with its reason and how to go on. Before step 3, `down` records the store's path in `<state_dir>/store-path`, and `up` binds a block with no `v2_path` to it. A workspace with no saved copy whose legacy root holds nothing but `.config/` and the store (set up under the new engine) is unbound with its remote untouched.
- **Installer.** `run_installer`, and the skills refresh route, first stop the runner of every registered workspace that has a `sync-v2` state directory, then take `invocation::Guard::exclusive()`. A runner holds the shared invocation lock like every ordinary process, so without this an install would be refused.
- `WorkspaceManifest` gains `with_minimum_brain_version(&self, version: &str) -> Result<Self, ManifestError>` (as ported: refuses a malformed version and one lower than the current minimum) and an accessor. Validation is unchanged.

**Tests:**

| Test | Asserts |
| --- | --- |
| `startup_migration::sync_engine::up_binds_only_complete_sync_blocks` | A workspace without sync, with sync disabled, and with an incomplete block are untouched |
| `...::up_is_idempotent_and_keeps_other_keys` | |
| `...::up_adds_the_store_exclude_exactly_once` | Also for a workspace pinned to `protocol = 1`. `down` leaves it. |
| `...::up_leaves_an_explicit_protocol_alone` | Including `protocol = 1` |
| `...::down_removes_the_binding_and_keeps_the_v2_state` | |
| `...::down_restores_the_saved_manifest` | With a fake rclone that records its invocations |
| `...::down_fails_cleanly_when_the_remote_is_unreachable` | The block still has `protocol = 2` |
| `...::down_makes_no_remote_write_when_nothing_was_saved` | |
| `sync_engine::migration::the_installer_route_stops_a_live_runner` | Start a runner with a task command. `brain __migrate --from-version <this> --to-version <this>` succeeds and no process holds the election lock afterwards. |
| `sync_engine::migration::an_ordinary_start_binds_a_legacy_workspace` | A legacy-configured Mac: after any command, the record has `protocol = 2` |
| `manifest::tests::raising_the_minimum_refuses_an_older_version` | `check_remote_manifest_identity` with the raised manifest and an older version string refuses |

**Commit:** `feat(sync): bind workspaces to the new engine at startup`

---

### M6.2: Genesis with server-side reuse

**Kind:** ordinary. **Unit review:** yes (migration of user data). **Design:** 5 (first runner on the first Mac), D6, Appendix C (server-side copy).

**Files:**
- Create: `crates/brain-sync/src/genesis.rs`, `crates/brain-sync/tests/genesis.rs`, `src/sync/v2/migrate/{mod,genesis,report}.rs`
- Modify: `crates/brain-sync/Cargo.toml` (`sha1 = "0.10"`), `crates/brain-sync/src/config.rs` (`EngineConfig::legacy_reuse`), `crates/brain-sync/src/ledger/schema.rs` (step 11, written as step 5 before M2 to M5 added steps: `blobs.sha1`, table `legacy_objects(path PRIMARY KEY, size, sha1, mod_time_ms)`), `crates/brain-sync/src/capture/stage.rs`, `crates/brain-sync/src/publish/mod.rs`, `crates/brain-sync/src/remote/mod.rs` and `daemon/` (`list_legacy`, `stat_legacy`, `start_copy_from_legacy`, `start_get_legacy`, `start_put_legacy`; `stat_legacy` was added for the mode choice), `crates/brain-sync/src/testing/memory.rs` (a legacy namespace), `src/sync/v2/runner.rs`, `src/sync/v2/status.rs`
- Docs: `docs/sync-engine.md` ("Migration"), `docs/features.md`

**Rules.**

*Which mode.* At the start of a runner's life, for a ledger that has never completed a discover:

| `format.json` | Legacy tree | Mode |
| --- | --- | --- |
| absent | holds a workspace manifest | Genesis |
| absent | empty or absent | Fresh store. The engine creates `format.json`. |
| present | any | Join (M6.3) |

*Genesis, Brain's part* (`v2::migrate::genesis`), before the engine's first pass. Each step is skipped when already done:
1. Clean up legacy conflict copies (M6.4).
2. Fetch the legacy remote manifest and keep an unchanged copy at `<state_dir>/legacy-manifest.json` (M6.1's `down` falls back to it when the store has none).
3. Write the legacy remote manifest back with `minimum_brain_version` raised to `SYNC_ENGINE_VERSION`. A Mac on an older version now refuses to sync. Nothing has been written under the store's prefix yet, so no legacy sync can ever see a half-built store.
4. Store the kept copy as `legacy-manifest.json` in the v2 root, immutably.
5. Open the engine with `legacy_reuse` on.

If the remote manifest already carries the raised minimum when step 2 runs, an earlier attempt got that far: use the copy in the state directory, or else the store's `legacy-manifest.json` (copied back into the state directory). With neither, a legacy tree holding nothing outside `.config/` is a new setup: nothing is kept or saved and the store is built as a fresh one, without legacy reuse; a populated tree fails with a clear message (corrected in M6.2 and its unit review: `brain sync setup` writes a manifest with its own version, at or above `SYNC_ENGINE_VERSION`, into an empty bucket before the first runner starts, so failing here failed every new setup; an older Brain refuses such a manifest already, and `down` refuses when no copy exists).

*Every runner start* (M6.2 unit review), whatever the mode: raise the legacy remote manifest to `SYNC_ENGINE_VERSION` when it is lower (steps 2 to 4 above, the store's copy saved only when the store has none), before the engine opens. This is also Join's raise (M6.3). A resumed genesis that had to raise it again drops its legacy listing so the engine lists again. On an established store a failure is logged and the runner goes on.

*Genesis, the engine's part.*
1. `format.json` is created by the ordinary store check.
2. Capture runs as usual and, with `legacy_reuse` on, computes SHA-1 in the same streaming pass and stores it on the blob row.
3. Before the first placement: `list_legacy()` once, stored in `legacy_objects`.
4. For each blob that is not remote, look up the legacy entry at a path that holds that blob. It matches when the sizes are equal and:
   - the entry has a SHA-1 and it equals the blob's, or
   - the entry has no SHA-1 and its modification time equals the local file's, to the millisecond.

   A match starts `start_copy_from_legacy` in the small or large slot by size. No match uploads as usual. A failed copy falls back to an upload.
5. Tables have no blobs, so their revisions are placed first. Small files follow in batches. Large files run in their own slot. Notes and tasks are in the store within minutes.
6. When the outbox is empty, set `meta.genesis = done`, drop `legacy_objects`, and turn `legacy_reuse` off.

A crash at any step resumes: blob rows already remote are skipped and the listing is kept.

*Report.* `<state_dir>/migration-report.json`, updated as the work advances: mode, files and bytes total, copied server-side by hash, copied by time, uploaded, pending by kind, start and end times. `brain sync status` shows one line from it while the migration runs and a summary once it is done.

*The legacy tree.* Nothing under the legacy root is written or deleted, apart from `.config/workspace.json` in step 3.

**Tests:**

| Test | Asserts |
| --- | --- |
| `crates/brain-sync/tests/genesis.rs::identical_legacy_files_are_copied_not_uploaded` | On `MemoryRemote`: 50 files, 50 copies, 0 object puts |
| `...::a_file_that_differs_from_its_legacy_copy_is_uploaded` | |
| `...::an_entry_without_a_hash_matches_by_size_and_time` | And a different time uploads |
| `...::a_failed_copy_falls_back_to_an_upload` | |
| `...::tables_and_small_files_publish_while_a_large_copy_is_held` | |
| `...::genesis_resumes_after_a_crash_without_repeating_copies` | Crash after half the copies: the second run copies only the rest |
| `...::the_legacy_namespace_is_not_modified` | Its keys and bytes are unchanged |
| `sync_engine::migration::genesis_of_a_legacy_synced_mac_uploads_nothing` | Through the binary: a fixture whose remote directory mirrors the workspace with equal modification times. The report says uploaded 0. A third Mac that joins an empty directory ends with an identical tree. |
| `sync_engine::migration::genesis_saves_and_raises_the_legacy_manifest` | `legacy-manifest.json` equals the original. The legacy manifest's minimum is `SYNC_ENGINE_VERSION`. |
| `sync_engine::migration::genesis_survives_a_killed_runner` | Kill the runner mid-way, run any command, the store completes |
| `sync_engine::migration::status_shows_migration_progress` | |

**Commit:** `feat(sync): build the new store from the legacy bucket without re-uploading`

---

### M6.3: Join

**Kind:** ordinary. **Unit review:** no. **Design:** 5 (first runner on the second Mac), Appendix C (join on identical trees).

**Files:**
- Modify: `src/sync/v2/migrate/{mod,report}.rs`, `tests/sync_engine/migration.rs`
- As built: the engine records what a join found (`crates/brain-sync/src/join/`, `ledger/join.rs`, schema step 12, `tests/join_report.rs`); `report.rs` became `report/{mod,line,reporter,tests}.rs`; `migrate/legacy_copies.rs` holds the no-op `tidy` seam that M6.4 fills, called by genesis and join; the binary tests are in `tests/sync_engine/join.rs`.

**Rules:**
- Join is the engine's first-contact rule from M1.6: the first discover completes before the first capture, and capture adopts a local file whose bytes equal the remote winner.
- Join also raises the legacy remote manifest's minimum to `SYNC_ENGINE_VERSION` when it is lower, after keeping an unchanged copy at `<state_dir>/legacy-manifest.json` and in the store when the store has none (found in the M6.1 review). Done since the M6.2 unit review by `migrate::manifest::ensure_raised`, which every runner start runs. After a rollback the store remains, so upgrading again is a join, and nothing else would raise the manifest again.
- Before that first pass Brain runs the conflict-copy cleanup of M6.4 (`legacy_copies::tidy`, a no-op seam until M6.4). It changes nothing in the remote.
- A path that exists remotely and not locally is installed. It is never treated as a deletion, because nothing was ever on disk for it in this ledger.
- The report records: adopted, installed, published as new, and differing. For each differing path it records which side was newer. `brain sync status` shows the summary and points at `brain sync conflicts -w <workspace>` when any differ.
- As built: the engine notes each path a join sees first (contract 5.4 step 12, 5.8 `join`), since only it knows whether a file was adopted or installed. A table counts as one path: differing when any cell differs from the store's winner, newer locally only when every such local cell wins. The join starts just before first contact is recorded (no genesis, a revision of another replica known) and is done at the end of the first quiet step after a whole-root capture. `migrate::prepare` returns `Prepared { legacy_reuse, report }`; the runner starts its reporter only when `report` is set (a genesis, a join, or a join a stopped runner left unfinished).
- As built, after the milestone review, "keeps both" in the last test: a joining table is merged against the legacy engine's CSV baseline (`EngineConfig::join_base`, staged by `migrate/join_base.rs`), so each Mac's edit of a different field survives in the converged table on both Macs, with no conflict. Without a baseline every differing cell is an edit and the newer table wins.
- A task row that exists only on the joining Mac is published as new. If that task had been deleted on the first Mac and the deletion never reached this Mac through the legacy engine, it comes back. The runbook's first section prevents this by syncing both Macs with the legacy engine first. The report counts the rows that existed only locally so the owner can check.

**Tests** (through the binary, after a genesis on Mac A):

| Test | Asserts |
| --- | --- |
| `join_of_an_identical_mac_adopts_everything` | Report: all adopted, 0 installed, 0 differing. No conflicts. |
| `join_with_a_newer_local_file_publishes_it` | Mac A receives it. The older version is restorable on both. |
| `join_with_an_older_local_file_takes_the_remote` | The local version is restorable on both |
| `join_with_a_local_only_file_publishes_it` | |
| `join_with_a_missing_local_file_installs_it` | And Mac A keeps its copy |
| `join_with_different_task_fields_keeps_both` | Each Mac had changed a different field of one task since the last legacy sync |

**Commit:** `feat(sync): join an existing store by adopting identical files`

---

### M6.4: Legacy conflict copies

**Kind:** ordinary. **Unit review:** no. **Design:** 5 (legacy conflict copies).

**Files:**
- Create: `src/sync/v2/migrate/legacy_copies.rs`
- Modify: `src/sync/v2/migrate/{mod,report}.rs`

**Rules:**
- Find legacy conflict copies with the existing functions in `src/sync/conflicts/` (`list_conflicts`, `parse_conflict_name`, `copies_for_original`), which know both the friendly `name (conflict <host> <date>).ext` form and the `__brainconflict__` marker form.
- A copy whose original exists and is byte-identical, compared by streaming both files, is deleted.
- Every other copy is kept as an ordinary file and listed in the report. Under v2 those names are no longer excluded, so they sync like any file.
- The cleanup runs once per ledger, before the first capture, and records that it ran.
- As built: one walk that follows no symlink, recognizing a copy by `parse_conflict_name` or `marker_original` (`list_conflicts` knows only the friendly form and also lists directories and links; `copies_for_original` needs the original first). Only a regular file is a copy, and only a regular file is an original. Each file is opened and checked to be the file its `lstat` saw. A kept copy is noted `differs`, `no_original` or `unreadable` (it or its original could not be read, or it could not be removed). The record is `<state_dir>/legacy-copies.json` (`removed`, `kept`); the reporter copies it into the report as `legacy_copies`, and `brain sync status` adds a counts-only line under the `Migration` row (`report::copies`). Tests: `legacy_copies/tests.rs`, `migrate::tests::a_genesis_and_a_join_tidy_legacy_copies_first`, and the report and status lines.

**Tests:**

| Test | Asserts |
| --- | --- |
| `an_identical_copy_is_removed_and_its_original_kept` | Both naming forms |
| `a_differing_copy_is_kept_and_reported` | |
| `a_copy_without_an_original_is_kept_and_reported` | |
| `the_cleanup_runs_once` | A copy created later is not touched |
| `sync_engine::migration::differing_copies_reach_the_other_mac_as_files` | |

**Commit:** `feat(sync): tidy legacy conflict copies before migrating`

---

### M6.5: Rollback proof

**Kind:** ordinary. **Unit review:** no. **Design:** 5 (`down`), 1 (migration criterion).

**Files:**
- Modify: `tests/sync_engine/migration.rs`, `tests/sync_engine/support.rs`

**Rules:** tests only. The alias shim serves the legacy engine too, because it rewrites the `BRAIN` remote for every rclone invocation. `support.rs` gains `World::legacy_mac(name)`, a Mac with a complete legacy `sync` block and no `protocol` key, and a helper that runs the migration route: `brain __migrate --from-version <from> --to-version <to>`.

As built: the tests are in `tests/sync_engine/rollback.rs` (`migration.rs` was near 400 lines), and the registry helpers moved from `support.rs` to `tests/sync_engine/registry.rs`, re-exported. The older Brain a downgrade returns to ignores `protocol`, but this binary binds a block without it at startup, so each legacy command pins `protocol = 1` for its own run and removes it afterwards; between commands the record has no `protocol`. The legacy Macs start from the M6.2 mirror fixture (`legacy_synced`), then each runs real legacy syncs (A, B, A) so both hold a bisync baseline. Upgrades and downgrades go through `World::migrate` (`0.111.0` to this version and back). The old-version test validates the raised remote manifest with `check_remote_manifest_identity` as `0.111.0`, the legacy engine's gate, since this binary cannot run as an older version.

**Tests:**

| Test | Scenario |
| --- | --- |
| `down_returns_both_macs_to_legacy_with_nothing_lost` | Two legacy Macs sync with the legacy engine. Both upgrade: A runs genesis, B joins. Each edits a note and a task under v2 and they converge. Both run `down`. The registry records have no `protocol`, and the remote manifest is the original. Then legacy `brain sync` on A and on B succeeds, both trees are equal, and they hold every v2-era edit. |
| `a_legacy_sync_after_rollback_never_touches_the_store` | In the scenario above: neither workspace gains a `brain-sync-v2` directory, and the store's keys and bytes in the remote are unchanged by the legacy syncs |
| `down_needs_no_data_from_the_v2_store` | Delete `objects/`, `logs/` and `heads/` from the remote directory before `down`, keeping `legacy-manifest.json`. The scenario above still ends the same way. |
| `upgrading_again_after_a_rollback_converges` | After the first scenario, both Macs edit under legacy and sync, then upgrade again. No conflicts, equal trees, and edits made during the legacy period are in the store. |
| `a_mac_left_on_the_old_version_refuses_to_sync` | After A's genesis, validate the remote manifest as an older version: refused, and A's store is unaffected |

**Commit:** `test(sync): prove the rollback path on two Macs`

---

### M6.6: Rehearsal on a clone of the real workspace

**Kind:** ordinary. **Unit review:** no. **Design:** 6 (rehearsal row), Appendix C.

**Files:**
- Create: `tests/sync_engine/rehearsal.rs`
- Modify: `docs/sync-engine.md` ("Rehearsal")

**Before dispatching this unit, the controller asks the owner** for the absolute path of the real workspace root and for a go-ahead. The run reads the real workspace, takes 30 minutes or more, and writes nothing outside a scratch directory. The path is passed in `BRAIN_REHEARSAL_ROOT` and is never written into the repository.

**Rules:**
- The test is `#[ignore]` and returns early with a note when `BRAIN_REHEARSAL_ROOT` is unset.
- Scratch is a new directory on the same volume as the real root. The test checks `MetadataExt::dev` and stops when it differs. Scratch is removed at the end, also on failure.
- Clones are made with `cp -cR`, which is copy-on-write on APFS.
- **Preflight.** Copy one large file through the daemon between two scratch directories and read free space before and after with `df -k`. If free space dropped by about the file's size, the remote does not clone: stop and report, because the full run would then need twice the workspace size in free space.
- **Run:**
  1. Clone the root to `mac-a/workspace` and to `mac-b/workspace`.
  2. Seed the remote: clone the root to `remote/fixture/<path>` and write a legacy remote manifest there.
  3. Mac A, with a legacy `sync` block for the fixture and the alias shim: run any command so `up` binds it, then `brain sync`. This is genesis. Record its duration and the report.
  4. Mac C, an empty root: join and wait until settled. Compare C's tree with A's by path, size and SHA-256, leaving out excluded paths. They must be equal.
  5. Mac B: join. The report must say: everything adopted, 0 installed, 0 differing, 0 conflicts.
  6. On A: `brain sync` again with no change. Record the duration.
- The output is counts and durations only. No file name from the real workspace is printed, logged to the repository, or committed. Pending rows are reported as counts by kind. If any exist, their paths are shown to the owner in the terminal only.
- As built: helpers in `tests/sync_engine/rehearsal/` (`scratch`, `macs`, `digest`, `record`, `synthetic`); `World::cloning_in` is a world whose shim leaves rclone's cloning on. Mac C runs a task command before `brain sync`, since an absent task table is invalid, never empty (C19), and stays so without one. A `.METADATA.json` whose bytes differ but whose JSON is equal counts as equal and is reported apart: key order and spacing are not synced, so an installing Mac writes the adapter's layout. `rehearsal_generates_a_synthetic_root` writes the synthetic root where `BRAIN_REHEARSAL_GENERATE` says. Failure output and differing paths show only with `BRAIN_REHEARSAL_SHOW_PATHS`.

**Steps:**

- [ ] Write the test against a synthetic root first: `BRAIN_REHEARSAL_ROOT` pointing at a generated 2,000-file tree with one 200 MB file. It must pass.
- [ ] Ask the owner, then run: `BRAIN_REHEARSAL_ROOT=<path> cargo test --release --test sync_engine rehearsal -- --ignored --nocapture --test-threads 1`.
- [ ] Record in "Rehearsal" in `docs/sync-engine.md`: file count, total size, genesis duration, capture throughput, files copied server-side by hash and by time, files uploaded, pending counts by kind, join duration, no-change sync duration. Numbers only.
- [ ] If files were uploaded instead of copied, or anything is pending, report why to the owner with options before closing the milestone.
- [ ] Commit: `test(sync): rehearse the migration on a clone of a real workspace`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes, with rclone installed.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] The rehearsal passed on the real workspace's clone and its numbers are recorded: byte-for-byte equal third replica, second replica joined with zero conflicts and zero downloads.
- [ ] `tests/sync_engine/migration.rs` passes, including the rollback scenarios.
- [ ] Contracts in the master plan match the code.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
