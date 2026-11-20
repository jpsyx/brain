# Sync Engine M2: Scale and Durability Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The engine handles the owner's real workspace shape: 156 GB, about 11,000 files, files over 1 GB. Cost follows what changed. A large transfer never delays a small one. A crash at any point loses nothing and repeats nothing.

**Architecture:** Capture becomes stat-gated with per-path problems. Install becomes a guarded atomic exchange with a journal. Transfers move into slots: control, small and large, per direction. Sequences are assigned at publish time. An opt-in harness measures the design's budgets.

**Tech Stack:** rustix (`renameat_with`, new dependency), rusqlite, the rclone daemon's job API.

**Budget:** 14 h. **Gate:** see the end of this file.

Every unit follows the five steps stated at the top of the M1 plan: write the listed tests, see them fail, implement, run the crate's tests and Clippy, then update docs, bump the version and commit.

**Test hooks.** Several units need to act in the middle of an engine step. `crates/brain-sync/src/testing/mod.rs` gains:

```rust
pub enum CrashPoint {
    AfterStage, AfterLocalRevision,
    AfterBlobPut, AfterPlace, AfterSegmentPut, AfterHeadPut,
    AfterSegmentInsert,
    AfterBlobGet, AfterApplyJournal, AfterSwap, AfterApplyCommit,
}
#[derive(Default)]
pub struct Hooks {
    pub after_clone: Option<PathHook>,                         // M2.1: runs on the source after capture cloned it
    pub crash_at: Option<CrashPoint>,                          // step() returns Err(Crashed) there, with no cleanup
    pub after_revalidate: Option<Box<dyn FnMut(&Path) + Send>>, // runs between install revalidation and the swap
    pub swap_unsupported: bool,                                // the exchange reports "not supported"
}
impl Engine { #[doc(hidden)] pub fn set_test_hooks(&mut self, hooks: Hooks); }
```

M2.1 adds `Hooks` with `after_clone` (and `pub type PathHook = Box<dyn FnMut(&Path) + Send>`), for the stable-read test. M2.4 adds `CrashPoint` and the points it needs. M2.5 and M2.7 add theirs.

---

### M2.1: Stat-gated capture, policy and per-path problems

**Kind:** ordinary. **Unit review:** no. **Design:** 4.5 (capture row, excludes bullet), 4.11 (one unreadable file).

**Files:**
- Create: `crates/brain-sync/src/capture/{policy,glob,path}.rs`, `crates/brain-sync/src/ledger/pending.rs`, `crates/brain-sync/tests/capture.rs`
- Modify: `crates/brain-sync/src/capture/{mod,scan,stage}.rs`, `crates/brain-sync/src/ledger/schema.rs` (step 2: `pending`, `applies`), `crates/brain-sync/src/engine.rs` (`StepReport::hashed`, `Engine::pending`)

**Port from:** `git show e687c22d:src/sync/capture/{glob,policy,path,scan,snapshot}.rs` and `policy_tests.rs`, `snapshot_tests.rs`. On the way in: no `SyncConfig`, no `regex` (write the matcher by hand), no `nix`, no per-component case-alias listing, and every per-path error becomes a `pending` row instead of aborting the pass.

