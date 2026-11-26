# Sync Engine M7: Proof and Performance Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every budget in design 7 is met on real Backblaze B2, the documentation describes the new engine, the cut-over runbook is written, and the whole branch has been reviewed.

**Architecture:** An opt-in harness drives two Macs through the real binary against the nonproduction bucket, plain and encrypted. Nothing new is built here unless a budget is missed.

**Tech Stack:** the system test harness of M5, the nonproduction bucket credentials in `.env`.

**Budget:** 7 h. **Gate:** see the end of this file.

---

### M7.1: Budgets on real B2

**Kind:** ordinary. **Unit review:** no. **Design:** 7, 6 (real B2 row).

**Files:**
- Create: `tests/sync_engine/b2.rs`
- Modify: `tests/sync_engine/support.rs` (`World::b2(crypt: bool)`), `crates/brain-sync/src/remote/daemon/mod.rs` and `ledger/status.rs` (a count of remote calls per pass, recorded in `attempts.detail`), `docs/sync-engine.md`

**Rules:**
- Every test is `#[ignore]` and returns early with a note when `.env` is missing.
- `World::b2` builds Macs whose `sync` block holds the bucket and key from `.env`, with `b2_path = sync-engine-tests/<run uuid>`, and no rclone shim. With `crypt` it also sets a random `crypt_password`. Values from `.env` are never printed.
- The run prefix is purged at the end, also on failure.
- Durations of engine work are read from the `attempts` rows the runner writes, not from how long a command took to return. Command latency is measured around the process only where the budget is about the command.
- Each measurement is the median of five. The harness prints one table and asserts each budget. This file is the opt-in harness, so it may assert on time.

| Row of design 7 | How it is measured | Budget |
| --- | --- | --- |
| No-change `brain sync`, runner warm | Command duration with a live runner | Under 1 s |
| No-change `brain sync`, cold | Command duration with no runner and no daemon | Under 2.5 s |
| Small edit, end of debounce to durable | From the attempt's capture start to its head put finishing | Under 1.5 s |
| Idle poll | Remote calls and downloads in a poll pass that found nothing | 1 call, 0 downloads |
| Change on Mac A visible on Mac B, both in use | Both hold a frontend lease. From the write on A to the file on B. | Under 15 s |
| Task command overhead | `brain tasks add` with sync bound, minus the same with sync disabled. Twenty runs each. | Under 20 ms, and the command starts no rclone process itself |
| Starting an agent session or daily triage during a sync | Re-run `never_blocks` flows with a real 200 MB upload in flight | Completes while the upload runs |
| Receiver run during a sync | As above | Starts within 3 s |
| Small edit while a large transfer is in flight | A 1 GB upload in flight. From the capture of a 1 KB edit to its head put. | Under 3 s |
| Peak memory during a large transfer | Runner resident size sampled during the 1 GB upload | Under 150 MB |
| Runner idle CPU | 60 s on an unchanged workspace with a frontend lease | Under 0.5 percent |
| Reconcile of 10,000 unchanged files | From M2.8 | Under 100 ms |
| Cost of one small edit with 50,000 revisions | From M2.8 | As with none |

**Steps:**

- [ ] Write the harness. Run `cargo test --release --test sync_engine b2 -- --ignored --nocapture --test-threads 1`, plain then crypt.
- [ ] For each missed budget: find the cause, fix it in the module that owns it, and add a regular test that pins the fix where that is possible without timing. If a budget cannot be met without a design change, stop and report the numbers and options to the owner.
- [ ] Record the final table in "Measured performance" in `docs/sync-engine.md`: budget, plain, crypt, legacy figure from the design, date, uplink speed, rclone version.
- [ ] In the same section, note that B2 keeps old versions of each `heads/<stream>.json`, and record the bucket lifecycle setting that prunes them. Add it to the backlog as an owner decision. Do not change bucket settings.
- [ ] Commit: `test(sync): meet the performance budgets on real B2`

---

### M7.2: Documentation

**Kind:** support (`haiku`, high). **Unit review:** no. **Design:** 8 (docs rule), Appendix B.

The units of M5 and M6 already updated the docs they touched. This unit makes each document read as one coherent account of the engine that ships, and removes legacy descriptions that the migration makes untrue for every sync-configured workspace.

**Files and sections:**

| File | Do |
| --- | --- |
| `docs/sync-engine.md` | Final pass. Sections: status, crate boundary, wire format, ledger, remote layout, transport, pipeline, installing a file, transfers, documents and adapters, runner, watcher, simulation, migration, rehearsal, measured performance, running the tests. Set "Status" to shipped. |
| `docs/features.md` | Rewrite "`brain sync`", "`brain check`", "What `brain sync` reports", "Migrating a machine to sync", "Complete package repair after sync", "Pending task deletion during sync" for v2. One short paragraph says the legacy engine remains only for rollback until it is retired. |
| `docs/architecture.md` | Rewrite the `sync/` section: the crate, `src/sync/v2/`, what legacy modules remain and why. Update the module ownership rows. |
| `docs/integrations.md` | Rewrite "Handoff: `rclone` + Backblaze B2" for the daemon and the store layout, and "Auto-sync triggers" for the runner. "Temporary Backblaze downloads" is unchanged. |
| `docs/data-model.md` | Rewrite "Sync config", add "Sync ledger" and "Sync store layout" from `docs/sync-engine.md` by reference, rewrite the `conflicts --json` section. Mark "Sync journal", "Sync lock", "Check-access marker", "Conflict-copy naming" and "CSV semantic merge" as legacy-only. |
| `docs/config.md` | "The `brain sync` command" and "Auto-sync triggers": the `sync` block's fields including `protocol` and `v2_path`, what `watch` and `debounce_ms` mean now. |
| `docs/decisions.md` | Add entries for: B2 as the only infrastructure, the causal model with newest-wins, the engine as its own crate, one rclone daemon, nothing waits for sync. Add one line to each legacy sync decision that it is superseded and by which entry. |
| `docs/testing.md` | The engine tests, the simulation, the system tests, the opt-in harnesses and their environment. |
| `docs/glossary.md` | Terms a user meets: runner, store, revision, conflict, protected file. |
| `README.md` | The sync paragraph, if it describes bisync. |

