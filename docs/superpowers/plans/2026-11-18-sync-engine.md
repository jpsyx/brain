# Sync Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan, one milestone per session, with the overrides in section 2. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace Brain's `rclone bisync` sync with a causal, incremental engine that never blocks the app, never conflicts with the owner's own edits, and uses only Backblaze B2.

**Architecture:** A new crate, `crates/brain-sync`, holds the engine: a model of targets and revisions, a SQLite ledger, and a five-stage pipeline (capture, publish, discover, resolve, materialize) driven by one non-blocking `step()` function. Its transport drives one long-lived `rclone rcd` process over a unix socket. A thin layer in `src/sync/v2/` builds the engine from workspace config, supplies adapters for the task CSVs and project metadata, and wires commands, the TUI and the receiver. A startup migration binds each workspace to the new protocol, and the first runner migrates the data.

**Tech Stack:** Rust 2024 (MSRV 1.85), rusqlite (bundled SQLite, WAL), serde, serde_json, sha2, sha1, uuid, rustix (flock, atomic exchange), the rclone `rcd` remote control API, notify (FSEvents), clap, ratatui.

**Design:** [`docs/superpowers/specs/2026-11-18-sync-engine-design.md`](../specs/2026-11-18-sync-engine-design.md), approved 2026-11-18. "Design 4.5" below means section 4.5 of that file.

---

## 1. How this plan is organized

| File | Holds |
| --- | --- |
| `2026-11-18-sync-engine.md` (this file) | Execution rules, clarifications, file map, contracts, milestone index |
| `2026-11-18-sync-engine-m0-foundation.md` | M0: workspace, crate, archive of the stopped branch |
| `2026-11-18-sync-engine-m1-skeleton.md` | M1: walking skeleton through the real rclone daemon |
| `2026-11-18-sync-engine-m2-scale.md` | M2: scale, durability, transfer jobs |
| `2026-11-18-sync-engine-m3-tables.md` | M3: tables, conflicts, simulation |
| `2026-11-18-sync-engine-m4-runner.md` | M4: runner, scheduler, watcher, status |
| `2026-11-18-sync-engine-m5-integration.md` | M5: Brain integration, nothing waits for sync |
| `2026-11-18-sync-engine-m6-migration.md` | M6: migration and rehearsal |
| `2026-11-18-sync-engine-m7-proof.md` | M7: budgets on real B2, docs, final review |
| `2026-11-18-sync-engine-m8-cutover.md` | M8: cut-over and retirement |
| `2026-11-18-sync-engine-progress.md` | Created in M0. One short entry per milestone, plus the backlog. |

**Terms.** A **milestone** is one plan task. Every milestone is high-risk because it touches sync. A **unit** (M2.4, for example) is one implementer dispatch inside a milestone.

**What is binding.** The contracts in section 5, each unit's rules, each unit's tests, and each milestone's gate. Function bodies and private helpers are the implementer's to write. Where a unit shows code, that code is the contract. A unit never carries code for bodies that an implementer can derive from its rules and tests.

**When the plan and the code disagree.** If a contract cannot be met as written, the implementer changes the contract in this file in the same commit and says so in the commit message. If a unit's rule conflicts with the design's intent, the design wins and the unit is corrected the same way.

## 2. Execution rules

These restate the design's process rules (design 8) in the terms of the owner's agent routing rules. They override the defaults of the superpowers skills.

### 2.1 Sessions

One fresh controller session per milestone, started in the `feat/sync-engine` worktree. The kickoff prompt:

```text
Execute milestone M<N> of docs/superpowers/plans/2026-11-18-sync-engine.md.
Read sections 2 to 5 of that file, then the milestone file, then the last entry
of docs/superpowers/plans/2026-11-18-sync-engine-progress.md. Use
superpowers:subagent-driven-development with the overrides in section 2 of the
plan. Stop when the milestone gate passes or the budget tripwire fires.
```

The controller does not carry context from one milestone to the next. The progress file is the only handoff.

### 2.2 Models

| Role | Model | Effort |
| --- | --- | --- |
| Controller | `sonnet` | medium |
| Implementer, ordinary unit | `opus` | high |
| Implementer, mechanical unit | `haiku` | high |
| Support: docs from finished behavior | `haiku` | high |
| Unit review | `opus` | high |
| Milestone review and final branch review | `opus` | xhigh |
| Blocked implementer, escalation | `opus` xhigh, then `fable` high | |

Each unit names its kind. Almost all are ordinary: the plan gives contracts, rules and tests, and the implementer designs the code. If the controller's own model or effort differs from this table when the session starts, it tells the owner before the first dispatch.

### 2.3 The unit loop

1. The controller dispatches one fresh implementer with: the unit's text, the path of this file with "read sections 2.7 to 2.10, 3 and 5", and the design sections the unit names.
2. The implementer writes the failing tests, runs them and sees them fail, implements, runs them and sees them pass, updates `docs/sync-engine.md` when the unit says so, bumps the version, and commits.
3. The implementer reports: commit hash, tests run with their result, and any contract change.
4. If the unit is marked **Unit review: yes**, the controller dispatches one reviewer for that commit. Findings go back to the same implementer for one fix round.
5. The controller appends one line to the progress file and moves on.

The controller reads commit summaries, test results and reviewer verdicts. It does not re-run tests the implementer ran, hash files, or keep evidence.

### 2.4 Reviews

| Review | When | Scope |
| --- | --- | --- |
| Unit review | Only units marked **Unit review: yes**: ledger schema, wire format, file replacement, migration `up` and `down` | That unit's commits |
| Milestone review | After the milestone gate passes | Every commit of the milestone, with the `requesting-code-review` template |
| Final branch review | M7 | The whole branch against `main` |

Reviewers report product defects only: lost data, wrong results, races, contract violations, missing tests for a stated rule. One fix round per review. A review is repeated only after a Critical finding.

### 2.5 Budget tripwire

Each milestone has a budget in hours of agent work. The controller records the start time in the progress file. At each unit boundary it compares elapsed time with the budget. At 1.5 times the budget it stops, writes what is done and what is left, and gives the owner two or three options. It does not split units further on its own.

### 2.6 Progress file

`docs/superpowers/plans/2026-11-18-sync-engine-progress.md`, at most 80 lines per milestone:

```markdown
## M<N> <name>
Started: <date time>  Finished: <date time>  Budget: <h>  Spent: <h>
| Unit | Commit | Note |
| --- | --- | --- |
| M<N>.1 | abc1234 | one line |
Gate: <command> passed. Measured: <numbers against the design's budgets>.
Contract changes: <list or "none">.
For the next milestone: <at most 10 lines>.

## Backlog
- <new requirement that was not in the plan> (found in M<N>)
```

New requirements go to the backlog. The owner decides which become work.

### 2.7 Commands

| Purpose | Command |
| --- | --- |
| Engine tests during a unit | `cargo test -p brain-sync` |
| One engine test file | `cargo test -p brain-sync --test <file>` |
| One Brain test file during a unit | `cargo test --test <file>` |
| Brain unit tests of one module | `cargo test --lib <module path>::` |
| Opt-in tests | add `-- --ignored`, with the environment the unit names |
| Milestone gate, full suite | `cargo test --release --workspace` |
| Milestone gate, lint | `cargo clippy --release --workspace --all-targets -- -D warnings` |

Never run two builds or test runs at the same time in the worktree. Tests that need `rclone` skip with `eprintln!("skipping: rclone not on PATH")` when it is missing, as `tests/sync_local.rs` does.

### 2.8 Commits

- Every commit bumps `version` in the root `Cargo.toml`, then runs `cargo metadata --format-version 1 > /dev/null` so `Cargo.lock` follows. Patch bump for internal work. Minor bump for the first commit of M5 and for M6.1.
- `crates/brain-sync/Cargo.toml` keeps `version = "0.0.0"` and `publish = false`. The root manifest stays the single version source.
- Subject style: `feat(sync): ...`, `test(sync): ...`, `docs(sync): ...`, `refactor(sync): ...`.
- Every message ends with `Co-Authored-By: Claude <noreply@anthropic.com>`.
- No session links or chat links in commits.
- No push, merge or pull request without the owner's explicit request.

### 2.9 Safety

- **Never run the built binary against the real home directory.** Every manual run and every test sets `HOME` and `XDG_CONFIG_HOME` to a scratch directory. From M6 on, the binary migrates every sync-configured workspace it can see.
- The worktree's `.env` holds nonproduction B2 credentials. Read it only inside opt-in tests. Never print, log or commit its values.
- Real-B2 tests write only under a per-run prefix `sync-engine-tests/<uuid>/` in the bucket named by `BRAIN_DEV_B2_BUCKET`, and purge that prefix when they finish.
- The owner's real workspace is read only by the M6 rehearsal, through a copy-on-write clone, and never uploaded.
- No personal data in the repository: fixtures use invented names and content.

### 2.10 Repository rules that bite here

- No `unsafe`. Clippy `pedantic` and `nursery` stay clean in both crates.
- A file past about 400 lines of production code is split along a real seam.
- `tests/workspace_suggestion_selector.rs` fails when a backticked `` `brain sync ...` `` string in `src/` lacks `-w` or `--workspace`. Write user-facing command hints accordingly.
- `tests/workspace_docs.rs` requires the root `Cargo.toml` to keep its exact `description` line.
- `tests/module_structure.rs` rejects files named `part_<digits>.rs`.
- Every shortcut and every toggleable TUI state has a palette command (see `AGENTS.md`).
- CLI output goes through `Theme` tokens. Long work narrates its phases.
- A new dependency is justified in `docs/architecture.md`.

### 2.11 Standing permissions

Implementers may fix test fixtures, and may delete or rewrite any test that asserts on elapsed wall-clock time. No test added by this plan asserts on elapsed time outside the opt-in performance harness. Tests wait for a condition with a liveness timeout of at least 30 s.

## 3. Clarifications of the design

Decisions made while planning. Each is consistent with the design's intent. The design file is amended in the same commit as this plan where its text differed.

