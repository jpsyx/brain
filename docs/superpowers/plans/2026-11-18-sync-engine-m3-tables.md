# Sync Engine M3: Tables and Conflicts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Task and habit tables and project metadata merge cell by cell. Concurrent edits resolve as newest wins with the loser restorable. A randomized multi-replica simulation proves convergence and that no saved edit is lost.

**Architecture:** The engine learns documents: paths claimed by a `TableAdapter`, captured as cells and written back through a guarded callback. Brain supplies three adapters: `tasks.csv`, `habits.csv` and `.METADATA.json`. Conflicts get a small API. A seeded simulation drives two to four engines on one in-memory remote with faults, crashes and clock skew.

**Tech Stack:** the engine crate, Brain's existing `csv` reader and writer, `src/sync/csv_merge` domain rules, `TaskStoreOwner`.

**Budget:** 11 h. **Gate:** see the end of this file.

Every unit follows the five steps stated at the top of the M1 plan. Brain-side units run `cargo test --lib sync::v2::` during the unit.

---

### M3.1: Conflicts on files: list, restore, dismiss

**Kind:** ordinary. **Unit review:** no. **Contracts:** 5.3. **Design:** D2, 4.2 (winner, table of cases).

**Files:**
- Create: `crates/brain-sync/src/conflicts.rs`, `crates/brain-sync/tests/conflicts.rs`
- Modify: `crates/brain-sync/src/engine.rs`

**Rules:**

```rust
pub struct Conflict { pub target: Target, pub winner: Candidate, pub losers: Vec<Candidate> }   // losers newest first
```

- `Engine::conflicts` lists every target whose candidates hold two or more distinct values.
- `Engine::restore(target, loser)` records a local mutation with the loser's value that observes every current candidate, with `at = clamp_at(now, newest candidate at, now)`. It fails when `loser` is not a current candidate. Materialize then writes the value, fetching its blob if needed.
- `Engine::dismiss(target)` records a local mutation with the winner's value that observes every current candidate.
- Both go through the outbox like any local revision, so every replica closes the conflict.
- A `Deleted` candidate is a candidate like any other: it can win, lose and be restored.

**Tests** (`tests/conflicts.rs`, two replicas on `MemoryRemote`, clocks and mtimes set explicitly):

| Test | Asserts |
| --- | --- |
| `concurrent_edits_list_one_conflict_with_the_older_as_loser` | Same on both replicas |
| `restoring_a_loser_makes_it_current_everywhere` | Both trees hold the loser's bytes and `conflicts()` is empty on both |
| `restoring_fetches_the_losers_blob_lazily` | The loser's object is downloaded only when restored |
| `dismissing_keeps_the_winner_and_closes_the_conflict_everywhere` | |
| `restore_refuses_a_revision_that_is_not_a_candidate` | |
| `a_delete_against_a_newer_edit_keeps_the_file` | The delete is listed as the loser |
| `a_delete_newer_than_an_edit_removes_the_file_and_the_edit_is_restorable` | Restoring brings the file back on both |
| `clock_skew_cannot_make_an_edit_lose_to_what_it_observed` | A's clock is one hour ahead and writes v1. B sees v1 and edits. B's edit is the only candidate and has `at` one past v1's. |
| `equal_content_from_two_replicas_is_not_a_conflict` | Two candidates, `conflicts()` empty |

**Commit:** `feat(sync): list, restore and dismiss conflicts`

---

### M3.2: Documents in the engine

**Kind:** ordinary. **Unit review:** yes (replaces user files). **Contracts:** 5.3 (rows), 5.9. **Design:** 4.2, 4.6, clarifications C2 and C14.

**Files:**
- Create: `crates/brain-sync/src/table.rs`, `crates/brain-sync/src/capture/document.rs`, `crates/brain-sync/src/materialize/document.rs`, `crates/brain-sync/src/testing/line_table.rs`, `crates/brain-sync/tests/tables.rs`
- Modify: `crates/brain-sync/src/capture/{mod,tombstone}.rs`, `crates/brain-sync/src/resolve.rs`, `crates/brain-sync/src/ledger/history.rs`, `crates/brain-sync/src/conflicts.rs`

**Port from:** `git show e687c22d:src/sync/capture/diff.rs` for the shape of the cell diff. Not ported: hidden habit aliases, the "keep what this Mac displays" row rule, and everything in `projection/`.

**Rules:**

*Claims.* A path an adapter claims is a document. It is never a `File` target. Claims are tested before excludes and size limits.

