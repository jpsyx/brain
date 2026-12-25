# Test and gate speed (PROJ-3)

Covers BR-37, BR-46, BR-47 and BR-48. Branch `chore/test-speed`, from `main` at `10f6b747`.

**Goal:** make a milestone's verification take well under an hour without adding workers and without weakening what it proves.

## Decisions

| ID and scope | Question and options | Recommended and why | User chose | Rejected alternatives | Followed recommendation? | Rationale and impact |
| --- | --- | --- | --- | --- | --- | --- |
| A1, fixes | Which of the seven fixes to build? All seven in order; only 1 to 5; only 1 | All seven: 1 and 2 save the most for the least work | All seven, in order | Only 1 to 5; only 1 | Yes | Reason unstated. Fix 4 lands only once the one-off crash-recovery test timeout is explained. Fix 6 starts with a short design. |
| A2, push | Push `main` (183 commits)? Push and update `avandarmini`; keep local | Push: `avandarmini` cannot get M2 otherwise | Push and update | Keep local | Yes | Reason unstated. Done 2026-12-25. |
| A3, leftover commit | `feat/multi-tui` has one docs commit. Merge and delete; leave | Merge: it only records M2's results | Merge and delete | Leave | Yes | Reason unstated. Done 2026-12-25. |
| A4, planning notes | Uncommitted notes in `feat/multi-tui-m1`. Renumber and save; leave | Renumber: BR-44 and BR-45 were taken on `main` | Renumber and save | Leave | Yes | Reason unstated. Saved as PROJ-3 and BR-46 to BR-48. |
| B1, merge | Merge this branch? Merge, push and clean up; merge locally only; wait for a review | Merge, push and clean up: every check passed and it merges cleanly | Merge, push and clean up | Merge locally only; wait | Yes | Reason unstated. 2026-12-25. Also takes the recommended answer to the walkthrough's three open questions. |
| B2, next work | What comes next? BR-45; shorten M2 further; stop | BR-45: it affects real use and causes the remaining flaky sync tests | BR-45, on its own branch | Shorten M2 further; stop | Yes | Reason unstated. 2026-12-25. |

## The fixes

1. **Gate rules.** A failed live case is rerun alone and must pass three times in a row; the report records it as flaked. Many failures at once are not retried. `scripts/gate_scope.py` says whether a diff needs the live matrices at all. The runners print each case as it finishes. The full `cargo test` run replaces the subset runs that preceded it.
2. **`fast-test` Cargo profile.** `release` without LTO, with 16 codegen units and incremental builds. The shipped `release` profile does not change.
3. **Cheap flushes everywhere in tests.** Production writes that called `sync_all` go through `SyncDurably`, and fixtures that clear the environment pass the switch on.
4. **Fast sync stop.** The runner ends its rclone daemon with `SIGTERM`. Tests stop their runners together, and held transfers use a size and rate that do not starve small files.
5. **No real 30 s waits in tests.**
6. **Test-lease build** (design below).
7. **All-pairs coverage** for A03, P01, P02 and P11.

## Design: the test-lease build (fix 6)

The receiver's recovery leases are constants, and most live recovery time is spent waiting for them. BR-46 forbids any ambient switch that could weaken a real run.

- **A Cargo feature, `test-leases`, off by default,** selects shorter constants at compile time: acceptance 90 s to 15 s, progress 300 s to 30 s, pre-acceptance retry 5 s to 1 s. The launch lease, the absolute work lease and the delivery retry schedule do not change. A shipped binary contains neither the short values nor any way to ask for them.
- **The runners take a second binary,** `--lease-brain`, used only for recovery cases. Both runners refuse a `--brain` that carries the feature and a `--lease-brain` that does not, by looking for a marker the feature logs. Every row records the SHA-256 of the binary it ran, and validation checks each row against the binary it should have used.
- **Two canary cases stay on the shipped binary** with real leases: one interrupted recovery (progress lease) and one pre-acceptance retry (acceptance lease and retry delay). They prove the shipped constants end to end.
- **Without `--lease-brain` everything runs on the shipped binary,** as before.

Rejected: an environment variable (ambient, and present in shipped binaries), and scaling the clock (it would also scale the provider and process timeouts the cases rely on).