| # | Clarification | Reason |
| --- | --- | --- |
| C1 | `at` lives on each mutation. The revision's own `at` is its capture time and is informational. The winner order is `(mutation.at, replica, revision id)`. | One revision batches many files. Each needs its own edit time. |
| C2 | `Meta(path, key)` has no separate presence target. A `.METADATA.json` exists when at least one of its keys has a winner that is not `Deleted`. | Same outcome as the design's row rule, with one target kind fewer. |
| C3 | `.METADATA.json` is handled by an adapter, like the task CSVs. Every top-level key is a `Meta` target except a project document's `tasks` (`projects/<name>/` or `archive/projects/<name>/`), which each Mac regenerates from the task tables after a table write, in each project document it writes, and when its runner starts; a project document always carries one. Any other document's `tasks` is an ordinary key (M6.7b). | Matches the stopped branch's tested split and Brain's own project model. M6.7b: only project documents regenerate the list, so another document's `tasks` was lost, and a Mac that installs a project derives its list while one that holds it kept a stale or missing list. |
| C4 | The ID counters (`tasks/.tasks_next_id`, `tasks/.habits_next_id`) and `tasks/SCHEMA.json` are not synced. After a table write, the adapter raises the local counter to one past the highest display ID ever seen in the table's history. | Equivalent to the legacy max-merge, with no extra remote object. |
| C5 | Every object upload and download is a daemon job. `list`, `stat` and `delete` are direct calls with a 30 s timeout. M7.5: a listing that grows with history (a stream's log) is a job too, read back as a stream. | Design D11. Direct calls are bounded and small; a whole stream's log is neither. |
| C6 | Task commands do not port the stopped branch's mutation-effects machinery (about 5,400 lines). After a task command, Brain enqueues one durable request with the two task table paths as hints. Everything else is found by the watcher and the stat-only reconcile. | The new capture makes an exact effect list unnecessary. |
| C7 | The legacy engine does not sync at exit. Reopening Brain is blocked by the startup pull that begins as Brain opens and by any detached sync still running. | Found while planning. The remedy in design 4.12 is unchanged. |
| C8 | v2 excludes are the legacy `EXCLUDES` without `*(conflict *)*`, `*.__brainconflict__*`, `tasks/tasks.csv` and `tasks/habits.csv`, plus the four generated skill directories, plus the user's `exclude` and `max_size`. The two CSVs are claimed by adapters before excludes apply. | Design 4.5, made exact. |
| C9 | The installer does not stop other Brain processes today. It refuses to run while any holds the shared invocation lock. `__migrate` therefore asks every v2 runner to stop before it takes the exclusive guard. | A runner outlives the TUI by 60 s and would otherwise block every install. |
| C10 | `brain sync setup` rewrites the whole `sync` block today, which would drop `protocol` and `v2_path`. Under v2 it merges into the existing block. | Found while planning. |
| C11 | Unknown JSON fields are preserved. A revision with an unknown target kind or value kind is recorded as an unreadable revision in `pending`, the cursor still advances, and other revisions proceed. New required behavior is announced in `format.json`. | Design 4.2, made exact. |
| C12 | Staged blobs and incoming downloads live in one staging directory on the workspace's volume. Brain uses `<cache>/sync-v2/staging` when that is on the same device as the workspace root, and `<root>/.brain-sync-staging` otherwise. The engine refuses to open when the two are on different devices. | Clones are free and exchanges atomic only within one volume. |
| C13 | The daemon's unix socket lives in a private directory under the system temp directory, not under the workspace cache. | A unix socket path is limited to about 100 bytes and the cache path alone is that long. |
| C14 | The stopped branch kept a row as the local Mac displayed it when a delete raced a field edit. That rule does not converge and is not ported. The design's rule applies: the row survives if any field edit is newer than the delete. | Design 4.2. |
| C15 | `brain sync` never becomes the runner. It starts a detached runner when none is alive and follows it. | Interrupting the command must stop the watching, not the sync. |
| C16 | First contact: until the first discover cycle of a ledger's life has completed, capture does not run. | A joining Mac must see the remote winners before it looks at its own files, or it would publish every file again. |
| C17 | The delete guard never blocks a pass that deletes ten entities or fewer. Held deletions are released with `brain sync --confirm-deletes`. | A percentage alone blocks ordinary deletions in a small workspace. |
| C18 | A capture pass writes revisions of at most 1,000 mutations. A segment holds at most 5,000 mutations and is cut on revision boundaries. | A revision is atomic, so its size must be bounded for segments to be. |
| C19 | A task table that is absent is invalid, never empty. It produces no tombstones. | A missing `tasks.csv` must not delete every task everywhere. |
| C20 | When the skills install lock is busy, an agent launch on a v2 workspace waits for it with the existing bounded wait. That lock is held for local work only. | A launch is never refused, and never waits on a transfer. |
| C21 | Binding a workspace also adds `/<v2_path>/**` to its `sync.exclude` list, and `down` leaves it there. Genesis raises the legacy manifest's minimum version before it writes anything under the store's prefix. | The store sits inside the legacy sync root. Without the exclude, a legacy sync after a rollback would download the whole store into the workspace as files. |

## 4. File map

### Engine crate

```text
crates/brain-sync/
  Cargo.toml
  src/
    lib.rs                 public re-exports only
    config.rs              EngineConfig
    clock.rs               Clock, SystemClock
    model/
      mod.rs
      ids.rs               Digest, RevisionId, ReplicaId, StreamId, WorkspaceId
      path.rs              RelPath
      target.rs            Target
      value.rs             Value
      revision.rs          Mutation, Revision, Placed
      codec.rs             canonical bytes, revision id, tolerant decode
    register.rs            Candidate, winner, conflicted, clamp_at (pure)
    ledger/
      mod.rs               Ledger::open, transactions, identity
      schema.rs            DDL and forward-only schema steps
      entries.rs           stat-gated index
      registers.rs         insert_revision, candidates, shown, disk, dirty
      history.rs           revisions, mutations, per-document queries
      outbox.rs
      cursors.rs
      blobs.rs
      pending.rs           (M2)
      applies.rs           (M2)
      documents.rs         document cells, guarded-write journal and commit (M3)
      requests.rs          (M4)
      status.rs            (M4)
      leases.rs            (M5)
    layout.rs              remote key names
    remote/
      mod.rs               Remote trait, RemoteEntry, JobId, JobState, PutMode
      daemon/
        mod.rs             RcloneDaemon: spawn, socket, stop
        http.rs            HTTP/1.0 over UnixStream
        rc.rs              typed rc calls
        jobs.rs            async job start, status, stop, progress
        status.rs          job/status read as a stream (M7.5)
        names.rs           listing jobs of one prefix (M7.5)
    capture/
      mod.rs               driver: hints or reconcile scan
      scan.rs              lstat walk
      stage.rs             clone, hash, stable-read check
      policy.rs            excludes, max_size (M2, ported)
      glob.rs              rclone-style pattern matching (M2, ported)
      path.rs              path safety (M2, ported)
      tombstone.rs         delete rules, max-delete guard (M2, ported)
      file.rs              capture of one ordinary file (split out in M3.2)
    document.rs          capture through a TableAdapter (M3)
    publish/
      mod.rs               pump: blobs, segment, head
      segment.rs           segment encoding and naming, streamed line by line (M2)
      place.rs             placement into segments, segment files from the ledger (M2)
      head.rs              head document
    discover/
      mod.rs               pump: list heads, fetch segments, insert
      stream.rs            one stream's work in a cycle: head, segments (M7.6 split)
      apply.rs             a fetched segment inserted with its cursor (M7.6 split)
      cover.rs             the segments that cover a gap; a bounded window over a listing's names (M7.5, M7.6 B10)
      catch_up.rs          a lagging stream's catch-up beside the cycle (M7.6 B9; replaced listing.rs)
      failures.rs          failed catch-ups: each stream's wait, reported with a cycle's end (M7.6 I1)
    resolve.rs             dirty targets to apply plans
    materialize/
      mod.rs               pump: fetch, verify, install
      exchange.rs          guarded exchange (M2, ported)
      document/            guarded table write (M3): mod (queue), safety, write, recover
    transfer/              job slots (M2): mod, retry, pace, stop, turns (M7.6 B11)
    table.rs               TableAdapter, Cells, TableHistory (M3)
    conflicts.rs           list, restore, dismiss (M3)
    scheduler.rs           pure scheduler (M4, ported)
    runner/
      mod.rs               the loop (M4)
      election.rs          flock and lock file (M4)
    client.rs              enqueue, ensure_runner, wait, stop, hold_open, status (M4)
    lease.rs               editor protection (M5)
    repair/                remote consistency check (M5): mod, streams, own_head, objects, coverage (M7.6 B11)
    preview.rs             `brain check`: stat-only walk against the read-only ledger (M5.2)
    genesis/               first-runner migration work (M6): mod, check, views
    join/                  what a join found, and its read-only view for Brain (M6.3)
    engine/                Engine facade and step(): mod, open, drive, work, store, sweep, leases, choices
    testing/
      mod.rs
      memory.rs            MemoryRemote with holds and faults
      clock.rs             ManualClock
      rng.rs               seeded xorshift
      oracle.rs            reference reducer
      line_table.rs        a trivial TableAdapter for engine tests (M3)
      sim/                 multi-replica simulation driver (M3)
  examples/
    engine.rs              run one engine against a local rclone remote (M2)
  tests/
    support/mod.rs         fixtures shared by the files below
    support/contract.rs    what every Remote must do (M1)
    remote_contract.rs     M1
    pipeline.rs            M1
    converge.rs            M1
    daemon_local.rs        M1
    b2.rs                  M1, opt-in
    capture.rs             M2
    exchange.rs            M2
    transfers.rs           M2
    recovery.rs            M2
    segments.rs            M2 (bounded revisions and segments)
    deferred.rs            M2 (lazy fetch, missing objects, unreadable revisions)
    support/forge.rs       hand-written remote streams (M2)
    scale.rs               M2, opt-in
    tables.rs              M3
    table_rows.rs          M3 (rows, the guard on rows, conflicts on cells)
    table_safety.rs        M3 (journal recovery, path checks, missing required table, busy store)
    support/tables.rs      table fixtures and small adapters (M3)
    conflicts.rs           M3
    simulation.rs          M3
    scheduler.rs           M4
    runner.rs              M4
    genesis.rs             M6
    join_report.rs         M6.3
```

### Brain

```text
src/sync/v2/
  mod.rs                   Protocol selector, re-exports
  config.rs                EngineConfig from WorkspaceContext and SyncConfig
  remote.rs                DaemonSpec from sync::remote::build_remote
  client.rs                submit, ensure runner, follow, stop
  runner.rs                the hidden `brain sync __runner` entry
  watch.rs                 FSEvents watcher feeding hints (M4)
  frontend.rs              TUI lease heartbeat
  hooks.rs                 applied paths to skills re-render
  quiet.rs                 the single seam the old lock users ask
  status.rs                status for CLI and TUI
  lease.rs                 editor leases and the launch wrapper
  table/
    mod.rs                 adapters()
    csv.rs                 tasks.csv and habits.csv (M3)
    layout.rs              a table file as cells, row order and bytes (M3)
    rules.rs               domain rules after a write (M3)
    projects.rs            derived project task lists (M3)
    ordered_json.rs        ordered top-level pairs of a JSON object (M3)
    atomic.rs              temporary sibling and rename (M3)
    metadata.rs            .METADATA.json (M3)
  command/
    mod.rs  sync.rs  status.rs  conflicts.rs  repair.rs  check.rs  protect.rs  setup.rs
    narrate.rs             phase lines and summary of a followed request (M5.2)
    retire_legacy.rs                                     (M8)
  migrate/
    mod.rs  genesis.rs  legacy_copies.rs  manifest.rs    (M6)
    report/  mod.rs  line.rs  reporter.rs               (M6.2, split in M6.3)
src/command/tasks/sync_hint.rs                           hint after task commands (M5)
src/tui/sync_conflicts/                                  conflict review overlay (M5)
src/tui/sync_engine/                                     TUI service seam, v2 actions, pure footer/gate (M5.4); mode, follow, source (M7.6)
src/tui/runtime/legacy.rs                                legacy watcher and puller handles (M7.6)
src/startup_migration/sync_engine.rs  sync_engine/restore/{mod,decide}.rs   (M6; decide M7.6)
tests/sync_engine.rs + tests/sync_engine/                system tests (M5, M6, M7)
tests/sync_never_blocks.rs                               guard test (M5)
tests/startup_migration/sync_engine.rs                   (M6)
docs/sync-engine.md                                      engine document, updated every milestone
docs/sync-engine-cutover.md                              runbook for the owner (M7)
```

Legacy `src/sync/*` is untouched until M8, apart from the call sites M5 names.

## 5. Contracts

### 5.1 Wire format

A revision is one JSON object. In a segment file each revision is one line.

| Field | Type | Notes |
| --- | --- | --- |
| `id` | 64 lowercase hex | SHA-256 of the canonical bytes of the object without `id`, `stream` and `seq` |
| `stream` | UUID string | Assigned at publish |
| `seq` | integer, from 1 | Assigned at publish, contiguous per stream |
| `replica` | UUID string | The writing ledger's replica |
| `actor` | string | Brain user ID |
| `at` | integer | Capture time, ms since the epoch |
| `mutations` | array | At most one per target |
| any other key | any JSON | Preserved, included in the id |

A mutation:

| Field | Type | Notes |
| --- | --- | --- |
| `target` | object | `{"file":"<path>"}`, `{"row":{"table":"<path>","row":"<key>"}}`, `{"field":{"table":"<path>","row":"<key>","field":"<name>"}}`, `{"meta":{"path":"<path>","key":"<key>"}}` |
| `value` | string or object | `"present"`, `"deleted"`, `{"text":"<string>"}`, `{"blob":{"sha256":"<hex>","len":<n>}}` |
| `observed` | array of revision ids | Sorted ascending, no duplicates, always present |
| `at` | integer | Edit time, ms. See 5.3. |
| `mtime_ms` | integer | Only on file mutations with a blob value. Omitted otherwise. |
| any other key | any JSON | Preserved |

**Canonical bytes.** Compact JSON with object keys sorted by code point at every depth, arrays in order, strings escaped as `serde_json` escapes them, integers only. A float anywhere is an error. The canonical writer sorts keys itself and does not rely on `serde_json`'s map order.

**Integers only** means every number is within the `i64` or `u64` range and written without a fraction or an exponent. Anything else, such as `1.0`, `1e3` or `18446744073709551616`, is `Malformed`, wherever it appears, including unknown keys.

**Strict reading.** A duplicate key in any object, at any depth, is `Malformed`. `encode_line` refuses a revision whose `id` is not the digest of its content (`Malformed`).

**Golden example.** Content:

```json
{"actor":"member","at":1763500000000,"mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"replica":"11111111-1111-4111-8111-111111111111"}
```

Its id is `b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c`. Placed in stream `22222222-2222-4222-8222-222222222222` at sequence 1, its segment line is the same object with `id`, `seq` and `stream` added in sorted position. The blob is the bytes `hello\n`.

### 5.2 Model types

```rust
// model/ids.rs
pub struct Digest(pub [u8; 32]);          // Display and FromStr are lowercase hex
pub struct RevisionId(pub Digest);
pub struct ReplicaId(pub uuid::Uuid);
pub struct StreamId(pub uuid::Uuid);
pub struct WorkspaceId(pub uuid::Uuid);

// model/path.rs: a workspace-relative path. `/` separators, no empty, `.` or
// `..` component, not absolute, valid UTF-8.
pub struct RelPath(String);
impl RelPath {
    pub fn new(path: &str) -> Result<Self, PathError>;
    pub fn as_str(&self) -> &str;
    pub fn under(&self, root: &Path) -> PathBuf;
}

// model/target.rs
#[serde(rename_all = "snake_case")]
pub enum Target {
    File(RelPath),
    Row { table: RelPath, row: String },
    Field { table: RelPath, row: String, field: String },
    Meta { path: RelPath, key: String },
}
impl Target {
    pub fn key(&self) -> String;            // canonical bytes of the target, as the ledger key
    pub fn doc(&self) -> Option<&RelPath>;  // the owning document: table or metadata path. None for File.
}

// model/value.rs
#[serde(rename_all = "snake_case")]
pub enum Value {
    Present,
    Deleted,
    Text(String),
    Blob { sha256: Digest, len: u64 },
}

// model/revision.rs
pub struct Mutation {
    pub target: Target,
    pub value: Value,
    pub observed: BTreeSet<RevisionId>,
    pub at: i64,
    pub mtime_ms: Option<i64>,
    pub ext: BTreeMap<String, serde_json::Value>,   // flattened unknown keys
}
pub struct Revision {
    pub id: RevisionId,
    pub replica: ReplicaId,
    pub actor: String,
    pub at: i64,
    pub mutations: Vec<Mutation>,
    pub ext: BTreeMap<String, serde_json::Value>,
}
pub struct Placed { pub stream: StreamId, pub seq: u64 }

// model/codec.rs
pub fn canonical_bytes(value: &serde_json::Value) -> Result<Vec<u8>, CodecError>;
pub fn revision_id(revision: &Revision) -> Result<RevisionId, CodecError>;
pub fn seal(replica: ReplicaId, actor: &str, at: i64, mutations: Vec<Mutation>) -> Result<Revision, CodecError>;
pub fn encode_line(revision: &Revision, placed: &Placed) -> Result<String, CodecError>;
pub fn decode_line(line: &str) -> Result<(Revision, Placed), CodecError>;   // verifies the id
pub fn encode_content(revision: &Revision) -> Result<String, CodecError>;   // the ledger's `body`
pub fn decode_content(text: &str, id: RevisionId) -> Result<Revision, CodecError>;   // verifies the id
```

### 5.3 Register rules

Per target the ledger keeps the **candidates**: mutations no other known mutation on that target has observed.

```text
insert(revision):
  if the revision id is already known: stop
  record the revision
  for each mutation m on target t:
    record the mutation
    for each id o in m.observed:
      remember (t, o) as observed
      remove candidate (t, o) if present
    if (t, revision.id) was never observed: add candidate (t, revision.id)
    mark t dirty
```

The result does not depend on delivery order.

```rust
// register.rs
pub struct Candidate { pub rev: RevisionId, pub replica: ReplicaId, pub at: i64, pub value: Value }
pub fn winner(candidates: &[Candidate]) -> Option<&Candidate>;   // greatest (at, replica, rev)
pub fn conflicted(candidates: &[Candidate]) -> bool;             // two or more distinct values
pub fn clamp_at(edit_ms: i64, newest_observed_at: Option<i64>, now_ms: i64) -> i64;
```

`clamp_at` returns `min(edit_ms, now_ms)`, raised to `newest_observed_at + 1` when it is not already later. The lower bound wins when the two bounds cross. `edit_ms` is the file's modification time for a file or a document cell, and the detection time for a deletion.

**Disk value and shown set.** For each target the ledger stores the value last known on disk (`disk`) and the revisions whose value the disk content was written from (`shown`).

| Event | Effect |
| --- | --- |
| Capture finds a new local value | New mutation observing `shown(t)`. Then `disk(t)` is the value and `shown(t)` is `{that revision}`. |
| Capture finds the value `disk(t)` already holds | No mutation. Only the stat entry is refreshed. |
| Capture finds a value that differs from `disk(t)` and equals the current winner's | Adoption. No mutation. `disk(t)` is the value. `shown(t)` is every candidate with that value. |
| Materialize writes the winner | `disk(t)` is the winner's value. `shown(t)` is every candidate at that moment. |
| Resolve finds the winner's value already on disk | `shown(t)` gains every candidate with that value. Nothing is written. A target with no `disk(t)` holds `Deleted` only while its path is absent: a file found there is a local edit capture has not recorded, never a copy that saw the winner. |

**Rows.** A row is visible when its `Row` winner is `Present`, or when its `Row` winner is `Deleted` and some `Field` of that row has a winner whose `at` is later than the delete's. A hidden row's fields are not written. A captured `Row: Deleted` mutation (M3.2) observes `shown(Row)` and also `shown(F)` for every field `F` of the row on disk, and its `at` is clamped above all of them: the deletion is later than every field value it saw, and an edit it never saw is the only kind left unobserved on the `Row` target. Adoption of a document cell (M3.2 review) compares the captured value with what the document's candidates want: a `Field` or `Meta` cell with its winner, a `Row` cell with the row rule (`Present` when visible). A guarded document write gives a written cell `shown` every candidate and a cell it left out only the candidates whose value is `Deleted`.

**Conflicts.** A target has an open conflict while `conflicted(candidates)` is true. Restoring a loser writes a mutation with the loser's value that observes every candidate. Dismissing writes a mutation with the winner's value that observes every candidate. Document cells follow the row rule (M3 milestone review). A `Row` whose winner is `Deleted` while a field winner's `at` is later keeps the row visible: its conflict's winner is the newest such field winner's revision with the value `Present`, and every `Deleted` `Row` candidate is a loser, restorable like a file's losing delete. A `Row` whose winner is `Deleted` and that is hidden is in conflict (M3.2) while some field of the row has a `Text` winner whose `at` is not later than the delete's and whose revision no `Row` mutation observed; each such revision is a loser with the value `Present`. A `Field` of a hidden row is in no listed conflict, and restoring or dismissing it records nothing. Restoring or dismissing a `Row` observes every `Row` candidate, the listed winner and losers, and every candidate of the row's fields, with `at` clamped above all of them.

### 5.4 Ledger schema

One database, `<state_dir>/ledger.db`, WAL mode, `synchronous = NORMAL`, `busy_timeout = 5000`. Never synced. Tables arrive with the milestone that first needs them. `meta.schema_version` records the step.

```sql
-- M1
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
-- keys: schema_version, workspace, replica, stream, hardware, next_seq, next_ord,
--       contacted (set once the first discover cycle completed, C16),
--       policy (M2 review: the capture policy's fingerprint; a change marks every
--       target with a candidate dirty at open)

CREATE TABLE entries (          -- stat gate, one row per captured path
  path TEXT PRIMARY KEY,
  size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, inode INTEGER NOT NULL,
  sha256 BLOB NOT NULL
) WITHOUT ROWID;

CREATE TABLE revisions (
  id BLOB PRIMARY KEY, replica BLOB NOT NULL, at INTEGER NOT NULL, actor TEXT NOT NULL,
  stream BLOB, seq INTEGER,     -- NULL until placed
  body TEXT NOT NULL            -- canonical JSON without id, stream, seq
) WITHOUT ROWID;
CREATE UNIQUE INDEX revisions_place ON revisions(stream, seq) WHERE stream IS NOT NULL;

CREATE TABLE mutations (
  target TEXT NOT NULL, rev BLOB NOT NULL, doc TEXT,
  replica BLOB NOT NULL, at INTEGER NOT NULL, value TEXT NOT NULL, mtime_ms INTEGER,
  PRIMARY KEY (target, rev)
) WITHOUT ROWID;
CREATE INDEX mutations_doc ON mutations(doc) WHERE doc IS NOT NULL;

CREATE TABLE candidates (target TEXT NOT NULL, rev BLOB NOT NULL, doc TEXT, PRIMARY KEY (target, rev)) WITHOUT ROWID;
CREATE INDEX candidates_doc ON candidates(doc) WHERE doc IS NOT NULL;
CREATE TABLE observed   (target TEXT NOT NULL, rev BLOB NOT NULL, PRIMARY KEY (target, rev)) WITHOUT ROWID;
CREATE TABLE shown      (target TEXT NOT NULL, rev BLOB NOT NULL, PRIMARY KEY (target, rev)) WITHOUT ROWID;
CREATE TABLE disk       (target TEXT PRIMARY KEY, doc TEXT, value TEXT NOT NULL) WITHOUT ROWID;
CREATE INDEX disk_doc ON disk(doc) WHERE doc IS NOT NULL;
CREATE TABLE dirty      (target TEXT PRIMARY KEY, doc TEXT) WITHOUT ROWID;

CREATE TABLE outbox (           -- local revisions not yet published
  rev BLOB PRIMARY KEY, ord INTEGER NOT NULL UNIQUE,
  seq INTEGER, segment TEXT     -- set together when the revision is placed in a segment
) WITHOUT ROWID;

CREATE TABLE own_segments (     -- this stream's segments, for writing the head
  first INTEGER PRIMARY KEY, last INTEGER NOT NULL, name TEXT NOT NULL
) WITHOUT ROWID;

CREATE TABLE cursors (          -- per remote stream
  stream BLOB PRIMARY KEY, seq INTEGER NOT NULL,
  head_mtime_ms INTEGER, head_size INTEGER
) WITHOUT ROWID;

CREATE TABLE blobs (
  sha256 BLOB PRIMARY KEY, len INTEGER NOT NULL,
  staged INTEGER NOT NULL,      -- 1: a copy exists at <staging>/objects/<aa>/<hex>
  remote INTEGER NOT NULL       -- 1: known durable at objects/<aa>/<hex>
) WITHOUT ROWID;

-- M2
CREATE TABLE pending (          -- keyed by path and kind: `.` carries several kinds at once
  path TEXT NOT NULL, kind TEXT NOT NULL, detail TEXT NOT NULL, since INTEGER NOT NULL,
  PRIMARY KEY (path, kind)
) WITHOUT ROWID;
-- kind: unreadable | changing | unsupported | invalid_table | missing_object |
--       no_exchange | protected | unreadable_revision | delete_guard
-- path: workspace-relative, `.` for the workspace, `<stream>:<seq>` for a revision.
-- A row reported again keeps its `since`.
CREATE TABLE applies (          -- journal of in-flight file replacements
  path TEXT PRIMARY KEY, rev BLOB NOT NULL, install TEXT NOT NULL,
  inode INTEGER NOT NULL,       -- of the install file, to tell after a crash whether the swap happened
  state TEXT NOT NULL, started INTEGER NOT NULL
) WITHOUT ROWID;
-- state: prepared (install is the install file) | removing (a deletion: install is
--        <staging>/displaced/<uuid>, inode the target's)
-- M2 schema step 3: the path's entry when the install revalidated it (step 2), NULL when
-- absent. Step 6 judges the displaced file by it, never by today's `entries` row.
ALTER TABLE applies ADD COLUMN prior_size INTEGER;
ALTER TABLE applies ADD COLUMN prior_mtime_ns INTEGER;
ALTER TABLE applies ADD COLUMN prior_inode INTEGER;
ALTER TABLE applies ADD COLUMN prior_sha256 BLOB;
-- M2 schema step 4 (milestone review): indexes for the lookups by digest and by segment name.
CREATE INDEX entries_sha256 ON entries(sha256);
CREATE INDEX own_segments_name ON own_segments(name);
-- M2 schema step 5 (milestone review): when each target last became dirty. Every insertion
-- that makes a target dirty gives it the next mark from meta.mark, so resolve reads only
-- the targets marked since it last looked.
ALTER TABLE dirty ADD COLUMN mark INTEGER NOT NULL DEFAULT 0;
CREATE INDEX dirty_mark ON dirty(mark);
INSERT OR IGNORE INTO meta (key, value) VALUES ('mark', '0');

-- M3.2 schema step 6: the journal of guarded document writes. A row is committed inside
-- `decide`, before the adapter writes, and removed by the write's commit. Recovery drops it
-- when the file's fingerprint is unchanged and otherwise finishes the write from `desired`.
CREATE TABLE documents (
  path TEXT PRIMARY KEY, desired TEXT NOT NULL,   -- JSON array of [target, value] pairs
  prior_size INTEGER, prior_mtime_ns INTEGER, prior_inode INTEGER,   -- NULL: the file was absent
  started INTEGER NOT NULL
) WITHOUT ROWID;
-- M3.2 review, schema step 7: set once the adapter returns. Recovery finishes a write only
-- when the file's fingerprint equals `after_*`, or, with no `written`, when the file holds
-- exactly `desired` apart from fills (5.9); otherwise it records the fills on disk, drops
-- the row, and capture diffs the file against `disk` (M3 review).
ALTER TABLE documents ADD COLUMN written TEXT;
ALTER TABLE documents ADD COLUMN after_size INTEGER;
ALTER TABLE documents ADD COLUMN after_mtime_ns INTEGER;
ALTER TABLE documents ADD COLUMN after_inode INTEGER;

-- M4 (schema step 8, M4.2)
CREATE TABLE requests (
  id INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL,
  args TEXT NOT NULL,           -- JSON: {"paths":[...],"confirm_deletes":false,"target":null,"revision":null}
  created INTEGER NOT NULL, done INTEGER, outcome TEXT
);
CREATE TABLE attempts (
  id INTEGER PRIMARY KEY AUTOINCREMENT, started INTEGER NOT NULL, finished INTEGER,
  phase TEXT NOT NULL, outcome TEXT, detail TEXT
);
CREATE TABLE status (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE transfers (
  job INTEGER PRIMARY KEY, direction TEXT NOT NULL, label TEXT NOT NULL,
  bytes INTEGER NOT NULL, total INTEGER, updated INTEGER NOT NULL
);
CREATE TABLE frontends (pid INTEGER PRIMARY KEY, heartbeat INTEGER NOT NULL);
-- requests.args (M4.2 review) also carries "runner": the started_ms a Stop is meant for.
-- M4.2: requests.outcome is 'done' once served, else the error of the last failed pass
-- that covered it (done stays NULL), or, with done set, why it cannot be served.
-- attempts.phase is 'pass' or 'poll'; attempts.outcome 'done' or 'failed'.
-- status keys: phase, error, backoff_until, started, last_check, last_publish,
-- last_apply, exiting; and (M4.3) conflicts, apply_generation; and (M5.2) repair (JSON
-- RepairReport of the last repair), last_pass (JSON PassCounts of the last pass that ended).
-- M5.7 (schema step 9): requests.counts TEXT, the JSON PassCounts of the pass that served
-- the request, set with done; NULL for a request served between steps or after a recheck.
-- transfers.direction is 'up' or 'down'. The runner and clients
-- open these tables through ledger::Board, which applies the schema and binds no identity.

-- M5.8 (schema step 10; the unit text first said step 4, written before M2 to M5.7 added steps)
CREATE TABLE leases (
  path TEXT NOT NULL, owner TEXT NOT NULL,   -- "manual" or "pid:<pid>:<start>"
  created INTEGER NOT NULL, PRIMARY KEY (path, owner)
) WITHOUT ROWID;
-- <start> is `ps -o lstart= -p <pid>` with LC_ALL=C, words joined by single spaces.

-- M6.2 (schema step 11; the unit text first said step 5), dropped again when genesis is done
-- (meta.genesis = 'done' drops the table and the column; put_blob is an upsert that keeps sha1)
ALTER TABLE blobs ADD COLUMN sha1 BLOB;
CREATE TABLE legacy_objects (
  path TEXT PRIMARY KEY, size INTEGER NOT NULL, sha1 TEXT, mod_time_ms INTEGER NOT NULL
) WITHOUT ROWID;
-- meta keys (M6.2): genesis ('running' | 'captured' | 'done'), genesis_started,
-- genesis_finished, genesis_listed, and genesis_copied_hash, genesis_copied_time,
-- genesis_uploaded as '<objects> <bytes>'.

-- M6.3 (schema step 12): what a join found, kept as its record once it is done
CREATE TABLE join_paths (
  path TEXT PRIMARY KEY, found TEXT NOT NULL, newer TEXT   -- found: adopted | installed |
) WITHOUT ROWID;                                          -- published | differing; newer:
                                                          -- local | remote, for differing
CREATE TABLE join_rows (target TEXT PRIMARY KEY) WITHOUT ROWID;   -- table rows only here
-- meta keys (M6.3): join ('running' | 'captured' | 'done'), join_started, join_finished.
-- The join starts before meta.contacted is written, on a first contact with no genesis
-- running and a revision of another replica known.
```

Every write is one short transaction. No transaction stays open across a network call or a hash of file content. The engine never waits on the network while an adapter holds its store lock.

### 5.5 Remote layout

Keys are relative to the v2 root, `<legacy remote>/brain-sync-v2`.

```rust
// layout.rs
pub const FORMAT: &str = "format.json";
pub fn object(digest: &Digest) -> String;   // "objects/<first two hex>/<64 hex>"
pub fn head(stream: &StreamId) -> String;   // "heads/<uuid>.json"
pub fn segment(stream: &StreamId, first: u64, last: u64, bytes_sha256: &Digest) -> String;
// "logs/<uuid>/<first:016>-<last:016>.<first 16 hex of the segment's SHA-256>.jsonl"
```

```json
// format.json, written once, never overwritten
{"protocol":2,"workspace":"<uuid>","required":[],"created_by":"<replica uuid>","created_at":1763500000000}

// heads/<stream>.json, overwritten by its owner only
{"stream":"<uuid>","replica":"<uuid>","last_seq":42,
 "segments":[{"first":40,"last":42,"name":"logs/<uuid>/...jsonl"}]}
```

A head lists its 64 most recent segments, newest last. A segment holds at most 5,000 mutations; a larger publish is split. A placement's segments are uploaded in sequence order and its head is written once, after the last of them, so the ledger may hold durable segments its remote head does not list yet. The staging directory mirrors `objects/` exactly, so a batch upload maps one to one.

**A stream never reuses a sequence.** A placement's sequences run from `next_seq` without a gap; the ledger refuses one that skips or repeats (M2.5). Before it places its first segment of a session, a publisher reads its own head. When that head is ahead of the ledger (its `last_seq` is at least the ledger's `next_seq`, or it lists a segment `own_segments` lacks), the ledger was rolled back by a power loss under `synchronous = NORMAL` or a restored state directory. The ledger then moves to a new stream the way a hardware change does, keeping its replica: a new stream id, `next_seq` 1, `own_segments` cleared, `seq` and `segment` cleared on every outbox row. The old head is never written again. A placed segment is always rebuilt from its outbox rows before its upload resumes, and the local file is rewritten when its bytes differ. A reader treats a head whose `last_seq` is below its cursor as an error for that stream, reported, never skipped: from M2.6 it stops that stream for the cycle with an `unreadable_revision` row at `<stream>`, like a segment it cannot read, and is not the step's error.

