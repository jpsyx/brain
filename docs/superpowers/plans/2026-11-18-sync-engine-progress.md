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

## Backlog
- Flaky test status_read_only::concurrent_status_commands_preserve_an_active_generation_and_durable_state (skills refresh_failed under load) (found in M1)
- Plain-B2 upload latency varies 80 ms to over 1 s per 1 KB put; one crypt run had a 9 s two-replica median. Revisit if M7 budgets miss (found in M1)