**Rules:**
- The walk uses `read_dir` and `DirEntry::file_type`, never follows a symlink, and never leaves the root.
- Pattern syntax, from the archived `glob.rs`: a leading `/` anchors at the root; without it the pattern matches at any depth. A trailing `/` or `/**` matches a directory's contents. `**/` matches zero or more directories, `**` any characters, `*` any characters except `/`, `?` one character except `/`. `{a,b}` and `[...]` are supported. A pattern that matches an ancestor directory matches everything below it. An invalid pattern excludes nothing and is reported once as a `pending` row for the path `.`.
- A path is skipped, in this order, when: it is the staging directory or a name starting with `.brain-`; it matches `config.excludes`; it is larger than `config.max_size`.
- A skipped path is never captured, never tombstoned and never installed over. A path in `disk` that is now skipped stays in `disk` and produces no mutation. Resolve clears a dirty target whose path is skipped without writing. (Amended in the M2 review: when the policy's fingerprint in `meta.policy` changes at open, every target with a candidate is dirty again, so a target that stops being skipped is written.)
- Problems become `pending` rows and the pass continues: `unreadable` (open or read failed), `unsupported` (symlink, special file, name that is not UTF-8), `changing` (below). A path that later captures cleanly loses its row.
- **Stable read:** `lstat` before the clone and after the hash must agree on device, inode, size, mtime and ctime. If not, the staged clone is discarded, the path becomes `changing`, and it is hinted again for the next pass.
- **Case collisions:** if one directory lists two names equal under `to_lowercase`, both become `unsupported`. Before installing, if the directory holds a different name that is equal under `to_lowercase`, the target becomes `unsupported` and is not written.
- `StepReport::hashed` counts the files hashed in the step. An unchanged tree hashes none.
- `Engine::pending() -> Result<Vec<PendingRow>>` lists the rows for status.

**Tests** (`tests/capture.rs` unless noted):

| Test | Asserts |
| --- | --- |
| `an_unchanged_tree_is_scanned_without_reading_a_file` | 500 files, second reconcile: `hashed == 0`, 0 captured |
| `a_hint_for_an_unchanged_path_reads_nothing` | `hashed == 0` |
| `one_changed_file_among_many_hashes_one_file` | `hashed == 1` |
| `an_unreadable_file_becomes_pending_and_the_rest_syncs` | Mode 000 on one file: one `unreadable` row, the others publish. Restoring the mode clears the row. |
| `a_symlink_is_pending_and_never_followed` | A link to a directory outside the root: one `unsupported` row, nothing from outside captured |
| `a_file_that_changes_during_capture_is_retried` | Unit test of the stable-read comparison, plus a capture with `Hooks` rewriting the file after the clone: `changing`, then captured on the next pass |
| `excluded_paths_are_never_captured_or_installed` | With `excludes = ["drafts/**", "*.tmp"]` on both replicas |
| `a_path_that_becomes_excluded_is_not_a_deletion` | Publish a file, add an exclude that matches it, reconcile: 0 captured, the other replica keeps the file |
| `a_file_over_max_size_is_skipped_in_both_directions` | |
| `the_staging_directory_inside_the_root_is_never_captured` | Staging placed at `<root>/.brain-sync-staging` |
| `glob::patterns_match_like_rclone` | Table: `.git/**` matches `.git/config` and `a/.git/config`; `/x/**` matches `x/a` but not `a/x/a`; `*.pyc` matches at any depth; `node_modules/**` matches `a/node_modules/b/c`; `*(conflict *)*` matches `a (conflict mac 2026).md`; `{a,b}.md` and `[ab].md` match `a.md` |
| `policy::two_names_differing_only_by_case_collide` | Pure function on a name list |

**Commit:** `feat(sync): capture only what changed and report problems per path`

---

### M2.2: Tombstones and the delete guard

**Kind:** ordinary. **Unit review:** no. **Design:** 4.5 ("Unknown is not empty").

**Files:**
- Create: `crates/brain-sync/src/capture/tombstone.rs`, `crates/brain-sync/tests/delete_guard.rs` (kept apart from `tests/capture.rs`, which would pass 400 lines)
- Modify: `crates/brain-sync/src/capture/{mod,scan}.rs`, `crates/brain-sync/src/config.rs` (`max_delete_percent`, `DEFAULT_MAX_DELETE_PERCENT` = 50), `crates/brain-sync/src/engine/{mod,work}.rs` (`Work::confirm_deletes`)

**Port from:** `git show e687c22d:src/sync/capture/{batch,prepared}.rs` for the entity counting, and `batch_tests/safety.rs` for scenarios.

**Rules:**
- A root that is missing, not a directory, or unreadable emits no tombstones. It records one `unreadable` row for the path `.` and capture ends.
- An **entity** is a `File` target, and from M3 a `Row` target. `live` is the number of entities in `disk` whose value is not `Deleted`, counted before the pass. `deletes` is the number of entity tombstones the pass would record.
- The pass may record its tombstones when `deletes <= 10`, or `deletes * 100 <= live * max_delete_percent`, or `work.confirm_deletes` is set.
- Otherwise it records none of them, records every other mutation, and writes one `pending` row of kind `delete_guard` for the path `.` whose detail is the count. The row clears when a later reconcile pass records the tombstones or finds nothing to delete. A hinted pass sees only its hints, so it may set the row but never clears it.
- While the row is open, a hinted pass that is not confirmed records no tombstone, and materialize installs a winner over an absent path that still has an entry instead of hinting it. (Amended in the M2 review: a hinted pass sees one missing path, so the guard never held it, and its detection-time `at` beat older edits made elsewhere.)
- A file whose prior value's size is over `max_size`, or whose path is skipped, is never tombstoned.

**Tests:**

| Test | Asserts |
| --- | --- |
| `a_missing_root_emits_no_tombstones` | Rename the root away: 0 captured, one `unreadable` row. Rename it back: nothing was deleted anywhere. |
| `an_empty_root_with_a_populated_index_trips_the_guard` | 100 files published, all removed locally: 0 tombstones, one `delete_guard` row with detail `100`, the other replica keeps its files |
| `confirming_publishes_the_held_deletes` | Same, then a step with `confirm_deletes`: 100 tombstones, the row is gone |
| `a_few_deletes_are_never_blocked` | 3 of 4 files deleted: recorded |
| `deletes_within_the_percentage_are_recorded` | 40 of 100 with the default 50 percent |
| `other_changes_in_a_guarded_pass_still_publish` | An edit made in the same pass as 100 guarded deletes is published |

**Commit:** `feat(sync): hold back mass deletions unless confirmed`

---

### M2.3: Bounded revisions and segments

**Kind:** ordinary. **Unit review:** no. **Design:** D4, 4.4 (segments, heads).

**Files:**
- Create: `crates/brain-sync/src/publish/place.rs`, `crates/brain-sync/src/ledger/tests/placement.rs`, `crates/brain-sync/tests/segments.rs` (kept apart from `tests/pipeline.rs`, which would pass 400 lines)
- Modify: `crates/brain-sync/src/publish/{mod,segment,own_head}.rs`, `crates/brain-sync/src/discover/mod.rs`, `crates/brain-sync/src/ledger/{discover,publish}.rs` (capture already cut revisions at 1,000 mutations in M2.1)

**Rules:**
- A capture pass splits its mutations into revisions of at most 1,000 mutations.
- A placement fills segments of at most 5,000 mutations, cut on revision boundaries. Each segment is uploaded and added to the head in order. The head is written after the last segment of the placement.
- Segment files are written and read line by line through buffered I/O. No stage holds a whole segment, a whole file or the whole history in memory.
- Discover inserts each segment in its own transaction and advances the cursor with it.

**Tests:**

| Test | Asserts |
| --- | --- |
| `a_large_backlog_is_split_into_bounded_revisions_and_segments` | 12,001 small files with distinct content in one pass: 13 revisions, none over 1,000 mutations. No segment holds more than 5,000 mutations. The head's `last_seq` is 13. |
| `discover_commits_each_segment_separately` | With the second of three segment downloads failing, the first segment's files are installed and the cursor sits at its last sequence. The next cycle finishes. |
| `a_reader_far_behind_lists_the_log` | A publishes 70 segments. B's first discover reads the 64 in the head and finds the other 6 by listing `logs/<stream>`. |

**Commit:** `feat(sync): bound revisions and segments and stream them`

---

### M2.4: Guarded exchange and the apply journal

**Kind:** ordinary. **Unit review:** yes (file replacement). **Design:** 4.5 (guarded exchange), 4.11 (crash, no atomic exchange), 4.2 (R4).

**Files:**
- Create: `crates/brain-sync/src/materialize/{exchange,recover}.rs`, `crates/brain-sync/src/capture/displaced.rs` (step 6), `crates/brain-sync/src/ledger/applies.rs`, `crates/brain-sync/tests/exchange.rs`
- Modify: `crates/brain-sync/src/materialize/{mod,install}.rs`, `crates/brain-sync/src/ledger/{local,registers}.rs` (step 7 records the displaced edit in its transaction), `crates/brain-sync/src/engine/mod.rs` (recovery at open), `crates/brain-sync/src/config.rs` (`install/`), `crates/brain-sync/src/testing/mod.rs`, `crates/brain-sync/Cargo.toml` (add `rustix = { version = "1", features = ["fs", "process"] }`), `docs/architecture.md` (justify rustix: safe `renameat_with` and `flock`, already in the lock file through other crates)

**Port from:** `git show e687c22d:src/sync/apply/platform.rs` for the `renameat_with` calls and the set of error codes that mean "not supported" (`EXIST` aside: `NOTSUP`, `OPNOTSUPP`, `NOSYS`, `INVAL`, `XDEV`), and `apply/tests/{contention,platform,recovery}.rs` for scenarios. Not ported: the five content copies, whole files held as bytes, the binding file, the per-component directory listings, and the recovery directory inside the workspace.

**The sequence.** For a `File` target whose winner differs from `disk`:

1. If the path is protected (a hook that returns false until M5.8), record `protected` in `pending` and stop.
2. Revalidate: the path's `lstat` must match `entries`, or the path must be absent when `entries` has no row. Otherwise hint the path and stop. Capture goes first.
3. Prepare the install file: clone the staged blob to `<staging>/install/<uuid>`, set its modification time from `mtime_ms`, and `sync_all` it. For a `Deleted` winner there is no install file. (Amended in the M2 review: a pump installs its plans as one group, step by step; each install file and each new parent directory gets a plain `fsync`, and the drive is flushed once with `F_FULLFSYNC` after the group's step 3, before any journal row or swap. The same order of durable writes as one `sync_all` per file, at one drive flush per group.)
4. Journal: insert the `applies` row with the path, the revision, the install path, the install file's inode, state `prepared`, and the step-2 fingerprint (the path's entry, or none when absent; schema step 3). Commit.
5. Swap, with `rustix::fs::renameat_with`:
   - target exists: `EXCHANGE` between the install file and the target;
   - target absent: `NOREPLACE` from the install file to the target, after creating parent directories;
   - `Deleted` winner: `NOREPLACE` from the target to `<staging>/displaced/<uuid>`.

   A "not supported" error records `no_exchange` in `pending`, removes the install file and the journal row, and stops. `EXIST` on a `NOREPLACE` means a file appeared, and `NOENT` that the target vanished: hint the path, clean up, stop. There is no fallback to a plain rename over the target.
6. Check what was displaced: its `lstat` must match the journaled fingerprint from step 2 (size, mtime and inode; a rename changes ctime), never the `entries` row of the moment, which a capture may have changed since. If it does not, an editor wrote between steps 2 and 5. Stage the displaced file as a blob and build a local mutation that observes `shown`, with `at` from its modification time. Both versions are now candidates. A directory or link displaced this way is swapped back and the install abandoned.
7. `sync_all` the target's parent directory and the staging directory (amended in the M2 review: a plain `fsync` of each, then one drive flush for the group before its first commit). In one transaction: record the displaced edit's revision (if any), update `entries`, set `disk` and `shown` per contract 5.3 except that the displaced edit is left out of `shown`, delete the journal row, and clear dirty unless an edit was displaced (resolve then installs the newer version). Then unlink the displaced file. Report the path as applied.

**Recovery at open**, and at the start of a step that finds rows a failed step left, before capture looks at their paths. Only the engine's own rename puts anything at a row's install path, and only the swap takes the prepared file away, so each `applies` row is resolved from what its install path holds:

| Found | Action |
| --- | --- |
| `prepared`: the install path holds the recorded inode. `removing`: the displaced path is empty. | The swap did not happen. Remove the install file and the row. The target is still dirty and is retried. |
| Anything else | The swap happened. Run steps 6 and 7, judging the displaced file by the journaled fingerprint. If the target changed after the swap, the rebuilt entry no longer matches it and capture records the change as an edit made after the install. |

A row whose recovery fails stays and gets an `unreadable` row. At open, files in `install/` and `displaced/` that no row names are removed.

**Tests** (`tests/exchange.rs`):

| Test | Asserts |
| --- | --- |
| `an_existing_file_is_replaced_and_the_old_bytes_survive_until_commit` | With a crash at `AfterSwap`, the old bytes exist in the staging directory. After reopen they are gone and the target holds the new bytes. |
| `the_installed_file_has_the_recorded_mtime` | To the millisecond |
| `install_creates_missing_parent_directories` | |
| `a_file_that_appears_before_the_swap_is_not_replaced` | `after_revalidate` creates the target. The local file keeps its bytes, is captured, and both versions become candidates. |
| `an_edit_between_revalidation_and_swap_is_captured_not_lost` | `after_revalidate` rewrites the target. After settling, the edit is a candidate and the newer of the two is on disk on both replicas. |
| `r4_an_editor_save_during_install_keeps_both_versions` | Two replicas. B saves while A's change is being installed on B. Nothing is lost: one is current, the other is a listed candidate, and both replicas agree. |
| `a_deletion_moves_the_file_aside_and_removes_it_after_commit` | |
| `a_crash_before_the_swap_leaves_the_target_untouched` | Crash at `AfterApplyJournal`. Reopen: target unchanged, then installed on the next step. No leftover install file. |
| `a_crash_after_the_swap_finishes_on_reopen` | Crash at `AfterSwap` |
| `a_crash_after_commit_removes_the_displaced_file` | Crash at `AfterApplyCommit` |
| `a_filesystem_without_exchange_defers_and_never_overwrites` | `swap_unsupported`: the target keeps its bytes, one `no_exchange` row |
| `exchange_swaps_two_files_on_this_filesystem` | A direct test of the `renameat_with` wrapper on the temp directory. It proves the dependency works on APFS. A unit test in `materialize/exchange.rs`, since the wrapper is crate-private. |
| `a_failed_install_is_pending_and_earlier_installs_are_reported` | One target whose directory is read-only: an `unreadable` row, no leftover install file or journal row, and the other target is applied and reported. Fixes the M1 limit. |
| `a_swap_left_unsettled_in_process_does_not_revert_the_install` | Crash at `AfterSwap`, no reopen: the next step keeps the new bytes, one candidate on both replicas |
| `a_save_after_an_unsettled_swap_is_kept` | Same, then an atomic save: the save wins everywhere and observes the install (one candidate) |
| `a_recovery_that_fails_once_judges_the_displaced_file_by_its_journaled_fingerprint` | Recovery fails once (`install/` unreadable) and capture adopts the new file first: the old bytes are not recorded as an edit |
| `a_save_moved_aside_by_an_interrupted_deletion_wins_after_reopen` | A save between the deletion's `lstat` and its swap, crash at `AfterSwap`, reopen: the newer save is reinstalled everywhere |
| `a_directory_that_takes_the_files_place_before_the_swap_is_put_back` | `after_revalidate` replaces the target with a directory: it is swapped back, nothing is left in staging |

**Docs:** add "Installing a file" to `docs/sync-engine.md` with the seven steps and the recovery table.

**Commit:** `feat(sync): install files by guarded atomic exchange`

---

### M2.5: Transfer slots, large files and publish-time sequences

**Kind:** ordinary. **Unit review:** yes (publish ordering and the outbox). **Design:** D11, 4.2 (`id` excludes `stream` and `seq`), 4.5 (first two bullets).

**Files:**
- Create: `crates/brain-sync/src/transfer.rs`, `crates/brain-sync/tests/transfers.rs`
- Modify: `crates/brain-sync/src/capture/mod.rs`, `crates/brain-sync/src/publish/mod.rs`, `crates/brain-sync/src/discover/mod.rs`, `crates/brain-sync/src/materialize/mod.rs`, `crates/brain-sync/src/engine.rs` (`StepReport::transfers`, `Engine::shutdown`), `crates/brain-sync/src/testing/memory.rs` (`bump_generation`, and `fail_jobs(prefix, n)` so a test can fail a job)

**Rules:**
- Six slots: control, small and large, for uploads and for downloads. Each runs one job at a time.
  - Control: heads, segments, `format.json`.
  - Small: blobs up to `large_threshold`. Uploads are batched with `start_put_objects`, at most 500 blobs or 16 MiB per batch. (Amended in the M2 review: downloads are batched the same way with `start_get_objects`; one download per step made joining quadratic.)
  - Large: blobs over `large_threshold`, one `start_put` or `start_get` each.
- Capture gives each changed file over `large_threshold` its own revision.
- Capture groups the other changes of a pass by the set of unplaced outbox revisions that change their target, one group per set, each cut at 1,000 mutations. (Amended in the M2 review: a deletion of a file whose large upload was still running went into the shared revision, which the placement rule then held until the upload ended.)
- **Placement.** An outbox revision is *ready* when all its blobs are remote. It is *held* while an earlier outbox revision that shares a target with it has not been placed. Each placement takes every ready revision that is not held, in `ord` order, and assigns them the next sequences. Sequences therefore follow publish order, not capture order.
- A failed blob job is retried: after 1 s, then doubling to at most 60 s, per object, on the engine's `Clock`. Other objects proceed meanwhile. A failed control job stays the step's error, as in M1, and is started again on a later step. (Amended in M2.5: backing off control objects inside the step would hide a store-level failure from the caller, which already retries on its next step.)
- Jobs are polled with backoff, never tight: at the next step, then at intervals doubling from 50 ms to 1 s.
- When `Remote::generation()` changes, every tracked job is forgotten and the pumps start what is still needed.
- `StepReport::transfers` lists each running job with direction, label, bytes and total.
- `Engine::shutdown` cancels running jobs.

**Tests** (`tests/transfers.rs`, on `MemoryRemote` with holds; the large threshold is set to 1 KiB in these tests):

| Test | Asserts |
| --- | --- |
| `a_small_edit_publishes_while_a_large_upload_is_held` | Hold the large object. Write a small file afterwards. Step until the remote head lists the small file's revision at sequence 1 while the large job is still `Running`. Release. The large revision gets sequence 2. A second replica ends with both files. |
| `a_small_download_installs_while_a_large_download_is_held` | The mirror image on the receiving replica |
| `a_large_file_is_its_own_revision` | One pass with two small files and one large: two revisions |
| `a_later_save_of_the_same_file_waits_for_the_earlier_one` | Save a large file twice with the first upload held: the second revision is not placed until the first is |
| `an_unrelated_later_revision_does_not_wait` | |
| `control_objects_never_wait_behind_blobs` | Hold every key under `objects/`. A revision whose blobs were already remote is still placed. |
| `a_changed_generation_restarts_transfers` | `bump_generation` during a held upload: the engine starts it again and publishes |
| `a_failed_upload_is_retried_while_other_work_continues` | |
| `transfer_progress_is_reported` | A held job appears in `StepReport::transfers` |
| `out_of_order_publishing_converges` | Three replicas, mixed small and large edits with random holds from a fixed seed: equal trees after release |

**Docs:** add "Transfers" to `docs/sync-engine.md`: the six slots, the threshold, the placement rule.

**Commit:** `feat(sync): run transfers in slots and sequence revisions at publish`

---

### M2.6: Lazy fetch and deferred targets

**Kind:** ordinary. **Unit review:** no. **Design:** 4.5 (lazy fetch), 4.11 (missing or corrupt object), clarification C11.

**Files:**
- Create: `crates/brain-sync/tests/deferred.rs` (the tests below; `pipeline.rs` would pass 400 lines), `crates/brain-sync/tests/support/forge.rs`
- Modify: `crates/brain-sync/src/materialize/mod.rs`, `crates/brain-sync/src/discover/mod.rs`, `crates/brain-sync/src/testing/memory.rs` (`corrupt_next_get`, `remove`)

**Rules:**
- A blob is downloaded only for a winner that must be written. Superseded versions are never fetched.
- A download whose SHA-256 does not match is deleted and retried with the backoff of M2.5. After three mismatches the path gets a `missing_object` row and the target waits for the next discover cycle.
- A get that fails because the object is absent records `missing_object` for the path. Other targets proceed. The row clears when the object is installed, or (amended in the M2 review) when resolve settles the target without an install: winner already on disk, no winner, or path now skipped. The same holds for `no_exchange` and `protected`.
- A segment line that decodes as `Unsupported` records one `unreadable_revision` row whose path is `<stream>:<seq>`. The cursor advances past it.
- A segment line that is `Malformed` or `Mismatch`, or a gap in sequences, stops that stream for the cycle and records `unreadable_revision` for `<stream>`. Other streams proceed. The stream is retried each cycle.

**Tests:**

| Test | Asserts |
| --- | --- |
| `a_new_replica_downloads_only_current_winners` | A publishes three versions of one file. B joins. Exactly one object get. |
| `a_missing_object_defers_only_its_target` | Remove one object from the remote. B installs the other files and has one `missing_object` row. Put the object back: installed, row gone. |
| `a_corrupt_download_is_rejected_and_retried` | The corrupt bytes never reach the workspace |
| `an_unreadable_revision_is_recorded_and_the_stream_continues` | A segment with one line of unknown target kind between two normal lines: both normal files install, one row |
| `a_corrupt_segment_stops_only_its_stream` | With two remote streams, the healthy one is fully applied |

**Commit:** `feat(sync): fetch lazily and defer what cannot be read`

---

### M2.7: Crash recovery

**Kind:** ordinary. **Unit review:** no. **Design:** 4.11 (crash at any point), Appendix C (publishing out of order).

**Files:**
- Create: `crates/brain-sync/examples/engine.rs`, `crates/brain-sync/tests/recovery.rs`
- Modify: `crates/brain-sync/src/remote/daemon/mod.rs`, and whichever pump a failing case points at

**Rules:**
- Every `CrashPoint` is wired: `step` returns `Err(testing::Crashed)` at that point with no cleanup.
- At open the engine removes files in `outgoing/`, `incoming/`, `<staging>/incoming/` and `<staging>/install/` that no ledger row refers to, and runs the apply recovery of M2.4.
- A staged blob file without a `blobs` row is removed. A `blobs` row with `staged = 1` and no file is set to `staged = 0`, and capture stages it again when a revision still needs it.
- `RcloneDaemon::start` first sends `core/quit` to a daemon already answering on its socket, waits for it to exit, then starts fresh. A killed runner leaves its daemon running, and this is what cleans it up.
- `examples/engine.rs`: `engine <root> <state_dir> <staging_dir> <remote_dir> [--once]`. It opens an engine on a local-directory remote through the daemon and loops `step` with all work, exiting when settled if `--once` is given. It prints one line per step report that did something.

**Tests** (`tests/recovery.rs`):

| Test | Asserts |
| --- | --- |
| `a_crash_at_every_point_recovers` | For each `CrashPoint`: A writes two small files and one large and syncs to B, with the crash injected on the replica that reaches that point. Reopen, settle. Both trees are equal, sequences in every stream are contiguous from 1 with no repeats, and the transient directories are empty. |
| `a_crash_during_a_held_large_upload_resumes_it` | Crash while the large job is `Running`. Reopen: the upload starts again and the revision is published once. |
| `losing_the_state_directory_rejoins_without_conflicts` | Delete one replica's state directory and reopen. It mints a new stream, discovers first, adopts its unchanged files, publishes nothing for them, and has no conflicts. An edit made while the state was missing is published. |
| `a_stale_daemon_on_the_socket_is_replaced` | Start a daemon, leak it, start another on the same state directory: one process answers and the first has exited. Skipped without rclone. |
| `killing_the_process_at_random_times_loses_nothing` | Skipped without rclone. Two workspaces on one local remote. Twenty rounds from a fixed seed: write or delete a few files, start the example for a random 0 to 400 ms, kill it. Then run both to settled with `--once`. Trees are equal and every file written and not later overwritten or deleted by the test is present. |

**Commit:** `test(sync): prove recovery from a crash at every point`

---

### M2.8: Scale and performance harness

**Kind:** ordinary. **Unit review:** no. **Design:** 7, 6 (scale row).

**Files:**
- Create: `crates/brain-sync/tests/scale.rs`
- Modify: `crates/brain-sync/tests/support/mod.rs`, `docs/sync-engine.md`

**Rules:**
- Every test is `#[ignore]`. This file is the opt-in harness, so it may measure time and assert on budgets.
- Fixtures are generated: small files of 200 to 4,000 bytes from a seeded generator, spread over nested directories. The 4 GB file is sparse, made with `File::set_len`.
- Memory is the peak resident size of the example process, sampled every 50 ms with `ps -o rss= -p <pid>`. The rclone daemon's peak is recorded separately and has no budget.
- Run with `cargo test -p brain-sync --release --test scale -- --ignored --nocapture --test-threads 1`.

**Tests and budgets:**

| Test | Budget |
| --- | --- |
| `reconcile_10k_unchanged_files` | Under 100 ms, `hashed == 0` |
| `reconcile_100k_unchanged_files` | Under 1 s, `hashed == 0` |
| `first_capture_of_100k_files` | Recorded only. It informs the M6 genesis estimate. |
| `small_edit_with_50k_revisions_of_history` | A one-file capture and resolve on a ledger holding 50,000 revisions takes under twice the time on an empty ledger, and under 50 ms |
| `a_4gb_file_syncs_within_memory` | Through the daemon to a local remote, with `:local,no_clone=true:` as the remote so bytes are really copied. Example process peak under 150 MB. Needs 8 GB of free disk and is skipped with a note otherwise. |
| `a_small_edit_lands_while_4gb_is_in_flight` | Same remote, daemon throttled with `core/bwlimit` at `2M`. A 1 KB edit made after the large upload started is in the remote head within 3 s of its capture. |
| `publish_latency_local` | One small edit, capture to head written, through the daemon on a local remote. Recorded. |
| `join_5k_files` | Added in the M2 review. A replica joins 1,000 and then 5,000 published files on a memory remote. Recorded, with the ratio. |
| `join_11k_files`, `join_11k_files_through_the_daemon` | Added in the M2 review. Joining 11,000 files, on a memory remote and through a local daemon: under 300 s. |

**Steps:**

- [ ] Write the harness and run it.
- [ ] For a missed budget, fix the cause in the module that owns it, with a regular test that pins the fix where one is possible without timing.
- [ ] Record the table in "Measured performance" in `docs/sync-engine.md`, with the machine model and date.
- [ ] Commit: `test(sync): add the scale and performance harness`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] The scale harness passes every budget in M2.8, and the numbers are in `docs/sync-engine.md`.
- [ ] `cargo test -p brain-sync --test recovery` passes with rclone installed.
- [ ] Contracts in the master plan match the code.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