### 5.6 Remote trait

```rust
// remote/mod.rs
pub struct RemoteEntry { pub key: String, pub size: u64, pub mod_time_ms: i64, pub sha1: Option<String> }
pub struct JobId(pub u64);
pub enum JobState { Running { bytes: u64, total: Option<u64> }, Done, Failed(String) }
pub enum PutMode { Immutable, Overwrite }

pub trait Remote: Send {
    // Direct calls, bounded by a 30 s timeout.
    fn list(&self, prefix: &str) -> Result<Vec<RemoteEntry>, RemoteError>;   // one level; a missing prefix is empty
    fn stat(&self, key: &str) -> Result<Option<RemoteEntry>, RemoteError>;
    fn delete(&self, key: &str) -> Result<(), RemoteError>;

    // Jobs. Starting never waits for the transfer.
    fn start_put(&self, src: &Path, key: &str, mode: PutMode) -> Result<JobId, RemoteError>;
    fn start_put_objects(&self, staging_objects: &Path, names: &[String]) -> Result<JobId, RemoteError>;
    fn start_get(&self, key: &str, dest: &Path) -> Result<JobId, RemoteError>;
    // M2 review: downloads objects/<name> to <dest>/<name> for each name. A name the
    // remote lacks is skipped and the job still ends Done.
    fn start_get_objects(&self, dest: &Path, names: &[String]) -> Result<JobId, RemoteError>;
    fn job(&self, id: JobId) -> Result<JobState, RemoteError>;
    fn cancel(&self, id: JobId) -> Result<(), RemoteError>;

    /// Changes when the transport lost its jobs, for example after a daemon restart.
    fn generation(&self) -> Result<String, RemoteError>;

    // M7.5 (final review I4): a stream's log is listed in a job, never by `list`, so catching up
    // never waits on a listing that grows with history. Default bodies fail.
    fn start_list_names(&self, prefix: &str) -> Result<JobId, RemoteError>;   // one level, the keys list would return
    fn listed_names(&self, job: JobId, each: &mut dyn FnMut(&str)) -> Result<(), RemoteError>;
                                                                              // once job() says Done; each name handed over
                                                                              // as read, none held; a missing prefix names nothing

    // M6: the legacy tree beside the v2 root. Default bodies fail: a remote without one.
    // M6.2 review: the listing is a job a step never waits for (it replaced a blocking list_legacy).
    fn start_list_legacy(&self) -> Result<JobId, RemoteError>;               // recursive, with SHA-1 where the backend has it;
                                                                              // leaves out the store's prefix
    fn legacy_listing(&self, job: JobId) -> Result<Vec<RemoteEntry>, RemoteError>;   // once job() says Done; a missing root is empty
    fn stat_legacy(&self, legacy_key: &str) -> Result<Option<RemoteEntry>, RemoteError>;   // M6.2: Brain's mode choice
    fn start_copy_from_legacy(&self, legacy_key: &str, key: &str) -> Result<JobId, RemoteError>;
    fn start_get_legacy(&self, legacy_key: &str, dest: &Path) -> Result<JobId, RemoteError>;
    fn start_put_legacy(&self, src: &Path, legacy_key: &str) -> Result<JobId, RemoteError>;
    // M8: delete the legacy tree except the named prefixes.
    fn start_delete_legacy(&self, keep: &[String]) -> Result<JobId, RemoteError>;
}
```

