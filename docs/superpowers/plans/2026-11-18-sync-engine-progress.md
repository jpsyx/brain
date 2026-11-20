# Sync engine: progress

One entry per milestone, at most 80 lines each. Format: section 2.6 of the plan.

## M0 Foundation
Started: 2026-11-19 10:53 EST  Finished: 2026-11-19 12:11 EST  Budget: 3 h  Spent: 1.3 h
| Unit | Commit | Note |
| --- | --- | --- |
| M0.1 | 980e41d8 | archived the old branch as tag archive/sync-provenance, carried over sync_repro tests, removed old worktree |
| M0.2 | 747f4403, f87866fb | workspace with default-members, brain-sync crate, run.sh rebuilds on crates/ changes, tests for run.sh and installer, docs |
Gate: cargo test --release --workspace (4533 passed) and clippy -D warnings passed. Milestone review: 1 Important and 4 Minor fixed in f87866fb.
Contract changes: none.
For the next milestone:
- A scratch HOME breaks rustup. For manual rebuilds also set RUSTUP_HOME and CARGO_HOME to the real toolchain (see docs/sync-engine.md).
- Pipe diffs into git apply with git diff --no-ext-diff --no-color.
- Plain cargo test and clippy at the root now cover both crates (default-members).
- fmt differences in src/skills/reconcile.rs and tests/brain_skill_contract/agenda.rs predate M0; leave them.

## M1 Walking skeleton
Started: 2026-11-19 12:15 EST  Finished: 2026-11-19 15:20 EST  Budget: 9 h  Spent: 3.1 h
| Unit | Commit | Note |
| --- | --- | --- |
| M1.1 | 2a0720fd, 158f3fe7 | model and canonical codec; review fix: id check on encode, duplicate keys and integer range rejected |
| M1.2 | 0cb4d1c1 | register rules, oracle, Rng, ManualClock |
| M1.3 | 3e46f40b | ledger; unit review approved, 1 Minor fixed in M1.6 |
| M1.4 | 8612e7f0 | Remote trait, MemoryRemote, shared contract check |
| M1.5 | a4d0c51c | rclone daemon transport; 5.7 amended; crypt immutable check in remote/daemon/verify.rs (c. 41161c01) |
| M1.6 | 68b15ea8 | five pumps and Engine::step |
| M1.7 | 564e5526 | convergence, R1, join, through MemoryRemote and the daemon |
| M1.8 | 41161c01 | real B2 harness and measurements |
| review | 759ba071..e02cb9cf | joiner no longer resurrects remotely deleted files, own-head check after ledger rollback, lost staged blob re-staged or deferred, segment rebuild, daemon socket cleanup, contract text |
Gate: cargo test --release --workspace (4649 passed, 0 failed) and clippy -D warnings passed; daemon_local ran with rclone 1.76. tests/status_read_only concurrent_status_commands_preserve_an_active_generation_and_durable_state is flaky (about 1 in 2 alone, skills reconcile refresh_failed), unrelated to the crate; it failed once in the first gate run and passed in later ones.
Measured (rclone 1.76.0, median of 5, plain/crypt ms): daemon start 472/531; list heads 20/24; segment put 298/210; head put 258/200; put_objects 1 blob 307/202; 10 blobs 1229/1059; get 1 KB 77/82; two-replica edit capture to materialized 1268/978. P (one blob + segment + head, plain) 864 ms in the recorded run, so M1.8's rule passed; across 4 runs P was 2278, 994, 1010, 864 ms (B2 upload latency spread, run 1 over 1.5 s). Legacy listing has SHA-1 on plain, none on crypt. All background jobs, nothing waits on them.
Contract changes: 5.1 (integers defined, duplicate keys Malformed, encode_line checks id), 5.2 (encode_content, decode_content), 5.3 (adoption and capture rows, missing disk), 5.4 (meta key contacted), 5.5 (no sequence reuse, rebuild placed segment, backwards head is an error), 5.6 (immutable job outcome is Err(Immutable)), 5.7 (real rc behavior, IgnoreTimes, crypt verify, leftover socket), 5.8 (StepReport::deferred, M2/M3 field notes). M1 trait omits legacy methods until M6.
For the next milestone:
- Known M1 limits for M2 pending rows: one bad path (not a directory, unreadable dir, directory or symlink at a winner path) stops the whole step and run_until_settled never settles; applied paths are dropped when a later install errors; an undecodable foreign segment blocks first contact forever (decouple in M2.6).
- Engine::open has no adapters parameter and EngineConfig lacks excludes, max_size, max_delete_percent, large_threshold (M2/M3 add them).
- Poll jobs with backoff, never tight: every rc call makes a job entry kept 10 min.
- Crypt remotes have no hashes: immutable put of same-size different bytes needs the verify step (start_copy_from_legacy has the same limit in M6).
- Crate tests use Replica in tests/support; scenarios in tests/support/scenarios.rs run on both transports.

