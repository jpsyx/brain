# Sync Engine M1: Walking Skeleton Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Two replicas converge on whole small files through the real rclone daemon, with the final shape of the engine already in place: one non-blocking `step()`, every transfer a job, registers that do not depend on delivery order.

**Architecture:** Model and codec, pure register rules, a SQLite ledger, a `Remote` trait with an in-memory implementation and an rclone daemon implementation that pass one shared contract, and five pumps behind `Engine::step`. Capture is still a full scan and install is a plain rename. M2 replaces both.

**Tech Stack:** rusqlite, serde_json, sha2, uuid, `std::os::unix::net::UnixStream`, rclone `rcd`.

**Budget:** 9 h. **Gate:** see the end of this file.

Every unit follows the same five steps unless it says otherwise:

- [ ] Write the tests the unit lists.
- [ ] Run them and see each fail for the stated reason: `cargo test -p brain-sync <filter>`.
- [ ] Implement until they pass, within the unit's rules and the contracts.
- [ ] Run `cargo test -p brain-sync` and `cargo clippy -p brain-sync --all-targets -- -D warnings`.
- [ ] Update `docs/sync-engine.md` where the unit says so, bump the version, commit.

---

### M1.1: Model and canonical codec

**Kind:** ordinary. **Unit review:** yes (wire format). **Contracts:** 5.1, 5.2. **Design:** 4.2.