`start_put_objects` uploads `<staging_objects>/<name>` to `objects/<name>` for each name, immutably. A put with `PutMode::Immutable` succeeds when the key already holds identical bytes and fails when it holds different bytes. `RemoteError` distinguishes `Unavailable` (retry later), `Immutable` (different bytes at an immutable key), `NotFound` and `Other`. A job that ends on an immutable violation is reported by `job()` as `Err(RemoteError::Immutable)`, on every poll after it ends. Any other failed job is `Ok(JobState::Failed(text))`.

### 5.7 rclone daemon mapping

Started as `rclone rcd --rc-addr unix://<socket> --rc-no-auth --rc-job-expire-duration 10m --log-file <state_dir>/rcd.log --log-level NOTICE`, with the remote's `RCLONE_CONFIG_*` variables in its environment and nowhere else. The client speaks HTTP/1.0 over `std::os::unix::net::UnixStream`: one `POST /<command>` with a JSON body per connection, then read to end of stream. The daemon answers HTTP/1.0 with a `Content-Length` and closes, so no chunked decoding is needed. Verified locally on rclone 1.76.

| Method | rc call | Parameters beyond `fs` and `remote` |
| --- | --- | --- |
| `list` | `operations/list` | `opt: {filesOnly: true, showHash: true, hashTypes: ["sha1"]}`. HTTP 404 "directory not found" is an empty list. Entries sorted by key. |
| `stat` | `operations/stat` | Same `opt`. `{"item": null}` is `None`. |
| `delete` | `operations/deletefile` | HTTP 404 "object not found" is success. |
| `start_put` | `operations/copyfile` | `srcFs` the file's directory, `srcRemote` its name, `dstFs`, `dstRemote`, `_async: true`. Immutable adds `_config: {Immutable: true, CheckSum: true, NoUpdateModTime: true}`. Overwrite adds `_config: {IgnoreTimes: true}`. |
| `start_put_objects` | `sync/copy` | `srcFs` the staging objects directory, `dstFs` `<fs>/objects`, `_filter: {FilesFromRaw: ["<list file>"]}`, `_async: true`, the same immutable `_config`. The list file sits in the state directory and is removed once the call returns. With no names, an async `rc/noop` instead. |
| `start_get` | `operations/copyfile` | `srcFs` the remote, `dstFs` the destination directory, `_async: true`, `_config: {IgnoreTimes: true}` |
| `start_get_objects` | `sync/copy` | `srcFs` `<fs>/objects`, `dstFs` the destination directory, `_filter: {FilesFromRaw: ["<list file>"]}`, `_async: true`, `_config: {NoTraverse: true}` (M8 fix: no listing of `objects/`, which on B2 scans the whole store). With no names, an async `rc/noop` instead. A listed name the source lacks is skipped and the job ends `Done` (verified on rclone 1.76, local and crypt). |
| `start_copy_from_legacy` | `operations/copyfile` | `srcFs` the legacy root, `dstFs` the v2 root, `_async: true`, immutable `_config` |
| `start_list_legacy`, `legacy_listing` (M6.2) | `operations/list` with `_async: true`; once `job` says `Done`, `job/status` | `fs` the legacy root, `opt` with `recurse: true`, `_filter: {ExcludeRule: ["/<store prefix>/**"]}` when the store lies inside the legacy root; the entries are the finished job's `output.list`. A synchronous listing of a large bucket outlasts the 30 s read timeout. `directory not found` is empty. The engine runs it in `Slot::Listing`, which it shares in first-come turns with catch-ups and repair (5.8), and retries a failure after the usual delay. |
| `stat_legacy` (M6.2) | `operations/stat` | `fs` the legacy root |
| `start_get_legacy`, `start_put_legacy` (M6.2) | `operations/copyfile` | between the legacy root and a local file, `_async: true`, `_config: {IgnoreTimes: true}` |
| `start_list_names`, `listed_names` (M7.5) | `operations/list` with `_async: true`; once `job` says `Done`, `job/status` read as a stream | `opt: {filesOnly: true, noModTime: true, noMimeType: true}`. Each `output.list[].Path` is handed to the caller as it is parsed; neither the reply's bytes nor a JSON tree of it is held. `directory not found` names nothing, and `job` reports such a listing `Done`. The engine runs it in `Slot::Listing`, whose turn is first come (5.8); discover and repair use it; a failure waits the retry delay and, after first contact, drops the catch-up as a discover error (5.8). |
| `job` | `job/status`, then `core/stats` with `group: "job/<id>"` while running | `finished`, `success`, `error`, the status read as a stream with its output skipped (M7.5); `bytes`, `totalBytes`. HTTP 500 "job not found" is `Failed("unknown job")`. |
| `cancel` | `job/stop` | HTTP 500 "job not found" is `NotFound`. |
| `generation` | `job/list` | `executeId` |

