# Sync engine: progress

One entry per milestone, at most 80 lines each. Format: section 2.6 of the plan.

## Status and what is next (read this first)
Updated: 2026-12-06. M8 Part A is done: both of the owner's Macs run the new engine for both synced workspaces (`family`, then `brain`), and the owner confirmed the gate on 2026-12-06. `main` was pushed on 2026-12-06. Numbers: the M8 Part A entry below.

What to work on next, in order:
1. Install the M8 download fix (0.112.77) on both Macs: quit Brain on both, `./install.sh` on each from the pushed checkout. Before it, every file download listed the whole store on B2 (about 10 s at 7,600 objects), so a note edit took about 18 s to reach the other Mac.
2. The clean period (runbook section 8): several days of normal use with no unexplained conflicts, no pending paths and a clean `brain sync repair` on both Macs.
3. M8 Part B (retire the legacy engine) starts only when the owner says the clean period is over. New worktree `wt new refactor retire-legacy-sync`.
4. Anything else: the Backlog below. New from the cut-over: symlinks stay listed as not syncing, any command naming a workspace starts its runner, one-Mac-only legacy conflict copies are published at join, and a batch download job ends `Done` when rclone could not list its source. Older items worth picking first: the M7.6 minors line, the real-B2 harness timing from the write instead of the runner's hint, and the M6 review items about rollback and pinned-to-protocol-1 Macs.
5. The project-management log's PROJ-2 (BR-20 to BR-30) and the bisync tasks BR-6, BR-7 and BR-11 were cancelled on 2026-12-05. This file, not the PM log, holds the remaining sync-engine work.

Proof it is ready (2026-12-02 to 2026-12-05): clippy `-D warnings` clean; full suite with only load flakes that pass alone; simulation soak passed; scale harness 10 of 10; real B2 harness passed clean on 0.112.72 code (plain / crypt small edit 1.2 s / 3.2 s, accepted exception 5 s). See the M7 and M7.6 entries.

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

## M4 Runner and scheduling
Started: 2026-11-20 04:20 EST  Finished: 2026-11-20 08:35 EST  Budget: 7 h (tripwire 10.5 h)  Spent: about 4.2 h of wall clock, all agent work
| Unit | Commit | Note |
| --- | --- | --- |
| M4.1 | e821b0f7 | adaptive scheduler, 16 tests |
| M4.2 | c235c9b5, 692e4a50 | requests, election, runner loop, client; unit review: edits join a running pass, lock file truncated and pid checked before signalling, exiting handshake, Stop names its runner, counted leases, tests for each |
| M4.3 | 13de1720 | read-only Status, conflicts and apply_generation maintained by the runner |
| M4.4 | 088f89f6 | FSEvents watcher in src/sync/v2/watch.rs, no new dependency |
| gate | 7b4aa0cd | idle CPU recorded in docs/sync-engine.md |
| review | d43e501f, 5c017265, 58fa7fc5 | counts written during a long pass, failing poll lets an idle runner exit, engine hints captured between passes, read events not hinted, lease reopens its ledger, wait tests |
Gate: cargo test --release --workspace --no-fail-fast (4,976 passed, 1 failed) and clippy -D warnings passed. The one failure differed per run and passed alone: workspace_capabilities frontend_lifecycle (skills install busy) in one run, server_lifecycle recovery in the other; both are load flakes outside the crates (add to the M1 skills flake family). Milestone review: no Critical, 2 Important and 5 Minor fixed; 2 Minor to Backlog.
Measured (Apple M4 Max, 10,000 files, local rclone remote, first 2 min after a pass, polling every 5 s): idle CPU 0.10 percent runner plus 0.03 percent rclone daemon over 60 s by CPU time (budget 0.5); ps %cpu mean 0.02, max 0.2. Nothing here waits on the network or on Brain.
Contract changes: 5.4 (schema step 8: requests, attempts, status, transfers, frontends through ledger::Board), 5.8 (StepReport::checked, hint rules), 5.10 (RunOptions::retry/new, RunnerLock::state_dir/info, RequestKind::as_str/parse, RequestArgs serde and runner, Status/Phase as in M4.3, counts written after unsettled steps that installed something), scheduler Timing and retry_at.
For the next milestone:
- M5.1 wires `skipped` for the watcher: it must also match a skipped directory's own path (for example .git), and `overflow` to a Reconcile request.
- stop_runner returns once the runner it asked is gone, even if a newer one took the lock; the installer (C9) must loop for no runner at all.
- Brain reloads on apply_generation, which now rises during a long upload; hooks on applied paths still run at pass settle.
- A failed start reconcile keeps the runner retrying (5 s to 300 s) even without a frontend, by choice.
- tests/status.rs and tests/runner_rows.rs take about 6 s each (they wait for the 5 s poll tier).