**Files:**
- Create: `crates/brain-sync/src/model/{mod,ids,path,target,value,revision,codec}.rs`, `crates/brain-sync/src/model/tests.rs`
- Modify: `crates/brain-sync/src/lib.rs`, `crates/brain-sync/Cargo.toml` (add `anyhow = "1"`, `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `sha2 = "0.10"`, `uuid = { version = "1", features = ["v4", "serde"] }`)

**Port from:** `git show e687c22d:src/sync/protocol/model.rs` and `codec.rs`, for shape only. The wire names, the canonical rule and the content of a revision are new: no `deny_unknown_fields`, no `protocol`, `workspace`, `previous`, `requires` or `sequence` in the content, and `at` and unknown keys added.

**Rules:**
- `canonical_bytes` writes keys in sorted order itself. It never relies on the order `serde_json::Map` iterates in.
- `decode_line` returns `CodecError::Mismatch` when the id does not match, `CodecError::Unsupported` when a target or value kind is unknown, and `CodecError::Malformed` otherwise.
- Unknown keys on the revision and on each mutation land in `ext` and are written back.
- `seal` sorts nothing in `mutations`. It rejects two mutations on one target.
- `Digest`, `RevisionId` and the UUID newtypes serialize as lowercase strings.

**Tests** (`model/tests.rs`):

```rust
#[test]
fn golden_revision_has_the_documented_id() {
    let blob: Digest = "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03".parse().unwrap();
    let mutation = Mutation {
        target: Target::File(RelPath::new("notes/a.md").unwrap()),
        value: Value::Blob { sha256: blob, len: 6 },
        observed: BTreeSet::new(),
        at: 1_763_499_990_000,
        mtime_ms: Some(1_763_499_990_000),
        ext: BTreeMap::new(),
    };
    let replica = ReplicaId("11111111-1111-4111-8111-111111111111".parse().unwrap());
    let revision = seal(replica, "member", 1_763_500_000_000, vec![mutation]).unwrap();
    assert_eq!(
        revision.id.to_string(),
        "b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c"
    );
    let placed = Placed {
        stream: StreamId("22222222-2222-4222-8222-222222222222".parse().unwrap()),
        seq: 1,
    };
    let line = encode_line(&revision, &placed).unwrap();
    assert_eq!(
        line,
        concat!(
            r#"{"actor":"member","at":1763500000000,"#,
            r#""id":"b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c","#,
            r#""mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"#,
            r#""target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"#,
            r#""sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"#,
            r#""replica":"11111111-1111-4111-8111-111111111111","seq":1,"#,
            r#""stream":"22222222-2222-4222-8222-222222222222"}"#
        )
    );
    let (decoded, at) = decode_line(&line).unwrap();
    assert_eq!(decoded, revision);
    assert_eq!(at.seq, 1);
}
```

| Test | Asserts |
| --- | --- |
| `id_ignores_stream_and_seq` | Two placements of one revision decode to the same id |
| `id_changes_when_any_content_field_changes` | Changing actor, revision `at`, replica, a value, a mutation `at`, `observed`, or an unknown key each gives a different id |
| `canonical_bytes_sort_keys_at_every_depth` | A nested object built with keys inserted `z` to `a` is written `a` to `z` |
| `canonical_bytes_reject_floats` | `1.5` anywhere is `CodecError::Malformed` |
| `unknown_fields_survive_a_round_trip_and_keep_the_id` | A line with an extra key on the revision and on a mutation decodes, and `encode_line` returns the identical line |
| `decode_rejects_a_line_whose_id_does_not_match` | `CodecError::Mismatch` |
| `decode_reports_an_unknown_target_kind` | `{"folder":"x"}` as a target gives `CodecError::Unsupported` |
| `seal_rejects_two_mutations_on_one_target` | Error |
| `rel_path_rejects_unsafe_paths` | `""`, `/a`, `a/../b`, `a//b`, `./a`, `a/` are rejected. `notes/a b.md` and a non-ASCII name are accepted. |
| `target_key_is_canonical` | The field target for table `tasks/tasks.csv`, row `10000000-0000-4000-8000-000000000001`, field `status` has key `{"field":{"field":"status","row":"10000000-0000-4000-8000-000000000001","table":"tasks/tasks.csv"}}` |

**Docs:** fill "Wire format" in `docs/sync-engine.md` from contract 5.1, including the golden example.

**Commit:** `feat(sync): add the revision model and canonical codec`

---

### M1.2: Register rules, oracle and test support

**Kind:** ordinary. **Unit review:** no. **Contracts:** 5.3. **Design:** 4.2.

**Files:**
- Create: `crates/brain-sync/src/register.rs`, `crates/brain-sync/src/clock.rs`, `crates/brain-sync/src/testing/{mod,oracle,rng,clock}.rs`

**Port from:** `git show e687c22d:src/sync/protocol/reduce.rs` and `tests/ancestry.rs` for scenarios. The old reducer needed dependency order. The new oracle does not.

**Rules:**
- `testing::oracle::reduce(revisions: &[Revision]) -> BTreeMap<Target, Vec<Candidate>>`: a mutation is a candidate when no mutation on the same target in the set lists its revision in `observed`. Candidates are returned sorted by revision id. Two passes over the input, no ordering requirement.
- `testing::rng::Rng`: xorshift64*, seeded, with `next_u64`, `below(n)`, `chance(numerator, denominator)`, `shuffle(&mut [T])`. No new dependency.
- `testing::clock::ManualClock`: `Clone`, shared, with `set(ms)` and `advance(ms)`.
- `clock::SystemClock` reads the system time.

**Tests** (in `register.rs` and `testing/oracle.rs`):

| Test | Asserts |
| --- | --- |
| `winner_is_the_greatest_at_then_replica_then_revision` | Three candidates that tie on `at`, then on replica, resolve by the next key |
| `equal_values_are_not_a_conflict` | `conflicted` is false for two candidates with one value |
| `different_values_are_a_conflict` | `conflicted` is true |
| `clamp_at_follows_the_table` | The five cases below |
| `oracle_drops_observed_mutations` | A, then B observing A, gives `{B}` |
| `oracle_keeps_concurrent_mutations` | A and B, neither observing the other, give `{A, B}` |
| `oracle_ignores_input_order` | Every permutation of a five-revision history gives the same map |

| edit | newest observed | now | result |
| --- | --- | --- | --- |
| 100 | none | 200 | 100 |
| 300 | none | 200 | 200 |
| 100 | 150 | 200 | 151 |
| 100 | 250 | 200 | 251 |
| 180 | 150 | 200 | 180 |

**Commit:** `feat(sync): add register rules and the reference reducer`

---

### M1.3: Ledger core

**Kind:** ordinary. **Unit review:** yes (ledger schema). **Contracts:** 5.3, 5.4. **Design:** 4.3, 4.11 (state directory lost, machine cloned).

**Files:**
- Create: `crates/brain-sync/src/ledger/{mod,schema,entries,registers,history,outbox,cursors,blobs}.rs`, `crates/brain-sync/src/ledger/tests.rs`
- Modify: `crates/brain-sync/Cargo.toml` (add `rusqlite = { version = "0.32", features = ["bundled"] }`)

**Rules:**
- `Ledger::open(state_dir, workspace, hardware)` creates the M1 tables of contract 5.4, sets WAL, `synchronous = NORMAL` and `busy_timeout = 5000`, and mints a replica and a stream on first open.
- Reopening with the same workspace and hardware changes nothing. A different workspace is an error. A different hardware ID mints a new replica and a new stream, resets `next_seq` to 1, clears `own_segments`, clears `seq` and `segment` on every outbox row, and keeps everything else.
- `insert_revision` implements the algorithm of contract 5.3 in one transaction and returns whether the revision was new.
- Recording a local revision is one transaction: insert it, set `disk` and `shown` for each of its targets, and append it to `outbox` with the next `ord`.
- Schema steps are forward-only functions in `schema.rs`, keyed by `schema_version`. Later milestones append steps and never edit an existing one.
- No function in this module touches the network or reads a workspace file.

**Tests** (`ledger/tests.rs`):

| Test | Asserts |
| --- | --- |
| `open_creates_the_schema_and_a_stable_identity` | Two opens return the same replica and stream |
| `a_different_hardware_id_mints_a_new_replica_and_stream` | Both change, outbox rows survive with `seq` cleared |
| `a_different_workspace_is_refused` | Error naming both IDs |
| `inserting_a_revision_twice_changes_nothing` | Second insert returns false, tables identical |
| `registers_match_the_oracle_for_every_delivery_order` | Four hand-built histories (linear chain, fork, fork then merge, delete against edit), every permutation |
| `registers_match_the_oracle_for_random_histories` | Seeds 1 to 200: up to 30 revisions over 5 targets from 3 replicas, each observing a random subset of what its author had seen, delivered shuffled |
| `a_mutation_arriving_after_its_observer_is_never_a_candidate` | Insert B (observes A), then A: candidates are `{B}` |
| `a_local_revision_observes_the_shown_set_and_replaces_it` | After recording, `shown` is `{new}`, `disk` is the new value, the outbox has one more row |
| `every_insert_marks_its_targets_dirty` | `dirty` lists each target once |

**Docs:** fill "Ledger" in `docs/sync-engine.md`: location, tables, the rule that no transaction spans I/O.

**Commit:** `feat(sync): add the ledger with order-independent registers`

---

### M1.4: Remote trait, in-memory remote and the remote contract

**Kind:** ordinary. **Unit review:** no. **Contracts:** 5.5, 5.6. **Design:** 4.8.

**Files:**
- Create: `crates/brain-sync/src/layout.rs`, `crates/brain-sync/src/remote/mod.rs`, `crates/brain-sync/src/testing/memory.rs`
- Create: `crates/brain-sync/tests/support/{mod,contract}.rs`, `crates/brain-sync/tests/remote_contract.rs`

**Rules:**
- `MemoryRemote` is `Clone` and shares its state, so several engines can use one store.
- A job in `MemoryRemote` completes on the first `job()` call after it starts, unless held.
- Test controls on `MemoryRemote`: `hold(key_prefix)` keeps jobs that touch a matching key `Running` until `release(key_prefix)`. `fail_next(n)` makes the next `n` calls return `RemoteError::Unavailable`. `keys()` lists every key. `counts()` returns how many puts, gets and lists ran. `set_mod_time(key, ms)`.
- `delete` of a missing key succeeds.
- `tests/support/contract.rs` holds `pub fn check(remote: &dyn Remote, scratch: &Path)`. It is the single statement of what a remote must do. M1.5 runs it against the daemon and M1.8 against B2.

**Tests.** `contract::check` asserts, in order:

| # | Check |
| --- | --- |
| 1 | `list` of a prefix that does not exist is empty |
| 2 | An `Overwrite` put, then `stat`, returns the size. A get returns identical bytes. |
| 3 | `list("heads")` returns the key just written under `heads/` and nothing from other prefixes |
| 4 | An `Immutable` put of a new key succeeds. The same bytes again succeed. Different bytes end as `RemoteError::Immutable` and the stored bytes are unchanged. |
| 5 | `start_put_objects` with no names uploads nothing. With two of three staged files it uploads exactly those two to `objects/<name>`. Running it again succeeds. |
| 6 | Overwriting a head with a file whose modification time is one second later changes the entry's `mod_time_ms`. Overwriting it again with different bytes of the same size and time replaces the bytes. |
| 7 | `delete`, then `stat`, returns `None`. Deleting again succeeds. |
| 8 | A get of a missing key ends `Failed` |
| 9 | `generation()` returns the same value twice |

`tests/remote_contract.rs` runs `check` on `MemoryRemote`. Further tests in `testing/memory.rs`:

| Test | Asserts |
| --- | --- |
| `a_held_job_stays_running_until_released` | `Running`, then `Done` after `release` |
| `fail_next_makes_calls_unavailable_then_recovers` | Two failures, then success |
| `layout_names_match_the_contract` | `object`, `head` and `segment` produce the exact strings of contract 5.5 for fixed inputs |

**Commit:** `feat(sync): add the remote trait and an in-memory remote`

---

### M1.5: rclone daemon transport

**Kind:** ordinary. **Unit review:** no. **Contracts:** 5.6, 5.7. **Design:** 4.8, D5.

**Files:**
- Create: `crates/brain-sync/src/remote/daemon/{mod,http,rc,jobs}.rs`
- Modify: `crates/brain-sync/tests/remote_contract.rs`, `crates/brain-sync/tests/support/mod.rs`

**Rules:**
- The HTTP client is contract 5.7 exactly: HTTP/1.0, one request per connection, read to end of stream, 30 s read and write timeouts on the socket.
- `RcloneDaemon::start` creates the socket directory, removes a stale socket file, spawns the child with `spec.env` added to the inherited environment, and waits up to 10 s for a successful `rc/noop`.
- The child's stdout and stderr go to null. Credentials are never placed in arguments or files.
- Dropping the daemon sends `core/quit`, waits up to 3 s, then kills the child and removes the socket directory.
- An rc error whose text contains `immutable file modified` maps to `RemoteError::Immutable`. A connection failure or timeout maps to `RemoteError::Unavailable`. HTTP 404 from `operations/list` is an empty list.
- `job()` on an id the daemon no longer knows returns `JobState::Failed("unknown job")`.
- For tests, `RcloneDaemon::rc_raw(command, body) -> Result<serde_json::Value, RemoteError>` is public.
- `tests/support/mod.rs` gains `local_daemon(remote_dir: &Path, state_dir: &Path) -> Option<RcloneDaemon>`, which returns `None` and prints the skip line when `rclone` is not on `PATH`. The local fs string is the directory path itself.

**Tests:**

| Test | Asserts |
| --- | --- |
| `remote_contract::daemon_on_a_local_directory` | `contract::check` passes |
| `http::parses_a_response_with_a_body` | Unit test on canned bytes: status, body |
| `http::reports_a_non_200_status_with_the_error_text` | The rc `error` string is surfaced |
| `daemon::the_socket_path_stays_under_the_limit` | For a 200-character state directory the path is at most 100 bytes |
| `daemon::dropping_it_stops_the_child` | After drop, the child has exited and the socket directory is gone |
| `daemon::credentials_are_not_in_the_child_arguments` | The spawned argument list contains none of the `spec.env` values |

**Docs:** fill "Remote layout" in `docs/sync-engine.md`, and add a "Transport" subsection with the rc mapping table of contract 5.7.

**Commit:** `feat(sync): drive a long-lived rclone daemon over a unix socket`

---

### M1.6: The five pumps and `Engine::step`

**Kind:** ordinary. **Unit review:** no. **Contracts:** 5.3, 5.5, 5.8. **Design:** 4.4, 4.5.

**Files:**
- Create: `crates/brain-sync/src/{config,engine,resolve}.rs`, `crates/brain-sync/src/capture/{mod,scan,stage}.rs`, `crates/brain-sync/src/publish/{mod,segment,head}.rs`, `crates/brain-sync/src/discover/mod.rs`, `crates/brain-sync/src/materialize/mod.rs`
- Create: `crates/brain-sync/tests/pipeline.rs`
- Modify: `crates/brain-sync/tests/support/mod.rs`

**Rules.**

*Open.* `Engine::open` creates the directories of contract 5.8 and fails when `root` and `staging_dir` are on different devices (compare `MetadataExt::dev`).

*Store check.* Before the first publish or discover of a session: `stat(format.json)`. Absent: write it with an `Immutable` put. Present: fetch it and require `protocol == 2`, the same workspace, and an empty `required` list. A mismatch is an error that stops publish, discover and materialize, and leaves local files untouched.

*First contact.* Until the first discover cycle of a ledger's life has completed, capture does not run (clarification C16). The ledger records that it completed. This is what lets a joining replica adopt its files instead of publishing them again.

*Capture* (this milestone's version). `Reconcile` walks `root`, skips the staging directory and any name that starts with `.brain-`, and considers regular files only. `Hints` considers the hinted paths only. For each path:
1. Compare `lstat` with `entries`. Same size, mtime and inode: skip.
2. Clone the file into the staging directory with `std::fs::copy`, hash the clone with SHA-256 while streaming, and move it to `objects/<aa>/<hex>`. Same digest as `entries`: update the stat fields only.
3. Otherwise apply the capture or adoption rule of contract 5.3. `at` is `clamp_at(mtime, newest at among shown, now)`.
4. A path in `disk` that no longer exists becomes a `Deleted` mutation with `at` set by `clamp_at(now, ...)`.

All mutations of one pass form one revision.

*Publish pump.* Reads the outbox in `ord` order.
1. Blobs needed by the outbox with `remote = 0`: start one `start_put_objects` job when none is running. When it ends `Done`, set `remote = 1`.
2. When the leading revisions have all their blobs remote and no segment is pending: assign the next sequences, write the segment file to `outgoing/`, record `seq` and `segment` on those outbox rows and the new `next_seq` in one transaction, then start an `Immutable` put of the segment.
3. Segment done: add it to `own_segments`, write the head file, start an `Overwrite` put of the head.
4. Head done: set `stream` and `seq` on the revisions, delete the outbox rows, delete the outgoing files, unlink staged blobs that are now remote and set `staged = 0`.

On start, outbox rows that already have a `segment` resume at step 2's put. A missing segment file is rebuilt from the rows: same sequences, same bytes, same name.

*Discover pump.* Runs a cycle when `work.discover` is set and none is in flight.
1. `list("heads")`. For each stream other than the engine's own whose `(mod_time_ms, size)` differs from `cursors`: get the head into `incoming/`.
2. Head fetched: when `last_seq` is past the cursor, pick the segments that cover the gap from the head's list. If the list does not reach back far enough, `list("logs/<stream>")` and pick by name. Get each.
3. When the next segment in sequence order is present: decode every line, require contiguous sequences, insert all revisions and advance the cursor in one transaction. A line that fails to decode stops that stream for this cycle and is reported. M2.6 refines this.
4. When every changed head is consumed, store its `(mod_time_ms, size)`.

*Resolve.* For each dirty `File` target: winner's value equals `disk`: update `shown` per contract 5.3 and clear dirty. Otherwise leave it for materialize.

*Materialize pump* (this milestone's version). For each dirty `File` target whose winner differs from `disk`:
1. Blob winner not staged: get `objects/<aa>/<hex>` into `incoming/<hex>.part`, verify its SHA-256, move it into `objects/`. A digest mismatch deletes the file and is reported.
2. Revalidate: if the path's `lstat` no longer matches `entries` (or the path exists and `entries` has no row), hint the path so capture runs first, and stop for this target.
3. Install: clone the staged blob to a temp file in the staging directory, set its modification time from `mtime_ms`, create parent directories, rename it over the path. For a `Deleted` winner, remove the file, then remove parent directories upward while `remove_dir` succeeds, stopping at the root.
4. In one transaction: update `entries`, apply the materialize row of contract 5.3, clear dirty. Add the path to `StepReport::applied` and call the `on_applied` callback once per step with all applied paths.

*`run_until_settled`* sleeps 5 ms between steps and returns an error when the timeout passes.

**Tests** (`tests/pipeline.rs`, on `MemoryRemote`). `tests/support/mod.rs` gains:

```rust
pub struct Replica { pub dir: tempfile::TempDir, pub engine: Engine, pub clock: ManualClock }
impl Replica {
    pub fn new(remote: Box<dyn Remote>, workspace: WorkspaceId, hardware: &str) -> Self;
    pub fn write(&self, path: &str, content: &str, mtime_ms: i64);   // creates parents, sets the mtime
    pub fn read(&self, path: &str) -> Option<String>;
    pub fn delete(&self, path: &str);
    pub fn sync(&mut self) -> StepReport;                             // all work, 30 s timeout
    pub fn tree(&self) -> BTreeMap<String, Vec<u8>>;                  // every file under the workspace root
}
```

The replica's workspace root, state directory and staging directory are three subdirectories of `dir`.

| Test | Asserts |
| --- | --- |
| `a_new_file_is_published_as_object_segment_and_head` | Remote keys are `format.json`, one object, one segment named `...0000000000000001-0000000000000001.<16 hex>.jsonl`, one head with `last_seq` 1 |
| `a_second_replica_materializes_the_file_with_its_mtime` | Same bytes and same modification time, to the millisecond |
| `an_unchanged_tree_publishes_nothing` | Second `sync` reports 0 published and the put count is unchanged |
| `an_edit_observes_the_previous_revision` | The second segment's mutation lists the first revision id in `observed` |
| `a_deletion_propagates_and_empty_parents_are_removed` | File and its now-empty directory are gone on the second replica |
| `a_touched_but_identical_file_creates_no_revision` | New mtime, same bytes: 0 captured |
| `publish_resumes_after_a_failure_between_segment_and_head` | With the head put failing once, the next steps finish. One segment exists and the head says `last_seq` 1. |
| `discover_applies_segments_in_order_and_advances_the_cursor` | Three publishes on A, one `sync` on B: all three files present, cursor at 3 |
| `a_store_for_another_workspace_is_refused` | Error. Nothing written remotely or locally. |
| `a_store_with_an_unknown_required_feature_is_refused` | Error. Local files untouched. |
| `open_refuses_a_staging_directory_on_another_device` | Skipped with a note when the test machine has one volume |
| `applied_paths_are_reported_once_per_step` | The callback receives the installed paths |

**Docs:** fill "Pipeline" in `docs/sync-engine.md` with the five stages and what each reads and writes.

**Commit:** `feat(sync): add the pipeline and the non-blocking engine step`

---

### M1.7: Convergence, R1 and join

**Kind:** ordinary. **Unit review:** no. **Design:** 4.2 (table of cases), 5 (join), Appendix C (join on identical trees).

**Files:**
- Create: `crates/brain-sync/tests/converge.rs`, `crates/brain-sync/tests/daemon_local.rs`

**Rules:** tests only. A failure here is a defect in M1.2 to M1.6 and is fixed in the module that owns it.

**Tests** (`tests/converge.rs`, on `MemoryRemote`):

| Test | Scenario and assertion |
| --- | --- |
| `two_replicas_converge_on_disjoint_edits` | A writes `a.md`, B writes `b.md`, both sync twice. Trees are equal and hold both files. |
| `r1_a_later_local_edit_survives_its_own_earlier_upload` | A writes B-version and syncs. A writes C-version. A runs discover and materialize only. `a.md` still holds C. After a full sync on A and B, both hold C and there is no conflict. |
| `concurrent_edits_converge_to_the_newer_one` | A and B both edit `a.md` from a common version, B's mtime later. After both sync twice, both hold B's bytes. The ledger on each shows two candidates. |
| `an_edit_after_resolution_collapses_the_conflict` | Continue the previous case: A edits the file again. After sync, each ledger shows one candidate. |
| `joining_with_an_identical_tree_adopts_everything` | A has 20 files and syncs. B starts with a byte-identical tree. B syncs. B captured 0 revisions, the remote get count for `objects/` is 0, and no target has two candidates. |
| `joining_with_a_different_file_keeps_the_newer` | As above with one file differing. Both replicas end with the newer bytes and the older is a second candidate. |
| `three_replicas_converge_after_interleaved_edits` | Scripted edits and deletes on three replicas, synced in a fixed interleaving. All three trees are equal. |

`tests/daemon_local.rs`, through two `RcloneDaemon` instances on one local directory, skipped without rclone: `two_replicas_converge_through_the_daemon`, `r1_through_the_daemon`, `join_through_the_daemon_downloads_nothing`. These repeat three of the cases above.

**Commit:** `test(sync): prove convergence, R1 and join at engine level`

---

### M1.8: Measure the daemon on real B2

**Kind:** ordinary. **Unit review:** no. **Design:** 4.8 (fallback), 7, Appendix C (first risk).

**Files:**
- Create: `crates/brain-sync/tests/b2.rs`
- Modify: `crates/brain-sync/tests/support/mod.rs`, `docs/sync-engine.md`

**Rules:**
- Every test in `b2.rs` is `#[ignore]` and returns early with a printed note when `.env` at the worktree root is missing. The root is `concat!(env!("CARGO_MANIFEST_DIR"), "/../..")`.
- `support::b2_env()` reads `BRAIN_DEV_B2_BUCKET`, `BRAIN_DEV_B2_KEY_ID` and `BRAIN_DEV_B2_APP_KEY` from that file. It never prints a value.
- Plain remote: env `RCLONE_CONFIG_BRAIN_TYPE=b2`, `RCLONE_CONFIG_BRAIN_ACCOUNT`, `RCLONE_CONFIG_BRAIN_KEY`; fs `BRAIN:<bucket>/sync-engine-tests/<run uuid>/plain/brain-sync-v2`; legacy fs `BRAIN:<bucket>/sync-engine-tests/<run uuid>/plain`.
- Crypt remote: additionally `RCLONE_CONFIG_BRAINCRYPT_TYPE=crypt`, `RCLONE_CONFIG_BRAINCRYPT_REMOTE=BRAIN:<bucket>/sync-engine-tests/<run uuid>/crypt`, and `RCLONE_CONFIG_BRAINCRYPT_PASSWORD` set to the output of `rclone obscure <random password>`; fs `BRAINCRYPT:brain-sync-v2`; legacy fs `BRAINCRYPT:`.
- Each test purges `sync-engine-tests/<run uuid>` at the end with `operations/purge` through `rc_raw`, also when an assertion failed.
- Timings are printed as a table. This file is the opt-in harness, so it may measure time. It asserts on behavior only.

**Tests:**

| Test | Does |
| --- | --- |
| `contract_on_b2_plain` | `contract::check` |
| `contract_on_b2_crypt` | `contract::check` |
| `reputting_an_identical_object_transfers_nothing` | After the second put, `core/stats` for that job group shows zero bytes. Plain and crypt. |
| `a_head_overwrite_changes_the_listed_mod_time` | Plain and crypt |
| `legacy_copy_is_server_side` | Put a 16 MB object under the legacy root, `start_copy_from_legacy`, assert the job's stats report a server-side copy and no transferred bytes. Plain and crypt. Record whether the legacy listing carries a SHA-1 in each mode. |
| `measure` | Median of five for: daemon start to first call, `list("heads")` with two heads, segment put (1 KB), head put, `start_put_objects` with 1 and with 10 blobs, get (1 KB), two-replica small edit from capture to materialized. Plain and crypt. |

**Steps:**

- [ ] Write the tests. Run `cargo test -p brain-sync --test b2 -- --ignored --nocapture --test-threads 1`.
- [ ] Fix anything the contract found. A behavior that differs between B2 and the local remote is fixed in `remote/daemon/` and pinned by a contract check.
- [ ] Record the `measure` table in "Measured performance" in `docs/sync-engine.md`, with the date and the rclone version.
- [ ] Apply the decision rule: let P be the plain-B2 median of one-blob `start_put_objects` plus segment put plus head put. If P is under 1.5 s, continue. If not, stop and report P with three options: upload the blob and the segment in one batch call, raise the budget, or use the batched-CLI fallback of design 4.8.
- [ ] Commit: `test(sync): measure the rclone daemon on real B2`

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] `cargo test -p brain-sync --test daemon_local` passes with rclone installed.
- [ ] The B2 table is in `docs/sync-engine.md` and the decision rule of M1.8 passed or was resolved by the owner.
- [ ] Contracts 5.1 to 5.8 in the master plan match the code. Any difference is corrected in the master plan in this milestone's last commit.
- [ ] Milestone review, one fix round.
- [ ] Progress file entry completed, including the measured numbers.