An immutable violation of an async job surfaces in `job/status` as HTTP 200 with `success: false` and an `error` containing `immutable file modified`; a synchronous call returns it as HTTP 500 with the same text. Either maps to `RemoteError::Immutable`. Verified on rclone 1.76 against a local directory: `_config` applies to one call, and the immutable `_config` accepts the same bytes again and refuses different bytes of the same or another size. Without `IgnoreTimes`, a copy skips a destination of the same size and modification time even when the bytes differ, hence its use for overwrites and gets. rclone reads a `FilesFromRaw` list file when it accepts the call; an empty `FilesFromRaw` array is no filter at all and is never sent. `ModTime` is RFC 3339 with nanoseconds and an offset. Every rc call, `job/status` included, gets a job id.

**Remotes without hashes.** A crypt remote shares no hash with a local file, so `CheckSum` falls back to sizes and an immutable copy of different bytes of the same size ends `Done` with nothing transferred (found on B2 in M1.8). The daemon asks `operations/fsinfo` once. When the v2 root lists no `Hashes`, an `Immutable` `start_put` whose job ends with zero `transfers` in `core/stats` is verified before it is reported: the daemon gets the stored object into the state directory, compares bytes, and `job()` reports `Running` until then, then `Done` or `Err(RemoteError::Immutable)`, on every later poll. `start_put_objects` is not verified, because an object's key is its content's SHA-256. `start_copy_from_legacy` (M6) meets the same limit under crypt and must not rely on `Immutable` there. Server-side bytes are counted in a job's `bytes` as well as in `serverSideCopyBytes`. Verified on rclone 1.76 against B2 and a local crypt directory.