## Results (2026-12-25)

All seven fixes are built on `chore/test-speed` (v0.122.87 to v0.122.93, review fixes to v0.122.96), measured on the same Mac under its usual load.

| What | Before | After |
|---|---|---|
| Live M1 and M2 matrices, one full pair | 74.1 min (28.7 + 45.4) | **38.3 min** (13.6 + 24.7), 144 of 144 cases passed first time |
| All test binaries, run time | 702 and 760 s | **343 s** |
| Whole `cargo test` command, compile included | 19 to 23 min (7 to 10 build, 12 to 13 run) | **7 min** |
| `sync_engine` | 131 to 137 s | 62 s |
| `brain_skill_migration` | 110 to 139 s | 16 s |
| `workspace_setup_startup` | over 30 s | 0.9 s |
| A docs-only commit after a passed gate | about 3.6 h | no live run: `gate_scope.py` says it is not needed |

The matrix pair ran on `f30cfb7d`, the reviewed code, with the test-lease build. `check_m2_sessions.py --validate` accepts both reports with both binary digests. The interrupted-recovery canary took 314 s on the shipped binary, so the real leases were exercised.

This is the second full pair. The first ran on `4b6eee5f` before the code review (38.5 min, also 144 of 144) and was replaced, because the review changed the shipped binary and the runners. The full `cargo test` run on `f30cfb7d` passed 6,051 tests with none failed.

**What the code review changed.** M1 cases on the scheduler's threads did not see `--supported-dir`, so they used the agents on the `PATH`; before this branch only `A01` and the slow `A03` cases had that fault. Every case now gets the directory. A dead rclone's process id is no longer signalled, flushing the drive lives in one place, the M1 runner refuses a `--cases` value that names no case, and both runners refuse a `--lease-brain` from another version.

**Left for later (BR-49),** because each is minor and changing it needs another matrix run: M2 still treats `--cases ,` as no selection and runs all 88 cases, `BRAIN_TEST_SKILL_WAIT_MS=0` gives up before trying the lock once, and two fixture comments are out of date.

**How each fix was built**

- **Fix 1** also gained `--cases` for M1, and a crash in one M1 case no longer loses the whole run. BR-47 asked for more workers and for resuming a run. Neither was built.
- **Fix 3** has a guard test: production code may not flush the drive outside `durable.rs`. The hook tests and the fake-agent test do not write durably, so they were left alone.
- **Fix 4's flake is explained.** A stub whose `--version` never answers reproduces the exact screen of the one failure, so the cause is BR-45 (a 2 s version check on a busy machine) and not the faster stop. Two runs of `sync_engine` alone and two full runs after the fix passed.
- **Fix 5** uses `BRAIN_TEST_SKILL_WAIT_MS`, which can only shorten the wait.
- **Fix 6** keeps two canaries on the shipped binary: `A03:claude:sms:interrupted-recovery` and `A03:codex:sms:pre-accept-retry`.
- **Fix 7** takes M1 from 68 to 56 cases and M2 from 115 to 88.

**What still takes the time.** M2 runs 74 fast cases one after another, 21 of its 25 minutes. `A01` is 27 cases (12 minutes of work on two workers) and `P14` waits out the real 60 s delivery retry. `the_local_task_store_exists_even_when_the_first_sync_fails` takes 11 s, and it is not the network.

## Findings (2026-12-24)

Measured on a 16-core Mac at load 15 to 90 from other apps.

### Where the 28.7 hours went

The transcript covers Dec 23 09:56 to Dec 24 14:37. M2 itself began on Dec 19 under earlier sessions that are not in this transcript.

| Share | Hours | What |
|---|---|---|
| 37.9% | 10.9 | Live M1 and M2 matrices |
| 13.2% | 3.8 | Waiting on Pablo (4 questions) |
| 12.7% | 3.6 | Gate build, clippy and cargo tests |
| 11.2% | 3.2 | Other background waits |
| 9.0% | 2.6 | Reproducing flaky live cases |
| 5.6% | 1.6 | Fix subagent, mostly 7 to 8 min release compiles |
| 5.1% | 1.5 | Cargo outside the gate |
| 4.3% | 1.2 | Model thinking and idle |
| 0.8% | 0.2 | External review |