## M5 Brain integration
Started: 2026-11-20 08:25 EST  Finished: 2026-11-24 EST  Budget: 13 h (tripwire 19.5 h)  Spent: about 9 h of agent work (wall clock about 4 days with pauses)
| Unit | Commit | Note |
| --- | --- | --- |
| M5.1 | 53824a44 | selector, config, hidden runner, client; 0.111.0 |
| M5.2 | 0ba001c6 | sync, status, repair, check; discover failure no longer fails the pass (M4 backlog fixed) |
| M5.3 | c330dbbe | conflicts, restore, dismiss, resolve; skills branch on JSON version |
| M5.4 | 0dd2f637 | TUI lease, footer, reload on apply_generation, triage gate, conflict overlay (model-level test, no PTY) |
| M5.5 | 1be6a924 | task command hints; 5 s same-process spawn rule |
| M5.6 | 16146829, 26ddce93 | quiet seam, hooks, guard test; unit review fix: durable skill-render marker, recovered installs reported, guard stronger |
| M5.7 | 759989b6, 6b11ab66 | receiver; flake root cause was a product bug (requests.counts, schema step 9) |
| M5.8 | 298f3654 | leases (schema step 10), protect/unprotect, editor registers a lease |
| M5.9 | 4ec79513 | setup merges the sync block, binds v2, stop runner then Sync; migrate activation without lock |
| M5.10 | 7fe81b13, 09e4500b | R cases, nothing-waits, crash tests in tests/sync_engine/; fix: follow waits while a started runner boots (up to 17 s) |
| gate | 1b87a042, e0ce34a9 | AppServices owns one SyncEngineService; privacy guard wording |
| review | 1029b7ba, 6daa23dc, 579c4e77, c1975db4, ff22b04c | no seeding before first contact, rollback keeps store exclude, TUI restarts a dead runner, stale-winner refusal, hook stops before lock release |
Gate: cargo test --release --workspace --no-fail-fast (5,187 passed, 0 failed, 27 ignored, rclone present) and clippy -D warnings passed; legacy sync_local, sync_cli, sync_trigger_workspace, sync_repro unchanged and green. Earlier full runs showed load flakes that pass alone (status_read_only concurrent..., habits takeover, crash mid_install via the 2 s server limit, recovery random_times). Milestone review (opus xhigh): no Critical, 5 Important fixed, migrate finding left (plan rule); Minor to Backlog.
4.12 rows: agent launch the_tui_opens_and_starts_its_agent_during_a_transfer; triage daily_triage_starts_during_a_transfer; reopen quitting_and_reopening_starts_the_agent_at_once; receiver a_receiver_run_starts_within_three_seconds_during_a_transfer and receiver_freshness_table; interrupted pull killing_the_runner_mid_install_needs_no_manual_sync and an_interrupted_legacy_receive_does_not_block_a_v2_workspace; startup refresh startup_refresh_does_not_wait; task commands a_task_command_completes_during_a_transfer; setup sync_setup_stops_the_runner_and_proceeds_during_a_transfer (migrate: M5.9 activation test); share share_is_not_refused_during_a_transfer. Guard: tests/sync_never_blocks.rs.
Measured: no performance budget in M5. Binary tests hold a 4 MiB upload at 4 KiB/s (shim sets RCLONE_LOCAL_NO_CLONE); a runner can take up to 17 s to take the lock under load (Brain startup runs first).
Contract changes: 5.4 (schema steps 9 requests.counts and 10 leases), 5.8 (SkipRules, Engine::on_settled, recovered installs in applied paths, request_repair, lease API, set_probe, check_leases, restore_seen, dismiss_seen, StepReport discover_error and repaired), 5.10 (runner_exiting, ConflictList and client::conflicts, served_counts, wait_starting, submit_with 5 s rule, Status leases, last_repair, last_pass, RequestArgs winner), scheduler PollFailed.
For the next milestone:
- Binding is by hand (sync.protocol = 2); M6 adds the migration, raises the legacy manifest minimum version (C21), and must handle the empty-root join (initialization now defers seeding to after first contact, but ensure_portable_access_mode and the managed AGENTS.md writer still write before contact).
- brain workspace migrate on v2 still waits for a full Sync and copies the task-schema transition to the legacy remote (M8 reviews it).
- Test world uses a shim alias remote; tests/sync_engine is about 2 min per run; keep at most six worlds at once.
- Runner startup includes full Brain startup; a runner can outlive a deleted workspace, and a daemon can outlive a SIGKILLed runner.