*Capture of a document.*
1. Stat gate through `entries`. Changed: hash the file's bytes directly. (M3.5: the same digest as the entry no longer skips the diff with `disk`; a crash after a local revision leaves the entry stale.)
2. `adapter.read`:
   - `Ok(Some(cells))`: continue.
   - `Ok(None)`: the file is absent. Treat as no cells.
   - `Err(Invalid)`: record `invalid_table` in `pending`. Record no mutation. Do not write this document until it parses.
   - `Err(Busy)`: hint the path again and move on.
3. Diff the cells against the document's rows in `disk`:
   - a cell that is new or has a different value: a mutation with that value;
   - a cell in `disk` that is gone: a `Deleted` mutation, except a `Field` whose `Row` is deleted in the same diff, which emits nothing.
4. Every mutation observes its target's `shown` set. `at` is `clamp_at(file mtime, newest observed at for that target, now)`. A removed document uses the detection time.
5. `Row` targets are entities for the delete guard of M2.2.

*Desired cells of a document.* A pure function over the document's candidates:
- a row is visible by contract 5.3;
- a visible row contributes `Row: Present` and each `Field` whose winner is `Text`;
- each `Meta` key whose winner is `Text` contributes itself;
- nothing else is desired.

A document needs a write when its desired cells differ from its cells in `disk`.

*Guarded write.* For a document that needs a write, and that is not protected and has no `invalid_table` row:
1. Call `adapter.write(root, path, history, decide)`.
2. Inside `decide(current)`: diff `current` against `disk` and record any difference as local mutations, exactly as capture would. Recompute the desired cells. Return them.
3. When `write` returns the cells as written: any cell that differs from what `decide` returned is an edit the adapter's domain rules made. Record those as local mutations.
4. In one transaction: set `disk` to the written cells, update `shown` per contract 5.3, refresh `entries` from the new file, clear the document's dirty targets. Report the path as applied.

The engine makes no network call while `write` runs. `history.texts(field)` returns every `Text` value any known mutation holds for that field name in this document.

*Test adapter.* `testing::LineTable::new(path)` claims one path. Its file has one cell per line: `row<TAB>field<TAB>value`, and `row<TAB><TAB>` for the row itself. A line with another shape makes the file invalid. `write` keeps the order of existing lines and appends new ones. Options: `required()` makes an absent file invalid, and `uppercase(field)` uppercases that field on write, to stand in for a domain rule.

**Tests** (`tests/tables.rs`, two replicas with `LineTable` on `data/table.txt`):

| Test | Asserts |
| --- | --- |
| `a_cell_edit_becomes_one_field_mutation` | One mutation in the published revision |
| `a_claimed_path_is_never_captured_as_a_file` | No object is uploaded for the table |
| `r2_a_second_edit_survives_its_own_earlier_upload` | Edit a cell and sync, edit it again, run discover and materialize only: the second value stays. After full syncs both replicas hold it with one candidate. |
| `r3_two_replicas_editing_different_fields_keep_both` | |
| `two_replicas_editing_one_field_converge_to_the_newer` | The older value is a listed loser |
| `r4_a_save_between_discover_and_write_is_captured_first` | B discovers A's change, then B's file is edited directly, then B materializes. Different field: both survive. Same field: the newer wins and the other is a candidate. |
| `a_deleted_row_emits_one_tombstone` | One `Row` mutation, no `Field` mutations |
| `a_row_delete_against_a_newer_field_edit_keeps_the_row` | The row is present on both replicas with the edit |
| `a_row_delete_newer_than_every_field_edit_removes_the_row` | Restoring the `Row` loser brings it back with its fields |
| `an_invalid_table_is_pending_untouched_and_not_overwritten` | The file's bytes are unchanged while an incoming change waits. Fixing the file applies the change. |
| `a_required_table_that_is_missing_is_never_a_mass_delete` | With `required()`: no tombstones, one `invalid_table` row |
| `domain_rule_edits_are_recorded_as_local_mutations` | With `uppercase("code")`: the uppercased value is published and both replicas agree |
| `table_history_returns_every_value_ever_seen` | Including values of deleted rows and from the other replica |
| `meta_keys_merge_independently` | With a small test adapter for `Meta` cells: two keys changed on two replicas both survive |
| `a_document_with_no_desired_cells_is_removed` | |
| `restore_and_dismiss_work_on_cells` | |

**Docs:** add "Documents and adapters" to `docs/sync-engine.md`: claims, the cell diff, the row rule, the guarded write.

**Commit:** `feat(sync): merge documents cell by cell through adapters`

---

