# Workspace Sync Provenance Implementation Plan

> **Superseded on 2026-11-18.** This plan was stopped during Task 13. See
> [the sync engine design](../specs/2026-11-18-sync-engine-design.md) for what
> replaced it and why. Do not execute this plan.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans
> to implement this plan task-by-task after design approval. Steps use checkbox
> (`- [ ]`) syntax for tracking. Delegation is not required by this plan.

**Goal:** Eliminate the four reproduced lost-edit paths, remove network waits
from ordinary local edits, and automatically migrate workspaces to a recoverable
sync protocol.

**Architecture:** Plain Markdown/CSV files remain the editing interface. A
durable local SQLite ledger records causal revisions and pending work; immutable
remote objects preserve concurrent publications. A workspace worker separates
capture, transport, projection, guarded application, and protocol activation.

**Tech Stack:** Rust, existing SQLite/serde/UUID/digest facilities, rclone B2
and crypt adapters, existing task transactions and invocation guards. Proposed
new direct dependency: `rustix` with filesystem support for safe exchange and
no-replace operations, subject to Task 7's platform proof.

**Status:** Review draft accompanying the
[design spec](../specs/2026-11-04-sync-provenance-design.md). Writing this plan
does not approve implementation. No steps below have been executed.

## Global constraints

- Use protocol **2**, initial ledger schema **1**, and the existing task CSV
  schema **2**. These version spaces are independent of the Brain crate version.
- The first activating release is a minor release after 0.110.0; freeze its
  actual version as the compatibility floor at release time.
- Auto-apply when safe; defer while Brain knows a file is being edited.
- Keep the configured local debounce, default **3 seconds**, with a
  **30-second** maximum wait during continuous activity.
- Remote metadata polls back off through **30, 60, 120, 300 seconds**;
  reuse a successful startup poll less than **30 seconds** old.
- Worker idle exit is **60 seconds** without a TUI lease or pending work.
- No network under task ownership or a SQLite write transaction. No `unsafe`.
- No legacy/v2 dual-writing. V2 storage must be physically disjoint from the
  legacy sync root. Help/version remain side-effect free.
- Use an isolated `wt` worktree. Preserve existing reproduction assertions.
  Do not access production sync storage for tests.
- Each production behavior starts with an observed failing test. Complete
  one red/green cycle before adding the next behavior.
- No push, merge, installation, or activation during development. Keep v2
  unselected until the final release gate. Follow repository version-bump
  rules for any implementation commit; planning-only edits stay uncommitted.
- Run relevant tests after each change, then the full release suite and Clippy
  at the final gate. Do not repeatedly run unrelated suites between tasks.

## Packages, dependencies, and file boundaries

| Package | Tasks | Gate |
| --- | --- | --- |
| A: Causal model and durable local state | 1-3 | Ancestry, capture basis, durable pending work |
| B: Transport and safe projection | 4-8 | Publication survives races; local content retained |
| C: Worker and user interaction | 9-11 | No network blocking; editor protection and honest status |
| D: Upgrade and activation | 12-16 | Mixed-version isolation, recovery, full regressions |

Tasks are ordered by dependency. Each produces a separately testable component;
none activates v2 prematurely. This is one coordinated protocol release, not
four independently writable sync implementations.

| New directory | Responsibility and files |
| --- | --- |
| `src/sync/protocol/` | `model.rs`, `codec.rs`, `validate.rs`, `reduce.rs`, thin `mod.rs` |
| `src/sync/ledger/` | `schema.rs`, `revisions.rs`, `projection.rs`, `requests.rs`, `recovery.rs`, thin `mod.rs` |
| `src/sync/capture/` | `snapshot.rs`, `classify.rs`, `csv.rs`, thin `mod.rs` |
| `src/sync/transport/` | `store.rs`, `rclone.rs`, `publish.rs`, `discover.rs`, thin `mod.rs` |
| `src/sync/projection/` | `files.rs`, `tasks.rs`, `metadata.rs`, thin `mod.rs` |
| `src/sync/apply/` | `plan.rs`, `platform.rs`, `journal.rs`, `recover.rs`, thin `mod.rs` |
| `src/sync/worker/` | `coordinator.rs`, `scheduler.rs`, `requests.rs`, `process.rs`, thin `mod.rs` |
| `src/sync/edit/` | `lease.rs`, `command.rs`, `launch.rs`, thin `mod.rs` |
| `src/sync/upgrade/` | `model.rs`, `layout.rs`, `snapshot.rs`, `import.rs`, `activate.rs`, `recover.rs`, thin `mod.rs` |

Put focused unit tests beside these modules in small `tests.rs` or behavior
submodules. Process suites live under `tests/sync_v2/`, with root
`tests/sync_v2.rs`. Split support into `workspace.rs`, `memory_remote.rs`,
`barriers.rs`, and `process.rs`; do not build a universal fixture module.
Existing paths modified by each task are listed below.

## Contract vocabulary

These are proposed interfaces, not declarations already in the repository.
Use validated wrappers at filesystem/wire boundaries; the signatures below
show their logical contents to make cross-task ownership explicit.