### Root causes

1. **Any flaky row forced a full matrix rerun.** On `d6056fcb` M1 ran 4 full times and each run failed different rows. On `7af7b339` it ran 3 full times because one 80 second row flaked in each of the first two.
2. **A docs-only commit reran the whole gate.** `7af7b339` changed a roadmap document and the version number, and cost about 3.6 hours.
3. **Tests compile with the shipping profile** (thin LTO, one codegen unit), relinking 155 test binaries after every edit.
4. **Full drive flushes.** Tests are meant to use a cheap fsync, but `env_clear()` in fixtures drops the switch and 9 production writes ignore it. The drive serves full flushes one at a time, so more workers cannot help.
5. **Real clocks in tests.** Matrix rows wait out 90 s and 300 s leases. Three removal tests wait 30 s each and one setup test waits 30 s.
6. **Every sync runner stop costs 1.5 s.** rclone's `core/quit` sleeps 1.5 s before exiting; SIGTERM exits in 6 ms. Tests also stopped runners one after another.
7. **End-to-end tests used as truth tables.** P02 starts a real TUI and agent for all 24 combinations although the expected view depends on two of the three axes only.

### Measured results, same tests, same worker counts

| Suite | Before | After | Tests |
|---|---|---|---|
| Edit, then build all test binaries | 7 to 10 min (session logs) | 22 s | |
| Unit tests (`--lib`) | 93 to 116 s | 43 to 51 s | 4,152 |
| `brain_skill_migration` | 110 to 139 s | 17 to 22 s | 76 |
| `sync_engine` | 131 to 137 s | 66 to 87 s | 106 |
| `log_cli` | 20 to 27 s | 1.2 s | 13 |
| `startup_migration` | 17 to 21 s | 4.2 s | 64 |
| `live_updates` | 11 to 16 s | 1.2 s | 6 |
| `task_deletion_skill_refresh` | 14.5 s | 3.4 s | 17 |
| All 155 binaries, run time only | 702 and 760 s | 484 s | 6,043 |

The 484 s run passed every test. It predates the last `sync_engine` throttle fix (8 to 29 s) and includes about 35 s of nested rebuild caused by my runner, so 420 to 440 s is the likely figure.

| Live rows, with short test leases | Before | After | Result |
|---|---|---|---|
| A03 interrupted-recovery | 313 s | 74, 78 s | pass |
| A03 forced-failure | 289 s | 87 s | pass |
| A03 pre-accept-retry | 105 s | 54 s | pass |
| P13 recovery | 318 s | 80, 82 s | pass |
| P15 recovery | 337 s | 135 s | pass |
| P14 delivery retry | 75 s | 120 s | FAILED once with the first retry cut from 60 s to 5 s, cause not investigated; proposal leaves this delay alone |

| Matrix pair, scheduling model | M1 | M2 | Total |
|---|---|---|---|
| Today (model; actual was 28.7 + 45.4) | 28.5 min | 44.5 min | 73 min |
| Short leases | 16.1 min | 35.9 min | 52 min |
| Plus every pair of values instead of every triple | 12.2 min | 27.1 min | 39 min |

### Hypotheses that did not hold up

- **Mocking the filesystem:** not the lever. The flush, not the file work, was the cost.
- **Deleting small unit tests:** 3,244 of 4,152 unit tests take under 50 ms and total 9 s, so deleting them saves nothing.
- **Faster sync polling (5 s to 0.5 s):** saves only 9%, so it is not proposed.
- **macOS scanning new executables:** real (about 0.2 s each, one at a time) but secondary. The Developer Tools setting is untested here.

### Caveats

These describe the spike. The results above supersede them.

- `sync_engine`'s final version failed once in 3 full runs: `killing_the_runner_mid_install_needs_no_manual_sync` timed out after 30 s waiting for a stub agent. It passed 3 of 3 alone. The five earlier full runs, before the last throttle change, did not fail. Cause: BR-45. The captured screen says the frontend "could not run", which is its 2 s version check failing on a busy machine.
- The short-lease rows were run once each, 8 cases in all, not as a full matrix.
- A separate test profile must also reach the nested `cargo build` in `crates/brain-sync/tests/support/example.rs`.