**Socket.** `<temp dir>/brain-rcd-<16 hex>/rcd.sock`, where the hex is the start of the SHA-256 of the absolute state directory. The directory is created with mode 0700 and refused when it exists with another owner or mode. A leftover socket is first sent `core/quit` (best effort), so a daemon whose owner crashed is not orphaned, then removed. If the path is longer than 100 bytes, `/tmp` replaces the temp directory.

```rust
// remote/daemon/mod.rs
pub struct DaemonSpec {
    pub rclone: PathBuf,                 // the `rclone` executable
    pub env: Vec<(String, String)>,      // RCLONE_CONFIG_* for the child only
    pub fs: String,                      // the v2 root, for example "BRAIN:bucket/path/brain-sync-v2"
    pub legacy_fs: Option<String>,       // the legacy root, for M6
    pub state_dir: PathBuf,
}
pub struct RcloneDaemon { /* child, socket */ }
impl RcloneDaemon {
    pub fn start(spec: DaemonSpec) -> Result<Self, RemoteError>;
    pub fn rc_raw(&self, command: &str, body: &serde_json::Value) -> Result<serde_json::Value, RemoteError>;
    pub fn pid(&self) -> u32;   // M2.7: the child's process id, for diagnostics and tests
}
pub fn find_rclone() -> Option<PathBuf>;   // the first `rclone` on PATH
impl Remote for RcloneDaemon { /* 5.6 */ }
impl Drop for RcloneDaemon { /* core/quit, then kill after 3 s */ }
```

### 5.8 Engine

```rust
// config.rs
pub struct EngineConfig {
    pub workspace: WorkspaceId,
    pub root: PathBuf,
    pub state_dir: PathBuf,          // ledger.db, rcd.log, outgoing/
    pub staging_dir: PathBuf,        // objects/, incoming/, install/, displaced/. Same device as root.
    pub hardware: String,            // the machine's hardware UUID
    pub actor: String,
    pub excludes: Vec<String>,       // rclone-style patterns (M2)
    pub max_size: Option<u64>,       // M2
    pub max_delete_percent: u8,      // M2
    pub large_threshold: u64,        // 8 * 1024 * 1024 (M2)
    pub legacy_reuse: bool,          // M6.2: start a genesis on a ledger that never made contact;
                                     // an unfinished genesis resumes whatever this says
    pub join_base: Option<PathBuf>,  // M6 review: a directory laid out like the root holding each table's
                                     // last agreed version (Brain: the legacy CSV baselines); a join merges a
                                     // table it sees first against it, read by the table's own adapter
}

// genesis.rs (M6.2): read-only views for Brain, binding and creating nothing.
pub enum GenesisState { None, Running, Done }
pub struct Tally { pub files: u64, pub bytes: u64 }
pub struct LedgerState { pub contacted: bool, pub genesis: GenesisState }
pub struct Progress { pub state: GenesisState, pub started_ms: Option<i64>, pub finished_ms: Option<i64>,
                      pub listed: Option<u64>, pub files: Tally, pub remote: Tally,
                      pub copied_by_hash: Tally, pub copied_by_time: Tally, pub uploaded: Tally,
                      pub pending: BTreeMap<String, u64> }   // files: distinct contents captured
pub fn ledger_state(state_dir: &Path) -> Result<LedgerState>;
pub fn progress(state_dir: &Path) -> Result<Option<Progress>>;   // None: no genesis ever ran
pub fn forget_listing(state_dir: &Path) -> Result<()>;           // M6.2 review: Brain drops a listing a rollback made stale
// M6.2 review: a finished copy counts as remote only once `stat` of its object shows the blob's size and,
// when listed, SHA-1, or else `stat_legacy` shows the source as listed; a rejected copy's object is deleted
// and the blob uploaded. A capture pass that could not list the root never moves genesis to `captured`.

// M6 review: with `join_base`, a table the store knows cells of is merged against its base at first sight:
// a cell equal to the base is adopted as on disk (the store's value is written; a row the store lacks is
// removed); an edit observes the store's candidates whose value is the base's, and a row's tombstone also
// its base-equal field candidates; a deletion of a row gone everywhere records nothing. No base: unchanged.
// join/ (M6.3): what a join found, read-only for Brain. A path seen first (no `disk` value) while the
// join runs is noted before its change is recorded: by capture, by a document's `decide`, or (installed)
// by the install's commit. Done at the end of the first step after a whole-root reconcile capture in
// which nothing waits to be captured, published, discovered or installed.
pub enum JoinState { Running, Done }
pub enum Newer { Local, Remote }   // the side whose version wins; Newer::as_str/parse: "local" | "remote"
pub struct JoinProgress { pub state: JoinState, pub started_ms: Option<i64>, pub finished_ms: Option<i64>,
                          pub adopted: u64, pub installed: u64, pub published: u64,
                          pub differing: BTreeMap<String, Newer>, pub local_rows: u64 }
pub fn progress(state_dir: &Path) -> Result<Option<JoinProgress>>;   // None: no join ever ran

// clock.rs
pub trait Clock: Send { fn now_ms(&self) -> i64; }

// engine.rs
pub struct TransferProgress { pub upload: bool, pub label: String, pub bytes: u64, pub total: Option<u64> }
pub enum Capture { None, Hints, Reconcile }
pub struct Work {
    pub capture: Capture, pub publish: bool, pub discover: bool, pub materialize: bool,
    pub confirm_deletes: bool,       // M2: release tombstones the delete guard held back
}
pub struct StepReport {
    pub captured: usize,             // revisions recorded in this step
    pub hashed: usize,               // M2: files whose content was read in this step
    pub published: usize,            // revisions made durable in this step
    pub deferred: usize,             // outbox revisions held back: a blob one needs is neither
                                     // remote, staged, nor still in its workspace file, and from
                                     // M2.5 every later one sharing a target with one that waits
    pub discovered: usize,           // remote revisions inserted in this step
    pub checked: bool,               // M4.2: a discover cycle completed in this step; after
                                     // first contact only one `Work::discover` asked for, never
                                     // one the engine started for a catch-up (M7.6 slice review I1)
    pub applied: Vec<RelPath>,       // paths installed in this step
    pub in_flight: usize,            // transfer jobs still running
    pub transfers: Vec<TransferProgress>,   // M2: one entry per running job
    pub settled: bool,               // nothing left to do for the requested work
    pub discover_error: Option<String>,     // M5.2: a discover cycle failed after first contact;
                                     // the step did not fail, publish and installs went on
    pub repaired: Option<RepairReport>,     // M5.2: the repair request_repair asked for finished
}
// ledger/pending.rs (M2), re-exported from `ledger`
pub enum PendingKind { Unreadable, Changing, Unsupported, InvalidTable, MissingObject,
                       NoExchange, Protected, UnreadableRevision, DeleteGuard }
pub struct PendingRow { pub path: String, pub kind: PendingKind, pub detail: String, pub since: i64 }
pub struct Engine { /* ledger, remote, adapters, jobs */ }
impl Engine {
    // M3.2 added `adapters`; paths one of them claims are documents.
    pub fn open(config: EngineConfig, remote: Box<dyn Remote>, adapters: Vec<Box<dyn TableAdapter>>,
                clock: Box<dyn Clock>) -> Result<Self>;
    /// M4.2: a hinted directory is walked; a hinted directory or missing path is
    /// checked together with every path `disk` knows below it.
    pub fn hint(&mut self, paths: &[RelPath]) -> Result<()>;
    /// One pass. Starts and polls transfer jobs. Never waits for one.
    pub fn step(&mut self, work: &Work) -> Result<StepReport>;
    /// Calls `step` until settled. Passes `discover` and a reconcile capture on the
    /// first pass only. For tests, the example binary and foreground commands.
    pub fn run_until_settled(&mut self, work: &Work, timeout: Duration) -> Result<StepReport>;
    pub fn on_applied(&mut self, callback: Box<dyn FnMut(&[RelPath]) + Send>);
    pub fn on_settled(&mut self, callback: Box<dyn FnMut() + Send>);       // M5.6: after each settled
                                        // step, after its on_applied; Brain's hooks run once per pass
    // M5.6 review: an install crash recovery finishes (at open, or at a later step's start) is
    // reported in the applied paths of the next step that runs, and so reaches on_applied.
    pub fn pending(&self) -> Result<Vec<PendingRow>>;                         // M2
    pub fn shutdown(&mut self);                                               // M2: cancel running jobs
    pub fn conflicts(&self) -> Result<Vec<Conflict>>;                         // M3
    pub fn restore(&mut self, target: &Target, loser: &RevisionId) -> Result<()>;   // M3
    pub fn dismiss(&mut self, target: &Target) -> Result<()>;                 // M3
    // M5 review: the same, made against the winner `seen`; refused, recording nothing, when
    // the conflict closed or its winner is another revision. restore/dismiss pass None.
    // M7.6: `seen` is the reviewed conflict, `conflicts::Seen { winner: Option<RevisionId>,
    // losers: Option<Vec<RevisionId>> }` (Default checks nothing); refused with the typed
    // `conflicts::ConflictChanged` also when the listed losers are another set.
    // M7.6 review: `Seen` gains `field_candidates: Option<Vec<RevisionId>>`, and `Conflict` gains
    // `field_candidates: Vec<RevisionId>` (a Row's fields' candidates, sorted; empty otherwise),
    // refused (`ConflictChanged::Fields`) when another set, since a row choice observes them all.
    pub fn restore_seen(&mut self, target: &Target, loser: &RevisionId, seen: &Seen) -> Result<()>;
    pub fn dismiss_seen(&mut self, target: &Target, seen: &Seen) -> Result<()>;
    pub fn request_repair(&mut self);   // M5.2: the remote check runs after the next reconcile
                                        // capture; the step does not settle until it reports
}
// repair/ (M5.2, M7.6 B11): streams' segments cover 1..=known seq, own head rewritten when missing or
// behind own_segments, each current file blob's object listed per prefix; missing ones this Mac
// holds are uploaded again, others reported. Each stream's log is listed by a job in Slot::Listing
// and read through Coverage; at most one direct remote call per step remains true for heads/, the
// own head and object prefixes.
pub struct RepairReport { pub streams: usize, pub gaps: Vec<String>, pub head_rewritten: bool,
                          pub objects: usize, pub reuploaded: Vec<String>, pub missing: Vec<String> }