```rust
type RevisionId = String; // canonical descriptor digest on the wire
type Frontier = BTreeMap<Target, Vec<Candidate>>;

enum Target {
    File(String),
    Row { table: String, row: String },
    Field { table: String, row: String, field: String },
}
enum Value {
    Present, Text(String), Blob { digest: String, len: u64 }, Deleted,
}
struct Mutation {
    target: Target,
    observed: BTreeSet<RevisionId>,
    value: Value,
}
struct Revision {
    id: RevisionId,
    protocol: u32, workspace: String, actor: String,
    stream: String, sequence: u64, previous: Option<RevisionId>,
    requires: BTreeSet<RevisionId>,
    mutations: Vec<Mutation>,
}
struct Candidate { revisions: BTreeSet<RevisionId>, value: Value }
struct Materialized {
    fingerprint: Option<String>,
    fields: BTreeMap<Target, Candidate>,
}
struct Snapshot { fingerprint: Option<String>, bytes: Option<Vec<u8>> }
struct ApplyPlan {
    path: PathBuf,
    expected: Option<String>,
    incoming: Option<Vec<u8>>,
    basis: BTreeMap<Target, Candidate>,
}
enum ApplyOutcome { Applied, Deferred, ContendedRetained }
```

Use the existing direction type where compatible rather than duplicating it.
`None` snapshot fingerprint means confirmed absence, not a read error. A
conflicted projection records its displayed candidate separately from all
known alternatives. An explicit resolution mutation observes every candidate
the user reviewed; an ordinary edit observes only its displayed basis.
Equal-valued candidates coalesce by unioning their revision IDs. Row presence
uses `Target::Row` with `Value::Present`; deletion uses `Value::Deleted`.
Row/field projection detects deletion concurrent with a field edit.

## Task 1: Causal reduction and validated descriptors

**Files:** Create `src/sync/protocol/{mod,model,codec,validate,reduce}.rs` and
`src/sync/protocol/tests/{mod,ancestry,validation}.rs`; register in
`src/sync/mod.rs`. Update `docs/architecture.md` with inactive component scope.

**Interfaces:** Produce `reduce(&[Revision]) -> anyhow::Result<Frontier>` and
`decode_verified(bytes: &[u8], workspace: &str) -> anyhow::Result<Revision>`.
Canonical encoding omits `id` from the digest input, fixes field order, and
sorts dependency sets. Unit reducer fixtures can use symbolic IDs; only the
codec accepts wire descriptors.

- [ ] Add a focused fixture constructor in `tests/ancestry.rs`:

```rust
fn edit(id: &str, observed: &[&str], value: &str) -> Revision {
    Revision {
        id: id.into(), protocol: 2,
        workspace: "w".into(), actor: "p".into(),
        stream: id.into(), sequence: 1, previous: None,
        requires: observed.iter().map(|s| (*s).into()).collect(),
        mutations: vec![Mutation {
            target: Target::File("note.md".into()),
            observed: observed.iter().map(|s| (*s).into()).collect(),
            value: Value::Text(value.into()),
        }],
    }
}
#[test]
fn descendant_beats_an_earlier_upload() {
    let result = reduce(&[
        edit("a", &[], "Initial"),
        edit("b", &["a"], "Zebra draft"),
        edit("c", &["b"], "Apple final"),
    ]).unwrap();
    let candidates = &result[&Target::File("note.md".into())];
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].value, Value::Text("Apple final".into()));
}
```

- [ ] Run `cargo test --release sync::protocol::tests::ancestry::descendant_beats_an_earlier_upload`; observe missing behavior before implementing reduction.
- [ ] Implement topological dependency validation, then remove only observed
  ancestor candidates. Never compare clocks or value spelling. Deduplicate
  identical descriptor IDs and coalesce equal values while retaining all bases.

```text
validate dependencies and reject cycles
for revision in dependency order:
    for mutation in revision:
        remove candidates dominated by mutation.observed ancestry
        insert this mutation as a candidate
retain unequal concurrent candidates
coalesce equal values while retaining their IDs
```

- [ ] Add separate red/green cases for delivery-order permutations, duplicates,
  missing ancestors, same-value concurrent edits followed by a new edit,
  same-field conflicts, explicit resolution, row deletion/edit, and causal
  status reopening. Validate digest, UUID, protocol, target, field type,
  dependency target compatibility, and conflicting reuse of immutable IDs.
- [ ] Run `cargo test --release sync::protocol::`; review reducer independence
  from filesystem/time. Commit the passing increment with the required version
  bump only if implementation commits are being made.

## Task 2: Durable ledger and independent progress markers

**Files:** Create `src/sync/ledger/` files in the map; modify
`src/workspace/paths.rs`; add `tests/sync_v2/ledger.rs` and path coverage in
`tests/sync_workspace_paths.rs`. Update `docs/data-model.md` and
`docs/architecture.md` for the inactive ledger.

**Interfaces:** `Ledger::open(path: &Path) -> Result<Ledger>`;
`record_local(&mut self, revision: &Revision, payloads: &[Snapshot],
captured: &BTreeMap<PathBuf, Materialized>)`;
`acknowledge(&mut self, id: &str)`; `materialized(&self, path: &Path)`;
`enqueue(&mut self, paths: &[PathBuf], direction: Direction) -> Result<u64>`;
`complete(&mut self, generation: u64)`;
`pending_generation(&self) -> Result<Option<u64>>`. All use `anyhow::Result`.