## M2 Scale and durability
Started: 2026-11-19 15:20 EST  Finished: 2026-11-19 22:55 EST  Budget: 14 h (tripwire 21 h)  Spent: about 4.7 h of agent work (wall clock 7.6 h, including a 2.9 h pause for a session limit)
| Unit | Commit | Note |
| --- | --- | --- |
| M2.1 | f057778a | stat-gated capture, policy, per-path pending rows |
| M2.2 | 5e1a6d1d | missing root emits no tombstones, delete guard, confirm_deletes |
| M2.3 | ba093000 | revisions of at most 1,000 and segments of at most 5,000 mutations, streamed |
| M2.4 | 65c5c1e8, fc429b1f | guarded exchange and apply journal; unit review: step-2 fingerprint journaled, recovery finishes like a live install |
| M2.5 | 0c250888, 3cf79143 | six transfer slots, publish-time sequences; unit review: control slot claim, outbox scan cursor, atomic head file |
| M2.6 | 80d670f3 | lazy fetch, missing_object and unreadable_revision rows, first contact no longer blocked |
| M2.7 | 128f6c90 | every CrashPoint wired, open-time sweep, stale daemon replaced, examples/engine.rs |
| M2.8 | 421808d1 | scale harness (opt-in) and Measured performance table |
| review | 02a24526..576a93ac | guard held in hinted passes, staged blobs dropped, large revision no longer holds unrelated edits, batched joins, policy change revisits skipped targets, pending rows cleared, indexes |
Gate: cargo test --release --workspace (3987 passed in the second run plus the rest; 4754 passed, 0 failed in the first) and clippy -D warnings passed; tests/recovery passed with rclone 1.76. status_read_only concurrent_status_commands... failed once in the second full run, passed 3 of 3 alone (the M1 backlog flake).
Measured (Apple M4 Max, release, final run): reconcile 10k unchanged 78 ms (budget 100), 100k 535 ms (1 s), hashed 0; first capture of 100k files 49.8 s (498 us per file); one-file edit 0.43 ms empty vs 0.63 ms with 50k revisions (budget 2x and 50 ms); 4 GB sparse file through the daemon: upload 16.3 s, download 16.0 s, example peak 4.8 MB (budget 150 MB), daemon peak 75 MB; small edit during a 2 MB/s 4 GB upload: capture to head 1,484 ms (budget 3 s); publish latency local daemon median 46 ms; join of 11,000 files 8.1 s memory remote, 10.9 s local daemon (was quadratic: 1,000 files 39 s before the fix). All background work, nothing in Brain waits on it.
Contract changes: 5.4 (pending keyed by path and kind; applies journal columns and state; schema steps 3 to 5, policy meta key, dirty.mark), 5.5 (segments upload in order before one head, placement sequences without gap, head going backwards is a stream row), 5.6 and 5.7 (Remote::start_get_objects, RcloneDaemon::pid), 5.8 (PendingKind, PendingRow), test hook after_clone, M2.4 steps 3 and 7 (fsync per file, F_FULLFSYNC once per group).
For the next milestone:
- Engine::open still has no adapters parameter (M3 adds it); EngineConfig now has excludes, max_size, max_delete_percent, large_threshold.
- Backoff of 1 s to 60 s applies to blob jobs only; a failed control job still ends the step with an error.
- Known and accepted: a failed cancel at shutdown can let an old head upload overwrite a newer head; a runner killed while its daemon starts can race the next start once.
- Batch download (start_get_objects) is verified on local and crypt-local remotes only, not on real B2; M7 should cover it.
- A hinted pass records no tombstones while a delete_guard row is open; only a full reconcile clears the row.
- testing/memory.rs is at the 400-line limit; split before growing it.