**Rules:**
- Describe what the code does now. Read the code or run the command before writing a claim about behavior.
- Paths in docs are relative to the project root. No personal paths and no personal data.
- Follow the owner's writing rules for documents in this repository: no em dashes, short sentences, tables for comparisons.

**Steps:**

- [ ] Make the edits.
- [ ] Run `cargo test --release --test workspace_docs --test skill_command_examples --test bundled_skill_commands`.
- [ ] Commit: `docs(sync): describe the new sync engine`

---

### M7.3: Cut-over runbook

**Kind:** ordinary. **Unit review:** no. **Design:** 5, 6 (cut-over checklist row).

**Files:**
- Create: `docs/sync-engine-cutover.md`

**Rules.** The runbook is for the owner, acting on two Macs. Each step is one action with the exact command and what to expect. Sections:

1. **Before.** Both Macs: close Brain, run the legacy `brain sync -w <workspace>` until it reports nothing to do, on one Mac and then the other, twice around. Note the installed version from `brain --version`.
2. **Install on the first Mac.** The install command. What `brain sync status -w <workspace>` shows during genesis and when it is done. How long the rehearsal took. Brain stays usable throughout.
3. **Check the first Mac.** `brain sync status` shows no pending paths and no conflicts. The migration summary shows how many files were copied and uploaded. `brain sync repair` passes.
4. **Install on the second Mac.** The same command. The join summary must say everything was adopted. What to do if it lists differing files: `brain sync conflicts`.
5. **Check both.** Edit a note on one Mac, see it on the other within 15 s. Add a task on one, see it on the other.
6. **Rollback.** When to use it. On each Mac: the downgrade install command with the earlier version. It needs the network. Then the legacy `brain sync` on each Mac. What is kept: every edit made under the new engine.
7. **Staying on legacy by hand.** `brain env set sync.protocol=1 -w <workspace>` on every Mac, and its limits.
8. **After a clean period.** What "clean" means: no conflicts the owner did not cause, no pending paths, on both Macs, over several days of normal use. Then the retirement work of M8 and, separately, the command that deletes the legacy files from the bucket.

- Every command hint includes `-w <workspace>`.
- Commands are taken from the code and the tests, and each was run against the system test harness before it was written down.
- Sections 2, 4, 6 and 7 follow "Rollout order" in `docs/sync-engine.md` (M6 milestone review): Mac B upgrades only once Mac A's status shows the store built; a Mac on an older Brain stays refused until A rolls back; a Mac that never ran the new version has no store exclude, so upgrade it (or roll both back) before any legacy sync on an older Brain; `protocol = 1` is not blocked by the raised minimum and must never pin one Mac while another is on the new engine.

**Steps:**

- [ ] Write the runbook.
- [ ] Copy it to the owner's downloads directory under `brain_sync-engine/sync-engine-cutover/` and render the PDF with `markdown-to-pdf "<md>" --out "<pdf>" --compact`. Remove an existing PDF of that name first, because the tool does not overwrite.
- [ ] Commit: `docs(sync): add the cut-over runbook`

---

### M7.4: Final branch review

**Kind:** review (`opus`, xhigh). **Design:** 8 (process rules), all of 1.

**Steps:**

- [ ] Merge `main` into the branch if it moved, resolve, and run the gate commands.
- [ ] Dispatch the final branch review with the `requesting-code-review` template, base `main`, head the branch. Give the reviewer the design, the master plan and `docs/sync-engine.md`. Ask for product defects only, with attention to: any path that can lose or overwrite a user's file, any place Brain can still wait on sync, the migration `up` and `down`, credentials in arguments or logs, and unbounded memory or history cost.
- [ ] Send findings to an implementer (`opus`, high) for one fix round, each fix with a test.
- [ ] Re-run the review only if a Critical finding was fixed.
- [ ] Run the simulation soak and the scale harness once more.

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes, with rclone installed.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] Every row of M7.1's table is within budget on plain and on encrypted B2, or the owner accepted a recorded exception.
- [ ] The final branch review is done and its fix round is merged.
- [ ] The runbook exists in the repository and in the owner's downloads directory.
- [ ] Progress file entry completed, with a one-paragraph statement of what is ready and what the owner must do next.
- [ ] Stop. Do not merge or push. M8 starts when the owner asks for the cut-over.