- [ ] Write the request-durability test using a temporary ledger:

```rust
let first = ledger.enqueue(&["a.md".into()], Direction::Push).unwrap();
let second = ledger.enqueue(&["b.md".into()], Direction::Push).unwrap();
ledger.complete(first).unwrap();
assert_eq!(ledger.pending_generation().unwrap(), Some(second));
drop(ledger);
let reopened = Ledger::open(&path).unwrap();
assert_eq!(reopened.pending_generation().unwrap(), Some(second));
```

- [ ] Run `cargo test --release sync::ledger::` and observe the failing
  generation/transaction behavior. Implement schema 1 and monotonic generations.
- [ ] Add distinct red/green tests showing acknowledgment does not change
  `materialized`, received data is not automatically applied, and rollback at
  payload/row boundaries leaves a retryable outbox. Reopen between assertions.
  Local capture records its revision and captured basis together: captured C
  must observe previously captured B whether or not B is acknowledged.
- [ ] Resolve the state root explicitly in workspace construction, with a
  testable override. Keep existing cache APIs compatible. Test two UUIDs,
  state-root override, cache deletion, unknown schema refusal, and cloned
  database startup creating distinct future stream IDs.
- [ ] Run `cargo test --release --test sync_workspace_paths` and ledger tests.
  Record SQLite backup/recovery rules; commit only the passing increment.

## Task 3: Capture saved changes against what was actually materialized

**Files:** Create `src/sync/capture/` files; reuse parsers in
`src/sync/csv_merge/table/mod.rs`; add `src/sync/capture/tests.rs`.
Read exclusions from `src/sync/args.rs` and config without depending on rclone
for classification. Update `docs/data-model.md` and `docs/decisions.md`.

**Interfaces:** `capture_file(path: &Path) -> Result<Snapshot>`;
`diff_fields(basis: &Materialized, current: &BTreeMap<Target, Value>) -> Vec<Mutation>`;
`classify(path: &Path, config: &SyncConfig) -> CaptureClass`, with
`CaptureClass::{Ordinary, Tasks, Habits, Metadata, Managed, Excluded}`.

- [ ] Test a saved field against displayed revision B even if revision D has
  been downloaded. The changed value must observe B only:

```rust
let mutations = diff_fields(&basis_showing_b, &fields_with_apple_final);
assert_eq!(mutations.len(), 1);
assert_eq!(mutations[0].observed, BTreeSet::from(["b".into()]));
assert_eq!(mutations[0].value, Value::Text("Apple final".into()));
```

  Build both inputs directly with the contract structs; the test does not use
  a remote fixture. Run `cargo test --release sync::capture::` to observe red.
- [ ] Implement stable reads with before/after file identity checks and a
  content digest. A changing file defers capture; a read error returns an error.
  Persist the captured payload and revision before queueing publication.
- [ ] Add red/green cases for unchanged content, invalid CSV, concurrent
  download not in the displayed basis, excluded paths, max-size changes,
  permission errors, confirmed deletion, and watcher overflow. Require a
  successful previous materialization before emitting a tombstone.
- [ ] Reject unsafe paths, symlink escapes, and case-fold aliases at capture
  and apply boundaries. Exercise the max-delete guard on tombstone batches,
  including its explicit override. No failed scan can produce mass deletion.
- [ ] Run capture and existing exclusion/task-schema tests; commit the passing
  component without changing default sync routing.

## Task 4: Immutable publication adapter

**Files:** Create `src/sync/transport/{mod,store,rclone,publish}.rs` and
`src/sync/transport/tests/publish.rs`; add
`tests/sync_v2/support/memory_remote.rs` and `tests/sync_v2/transport.rs`.
Reuse remote identity and credential construction from `src/sync/remote.rs`.
Update `docs/integrations.md`.

**Interfaces:**

```rust
trait ObjectStore {
    fn get(&self, key: &str) -> anyhow::Result<Option<Vec<u8>>>;
    fn put(&mut self, key: &str, bytes: &[u8]) -> anyhow::Result<()>;
    fn list(&self, prefix: &str) -> anyhow::Result<Vec<String>>;
}
fn publish(
    store: &mut impl ObjectStore,
    revision: &Revision,
    objects: &BTreeMap<String, Vec<u8>>,
) -> anyhow::Result<()>;
```

`get(None)` is only verified absence; transport failure is `Err`. `put` has
no assumed CAS semantics. Only canonical immutable bytes are put at a digest
key; verify existing keys and every ambiguous outcome. A memory adapter records
keys and permits injected failure before/after persistence.

- [ ] Write a test that faults the second payload upload and asserts that the
  commit descriptor was never published:

```text
objects = {digest_a: bytes_a, digest_b: bytes_b}
remote.fail_before_put(digest_b)
publish(revision_referencing_both, objects) -> error
assert remote.get(commit_key) == None
assert ledger.outbox still contains revision
```

  Run `cargo test --release sync::transport::tests::publish` and observe red.
- [ ] Implement payload verification followed by descriptor publication and
  exact-key verification, followed by local acknowledgment. Implement an
  ambiguous-success retry using the identical descriptor ID.