// preview.rs (M5.2): `brain check`. Ledger::open_read_only binds and creates nothing.
pub struct Preview { pub prepared: bool, pub publish: Vec<String>, pub gone: Vec<String>, pub apply: Vec<String> }
pub fn preview(config: &EngineConfig, adapters: &[Box<dyn TableAdapter>]) -> Result<Preview>;
// lease.rs (M5.8): editor protection. Board-backed, so usable before an engine bound the ledger.
pub enum LeaseOwner { Manual, Process { pid: u32, started: String } }
impl LeaseOwner { pub fn to_text(&self) -> String; pub fn parse(text: &str) -> Option<Self>; }
pub trait ProcessProbe: Send { fn started(&self, pid: u32) -> Option<String>; }   // None when the process is gone
pub struct SystemProbe;   // ps -o lstart= -p <pid>; a ps that cannot run counts as gone
pub fn protect(state_dir: &Path, path: &RelPath, owner: &LeaseOwner) -> Result<()>;   // twice is once
pub fn unprotect(state_dir: &Path, path: &RelPath) -> Result<usize>;   // removes manual leases, returns how many
pub fn leases(state_dir: &Path) -> Result<Vec<(RelPath, LeaseOwner)>>;
impl Engine {
    pub fn set_probe(&mut self, probe: Box<dyn ProcessProbe>);   // SystemProbe by default
    /// Removes dead process leases, clears the `protected` row of each path with no lease left,
    /// hints those paths and marks their targets dirty; returns them. The runner calls it every
    /// 5 s and before each pass starts.
    pub fn check_leases(&mut self) -> Result<Vec<RelPath>>;
}
// An install (file or document) asks for the path's live leases first: manual is live; a process
// lease is live while the probe returns its recorded start (an answer trusted for 5 s), and is
// removed when not. A live lease records `protected` and blocks the plan. Capture never reads leases.
```

**A failed discover (M5.2).** After first contact, an error of the discover stage ends the cycle
and is `StepReport::discover_error`, not the step's error; `run_until_settled` still returns it.
Before first contact it stays the step's error.
M7.6 B9 (replaces M7.5 review F1): a stream's log listing is a catch-up outside the cycle
(`discover/catch_up.rs`). A head that does not list back to the cursor hands its stream over
(`Phase::Deferred`): the head is not consumed and no row is written. After first contact the cycle
completes without it; a listing failure, or names that cannot be read, drops the catch-up and is a
`discover_error` once, with the end of a cycle, never mid-cycle (review I1): the running cycle
carries it, or one the engine starts for it on the next step (its failed `heads/` listing carries it
too), so `discover_error` still means a cycle ended and such a cycle is never `checked`. A held slot
or a retry delay is a wait, not an error, except that a stream that still waits after a failed
catch-up (5 s, doubling to 300 s, `discover/failures.rs`) or whose label still waits a retry delay
when its head is read is failed for that cycle, so no `checked` resets the poll backoff meanwhile;
a cycle the engine started by itself for a slice skips such a stream instead, since it is never
`checked` and would only report the failure again on every slice (whole-spec review minor 2). A
catch-up or a slice that finds the stream unreadable makes it wait the same way, without a
`discover_error` (its `unreadable_revision` row reports it): a cycle meanwhile marks the stream
unreadable again and does not list its log (whole-spec review I-A).
Before contact the cycle waits for every handed-over stream and adopts its listed segments whole,
mid-cycle; each failure is the step's error, once. A catch-up keeps the pass unsettled (`settled`
and the join's quiet test require none, nor an unreported failure), counts as remote work, and a
ready or failed one makes the engine start a cycle on the next step, unless listing `heads/` failed
and its retry delay (key `heads/`) has not passed (plan D8; a ledger error sets no delay, and a
requested cycle ignores it). After first contact a ready catch-up does not keep the pass unsettled
while the last cycle start failed to list `heads/`: the pass settles with that `discover_error`,
and the catch-up is kept for the next cycle that lists `heads/` (whole-spec review I-B). A cycle applies at most `CATCH_UP_SLICE` (16) of a catch-up's
segments after first contact (`Hooks::catch_up_slice` in tests); a cycle that only a ready
catch-up started does not unpark parked blobs and, after first contact, is never `checked`, so
the runner's polls keep their cadence during a catch-up (slice review I1). A slice whose segment
fails drops its catch-up and makes the stream wait like a failed listing (slice review A1); a
slice inserted in full or a consumed head forgets the stream's failures, a listing that ends does
not. M7.6 B12: after first contact no discover state holds downloads back; before it, a running
cycle or catch-up does. `cover` refuses an overlap in the last segment too (M7.5 review F2).
M7.6 B10: a catch-up keeps at most `CATCH_UP_WINDOW` (50,000) segment names whatever the gap, per
lagging stream
(`Hooks::catch_up_window` in tests); a window that dropped names applies all but its last segment
and lists again.

```rust
// capture/policy.rs, re-exported from the crate root (M5.1)
pub struct SkipRules;   // capture's own skip rules for a caller outside capture (Brain's watcher)
impl SkipRules {
    pub fn new(config: &EngineConfig) -> Self;
    pub fn skips(&self, path: &RelPath, is_directory: bool) -> bool;   // own names, staging, excludes
}
```

`step` runs the stages in order: capture, publish pump, discover pump, resolve, materialize pump. Each pump is idempotent: it reads the ledger and the job table, harvests finished jobs, commits what they completed, and starts the next jobs when a slot is free.

From M2, transfers run in six slots: control, small and large, for uploads and for downloads, one job each. Control carries heads, segments and `format.json`. Small carries blobs up to `large_threshold`, uploaded in batches and (from the M2 review) downloaded in batches with `start_get_objects`. Large carries one bigger blob at a time. A running job is polled at the next step, then at intervals doubling from 50 ms to 1 s. A failed blob job is not the step's error: each of its objects is retried after 1 s, doubling to at most 60 s, on the engine's `Clock`, while other objects proceed. A failed control job stays the step's error, as in M1, and its work starts again on a later step (a discover cycle on the next cycle).

`Slot::Listing` (M6.2, M7.5, M7.6 B11) is shared by a genesis's legacy listing, discover catch-ups and repair, in first-come turns (`Transfers::queue`, `turn`, `leave`): a waiter in its retry delay does not block those behind it, a waiter that did not ask during a whole step leaves the queue, and starting a job leaves it. A job whose owner no longer needs it (a genesis that ended while its listing ran) is still polled until it ends, so the slot is never left held.

**Local paths.**

| Path | Holds |
| --- | --- |
| `<state_dir>/ledger.db` | The ledger |
| `<state_dir>/outgoing/` | Segment and head files being uploaded |
| `<state_dir>/incoming/` | Head and segment files being downloaded |
| `<state_dir>/runner.lock` | The election lock (M4) |
| `<staging_dir>/objects/<aa>/<hex>` | Staged blobs, local and downloaded |
| `<staging_dir>/incoming/<hex>.part` | A blob being downloaded |
| `<staging_dir>/install/<uuid>` | A file being installed; after an exchange, the file it replaced, kept until the ledger commits (M2.4) |
| `<staging_dir>/displaced/<uuid>` | A file a deletion moved aside, kept until the ledger commits (M2.4) |

### 5.9 Table adapter

```rust
// table.rs
pub type Cells = BTreeMap<Target, Value>;
pub trait TableHistory {
    /// Every text value ever known for this field name in the document, across all replicas.
    fn texts(&self, field: &str) -> Vec<String>;
}
pub enum TableError { Invalid(String), Busy, Io(std::io::Error) }   // Display + Error
pub trait TableAdapter: Send {
    fn claims(&self, path: &RelPath) -> bool;
    /// `None` when the file does not exist.
    fn read(&self, root: &Path, path: &RelPath) -> Result<Option<Cells>, TableError>;
    /// Under the store's own lock: read the current cells, call `decide` with them,
    /// write what it returns, apply the store's domain rules, and return the cells
    /// as finally written. Writing an empty map removes the file, except a table
    /// whose absence `read` calls invalid, which keeps a file with no rows (M3.3).
    /// The write is atomic: on an error the file is as it was. When `decide`
    /// returns the current cells, the file is not touched. A file that no
    /// longer holds what was read is never replaced: `Busy` (M3 review, R4;
    /// `replace_if_unchanged` / `remove_if_unchanged` below).
    fn write(&self, root: &Path, path: &RelPath, history: &dyn TableHistory,
             decide: &mut dyn FnMut(&Cells) -> Result<Cells, TableError>) -> Result<Cells, TableError>;
}
// M3 review: swap the new file in and compare what it displaced with `read`
// (`None`: absent); a difference is put back and answered `Busy`.
pub fn replace_if_unchanged(path: &Path, read: Option<&[u8]>, bytes: &[u8]) -> Result<(), TableError>;
pub fn remove_if_unchanged(path: &Path, read: &[u8]) -> Result<(), TableError>;
```

A table's cells are `Row` targets with `Value::Present` and `Field` targets with `Value::Text`. A metadata document's cells are `Meta` targets with `Value::Text` holding the value's canonical JSON, or, for a value canonical JSON cannot hold (a fractional number, an integer past 64 bits), the value's own bytes, so nothing is rounded; a key repeated at any depth makes the document `Invalid`, and a write refuses any other text (M3.4 review). The engine holds no lock of its own while the adapter holds its store lock, and makes no network call inside `write`. Inside `decide` it records local revisions and commits a `documents` journal row (5.4), each one short transaction; the domain rules' edits and the write's ledger changes commit in one transaction after `write` returns. A `decide` that must not write returns an error to the adapter, which must return that error without writing: `Busy` when its changes hold row tombstones the delete guard holds or the path is no longer safe to write (a link, a file where a directory should be, a case alias), and `Invalid` when the file is absent, the ledger knows cells of the document, and `read` says the absent file is invalid (a missing required table, C19).

`write` returns `Invalid` wherever `read` would, with one exception: an absent file is passed to `decide` as no cells, and the engine's `decide` refuses it as above unless the ledger knows no cells of the document (a joining Mac, which needs the file created). A table file with a `Field` whose `Row` has no line or cell is `Invalid`. A `Field` that `decide` left out and the adapter wrote as empty text is not a domain-rule edit (M3.3 review): an adapter whose rows all carry the same columns fills them, and publishing the empty text would override a value the replica has not seen. Its `disk` value is the empty text and no mutation is recorded. A fill no candidate knows is never by itself a reason to write the document, and a dropped journal row records the fills the adapter wrote on disk (M3 review). The engine never calls `write` for a path a link, a non-directory ancestor or a case alias makes unsafe, or while capture reports the path or an ancestor `unsupported` or `unreadable`. An `unreadable` row a failed write of the document itself recorded is not capture's: the write is tried again on every pump (M3 review). After a `Busy` from `write`, the pump writes no other document that step, so a step waits on at most one store lock (M3 review).

### 5.10 Runner and client

```rust
// runner/election.rs, re-exported from `runner`
pub const LOCK_FILE: &str = "runner.lock";
pub struct RunnerLock { /* open file */ }
impl RunnerLock { pub fn state_dir(&self) -> &Path; pub fn info(&self) -> &RunnerInfo; }  // M4.2
pub struct RunnerInfo { pub pid: u32, pub started_ms: i64, pub version: String }
pub fn try_lock(state_dir: &Path, version: &str) -> Result<Option<RunnerLock>>;   // flock, non-blocking
                                                    // (M4.2: ten tries 10 ms apart, see owner)