## M3 Tables and conflicts
Started: 2026-11-19 22:50 EST  Finished: 2026-11-20 04:15 EST  Budget: 11 h (tripwire 16.5 h)  Spent: about 4.5 h of agent work (wall clock 5.4 h)
| Unit | Commit | Note |
| --- | --- | --- |
| M3.1 | 006cac16 | list, restore, dismiss conflicts on files |
| M3.2 | e565fbe7, 360adae7 | documents and adapters; unit review: revived row deletable, journal recovery, path safety, missing required table, shown rule |
| M3.3 | 34867994, e275a19a, 7209d23b, a6b7982a | task and habit CSV adapter; review: project list rule, key order kept, filled cells not published, write refuses what read rejects, temp sweep |
| M3.4 | 210cb19e, a68dfe43 | metadata adapter; review: no ghost file after archive, numbers kept verbatim, list rule |
| M3.5 | 48c93978, 5c6d967f | simulation suite; soak found one defect (stale index entry hid a save of the same bytes after a crash) |
| review | cf23a141, 73564aad, ee0cf8f9, 3193f867 | conflicts follow the row rule and are linear, guarded replace so a save during a document write is kept, filled cells recovered, failed writes retried, one busy store per step |
Gate: cargo test --release --workspace (4,902 passed, 0 failed), clippy -D warnings, soak seeds 1 to 5,000 (1,305 s) all passed after the review fixes; R1 to R4 tests present (converge::r1_, tables::r2_, r3_, r4_, exchange::r4_). Milestone review: no Critical, 3 Important and 3 Minor fixed.
Measured: simulation 5.6 to 5.7 seeds per second in release (disk flushes dominate); seeds_1_to_100 about 20 s; conflicts() on 1,500 rows x 24 fields with 500 deleted rows 844 ms before, 266 ms after (debug build). Nothing here waits on the network.
Contract changes: 5.3 (row tombstones observe their fields, row conflicts by the row rule, adoption by the row rule, shown rule), 5.4 (schema steps 6 and 7: documents journal, written cells and fingerprint), 5.8 (Engine::open takes adapters), 5.9 (Invalid wherever read would be, absent file refused when the ledger knows cells, header-only file for required tables, fills are not edits, verbatim metadata numbers, guarded replace answers Busy, one Busy ends the pump's document writes).
For the next milestone:
- Engine::open takes adapters now; Brain builds them with sync::v2::table::adapters(workspace).
- Capture skips .brain-* files; adapters sweep stale .brain-sync-*.tmp under the task-store lock.
- conflicts() still reads every candidate of documents with deleted rows; do not poll it per step in M4 status.
- A hinted pass and a failed document write are retried on later pumps; one Busy store ends that step's document writes.
- testing/memory.rs is at the 400 line limit; split before growing.
- The soak takes about 22 min in release; run it once per milestone.

## Backlog
- Flaky test status_read_only::concurrent_status_commands_preserve_an_active_generation_and_durable_state (skills refresh_failed under load) (found in M1)
- Plain-B2 upload latency varies 80 ms to over 1 s per 1 KB put; one crypt run had a 9 s two-replica median. Revisit if M7 budgets miss (found in M1)
- Batch download via start_get_objects untested on real B2 (found in M2)
- Failed cancel at shutdown can let an old head upload overwrite a newer head (found in M2)
- Delete guard no longer covers .METADATA.json removals: count a document whose keys all become Deleted as one entity (found in M3 review, F7)
- File installs ignore adapter claims: a File revision at a claimed path (from an engine without adapters) would replace the document without the lock or merge (F8)
- Simulation strength: invariant 4 accepts a matching value from any replica and the workload has 3 values; restore, dismiss, domain-rule adapters, metadata documents and saves during a write are not exercised; replica ids are random so replay is not exact (F9)
- Daemon start race: a runner killed while its rclone daemon starts leaves a daemon that later binds the shared socket path; the next runner's daemon can lose its socket and the runner never restarts its transport, so every pass fails until it exits. The example's --runner retries opening, which covers a failed start but not a lost socket (found in M4.2 review)
- Legacy dedupe_habit_occurrences copies the duplicate's task_uuid into the surviving row (found in M3.3, legacy path left alone)