- [ ] Add red/green tests for two disjoint writers publishing from the same
  ancestor in both orders, duplicate replay, mismatched immutable content,
  partial uploads, and wrong-workspace identity. Both commits must remain.
- [ ] Implement rclone transfer of explicit immutable keys with isolated
  subprocess configuration. Test against temporary local roots and a crypt
  wrapper; assert payloads and descriptors are encrypted and secrets never
  enter status/log output. Keep real-tool tests opt-in.
- [ ] Run focused transport tests; commit the passing transport independently
  of any production selector.

## Task 5: Discovery that tolerates missing hints and incomplete history

**Files:** Create `src/sync/transport/discover.rs`,
`src/sync/transport/tests/discover.rs`; extend ledger cursor storage.
Update `docs/integrations.md` and `docs/architecture.md`.

**Interfaces:** `discover(store: &impl ObjectStore, known: &BTreeSet<RevisionId>,
audit: bool) -> Result<Vec<Revision>>`. The caller durably stores validated
dependencies before updating per-stream cursors.

- [ ] Write the lost-hint test. Publish a descriptor, simulate a crash before
  writing its tip, and assert an audit finds it:

```rust
let known = BTreeSet::new();
let ordinary = discover(&remote_without_tip, &known, false).unwrap();
assert!(ordinary.is_empty());
let found = discover(&remote_without_tip, &known, true).unwrap();
assert_eq!(found.len(), 1);
assert_eq!(found[0].id, revision.id);
```

- [ ] Run `cargo test --release sync::transport::tests::discover`; implement
  ordinary tip/range discovery and complete commit-metadata audit separately.
- [ ] Add red/green tests for a missing middle dependency, corrupt payload,
  duplicate/out-of-order listing, stale tip, and failure halfway through a
  listing. Cursors must not skip holes. Audit is mandatory at startup, explicit
  full sync, and daily while running.
- [ ] Instrument metadata calls and payload fetches. Assert repeated unchanged
  metadata polling transfers zero payloads. Measure metadata cost with many
  retired streams rather than assuming the hint directory stays small.
- [ ] Run discovery/publication suites together and commit the passing increment.

## Task 6: File and task projection with one owner per field

**Files:** Create `src/sync/projection/{mod,files,tasks,metadata}.rs` and
`tests/sync_v2/projection.rs`. Reuse `src/sync/csv_merge/{dedupe,reconcile,relationships}.rs`,
`src/sync/counters.rs`, and task-removal parsing. Update `docs/data-model.md`,
`docs/features.md`, and `docs/decisions.md` with explicitly inactive v2 behavior.

**Interfaces:** `project(frontier: &Frontier, local: &BTreeMap<PathBuf, Materialized>)
-> Result<Projection>`, where `Projection { plans: Vec<ApplyPlan>,
conflicts: BTreeMap<Target, Vec<Candidate>> }`.

- [ ] Port R2/R3's input rows into projection tests and keep dates identical:

```text
base: name=Initial, notes=initial
A observes base; changes name=Changed on A
B observes base; changes notes=Changed on B
project(reduce([base, B, A]))
assert name == Changed on A
assert notes == Changed on B
assert conflicts is empty
```

- [ ] Run `cargo test --release --test sync_v2 projection::` and observe the
  missing merge behavior. Implement per-field projection using Task 1 reduction;
  never route through the old date/value conflict winner.
- [ ] Add red/green cases for three replicas, UUID identity, duplicate display
  IDs, counters, causal status reopening, deletion/edit conflicts, task-removal
  receipt import, and schema mismatch. Preserve invalid local CSV as staged.
- [ ] Test file conflicts retain the local displayed candidate; new replicas
  use deterministic display order but keep conflict state. Equal bytes produce
  no false conflict. Resolving all candidates produces one descendant.
- [ ] Split metadata ownership by key: task reverse links are derived once
  from the task projection; ordinary keys retain user field histories. Assert
  every path/key routes to exactly one writable driver.
- [ ] Run projection and existing task relationship/removal tests; commit the
  inactive projection component.

## Task 7: Guarded replacement and the platform proof

**Files:** Create `src/sync/apply/{mod,plan,platform,journal,recover}.rs`,
`src/sync/apply/tests/{mod,contention,recovery}.rs`; modify `Cargo.toml` and
`Cargo.lock` for the justified safe filesystem dependency. Update
`docs/architecture.md` and `docs/decisions.md`.

**Interfaces:** `apply(plan: &ApplyPlan, recovery_root: &Path)
-> Result<ApplyOutcome>` and `recover(recovery_root: &Path) -> Result<()>`.
Test-only barriers are injected at `AfterRead`, `BeforeExchange`,
`AfterExchange`, `BeforeLedgerCommit`, and `BeforeCleanup`. They do not become
an environment-controlled production behavior.

- [ ] Reproduce R4 with a direct save before final validation:

```text
plan expected=hash(initial), incoming=remote_change
write live file = Editor saved this
apply(plan) -> Deferred
assert live bytes == Editor saved this
assert materialized basis unchanged
```

- [ ] Run `cargo test --release sync::apply::tests::contention` to see red.
  Implement revalidation and deferral first; keep that test green.