## M6 Migration
Started: 2026-11-25 12:15 EST  Finished: 2026-11-25 23:15 EST (except the real rehearsal)  Budget: 9 h (tripwire 13.5 h)  Spent: about 6.5 h of agent work (wall clock 11 h, including a 5 h pause for a session limit)
| Unit | Commit | Note |
| --- | --- | --- |
| M6.1 | ff5d8bd1, af5b9b49 | binding up/down, store exclude, installer stops runners; 0.112.0; unit review: disabled block read before unbind, never unbind while the remote stays raised, truthful partial-failure text, stop_all waits, runner-stop tests |
| M6.2 | 163cbf49, 2c7557ac | genesis with server-side copy, report, schema step 11; unit review: copy verified before mark_remote, manifest re-raised on every runner start, listing is a background job, populated tree with lost manifest fails, unreadable root never completes genesis |
| M6.3 | 11d14e73 | join, report, schema step 12 (join_paths, join_rows) |
| M6.4 | 348bdb53 | legacy copy cleanup, only byte-identical copies deleted, once per ledger |
| M6.5 | a78fc521 | five rollback tests on two Macs (tests/sync_engine/rollback.rs) |
| M6.6 | 88c08b76 | rehearsal test (ignored), passes on a synthetic root; real run NOT done |
| review | 98bdc2cd, 2bc65607, 651fa789, bd75a544 | join merges tables against the legacy baseline, tests split, down keeps a custom store path, per-workspace down errors, Rollout order docs, portable files (access mode, AGENTS.md) held back until first contact on a joining Mac (the M5 backlog item) |
Gate: cargo test --release --workspace --no-fail-fast (5,304 passed, 0 failed, 29 ignored, rclone present) and clippy -D warnings passed after the review fixes (commit bd75a544 came after: sync_engine 66/66, guards and clippy re-run, full workspace not re-run). Milestone review (opus xhigh): no Critical, 4 Important (1 fixed, 2 to 4 documented and in Backlog), 5 Minor (3 fixed, 2 to Backlog). OWNER GATE OPEN: the rehearsal on a clone of the real workspace has not run (needs the owner's go-ahead and path); the gate item "rehearsal passed and numbers recorded" is therefore incomplete.
Measured, SYNTHETIC root only (2,001 files, 207 MiB, 512 MiB clone probe used 0 MiB): genesis 160.5 s, 1,990 copied server-side by hash, 0 by time, 13 uploaded (files the binary wrote itself), 0 pending; empty Mac joined in 5.3 s, clone Mac joined in 5.1 s with 2,006 adopted, 0 installed, 0 differing, 0 conflicts; no-change sync 0.1 s. Genesis copies one file per job, about 80 ms each, so a 100k-file workspace would take about 2.2 h of background work (nothing in Brain waits). Real numbers belong in docs/sync-engine.md "Rehearsal" after the owner's run.
Contract changes: 5.4 (schema steps 11 genesis and 12 join), 5.6 (stat_legacy, start_list_legacy and legacy_listing replace list_legacy, Slot::Listing, forget_listing), 5.7 (listing as a background job), 5.8 (EngineConfig::legacy_reuse and join_base, genesis::ledger_state/progress, join::{JoinState, Newer, JoinProgress, progress}), WorkspaceManifest::with_minimum_brain_version returns Result.
For the next milestone:
- Owner must run the rehearsal: BRAIN_REHEARSAL_ROOT=<path> cargo test --release --test sync_engine rehearsal -- --ignored --nocapture --test-threads 1 (BRAIN_REHEARSAL_SHOW_PATHS, _SCRATCH and _LIMIT_MINUTES are optional). Record the numbers in docs/sync-engine.md "Rehearsal".
- Genesis copies small files one per job (rclone 1.76 has job/batch); revisit if the real rehearsal is slow.
- Rollout order is in docs/sync-engine.md: Mac A's genesis report must show done before Mac B upgrades; the M7.3 runbook must carry it.
- M8 still reviews the migrate-under-v2 path from the M5 backlog.

### M6 follow-up: real rehearsal (2026-11-27)
The owner-approved rehearsal on a clone of the real workspace passed genesis and Mac C's join but Mac C's tree differed from A's (47 differing, 503 laid out differently). Numbers are in docs/sync-engine.md "Rehearsal"; no file name or content was recorded.
| Unit | Commit | Note |
| --- | --- | --- |
| M6.7a | ca25ba9 | non-identifying categorizer for differing paths; synthetic shapes; diagnosis: RC1 derived tasks array (never written when empty on a fresh Mac, a tasks key outside projects lost, stale list on A), RC2 fresh table rows in task_uuid order, RC3 metadata layout not synced |
| M6.7b | 4a7eac70 | RC1 fix: tasks derived only in project documents, always written, regenerated at runner start; contract C3 changed |
| M6.7c | b03b813c | owner decision R: layout-only differences (equal JSON, equal table cells) are reported apart as "layout only", not differing; no normalization, no layout wire target; evidence: no Brain code gives row, key or column order meaning |
| M6.7b fix | 824e9288 | unit review: regeneration keeps the document's mtime (a rewrite had let a stale edit win), malformed tasks left alone, exact-case folder match |
| M6.7d | 3f56ac0, 7f028a9, 079432e | second run found 2 differing: table rules renumbered a duplicate display ID the first Mac already held (now only rows one write brings together are reworked); managed AGENTS.md written before first contact because the startup binding ran after the skill refresh (bound_at_start); categorizer names columns and managed files from fixed lists |
| M6.7d fix | 52e8e91 | unit review: rows without a display ID are never reworked, tests for held loser, triple group, habits, two-Mac convergence |
Result: real rehearsal at 52e8e91 passed. Mac C vs A 0 differing, 548 layout only; Mac B 7,136 adopted, 0 installed, 0 published, 0 differing, 0 conflicts; no-change sync 1.8 s; genesis 1,251.8 s, 6,229 copied by hash, 0 uploaded.
Gate: cargo test --release --workspace --no-fail-fast 5,360 passed, 1 failed (recovery killing_the_process_at_random_times_loses_nothing, known load flake, passes alone), 30 ignored; clippy -D warnings clean.
Contract changes: C3 (tasks derived only in project documents, always present, regenerated at runner start); table rules (only rows brought together by one write are reworked, empty keys never); contact::awaiting uses bound_at_start; new brain-sync replace_if_unchanged_dated.
Backlog added:
- Agent lifecycle files (.claude/settings.json, .codex/hooks.json, .brain/hooks/*) are written before first contact on an empty root; a customised copy on A would make C's fresh copy win (OWNER DECIDED 2026-11-27: defer writing these on a joining Mac until first contact, then regenerate only what is missing; do this at the start of M7 with the ignored test turned on and a red/green test; also add to the cut-over runbook that genesis is started by opening Brain, not by typing `brain sync`, and add a system test that the TUI and an agent launch stay usable during a genesis)
- `brain sync` on a genesis or join waits for the whole pass (1,251.8 s on A, 404.7 s on B, 674 s for C); check this against the never-block rule
- Fresh table row order and metadata layout differ on a joined Mac (decision R); `--sort defer` ties show in file order (add an ID tie-breaker)
- A complete sync block without protocol added after 0.112 waits one run before binding; ledgers older than the area tasks fix never send an area's tasks key until the file is edited

## M7 Proof and performance
Started: 2026-11-29 10:00 EST  Resumed: 2026-12-01 18:35 EST  Finished: 2026-12-02  Budget: 9 h (7 h plan + 2 h M7.0; tripwire 13.5 h)  Spent: about 11.5 h (3.1 h + 5.1 h + 3.3 h for M7.5)
| Unit | Commit | Note |
| --- | --- | --- |
| M7.0 | bf08b788 | E1: defer agent lifecycle files until first contact, regenerate only missing; fresh_join_startup enabled; held-transfer genesis usability tests; docs updated |
| M7.1 | 1bd32f59 | real-B2 budget harness (plain + crypt), remote call/download accounting in attempts.detail, joined Discover + immediate last_check flush (receiver during 200 MB: 3.1 s -> 159/164 ms), short-slot polling, single-object copyfile, NoCheckDest, cached ledger statements; 12/13 Design 7 rows pass; HARD STOP on small-edit < 1.5 s due to B2 storage-pod upload latency |
| M7.1 follow-up | fe1d0005, 108d9674 | owner decision A1: small-edit B2 assertion relaxed to 5 s, exception recorded in docs/sync-engine.md; clippy fix |
| M7.2 | 02c42268 | docs rewritten for the shipped engine (haiku) |
| M7.3 | f6835117 | cut-over runbook, PDF in Downloads (brain_sync-engine/sync-engine-cutover/) |
| M7.4 | e5495775, 077bbfc4, dfdea9ed, f74598f5, c4b8b4d6, aca9222c | final review: 0 Critical, 6 Important, 9 Minor. Fixed I1 (sync.enabled false honored), I2 (B2 key redacted, BRAIN_B2_APP_KEY), I3 (durable placements and applies, quarantine, folder flush, overlap refused), I5 (domain-rule edit dating), I6 (case alias on folders), M4 (runbook rollback one-liner). I4 and Minors to Backlog. No Critical, so no re-review |
| M7.5 | e6cfa21e, e213824f | owner decision A1: I4 fixed. Catch-up listing of logs/<stream> runs as a Listing-slot job, streamed and bounded; review fix: a failing listing ends the stream for the cycle after first contact (discover_error) instead of holding the cycle; cover refuses an overlap in the last segment |
Final gate: cargo clippy --release --workspace --all-targets -D warnings clean. cargo test --release --workspace --no-fail-fast: one failure, sync_engine commands::repair_reuploads_an_object_that_went_missing (head md5 mismatch on a local-remote download while the head was rewritten), passed 5 of 5 alone; the earlier full run before the fix round passed. Simulation soak (seeds 1 to 5,000) passed, scale harness 10 of 10 passed. Real B2 harness re-run on 2026-12-02 after the I3 change (owner decision A2), before the M7.5 commits: all rows in budget, small edit 3,264 ms plain / 3,808 ms crypt under the accepted 5 s exception, small edit during 1 GB 852 / 1,229 ms, purge clean. M7.5 touches only the catch-up listing path (head-fed publishing and polling are unchanged) and was not re-measured on B2. After M7.5: clippy clean; cargo test --release --workspace --no-fail-fast failed only join::join_with_different_task_fields_keeps_both and never_blocks::opening_the_tui_starts_a_genesis_while_its_agent_stays_usable (30 s liveness timeouts under load); both pass alone 3 of 3 and the whole sync_engine binary passes 102 of 102 on a rerun.
Contract changes (review round): BRAIN_B2_APP_KEY env input to setup; brain sync and conflict commands refuse while sync.enabled is false; unnamed staging files go to staging/quarantine/; domain-rule edits are dated newest + 1.
(Historical, superseded by the Status section at the top.) What is ready: the engine, docs and runbook are complete and reviewed; 0.112.35 on feat/sync-engine, nothing pushed or merged. The owner must: read docs/sync-engine-cutover.md, decide I4 (whole-stream listing on catch-up) and the I3 durability cost (placements and applies now fsync; re-run the real-B2 harness if latency matters), accept or schedule the Minors, then ask for M8.
Gate (pre-M7.2 hard stop note): not run at the hard stop; run in full above.
Measured on real B2 (2026-11-29, rclone v1.76.0, uplink 159.9 Mbps plain / 119.7 Mbps crypt, 6-file batch download verified):
| Budget | Plain | Crypt |
| --- | ---: | ---: |
| Warm no-change sync (< 1 s) | 245 ms | 248 ms |
| Cold no-change sync (< 2.5 s) | 1,080 ms | 1,184 ms |
| Small edit, debounce to durable (< 1.5 s) | 3,247 ms (MISS) | 3,686 ms (MISS) |
| Idle poll (1 call, 0 dl) | 1 call, 0 dl | 1 call, 0 dl |
| Mac A -> Mac B, both in use (< 15 s) | 5.68 s | 5.63 s |
| Task command overhead (< 20 ms, 0 rclone) | +1.2 ms, 0 | +0.7 ms, 0 |
| Agent/triage during 200 MB upload | Pass | Pass |
| Receiver during 200 MB upload (< 3 s) | 159 ms | 164 ms |
| Small edit during 1 GB upload (< 3 s) | 1,121 ms | 1,210 ms |
| Peak runner RSS during 1 GB (< 150 MB) | 16.4 MiB (daemon 76.5) | 16.2 MiB (daemon 668.7) |
| Runner idle CPU, 60 s (< 0.5%) | 0.15% | 0.28% |
| Reconcile 10k unchanged (M2.8, < 100 ms) | 81 ms, 0 reads | same |
| Small edit with 50k revs (M2.8, ~none) | 0.44 vs 0.42 ms | same |
Contract changes: RemoteCounts, AttemptDetail (attempts.detail JSON), client::attempts added in brain-sync; Engine::take_remote_counts; Remote::take_counts (default empty).
Hard stop and options for the owner:
- Cause: 12/13 Design 7 rows pass on both plain and crypt. Small edit (debounce to durable < 1.5 s) missed (3,247 ms plain, 3,686 ms crypt) due to bimodal B2 storage-pod b2_upload_file latency (~150-350 ms on fast pods vs ~800-1,100 ms on slow pods) across the protocol's 3 sequential puts (blob -> segment -> head). Bare RcloneDaemon micro-benchmark on the same day measured P = 3,101 ms plain (995+1111+993) and 2,248 ms crypt, while fast-pod edits during the 1 GB upload completed in 1,121 ms plain / 1,210 ms crypt (samples down to 489 ms).
- Option A (recommended): Accept a recorded B2 pod-latency exception for this row (relax the B2 harness assertion to e.g. 5 s while keeping the local-daemon publish budget tight), then resume M7.2, M7.3, and M7.4.
- Option B: Authorize a design change to cut 3 sequential puts to 2 (e.g. inline tiny blobs in segments) or change transport strategy, then re-measure M7.1 before M7.2-M7.4.
- Option C: Drop the wall-clock assertion on B2 for this row (record B2 numbers only) and assert publish latency on local daemon only, then resume M7.2-M7.4.
Remaining in M7: resolve hard stop, M7.2 (docs rewrite), M7.3 (cut-over runbook + Downloads PDF), pre-review full gate, M7.4 (final branch review + fix round + post-fix gate + soak + scale).

## M7.6 Pre-cut-over fixes (12 backlog items B1 to B12)
Started: 2026-12-02 14:39 EST  Finished: 2026-12-03 21:30 EST  Spent: about 31 h wall clock (about 8 h of that waiting on a heavily loaded machine, soak 47 min instead of 22, and on the owner's spec approval; B7 to B1 about 6 h, catch-up spec about 13 h, cut-over spec about 8 h, final gate about 3 h)

| Step | Result |
| --- | --- |
| Triage | Opus medium: direct B4 to B8; spec B1 to B3, B9 to B12. Controller moved B1 to direct (additive request field, stop-if-wire-change guard); B2 and B3 stay one cut-over spec; B9 to B12 one catch-up spec |
| B7 | caa339f8 never fall back to the cached machine id on macOS (follow-up D1 from the implementer: a runner that cannot start leaves queued requests with the generic message) |
| B8 | e761ce2d, 55f77fd7 slot freed only after a poll shows the job ended (review I1 fixed) |
| B6 | 22a21e21 skip read-back of an existing objects/ key on crypt |
| B4 | 915c2407 forget a lost blob once the remote holds it |
| B5 | 769793db place again only when placement inputs changed, idle check, same-pass settle |
| B1 | 318da374, f90a10e7 choice carries reviewed winner, losers and row field candidates; late candidate refused (review Important fixed) |
Review minors not fixed (Backlog): B8 M1 a job whose polls stay Unavailable holds its slot with no bound; B4/B5 M1 choice upsert sets remote without counting (safe only through the same-transaction next_ord bump), M2 outbox loaded O(n) three times per step, M3 put_blob double read, M4 no unit tests for the counters, M5 publish/blobs.rs 429 lines; B1 winner-only script path is only checked against the command's own listing.
Direct-fix gate: full suite run 1 at 318da374 failed only agent::registry claude_compatibility_rejects_malformed_version_output, agent::pi::probe output_from_some_other_program_is_not_a_pi_version, server_lifecycle process::elected_starter_exit_after_token_removal_retries_within_original_deadline and sync_engine migration::genesis_of_a_legacy_synced_mac_uploads_nothing (30 s timeout, 8 s alone); all four pass alone on f90a10e7.
| Specs | Owner approved both (Q1 yes, Q2 yes for catch-up; Q1 yes, Q2 refuse for cut-over). Plan deviation D2 of the cut-over plan (the Q2 refusal applies only when a saved copy exists, otherwise a bucket created by the new engine could not roll back) was not put to the owner: please confirm |
| Catch-up spec (B9 to B12) | b88c77b0 split, 50d15f4b B12, d9c72056 + ac51a7e5 B9 beside the cycle, df152b0e + b0c65219 slices and poll cadence, 0f87b6b6 + 046d7e1f B10 window (50,000 names), 711a2988 split, 7b482e56 + 355926a4 + 9bff80bd B11 repair listing job, 2dcefd0d + 9f53cab4 + 8e0b9b2e listing turns, finished genesis never keeps the slot, unreadable catch-up backoff, a pass settles offline. Whole-spec review found 2 Important (fixed in 8e0b9b2e) |
| Cut-over spec (B2, B3) | 7a01517f + ab9fd628 + 72ce088e B3 (both saved copies mean the manifest just before the latest raise, rollback restores only the minimum, refuses above the engine's version beside a saved copy, runbook rewritten), a56d5dfa + 22aba7c7 + 356eb63d + 34ea8c6d + c8303ad4 + 1dad06f1 B2 (TUI re-checks the binding every 500 ms, drains the runner before legacy, waits for a running legacy sync before the engine). Whole-spec review found 2 Important (watcher built on the UI thread, engine started beside a running legacy bisync) and a failing structure guard, all fixed in 1dad06f1 |
Final gate: clippy -D warnings clean. Full suite (run 5, 1dad06f1): 5,526 passed, 3 failed, all load flakes that pass alone: lib sync::v2::watch a_burst_of_2000_files_is_hinted_or_reports_overflow (3 of 3 alone), status_read_only concurrent_status_commands_preserve_an_active_generation_and_durable_state (known flake), recovery killing_the_process_at_random_times_loses_nothing (rclone exited while starting, passes alone). Earlier runs (known/new flakes, all pass alone): agent registry/pi probe version-output tests, server_lifecycle elected_starter_exit_after_token_removal, sync_engine migration::genesis_of_a_legacy_synced_mac_uploads_nothing, crash::killing_the_runner_mid_install, never_blocks::the_tui_opens_and_starts_its_agent_during_a_genesis, recovery::published_elected_child_is_reaped, recovery::startup_registration_recovers_when_final_unregister_wins. Simulation soak passed (2,851 s). Scale harness 10 of 10 (343 s).
Real B2 harness (scratch HOME): the first three runs under a loaded machine each failed one row with `timed out waiting until watcher publishes small edit` (investigation, Opus xhigh, 104 instrumented edits: not a defect; macOS FSEvents delivered the edit to the runner 9 to 27 s late while fseventsd sat at 99 to 116% CPU; capture to head took 0.87 s once the hint arrived). After a reboot cleared the load, the re-run on 1dad06f1 passed clean (2 of 2, 505 s, 2026-12-04, purge clean, 0 objects left): plain / crypt warm 254 / 277 ms, cold 1,289 / 1,242 ms, small edit 1,232 / 3,179 ms (accepted 5 s exception), cross-Mac 5.71 / 5.69 s, receiver during 200 MB 163 / 174 ms, small edit during 1 GB 1,260 / 991 ms, 1 GB upload 63.2 / 69.7 s (135.9 / 123.2 Mbps), runner idle CPU 0.10 / 0.03%, peak runner RSS 16.6 / 16.7 MiB. Owner accepted D2 of the cut-over plan on 2026-12-04.
Also: the cut-over runbook source docs/sync-engine-cutover.md changed (steps 1.8, 2.2, 6.3, 6.9 to 6.14, section 7); the Downloads PDF brain_sync-engine/sync-engine-cutover/ was regenerated by an implementer.

## M8 Part A Cut-over
Started: 2026-12-05 (merge)  Finished: 2026-12-06 13:18 EST (gate), fix 2026-12-06  Budget: 1 h agent work  Spent: about 5 h of agent work (wall clock about 12 h: 3 h of `brain` genesis, the rest waiting on owner decisions)
| Step | Result |
| --- | --- |
| Merge and push | `docs/sync-backlog-audit` fast-forwarded into `main` (8a14e808, 0.112.76); `main` pushed 2026-12-06 (172 commits) |
| Pin | `brain` pinned (`protocol: 1`) on both Macs before the install: 0.110.1 accepts `brain env set sync.protocol=1`, and `bind_ready` keeps an explicit protocol |
| `family`, Mac A | genesis 2026-12-06 01:56:10 to 01:58:14, 124 s: 84 files (4.9 MB) copied server-side by hash, 0 by time, 0 uploaded; legacy listed 148; repair 1 stream, 110 objects, none missing (99 s) |
| `family`, Mac B | join 02:01:19, 6.5 s: 113 adopted, 0 installed, 2 published as new (legacy conflict copies only Mac B held), 0 differing; 9 legacy conflict copies kept as files; all 9 deleted on owner decision |
| `family`, cross-Mac | note edit A to B 13.6 s; task B to A about 10 s; status clean on both |
| `brain`, legacy syncs | four on 0.112.76 pinned, 3.8 to 4.4 min each from the terminal; one file carried, then nothing to do |
| `brain`, Mac A | unpinned on both Macs 09:33; genesis 09:33:40 to 12:32:36, 10,735 s: 6,691 files (153.0 GB) copied server-side by hash, 0 by time, 0 uploaded; legacy listed 10,601; first capture about 8 min; 9 symbolic links not syncing until excluded on both Macs (owner decision); repair 2 streams, 7,626 objects, none missing (411 s) |
| `brain`, Mac B | runner started 12:13:49 by a `brain env set … -w brain` on Mac B during Mac A's genesis (operator error; runbook rule added); join 12:23:43 to 12:34:56: 7,577 adopted, 0 installed, 49 published as new (objects Mac A had not copied yet), 0 differing; both trees equal by path and size apart from caches; owner accepted |
| `brain`, cross-Mac | note edit A to B 18.8 s and 17.7 s, about 10.2 s of it the batch download listing `objects/`; task B to A 4.4 s; status clean on both |
| Fix | 4c8e8425 batch downloads with `NoTraverse` (0.112.77): one 56-byte object on the `brain` store 10.20 to 10.35 s before, 0.05 to 0.07 s after (Mac B's daemon); `objects/` listing 10.1 s vs 0.09 s for one prefix |
| Cleanup | `feat/sync-engine` worktree removed at merge; `docs/sync-backlog-audit` removed after its fast-forward; downloads folder `brain_sync-engine` trashed after the owner confirmed |
Counts: repair and join count every current path, genesis only the files it placed from the legacy tree.
Gate: protocol 2, no pending paths and no conflicts on both Macs for both workspaces; a note and a task crossed in both directions; owner confirmed 2026-12-06.
Runbook changes: no command naming the workspace on Mac B during genesis, steps 1.9 (conflict copies) and 1.10 (symbolic links), real-B2 genesis times, poll bands at step 5.2, unpinning a workspace that was never cut over (section 7).

## Backlog
- On a protocol-2 Mac without a v2 ledger, every command that selects the workspace (by `-w` or as the default) and is not a sync, status, check or registry command, `brain env set` included, runs the one-time setup sync (`performs_setup_sync` and `has_synced_before` in src/workspace/initialize.rs), which starts the runner; at the cut-over one on Mac B joined the unfinished store. Consider skipping the setup sync for config commands (found at the M8 cut-over; runbook rule added)
- Symbolic links stay listed under Not syncing for good, where the legacy engine skipped them silently; excluding them clears the rows. Consider a quiet skip or a one-time notice (found at the M8 cut-over)
- A join publishes legacy conflict copies only one Mac holds as new files (2 at the `family` join); runbook step 1.9 asks to settle them first (found at the M8 cut-over)
- Real-B2 harness, crypt half (2026-12-06, after the M8 fix): the harness's first Mac's rcd.log had 74 `ERROR :` lines, plain 0; the harness counts them without keeping the log, so they are unattributed. Mac A makes almost no batch downloads there, and a crypt batch download with `NoTraverse` logs none (checked locally); keep the log on the next run (found in the M8 fix)
- A batch download job ended `Done` with nothing delivered when rclone could not list its source (permission denied, seen in the red run of daemon_get_objects); the fetch harvest retries an undelivered blob, but the job state hides the error (found in the M8 fix)
- M7.6 minors not fixed: transfer: a job whose polls stay Unavailable holds its slot with no bound; publish: choice upsert sets remote without counting (safe only through the same-transaction next_ord bump), outbox loaded O(n) three times per step, put_blob reads the row twice, no unit tests for the placement counters, publish/blobs.rs 429 lines; conflicts: a winner-only script is checked only against the command's own listing, `conflicts --json` prints no field versions; catch-up: memory is 8 MB per lagging stream (N streams x 8 MB), turn order resets after a step that skips the pumps, repair retries a failed log listing forever and keeps the pass unsettled, an unreadable segment relists per backoff, tests/catch_up.rs is 766 lines, repair tests wait out a real retry delay, remote/daemon names listing helper; cut-over: a hand-edited remote minimum between 0.112.0 and the rollback target makes `down` write nothing and succeed (runbook documents it), legacy sync started less than one poll before a switch can briefly overlap, D8 race branch of save_if_absent and the store-before-kept order are untested, user-facing refusal wording still says "original" in places, runner whose identity read fails leaves queued `brain sync` requests with the generic message (B7 follow-up D1)
- Real-B2 harness waits 30 s from the write, so a late macOS FSEvents notice fails the small-edit rows; consider timing from the runner's hint and re-run it on a quiet machine (found in M7.6)
- Commit trailers on e761ce2d, 55f77fd7, df152b0e and some follow-ups name Opus 5.5 instead of Sonnet 5.5 as the author model (found in M7.6)
- DONE (M7.5, M7.6): I4 catching up lists the whole stream history in one blocking call; its four leftovers (B9 to B12) are fixed in M7.6
- DONE (M7.6): M7.4 review Minors M1 to M9 (B1 to B8, B2/B3 by spec)
- M7.3 findings: install.sh --target-source downgrade is refused (skill_refresh/target.rs allows only 0.101.0, 0.105.3 and current), so the runbook rolls back with `brain __migrate` then removes the binary; brain env set sync.protocol=1 does not stop a running runner; brain sync can return before the join report exists and says "applied 2 files" for a join that adopted 22; genesis reads "0 of 0 files" until first capture finishes; brain sync --help still describes repair/--push/--pull in legacy terms; unconfigured sync and repair mention RCLONE_TEST; legacy engine fails with very long workspace/remote paths (rclone bisync work file name over 255) (M7.6 B2: an open TUI now asks the runner to stop and waits for it when the protocol changes; the CLI alone still does not stop a running runner)
- Flake: sync_engine join::join_with_different_task_fields_keeps_both and never_blocks::opening_the_tui_starts_a_genesis_while_its_agent_stays_usable time out under full-suite load (found in M7.5 gate); sync_engine commands::repair_reuploads_an_object_that_went_missing (head md5 mismatch while head rewritten on a local remote, passes alone); setup_serializes_identical_after_images_across_rollback_ownership 3 s timeout under load (found in M7.4)
- Quarantine directory staging/quarantine/ is never emptied automatically (found in M7.4 I3)
- DONE (2026-12-02, 2026-12-04): Real-B2 harness was not re-run after the M7.4 fix round; I3 adds fsyncs to placements and applies, so the small-edit row may move slightly (found in M7.4); re-run after the I3 change and again on 0.112.72 code, small edit 1.2 s plain / 3.2 s crypt
- Follow-up for the M7.4 reviewer (not a blocker): assess uploading the blob and the segment in parallel with the head still last (no format change) to cut the small-edit publish from three sequential B2 puts to two round trips (found in M7.1, owner decision A1). Still not assessed as of 2026-12-05: the M7.4 review did not cover it
- DECIDED 2026-12-01 (Option A, owner): accept a recorded B2 pod-latency exception for the small-edit row (relax the B2 assertion to about 5 s, keep the local-daemon publish budget tight), resume M7.2 to M7.4. M7.4 reviewer assesses parallel blob+segment upload as a follow-up, not a blocker. Was: (HARD STOP, M7.1): Small edit end-of-debounce to durable (< 1.5 s) missed on real B2 (3,247 ms plain, 3,686 ms crypt) due to bimodal B2 storage-pod latency across 3 sequential puts (blob -> segment -> head); choose Option A (accept B2 exception / relax B2 threshold), Option B (authorize design change such as inlining tiny blobs in segments), or Option C (assert publish latency on local daemon only) before resuming M7.2-M7.4.
- DONE 2026-12-01: rule applied to pablo-brain and family-brain (both plain, b2_path empty) with prefix `brain-sync-v2/heads/` only; both buckets had no prior rules. Undo: set lifecycle rules to []. M7.3 runbook should record it and the b2 CLI 4.7.1 --lifecycle-rules crash (Python 3.14 pydantic), applied via b2sdk instead. Rule: Configure a B2 bucket lifecycle rule on `<b2_path>/<v2_path>/heads/` (`daysFromUploadingToHiding: null`, `daysFromHidingToDeleting: 1`) to prune superseded `heads/<stream>.json` versions; bucket settings were left untouched.
- Rolling back before the second Mac upgrades makes an old-Brain Mac download the store, since the C21 exclude is local (found in M6 review)
- A 0.112+ Mac pinned to protocol 1 is not blocked by the raised minimum and can diverge from a v2 Mac (found in M6 review)
- A join during genesis re-uploads, and both Macs can run genesis if B starts before format.json exists (found in M6 review; observed at the M8 cut-over: Mac B joined 9 min before Mac A's store was built and published 49 objects as new, no conflict, trees equal)
- Offline re-upgrade leaves the legacy manifest unraised until the next runner start (found in M6 review)
- Installer cannot stop a runner cleanly during prepare: SIGTERM handler installed late, 30 s then kill (found in M6 review)
- Load flake: sync_engine genesis_of_a_legacy_synced_mac_uploads_nothing timed out once under load, passes alone (found in M6.3 fix)
- A publish that collides with an incoming identical AGENTS.md fails the command and moves the synced copy aside (rare); brain sync setup writes the access mode before binding (found in M6 fix)
- Flaky test status_read_only::concurrent_status_commands_preserve_an_active_generation_and_durable_state (skills refresh_failed under load) (found in M1)
- DECIDED (M7.1, owner A1 2026-12-01): Plain-B2 upload latency varies 80 ms to over 1 s per 1 KB put; one crypt run had a 9 s two-replica median. Revisit if M7 budgets miss (found in M1); small-edit row accepted at 5 s on B2
- DONE (M7.1): Batch download via start_get_objects untested on real B2 (found in M2); the real-B2 harness verifies a 6-file batch on plain and crypt
- DONE (M7.6 B8, e761ce2d, 55f77fd7): Failed cancel at shutdown can let an old head upload overwrite a newer head (found in M2); a transfer's slot is now freed only after a poll shows its job ended
- Delete guard no longer covers .METADATA.json removals: count a document whose keys all become Deleted as one entity (found in M3 review, F7)
- File installs ignore adapter claims: a File revision at a claimed path (from an engine without adapters) would replace the document without the lock or merge (F8)
- Simulation strength: invariant 4 accepts a matching value from any replica and the workload has 3 values; restore, dismiss, domain-rule adapters, metadata documents and saves during a write are not exercised; replica ids are random so replay is not exact (F9)
- Daemon start race: a runner killed while its rclone daemon starts leaves a daemon that later binds the shared socket path; the next runner's daemon can lose its socket and the runner never restarts its transport, so every pass fails until it exits. The example's --runner retries opening, which covers a failed start but not a lost socket (found in M4.2 review)
- Legacy dedupe_habit_occurrences copies the duplicate's task_uuid into the surviving row (found in M3.3, legacy path left alone)
- DONE (M5.2, 0ba001c6): A discover failure fails the whole pass: a list error lands on covered Publish rows and the shared backoff throttles publishing (found in M4 review); pinned by crates/brain-sync/tests/discover_failure.rs. Its status follow-ups stay open in the M5.2 status line below
- A file still being written is re-cloned and re-hashed every step (Changing retry bypasses the scheduler debounce); hand Changing paths back as a debounced LocalChange (found in M4 review)
- A runner whose last successful step had transfers in flight and whose later steps fail forever stays busy (found in M4 review fix)
- Flaky under load: workspace_capabilities frontend_lifecycle (skills install busy) and server_lifecycle recovery::published_elected_child_is_reaped_for_heartbeat_recovery_with_token_removed (found in M4 gate)
- DECIDED (owner, 2026-12-05): Generated hook files (.brain/hooks, .claude/settings.json, .codex/hooks.json, .opencode/plugins) are synced by v2 on purpose; a joining Mac writes them only after first contact (M7.0). No excludes (found in M5.2)
- Status shows backoff while only the poll backs off; attempt log marks a pass done after a discover failure; phases shorter than the follow poll are not printed (found in M5.2)
- No command shows the content of a losing file version; guided restore picker untested at a real terminal; exit 1 after a recorded choice if the follow-up sync fails (found in M5.3)
- Habits page edits through the shared server get no hint (found in M5.5)
- Crash between an install commit and on_applied leaves a skill render unreported (found in M5.6)
- Load flakes: late_revocation x2, setup locking, habits takeover (10 s server deadline), TUI 2 s server start, recovery random_times (rclone start) (found in M5.7 to M5 gate)
- Lease check interval not configurable; brain sync protect runs full startup in the editor tab (found in M5.8)
- Migrate under v2 writes the legacy remote; setup and migrate can overlap without a lock (found in M5.9). The final sync now uses the engine (4ec79513, `migration::final_sync`); the task-schema publish in src/migration/schema_transition.rs still writes the legacy remote with `rclone copyto`, and the overlap is still open
- Runner outliving its deleted workspace; daemons outliving SIGKILLed runners; rclone bwlimit is one shared budget (found in M5.10)
- M5 review Minor: repair copies and hashes missing objects synchronously in one pump; receiver freshness ignores downloads in flight; stale PID in the 5 s rule; guard scan bypassable via aliased imports; --winner on --dismiss only with one conflict; the overlay handles one choice at a time
- cargo fmt drift in crates/brain-sync, src/skills/reconcile.rs, tests/brain_skill_contract/agenda.rs (found in M5.4)