pub fn owner(state_dir: &Path) -> Result<Option<RunnerInfo>>;                     // None when no process holds it
                                                    // (M4.2: probes with a shared flock; creates nothing)

// runner/mod.rs
pub struct RunOptions {
    pub debounce: Duration, pub idle_exit: Duration, pub tick: Duration,
    pub reconcile_every: Duration,                           // 60 min in production
    pub retry: Duration,                                     // M4.2: first retry, 5 s in production
    pub stop: std::sync::Arc<std::sync::atomic::AtomicBool>, // set by a signal handler
}
impl RunOptions { pub fn new(debounce: Duration, stop: Arc<AtomicBool>) -> Self; }  // production pacing
pub enum ExitReason { Idle, Stopped, Signal }
pub fn run(engine: Engine, lock: RunnerLock, hints: std::sync::mpsc::Receiver<Vec<RelPath>>,
           options: &RunOptions) -> Result<ExitReason>;

// client.rs
pub enum RequestKind { Sync, Publish, Discover, Reconcile, Repair, Restore, Dismiss, Stop }
impl RequestKind { pub const fn as_str(self) -> &'static str; pub fn parse(text: &str) -> Option<Self>; }
#[derive(Default, Serialize, Deserialize)]   // serde(default)
pub struct RequestArgs {
    pub paths: Vec<RelPath>,
    pub confirm_deletes: bool,
    pub target: Option<Target>,          // Restore, Dismiss
    pub revision: Option<RevisionId>,    // Restore
    pub winner: Option<RevisionId>,      // M5 review: Restore, Dismiss; the winner the choice was
                                         // made against, refused when no longer current
    pub losers: Option<Vec<RevisionId>>, // M7.6: Restore, Dismiss; every listed loser the choice was
                                         // made against, refused when the set changed; ignored
                                         // by an older runner
    pub field_candidates: Option<Vec<RevisionId>>, // M7.6 review: Restore, Dismiss of a Row; the
                                         // listed field candidates, refused when the set changed
    pub runner: Option<i64>,             // M4.2 review: Stop, the target runner's started_ms
}
pub struct RequestId(pub i64);
pub enum RequestOutcome { Done, Failed(String), TimedOut }
pub fn enqueue(state_dir: &Path, kind: RequestKind, args: &RequestArgs) -> Result<RequestId>;
pub fn ensure_runner(state_dir: &Path, spawn: &mut dyn FnMut() -> std::io::Result<()>) -> Result<bool>;
pub fn wait(state_dir: &Path, id: RequestId, timeout: Duration,
            progress: &mut dyn FnMut(&Status)) -> Result<RequestOutcome>;
pub fn stop_runner(state_dir: &Path, timeout: Duration) -> Result<()>;
pub fn hold_open(state_dir: &Path) -> Result<FrontendLease>;   // heartbeat every 10 s; drop removes it
pub fn status(state_dir: &Path) -> Result<Status>;             // read-only; never starts a runner (M4.3)
// M4.3: `Status`, `Phase` live in ledger/status.rs, re-exported from `ledger` and `client`;
// `TransferProgress` is the engine's. `Status::prepared` is false until an engine bound the
// ledger (meta.workspace), not only until ledger.db exists. `wait` reads the same `Status`
// through `Board::status`. The runner writes `conflicts` (Engine::conflicts().len(), only when
// a capture, discovery, install, failed step, restore or dismiss happened since the last count)
// and `apply_generation` at each settled step, before marking the pass's requests done, and
// (M4 review) after any unsettled step once something was installed, the generation rising at
// most once a second.
// M4.2: `wait` returns Failed when the row has an outcome other than "done", with or without `done`.
// M4.2: `ensure_runner` waits out a runner whose `status.exiting` mark ("<pid>:<started_ms>")
// names the lock's holder before it spawns; its 5 s deadline restarts at the spawn.
// M4.2 review: `wait` returns Failed when no runner has held the lock for 5 s while the row waits.
// M4.2 review: `stop_runner` names the owner's started_ms in its Stop, signals only while the lock
// file still names that runner, and returns once that runner is gone.
// M4.2 review: leases of one process on one state directory share a row and are counted.
// M4.2 review: `try_lock` empties the file right after locking and `RunnerLock` empties it on drop.
// M4.2 review: work due while a pass runs joins it; `covers` stays the requests read before it began.
pub fn runner_exiting(state_dir: &Path) -> Result<bool>;   // M5.1: a live runner marked itself exiting
// M5.2: `Status` gains `last_repair: Option<RepairReport>` and `last_pass: Option<PassCounts>`
// (runner::PassCounts { captured, published, discovered, applied }, summed over a pass's steps).
// M5.2: a step's discover_error backs off the poll only (scheduler `ScheduleEvent::PollFailed`,
// `ScheduleState::poll_retry_at`; activity never pulls the poll before it). The pass's requests
// that asked for a discover get the error as outcome and are marked done after a later completed
// discover cycle and a settled step; the others are done when the pass settles. The runner does
// not exit idle while such a request waits.
// M5.3: the read-only listing for the conflict commands and the TUI. Creates nothing,
// binds nothing, starts no runner; replica is None and the list empty before a bind.
pub struct ConflictList { pub replica: Option<ReplicaId>, pub conflicts: Vec<Conflict> }
pub fn conflicts(state_dir: &Path) -> Result<ConflictList>;
// M5.1: Brain's `submit` never calls `ensure_runner` (it would wait up to 5 s). It enqueues and spawns
// a runner when there is no owner or `runner_exiting`; `brain sync __runner` then waits up to 5 s,
// only while the holder is exiting, before it gives up silently.
// M7.6 B2: Brain's `v2::client::ask_stop(workspace) -> Result<bool>` enqueues one `Stop` naming
// the owner's started_ms and returns at once (no wait, no signal); `false` when no runner holds
// the lock. The TUI uses it when the binding leaves the engine and polls the status for the exit.
// M5.5: `submit` starts no runner for a state directory this process started one for less than
// 5 s ago, so one command that submits twice (startup `Sync`, then the task-table hint) starts one.
// M5.8: `Status` gains `leases: Vec<(RelPath, LeaseOwner)>`, read also before an engine bound the
// ledger (an unprepared status still lists them).
pub fn served_counts(state_dir: &Path, id: RequestId) -> Result<Option<PassCounts>>;
// M5.7: what the pass that served `id` did, from `requests.counts`. `last_pass` is whatever pass
// ended last, which a pass started by a hint may overwrite before the follower reads it, so
// `brain sync` prints its summary from `served_counts` and falls back to `last_pass`.
pub fn wait_starting(state_dir: &Path, id: RequestId, timeout: Duration,
                     starting: &dyn Fn() -> bool, progress: &mut dyn FnMut(&Status)) -> Result<RequestOutcome>;
// M5.10: `wait` whose 5 s orphan limit runs only while `starting()` is false; `wait` passes
// `|| false`. Brain's `v2::client::follow` passes "the runner process this process spawned is
// alive", since a runner goes through Brain's start-up before it takes the lock.
```

Nothing outside `crates/brain-sync` and `src/sync/v2/` names `runner.lock`, `RunnerLock` or `election`.

## 6. Milestones

| # | Milestone | Budget | Units with a unit review | Gate |
| --- | --- | --- | --- | --- |
| M0 | Foundation | 3 h | none | Workspace builds, crate tests run, old branch archived as a tag, old worktree removed |
| M1 | Walking skeleton | 9 h | M1.1, M1.3 | Two replicas converge through the real daemon on a local remote. R1 at engine level. B2 latency recorded. |
| M2 | Scale and durability | 14 h | M2.4, M2.5 | 4 GB and 100,000-file tests in budget. A small edit publishes during a held 4 GB upload. Crash recovery proven. |
| M3 | Tables and conflicts | 11 h | M3.2, M3.3, M3.4 | Simulation suite passes, including R2 to R4. CSV order preserved on golden files. |
| M4 | Runner and scheduling | 7 h | M4.2 | Runner survives kill and restart, coalesces requests, exits when idle. Watcher feeds hints. |
| M5 | Brain integration | 13 h | M5.6 | R1 to R4 and the flows of design 4.12 pass through the real binary |
| M6 | Migration | 9 h | M6.1, M6.2 | `up`, `down`, genesis and join pass system tests. Rehearsal passes on a clone of the real workspace. |
| M7 | Proof and performance | 7 h | none | Every budget in design 7 met on real B2. Docs rewritten. Final branch review done. |
| M8 | Cut-over and retirement | 6 h | M8.3, M8.4 | Both Macs on v2. Legacy sync code deleted after the owner confirms. |

Milestones run in order. About 79 hours in total. M8 has two parts separated by the owner's clean period.

## 7. Design coverage

| Design section | Where |
| --- | --- |
| 1 Success criteria | Gates of M1, M2, M3, M5, M6, M7 |
| 3 D1 to D11 | Section 3 and 5 here; M1 (D5, D6), M2 (D4, D11), M3 (D2, D7), M5 (D10), M6 (D8), M8 (D9) |
| 4.1 Boundaries | Section 4 here; M0.2; guard test in M5.6 |
| 4.2 Data model | 5.1 to 5.3; M1.1, M1.2, M3.1 |
| 4.3 Local ledger | 5.4; M1.3 and later schema steps |
| 4.4 Remote layout | 5.5; M1.6 |
| 4.5 Pipeline | M1.6, M2.1 to M2.6 |
| 4.6 Tables | 5.9; M3.2 to M3.4 |
| 4.7 Runner, scheduling, watcher | 5.10; M4.1 to M4.4 |
| 4.8 Transport | 5.6, 5.7; M1.4, M1.5, M1.8 |
| 4.9 Editor protection | M5.8 |
| 4.10 Commands and surfaces | M5.2 to M5.4, M5.7, M5.9 |
| 4.11 Failure handling | M2.1, M2.6, M2.7, M1.3 (identity), M2.4 (no exchange) |
| 4.12 Nothing waits for sync | M5.6, M5.7, M5.10 |
| 5 Migration and cut-over | M6.1 to M6.6, M7.3, M8 |
| 6 Verification | Tests in every unit; M2.8, M3.5, M5.10, M6.6, M7.1 |
| 7 Performance budgets | M2.8, M4 gate, M7.1 |
| 8 Process rules | Section 2 here |
| Appendix A reuse map | Each unit's **Port from** line. Not ported: the task mutation-effects commits (C6) and the TUI sync thread (M5.4). |
| Appendix B legacy contracts | M5 units, M8.2, M8.3 |
| Appendix C risks | Daemon on B2: M1.8. Server-side copy: M6.2, M6.6. Join on identical trees: M1.7, M6.3. FSEvents: M4.2, M4.4. Task-effects port: replaced by C6. A path that still waits: M5.6, M5.10. Out-of-order publishing: M2.5, M2.7. CSV order: M3.3. |