- [ ] Add a new failing test for the later race, saving after validation but
  immediately before exchange. Its contract is retained content and visible
  contention, not impossible universal ordering of uncooperative writers:

```text
after validation: external save = Last-moment save
exchange candidate and live inode
assert outcome == ContendedRetained
assert recovery contains exact Last-moment save bytes
assert sync status is not clean
```

- [ ] Implement safe exchange and no-replace operations through `rustix`.
  Exercise real macOS and Linux temporary files, absent-file creation,
  deletion, symlinks, cross-device failure, and unsupported filesystem errors.
  Unsupported exchange must stage/defer, never fall back to blind overwrite.
  Keep exchange files under an excluded `.brain-sync-recovery` directory on
  the target filesystem, with durable journal references and payload copies
  in the ledger state root. Test a state root on another volume and hide
  recovery artifacts from ordinary directory browsing.
- [ ] Crash at each barrier and reopen recovery. Verify intent/payload/directory
  fsync ordering and preserve both generations. Keep displaced inodes; test an
  editor descriptor writing after exchange and make recovery retain that data.
  Do not promise that the live pathname always reflects a late descriptor write.
- [ ] Gate later activation on this proof. Run apply tests and Clippy for the
  new adapter. Commit only after the platform contract is demonstrated.

## Task 8: Recoverable grouped task application

**Files:** Modify `src/tasks/store_transaction/{mod,artifacts,journal}.rs`,
add `src/tasks/store_transaction/tests/sync_apply.rs`, and add
`tests/sync_v2/grouped_apply.rs`. Integrate `sync/apply/` and ledger projection
receipts. Update `docs/data-model.md` and `docs/integrations.md`.

**Interfaces:** Extend the existing `FileChange`/`TargetPolicy` contract for
expected-generation sync application. Produce
`apply_task_projection(workspace: &WorkspaceContext, plans: &[ApplyPlan])
-> Result<ApplyOutcome>`. Keep `TaskStoreOwner` acquisition inside this bounded
local operation; no transport argument is accepted.

- [ ] Use R4's tasks/habits interleaving as a transaction test:

```text
plan tasks and habits from generation G
editor saves new habit notes before grouped install
apply_task_projection(plans) -> Deferred
assert habit notes == Editor saved this
assert no receipt claims the full G projection was installed
```

- [ ] Run `cargo test --release tasks::store_transaction::tests::sync_apply`;
  add expected-generation validation before mutation and retained per-file
  exchange during commit. Reuse existing authentication and target policies.
- [ ] Add red/green crash tests between group members, ledger acknowledgment,
  and cleanup. Recovery must identify applied, deferred, and contended members
  and reconstruct the group without deleting unexpected editor bytes.
- [ ] Assert task-derived metadata and CSVs share the same recovery receipt.
  Document that external readers are not given atomic multi-file snapshots.
  Test watcher echoes between exchange and ledger commit: pending application
  recovery must settle before capture so sync does not invent a local edit.
- [ ] Run existing store-transaction authentication/recovery suites plus the
  new grouped tests; commit the passing integration.

## Task 9: Coordinator and durable scheduling

**Files:** Create `src/sync/worker/` files; modify `src/sync/{trigger,watch,periodic}.rs`,
`src/tui/runtime/builder.rs`, and `src/tui/app_sync.rs` behind an inactive
protocol selector. Add `tests/sync_v2/{scheduler,worker}.rs`.
Update `docs/features.md`, `docs/architecture.md`, `docs/integrations.md`,
and `docs/decisions.md` together.

**Interfaces:** `run_generation(ledger: &mut Ledger, store: &mut impl ObjectStore,
generation: u64, direction: Direction) -> Result<()>` orchestrates the
components. `schedule(state: &ScheduleState, event: ScheduleEvent) -> ScheduleState`
is pure. `ScheduleState` stores dirty/active generations, first/last event time,
next poll time, unchanged poll count, and TUI lease count. Time is passed in
events as monotonic durations; jitter is an injected bounded value.

- [ ] Write a scheduler test for edits arriving during a blocked publication:

```text
enqueue generation 1; start its transport; block at barrier
enqueue generation 2 with different path
release generation 1; complete generation 1
assert generation 2 still queued
run generation 2; assert both paths published
```

- [ ] Run `cargo test --release --test sync_v2 scheduler::`; implement durable
  enqueue before wakeup, snapshot generations on drain, and completion by
  generation. Elect one local worker using the existing workspace lock.
- [ ] Add red/green virtual-time cases for 3-second debounce, 30-second maximum
  batch wait, 30/60/120/300-second polls, 30-second startup reuse, daily audit,
  watcher overflow, and 60-second idle exit. Avoid wall-clock sleeps.
- [ ] Register workers with existing invocation/quiescence controls. Test crash
  restart, simultaneous spawn, TUI close, and installer stop. The HTTP server
  lifetime must remain unchanged. Retry transport failures with bounded backoff
  while leaving requests durable.
- [ ] Implement direction semantics: push captures/publishes; pull discovers/
  applies; both does both. Do not mark pull-created outbound changes published.
  Explicit sync tracks its requested generation, including errors/conflicts.