### M3.3: Task and habit CSV adapter

**Kind:** ordinary. **Unit review:** yes (rewrites the task files). **Design:** 4.6, D7, clarification C4, Appendix C (row and column order).

**Files:**
- Create: `src/sync/v2/mod.rs`, `src/sync/v2/table/{mod,csv,rules}.rs`, `src/sync/v2/table/tests/{mod,golden,order,rules,engine}.rs`
- Create: `tests/fixtures/sync_engine/{tasks_plain,tasks_quoted,habits}.csv` with invented content
- Modify: `src/sync/mod.rs` (`pub mod v2;`), root `Cargo.toml` (`brain-sync = { path = "crates/brain-sync" }`), `docs/architecture.md`

**Port from:** `git show e687c22d:src/sync/capture/fields.rs` for reading cells. From `main`, reused by calling them, not copied: `sync::csv_merge::parse`, the habit rule, `csv_merge::reconcile::reconcile`, the relationship rewrite, `rewrite_project_metadata`, and `counters::reconcile_counter_value`. Not ported: the archived projection writer, which sorted columns and rows.

**Rules:**
- One adapter value per table: `CsvTable::tasks(workspace)` claims `tasks/tasks.csv`, `CsvTable::habits(workspace)` claims `tasks/habits.csv`.
- **Cells.** The row key is the `task_uuid` cell. Each row is `Row: Present`. Every other column is a `Field` with the cell's text.
- **Read.** Invalid when: the file is absent, the header lacks `task_uuid`, the schema is not current, a `task_uuid` repeats, or the CSV does not parse.
- **Write**, in this order:
  1. Acquire the task-store lock with `TaskStoreOwner::acquire`'s 30 s bound (`acquire_within`, so a test can shorten it). A timeout is `TableError::Busy`.
  2. Read the current file. A file `read` would call `Invalid` is `Invalid` here too, written nothing. An absent required table is `Invalid` on write as on read, with one exception: a joining Mac that never had the file must get it created. The adapter cannot see the ledger, so an absent file is passed to `decide` as an empty table and, when written, gets only the columns its cells have, in the schema's order (M3.3 review), and the engine's `decide` returns `Invalid` (recording nothing) whenever the ledger holds rows of the table; the adapter returns that error without writing. An absent file is therefore an empty table only when the ledger holds no rows of it (M3.2 review, contract 5.9).
  3. Call `decide(current)`. If the result equals `current`, return it without touching the file.
  4. Render. Columns: the current header's order, then new columns appended. Rows: the current file's order for rows that stay, rows that are not desired removed, new rows appended sorted by `task_uuid`. A missing cell is an empty string. No rows keeps the header: an absent table is invalid (contract 5.9, amended in M3.3).
  5. Apply the domain rules to the rendered table: the habit duplicate rule (habits only; the surviving row keeps its own `task_uuid`, which the rule's field fold would otherwise overwrite), display-ID reconciliation with a floor of the highest display number in the table or in `history.texts("task_id")`, then the relationship rewrite for any renumbered ID. A reference cell the current file already held resolves against the current file's IDs; any other against the IDs that arrived with the write (M3.3).
  6. Check the rendered table with `read`'s checks and return `Invalid`, written nothing, when it fails (M3.3 review: a non-canonical row key or an unknown column can arrive from another Mac). Write atomically: a sibling temp file named `.brain-sync-<uuid>.tmp`, then rename, after removing the `.brain-sync-*.tmp` files a dead write left in the directory. Use the same `csv` writer settings as `tasks::complete::complete_ops::write_csv`.
  7. Raise the table's counter file to at least the floor plus one.
  8. Regenerate the derived `tasks` array of each project's `.METADATA.json`, for either table (M3.3: habits name projects too, as in the legacy merge). While the other table is valid, from both tables. While it is absent or invalid (unknown, never empty), keep the listed IDs of its namespace and regenerate only the written table's (M3.3 review). An unchanged list leaves the file untouched; a changed one replaces only `tasks`, keeping key order and every other value's bytes (`ordered_json.rs`, reused by M3.4). Steps 7 and 8 are logged on failure, never reported as a failed write, since the table is already written.
  9. Release the lock and return the written cells.
- The adapter makes no network call and holds no ledger handle.
- New user-facing strings follow section 2.10 of the master plan.

**Tests:**

| Test | Asserts |
| --- | --- |
| `golden::an_identity_write_never_touches_the_file` | For each fixture: `decide` returns its input, and the file's bytes and inode are unchanged |
| `golden::a_one_cell_change_rewrites_only_that_cell` | The new file differs from the fixture in exactly that cell, byte for byte elsewhere. Covers quoted commas, embedded newlines and non-ASCII text. |
| `order::columns_and_rows_keep_their_order` | |
| `order::a_new_row_is_appended_and_a_removed_row_disappears` | |
| `order::a_new_column_is_appended` | |
| `rules::duplicate_display_ids_are_renumbered_past_every_id_ever_seen` | History holds `T9` from a deleted row. Two rows both `T3`: one keeps `T3`, the other becomes `T10`. |
| `rules::the_counter_is_raised_past_the_highest_id_ever_seen` | |
| `rules::habit_duplicates_follow_the_existing_rule` | Same outcome as calling the `csv_merge` rule directly |
| `rules::relationships_follow_a_renumbered_id` | |
| `rules::project_task_lists_are_regenerated_locally` | |
| `an_invalid_csv_is_reported_and_left_untouched` | |
| `the_store_lock_is_held_only_inside_write` | Inside `decide`, a second `TaskStoreOwner::acquire_path` with a short timeout fails. After `write` returns it succeeds. |
| `engine::r2_and_r3_on_real_task_files` | Two engines on `MemoryRemote` with this adapter and two `WorkspaceContext` fixtures: a repeated same-day edit survives, and edits to different fields on two replicas both survive |
| `engine::concurrent_task_creation_keeps_both_tasks_with_distinct_ids` | Both replicas add a task offline and get the same display ID. After sync both rows exist everywhere with different IDs. |

**Docs:** in `docs/architecture.md`, list `brain-sync` as a dependency of `brain` and describe `src/sync/v2/table/`.

**Commit:** `feat(sync): add the task and habit table adapter`

---

### M3.4: Project metadata adapter

**Kind:** ordinary. **Unit review:** yes (rewrites user files). **Design:** 4.2 (`Meta`), clarifications C2 and C3.

**Files:**
- Create: `src/sync/v2/table/metadata.rs`, `src/sync/v2/table/tests/metadata.rs` (reuse `ordered_json.rs` from M3.3 for the ordered pairs)
- Create (M3.4): `src/sync/v2/table/owner.rs` (the task-store lock both adapters take), `src/sync/v2/table/tests/{mac,metadata_engine,metadata_write,metadata_numbers}.rs` (the engine-level harness, moved out of `tests/engine.rs`, the engine-level metadata tests, the write's removal, lock and temp files, and values kept verbatim)
- Modify: `src/sync/v2/table/mod.rs` (`adapters(workspace) -> Vec<Box<dyn TableAdapter>>` returning the three adapters), `src/sync/v2/table/projects.rs` (one document's list, with either table unknown), `src/sync/v2/table/atomic.rs` (a removal that sweeps)

**Rules:**
- Claims every path whose file name is `.METADATA.json`.
- **Cells.** Each top-level key except `tasks` is `Meta { path, key }` with `Text` holding `canonical_bytes` of the value. Absent file: `Ok(None)`. Invalid JSON or a top level that is not an object: `Invalid`. A key repeated at any depth: `Invalid`. A value `canonical_bytes` refuses (a fractional number, an integer past 64 bits) is not invalid: its cell text is the value's own bytes, never rounded through a parsed number (M3.4 review).
- **Write**, under `TaskStoreOwner`:
  1. Read the current file, keeping the top-level key order (deserialize the top level as an ordered list of pairs).
  2. Call `decide(current)`. If the result equals `current`, return without touching the file.
  3. If nothing is desired: remove the file, whatever its `tasks` holds (M3.4 review: C2 and design 4.2 win over the earlier text, which kept a file holding only `tasks` and left a ghost of an archived project on every other Mac).
  4. Otherwise render: existing keys in their order, undesired keys dropped, new keys appended sorted, the existing `tasks` value kept. Pretty JSON with a trailing newline, written through a `.brain-sync-<uuid>.tmp` sibling and a rename. An unchanged value keeps its bytes. A canonical cell text is written pretty; a text `canonical_bytes` refuses, with distinct keys at every depth, is written as its own bytes. Any other text, or a rendered file `read` would refuse, is `Invalid`, written nothing; a `tasks` cell is ignored (M3.4). A write or removal sweeps dead temp files as M3.3 does.
  5. For a file under `projects/*/` or `archive/projects/*/`, regenerate `tasks` from the task table, as M3.3 step 8 does. A listed ID is kept only while some table is absent or invalid and no valid table owns it (M3.4 review).
- A change to `tasks` alone never produces a mutation.

**Tests:**

| Test | Asserts |
| --- | --- |
| `user_keys_are_cells_and_tasks_is_not` | |
| `an_unchanged_document_is_not_rewritten` | Bytes and inode unchanged |
| `key_order_is_preserved_and_new_keys_are_appended` | |
| `two_replicas_changing_different_keys_keep_both` | Engine-level, on `MemoryRemote` |
| `deleting_the_file_removes_it_on_the_other_replica` | |
| `a_newer_key_edit_brings_a_deleted_document_back` | With that key only |
| `invalid_json_is_reported_and_left_untouched` | |
| `resource_metadata_merges_the_same_way` | A file under `resources/` |
| `a_tasks_only_change_publishes_nothing` | |

**Commit:** `feat(sync): add the project metadata adapter`

---

### M3.5: Simulation suite

**Kind:** ordinary. **Unit review:** no. **Design:** 6 (simulation row), 1 (correctness criteria).

**Files:**
- Create: `crates/brain-sync/src/testing/sim/` (`mod`, `world`, `ops`, `user`, `workspace`, `edits`, `quiesce`, `invariants`), `crates/brain-sync/tests/simulation.rs`
- Modify: `Hooks::unpaced_polls` (every step polls every running job, so a seed does not depend on wall-clock time), `Ledger::revision_ids`, `MemoryRemote::object`

**Rules:**
- A world has 2 to 4 replicas on one `MemoryRemote`. Each has its own temp directories, a `ManualClock` with a fixed skew of up to ten minutes either way, and a `LineTable` on `data/table.txt`. The large threshold is 64 bytes so both slots are exercised.
- One seed fixes everything. Operations, chosen by weight from the seeded generator:

| Operation | Detail |
| --- | --- |
| Write a file | One of 6 paths, content from a small alphabet so equal content happens, mtime from the replica's clock |
| Delete a file | |
| Set a cell, add a row, delete a row | 4 rows, 3 fields |
| Step a replica | A random subset of capture, publish, discover and materialize |
| Hold or release a key prefix | |
| Fail the next 1 to 3 remote calls | |
| Crash a replica | Set a random `CrashPoint`, step until it fires, reopen |
| Advance the clocks | |

- After 200 operations the world quiesces: release every hold, clear faults and hooks, advance the clocks two minutes so every object waiting after a failed transfer is due (unit amendment), then run every replica to settled, repeating until a whole round does nothing, at most 20 rounds.
- **Invariants** at quiescence:
  1. Every replica's workspace tree is byte-identical, except that a document compares by its cells: an adapter keeps each replica's line order (contract 5.9), so two replicas' table files can list the same cells in a different order (unit amendment). The tree shows the winners.
  2. Every replica's candidates are identical for every target, and equal the oracle over all revisions in the remote.
  3. Every revision recorded on any replica is in the remote exactly once. Every stream's sequences are contiguous from 1.
  4. No saved edit is lost. Each write the simulation made is logged with its digest. Unless a later operation on the same replica replaced that path before that replica next ran capture, the history holds a mutation with that digest.
  5. Nothing is resurrected. A file target whose winner is `Deleted` exists on no replica, and no candidate is observed by a known mutation on its target.
- A failure prints the seed. `SIM_SEED=<n> cargo test -p brain-sync --test simulation replay -- --nocapture` replays one seed and prints each operation.

**Tests** (`tests/simulation.rs`):

| Test | Does |
| --- | --- |
| `seeds_1_to_100` | Runs in the default suite |
| `replay` | Runs the seed in `SIM_SEED`, or seed 1 |
| `soak` | `#[ignore]`. Seeds 1 to 5,000. Run once in this unit and once at the M3 gate. |

**Steps:**

- [ ] Write the driver and the tests. Run `cargo test -p brain-sync --test simulation`.
- [ ] For each failing seed: replay it, find the defect, fix it in the module that owns it, and add a named regression test beside that module that reproduces it without the simulator.
- [ ] Run the soak: `cargo test -p brain-sync --release --test simulation soak -- --ignored`.
- [ ] Add "Simulation" to `docs/sync-engine.md`: the operations, the five invariants, how to replay a seed.
- [ ] Commit: `test(sync): add the multi-replica simulation suite`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] The simulation soak passes for seeds 1 to 5,000.
- [ ] R1 to R4 each have a passing engine-level test: `converge::r1_...`, `tables::r2_...`, `tables::r3_...`, `exchange::r4_...` and `tables::r4_...`.
- [ ] Contracts in the master plan match the code.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed.