- [ ] Run worker/trigger/periodic tests; commit the inactive coordinator.

## Task 10: Foreground responsiveness and truthful status

**Files:** Modify `src/sync/command/{mod,reporting}.rs`,
`src/sync/{freshness,current,follow}.rs`, `src/cli/sync.rs`,
`src/tui/app_sync.rs`, and `src/tui/receiver/runtime/sync.rs`;
add `src/sync/command/v2.rs`, `tests/sync_v2/{responsiveness,status}.rs`.
Update `docs/features.md`, `docs/integrations.md`, and `docs/config.md`.

**Interfaces:** `request_sync(workspace: &WorkspaceContext, direction: Direction)
-> Result<u64>` returns after local enqueue. `wait_for_generation` is only
used by explicit sync/freshness-dependent actions, with a bounded timeout and
phase reporting. `SyncStatus` carries protocol, phase, queued generation,
last metadata/publication/application success times, pending and conflict counts.

- [ ] Write a process/barrier test proving a local task update completes while
  transport remains blocked. Fail on an unexpected network call or lock wait:

```text
worker enters remote barrier and holds no task-store owner
foreground task command edits task
assert local task edit completes before remote barrier is released
assert edit is queued durably
```

- [ ] Run `cargo test --release --test sync_v2 responsiveness::`; remove long
  task ownership from the coordinator. Acquire it only for capture/application.
- [ ] Add red/green tests for zero network calls from ordinary unchanged
  commands, bounded receiver freshness failure, actual completion timestamps,
  and unavailable versus disabled sync. Status reads do not start a worker.
- [ ] Render deterministic themed progress for explicit waits and phases;
  preserve stdout contracts and JSON compatibility through additive fields.
  Explain staged/protected/conflicted states without claiming full completion.
- [ ] Run existing CLI/status/freshness suites plus new tests; commit the
  inactive command integration.

## Task 11: Editor protection and revision-based resolution

**Files:** Create `src/sync/edit/` files; modify `src/open_target.rs`,
`src/cli/sync.rs`, `src/sync/command/{mod,resolve}.rs`,
`src/sync/conflicts/mod.rs`, `src/tui/palette/{context,command/mod,command/catalog,command/naming}.rs`,
and `src/tui/app_actions/entry_commands.rs`. Add
`tests/sync_v2/{editor_leases,conflicts}.rs`.
Update `docs/features.md`, `docs/keybindings.md`, `docs/config.md`,
`docs/data-model.md`, and `docs/integrations.md`.

**Interfaces:** `protect(workspace, path, owner)` and `unprotect(workspace, path)`
persist per-path leases. `owner` is either a validated process identity or
manual protection. `is_protected(path)` gates application, not capture.
`resolve_candidates(target, reviewed_ids, value) -> Mutation` explicitly
observes the reviewed IDs. Use the contract `Target`, `RevisionId`, and `Value`.

- [ ] Write a protected-file test:

```text
protect(note.md); save local B; publish B
receive genuine remote C
assert incoming C staged and local B unchanged
unprotect(note.md); revalidate local input
assert C applied only if causal and safe; otherwise conflict remains
```

- [ ] Run `cargo test --release --test sync_v2 editor_leases::`; implement
  terminal editor lifetime leases and conservative GUI/manual leases.
  Do not clear uncertain leases by age or a reused PID alone.
- [ ] Add `brain sync protect <path>` / `unprotect <path>` with interactive
  path fallback, palette actions, target pickers, and persisted state parity.
  No shortcut is needed. Test process exit/crash, external manual protection,
  paths with spaces, and application after a new save during unprotect.
- [ ] Add red/green tests that conflict resolution appends a descendant rather
  than deleting remote copies. Extend JSON with candidate revision/replica IDs.
  Ordinary saves must not implicitly resolve unseen candidates.
- [ ] Update `skills/brain-sync/SKILL.md` and compatibility routes in
  `skills/second-brain/SKILL.md` for v2 resolution. Read their instructions
  before changing them; preserve extension-neutral defaults and protocol-aware
  legacy behavior. Run skill contract/example tests and palette parity tests.
- [ ] Commit the passing UX layer with complete docs parity.

## Task 12: Disjoint remote layout and compatibility preflight

**Files:** Create `src/sync/upgrade/{mod,model,layout}.rs`; modify
`src/sync/{config,remote}.rs`, `src/sync/setup/{mod,sync_block,prompt}.rs`,
`src/workspace/manifest.rs`, and workspace registry schema/migrations only as
needed for the v2 binding. Add `tests/sync_v2/{layout,compatibility}.rs`.
Update `docs/config.md`, `docs/data-model.md`, `docs/integrations.md`,
and `docs/decisions.md`.

**Interfaces:** `plan_layout(legacy: &RemoteRoot, workspace: &str)
-> Result<RemoteRoot>` and `validate_disjoint(a: &RemoteRoot, b: &RemoteRoot)`.
`RemoteRoot` stores normalized provider identity, bucket, underlying prefix,
and crypt-wrapper identity. `Compatibility` separates binary floor, wire
protocol, local ledger schema, and task schema.

- [ ] Write table tests before implementation:

```text
bucket/x -> bucket/x-brain-v2-<uuid>: accept
bucket/x -> bucket/x/v2: reject descendant
bucket root -> same bucket any prefix: reject
bucket root -> separate bucket brain-sync-v2-<uuid>: accept
logical aliases resolving to overlapping physical roots: reject
unresolvable wrapper chain: needs_configuration
```

- [ ] Run `cargo test --release --test sync_v2 layout::`; implement root
  resolution and deterministic target derivation. Never rely on a string
  prefix check of user-facing remote aliases alone.
- [ ] Add red/green credential capability tests: missing new-bucket access,
  encryption mismatch, unknown wire protocol, wrong UUID, read-only location,
  and two simultaneous setup attempts. Do not provision broader credentials.
- [ ] Keep manifest schema 1 parseable by old clients when raising the minimum
  version; put v2-specific fields in its separately validated identity/binding.
  Provide setup flags and guided configuration for `needs_configuration`.
- [ ] Run setup/identity/registry migration tests; commit the inactive
  preflight and setup changes.

## Task 13: Automatic local migration and conservative legacy import

**Files:** Create `src/startup_migration/sync_protocol.rs` and
`src/sync/upgrade/{snapshot,import}.rs`; modify
`src/startup_migration/{mod,receive,invocation}.rs`; add
`tests/sync_v2/{migration_import,migration_local}.rs`.
Update `docs/config.md`, `docs/features.md`, `docs/architecture.md`,
`docs/data-model.md`, `docs/integrations.md`, and `docs/decisions.md`.

**Interfaces:** `sync_protocol::up(home: &Path) -> Result<()>` and
`down(home: &Path) -> Result<()>` match the migration registry. The local
phase produces `UpgradeState::{Prepared, Imported, NeedsConfiguration,
RemoteReady, Activated, Reconciled}` in a durable journal.
`import_legacy(snapshot: &LegacySnapshot) -> Result<Vec<Revision>>` is pure;
`LegacySnapshot` owns current bytes, known bases, unresolved candidates,
removal receipts, schemas, and pending-receive evidence.

- [ ] Write an offline startup test proving local preparation needs no network
  and preserves unsent local changes:

```text
legacy local=B, baseline=A, remote unavailable
up(home)
assert backup contains A and B
assert ledger retains B as an unpublished import
assert local file remains B
run up(home) again
assert no duplicate import and no overwrite
```

- [ ] Run `cargo test --release --test sync_v2 migration_local::`; implement
  quiescence before freezing legacy writes, retained backups, local schema
  migration, and resumable journal transitions. If quiescence fails, leave
  the active legacy state unchanged and explain the blocking process.
  Detect pending preparation before the ordinary shared invocation guard;
  acquire exclusive quiescence for local preparation, release it, then resume
  ordinary shared invocation. Test this ordering without upgrading a held
  shared lock or deadlocking on the current process's own lease.
- [ ] Add red/green import tests for missing baselines, divergent snapshots,
  stale receipts, pending legacy receive, invalid CSV, task removals, and edits
  after the snapshot. Missing ancestry creates candidates, never invented
  deletes. Preserve reliable old bases without claiming unseen edits were read.
- [ ] Implement `down` for preactivation representable state; refuse it after
  activation or nonrepresentable state. Never discard outbox/conflicts to make
  downgrade succeed. Test state-root/cache loss and same-version self-healing.
- [ ] Run startup and workspace migration suites; commit the inactive migration
  registration with the release floor still controlled by final activation.

## Task 14: Resumable remote activation and mixed-version isolation

**Files:** Create `src/sync/upgrade/{activate,recover}.rs`; integrate worker
upgrade phases; add `tests/sync_v2/{activation,mixed_versions}.rs`.
Update all six migration docs from Task 13.

**Interfaces:** `advance_upgrade(ledger: &mut Ledger, store: &mut impl ObjectStore,
state: &UpgradeState) -> Result<UpgradeState>`. Store references here are
separate verified legacy/v2 roots; never let a v2 data transfer accept the
legacy data root by default.

- [ ] Write a deterministic two-process isolation test:

```text
old client checks legacy identity; pause before its upload
new client imports and activates in disjoint v2 root
resume old upload into legacy root
assert v2 descriptors and payloads unchanged
upgrade old client's home; import its unsent/late local edit
assert edit retained in v2, as conflict if ancestry is ambiguous
```

- [ ] Run `cargo test --release --test sync_v2 mixed_versions::`; implement
  verified import publication, binding activation, and retryable legacy locator/
  minimum-version notice. No v2 activation before payload/descriptor verification.
- [ ] Add red/green crash tests after every phase, including activation before
  legacy notice and notice failure. Never revert an activated binding to legacy
  because notification failed. Test simultaneous first imports and same genesis.
- [ ] Retire active legacy cache state only after verified import, keeping
  backup and legacy remote data. Test unknown/newer protocol, missing credentials,
  and multiple workspaces without cross-root access.
- [ ] Run activation/import/identity suites; commit the gated activation code.

## Task 15: Installer, pending receives, and downgrade safety

**Files:** Modify `install.sh`,
`src/startup_migration/{invocation,receive}.rs`,
`src/startup_migration/skill_refresh/{recovery,target,replacement}.rs`;
add `tests/sync_v2/{installer,downgrade}.rs` and extend relevant
`tests/brain_skill_migration/` fixtures. Update `docs/integrations.md`,
`docs/decisions.md`, and `docs/testing.md`.

**Interfaces:** Target preflight returns compatibility for every registered
workspace before binary replacement. Protocol-specific recovery selects legacy
import/reconciliation or v2 apply recovery from the journal identity, never
from whichever path happens to be present.

- [ ] Write the activated-workspace downgrade test:

```text
installed=v2-capable, workspace=Activated, outbox pending
attempt install target pre-v2
assert refused before executable replacement
assert installed executable unchanged
assert outbox, conflicts, files, and journals unchanged
```

- [ ] Run `cargo test --release --test sync_v2 downgrade::`; implement target
  capability preflight and supported `down` dispatch before any destructive
  installation step. A friendly error identifies the unsupported protocol and
  supported minimum version; it does not prescribe a user-run migration.
- [ ] Add red/green tests for active workers, failed quiescence, offline upgrade,
  current-version repair, pending legacy receive, pending v2 apply, skill package
  refresh, read-only roots, and one incompatible workspace among several.
- [ ] Ensure installer recovery never runs legacy autoresync for v2 or for an
  ambiguous imported receive. Failed preflight leaves the existing installation
  usable. Help/version tests assert no filesystem/network/process side effects.
- [ ] Run installer, startup, and skill-migration suites; commit the passing
  lifecycle integration.

## Task 16: Reproduction acceptance, performance evidence, and activation

**Files:** Update `tests/sync_repro.rs` and its focused files to invoke the new
production path; add `tests/sync_v2/{acceptance,metrics}.rs`; finalize the
protocol selector and release floor in `src/sync/command/mod.rs` and
`src/startup_migration/mod.rs`. Update `docs/testing.md`, all sync contract docs,
and the investigation with implementation results without rewriting history.

**Interfaces:** The normal production route selects protocol from validated
workspace binding. A test-only transport seam drives that same coordinator;
there is no alternate test merge algorithm.

- [ ] Before switching the selector, port each original scenario to the new
  production entry point. Preserve its saved-content assertions and run red
  against the legacy route. Keep the original real-rclone test documented as
  legacy evidence; it must not be relabeled as a v2 pass while calling bisync.
- [ ] Enable v2 equivalents of R1-R4 and the three controls in the normal suite
  using deterministic in-memory object transport. Run the real rclone/crypt
  adapter suite opt-in against temporary directories, with no live cloud data.
- [ ] Verify the behavioral acceptance table:

| Case | Required assertion |
| --- | --- |
| R1: B published, C saved, pull B | Primary C, no conflict |
| R2: same-day Zebra then Apple | Apple, no lexical/date winner |
| R3: overlapping independent fields | Both fields on all replicas in either publication order |
| R4: editor save before install | Saved bytes retained at live path; stale plan deferred/replanned |
| Final replacement race | Competing saved generation retained; contention visible |
| Busy worker receives another edit | Later generation remains queued and eventually published |
| Network barrier held | Foreground local task edit completes before release |
| Idle operation | Zero payload transfers; unchanged CLI performs zero network calls |
| Old client resumes after activation | Can change legacy root only |
| Unsafe downgrade | Binary and all state unchanged |

- [ ] Record a legacy baseline from `fdfd7449`, then benchmark v2 with the same
  1k/10k-file, large-CSV, and growing-history fixtures and injected transport
  latency. Report p50/p95 command latency,
  task-lock hold time, bytes hashed/transferred, metadata calls, queue age,
  and scans per event. Compare with the recorded legacy baseline using the
  same fixture. Do not claim a measured speedup without these results.
- [ ] Run the full required checks:

```sh
cargo fmt --check
cargo test --release
cargo test --release --test sync_v2 -- --include-ignored
cargo clippy --release --all-targets -- -D warnings
git diff --check
```

  The opt-in target must include only isolated external-tool cases. Keep any
  deliberately failing legacy evidence clearly separate from release checks.
- [ ] Review every changed user-facing contract, freeze the first supported
  binary floor, and enable automatic v2 preparation/activation only when all
  prior gates pass. Select a minor version above the then-current main version
  and update Cargo.lock with Cargo.toml. No installation or remote cutover is
  performed merely because tests pass.
- [ ] Present the completed implementation, validations, measured performance,
  and any workspace setup prerequisite for review. Follow the user's Git and
  installation authorization at that later point.

## Coverage and handoff review

| Design guarantee | Tasks |
| --- | --- |
| R1/R2 ancestry instead of timestamps | 1, 3, 6, 16 |
| R3 no lost concurrent publication | 4, 5, 6, 16 |
| R4 local revalidation and retained replacement | 7, 8, 16 |
| Durable queue and distinct progress markers | 2, 9, 10 |
| Editor policy and honest conflicts | 6, 7, 11 |
| Exclusions, invalid data, deletion safety | 1, 3, 6, 8 |
| Encryption and remote identity | 4, 5, 12 |
| Offline preparation and mixed versions | 12, 13, 14 |
| Up/down, pending receives, installer safety | 13, 14, 15 |
| Responsiveness and bounded discovery work | 5, 9, 10, 16 |

