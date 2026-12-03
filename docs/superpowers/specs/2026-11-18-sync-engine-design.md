# Sync engine: design

**Status:** Approved by the owner on 2026-11-18.
**Date:** 2026-11-18
**Supersedes:** [Workspace sync with causal history](2026-11-04-sync-provenance-design.md)
and its [plan](../plans/2026-11-04-sync-provenance.md), stopped during Task 13.
**Companion plan:** [Sync engine implementation plan](../plans/2026-11-18-sync-engine.md).
Its section 3 lists the clarifications made while planning. This file already
includes them.

## 1. Purpose

Brain's sync has been slow and has flagged the owner's own edits as conflicts
since it shipped. Two investigations explain why:
[the self-conflict loop](../../investigations/2026-09-05-sync-self-conflict-loop.md)
and [four reproduced lost-edit paths](../../investigations/2026-11-04-sync-self-conflicts.md)
(R1 to R4). A first rebuild got the conflict semantics right but was never run
against a real workspace or a real remote, and its data path does not scale.

This design finishes the job. The owner's priorities, in order:

1. **Latency.** Nothing in Brain waits on sync. Changes reach the other Mac in seconds.
2. **Accuracy.** Sync is predictable. A machine never conflicts with its own edits. No edit is lost.
3. **Predictable deployability.** No new infrastructure to run, bill, or monitor.

### Success criteria

Every row is a release gate. Section 7 gives the numbers.

| Area | Criterion |
| --- | --- |
| Correctness | R1 to R4 pass as black-box tests through the real `brain` binary |
| Correctness | A randomized multi-replica simulation always converges and never loses a saved edit |
| Scale | Works on the owner's primary workspace: 156 GB, about 11,000 files, six files over 1 GB |
| Scale | Cost per sync is proportional to what changed, not to workspace size or history length |
| Availability | Nothing waits for a running sync or is refused because of one: opening Brain, starting an agent session or daily triage, receiver messages, task commands (section 4.12) |
| Availability | A multi-gigabyte transfer does not delay small changes in either direction |
| Latency | Ordinary local commands perform zero network calls and never wait on a sync lock |
| Latency | A no-change sync finishes in about a second (legacy: 7.2 s) |
| Latency | A small edit is durable in the remote within about 1.5 s after the debounce |
| Deployability | Backblaze B2 remains the only infrastructure |
| Migration | Both Macs cut over automatically with a tested rollback, with no re-upload of unchanged bytes |

## 2. Where we are

### Legacy engine (ships today)

`rclone bisync` for files plus a three-way CSV merge for tasks and habits. It
compares listings and timestamps with no notion of which change followed which.
That produces R1 to R4. A no-change sync was last measured at 7.2 s, and a
pull with changes at 23.8 s across nine rclone processes. The macOS
watcher stat-walks the whole tree every second. Sync holds the task-store lock
across network work, so task commands wait.

A sync also holds one workspace lock for its whole run, transfer included, and
starting any agent session needs that same lock
(`skills::generation::prepare_launch`). While a sync runs, the brain panel and
manual sessions are refused, daily triage is queued, and receiver messages wait
and are answered with "re-syncing all documents first". Syncs start as Brain
opens, every five minutes and after every change, as detached processes that
outlive the TUI. Quitting and reopening Brain therefore hits the lock too: the
startup pull takes it as Brain opens, and a sync from the previous session may
still hold it. An interrupted pull blocks agent sessions until a manual pull or
repair. This is the owner's most frequent complaint.

### First rebuild (branch `test/sync-repro`, stopped)

Five read-only audits of that branch found:

| Part | Verdict | Finding |
| --- | --- | --- |
| Causal model | Sound | Clock-free, field-level registers with explicit observation. Well tested in isolation. |
| CSV field diff, tombstone rules, path safety | Sound | Worth porting. |
| Guarded file replacement | Sound | Atomic exchange with a retained copy. About 5 content copies and 16 fsyncs per file need trimming. |
| Scheduler, status reader, brain-side wiring | Sound | Pure scheduler on a virtual clock. Status never starts a worker. |
| Ledger | Not fit | No stored frontier. Every generation replays full history with quadratic ordering. Practical ceiling: a few thousand revisions. |
| Capture | Not fit | Reads and hashes every file on every generation. One bad path aborts capture for the whole workspace. |
| Payload handling | Not fit | Whole files held in memory. Cannot handle a 7 GB file. |
| Transport | Not fit | 23 rclone processes to publish one revision. Discovery is all-or-nothing and in memory. |
| Projection | Defect | Rewrites `tasks.csv` with alphabetical columns and UUID-ordered rows. |
| Wire format | Defect | Strict parsing makes any future field a protocol break. |
| Worker process layer | Over-built | Three locks, a token-authenticated socket, 2 ms polling loops. Source of most timing-flaky tests. |
| Watcher | Not fit | Still the one-second full-tree poll. |
| Conflict handling | Does not converge | Each Mac keeps its own version until resolved by typing JSON targets and revision IDs. |
| Activation | Missing | No selector, no transport built from config, no remote creation, no join mode. |
| Blocking on sync | Not addressed | Agent launch and skill installs still took the workspace sync lock at eight call sites. |
| Migration (Tasks 12 to 13) | Discard | 40,000 lines serving mixed-version isolation that a single owner does not need. Never registered to run. |

None of this was visible because the plan kept the engine inactive until its
last task and every fixture was tiny. That is the main lesson for this design:
**run end to end at realistic scale from the first milestone.**

## 3. Decisions

| # | Decision | Reason |
| --- | --- | --- |
| D1 | B2 is the only infrastructure. No server. | See the comparison below. |
| D2 | Keep the causal model. Add a timestamp so concurrent edits resolve as **newest wins, loser restorable**. | Owner's choice. Every replica converges with no action. Nothing is lost. |
| D3 | Build the engine as its own crate, `crates/brain-sync`, on a new branch from `main`. Port the sound parts. | Compiler-enforced boundary. Engine tests compile in seconds. No inert code carried. |
| D4 | Design every stage to cost O(changes) and to stream. No whole-file or whole-history value in memory. | The first rebuild failed here. |
| D5 | Transport is one long-lived `rclone rcd` process per sync runner, driven over a unix socket. | Authenticates once. Keeps crypt, multipart upload and retries. Verified locally in a spike. |
| D6 | The v2 store lives in the same bucket under a reserved prefix. | No new bucket or credentials. Enables server-side copy of existing bytes. |
| D7 | Tasks and habits stay CSV in this project, behind a table adapter. | Moving them to SQLite touches every task reader and writer. The adapter makes it a contained follow-up. |
| D8 | Single-owner cut-over: automatic, with rollback. No mixed-version live isolation. | Owner's choice. Removes the 40,000-line migration. |
| D9 | Legacy sync code is deleted only after both Macs have run v2 cleanly. | Keeps rollback real until it is no longer needed. |
| D10 | Sync never needs a quiet workspace. No code outside the engine takes, tests or waits on a sync lock. | Removes every case where a running sync refuses or delays the owner. See 4.12. |
| D11 | Every transfer is a background job on the daemon. Small and large files use separate slots. | A multi-gigabyte upload must not delay a note or a task edit. Verified locally in a spike. |

### D1: why no server

| | B2 only (chosen) | B2 plus a notify relay | Metadata server on Fly.io |
| --- | --- | --- | --- |
| Cross-device propagation, in the background | 5 to 15 s while in use (adaptive polling) | About 1 s | About 1 s |
| Anything in Brain waits meanwhile | No | No | No |
| Correctness depends on | Immutable objects and the causal log | Same. The relay is only a hint. | Server availability, backups, auth, client and server version lockstep |
| New things to run, bill, monitor | None | One small service | One service, one volume, one database, one public endpoint |
| Sync while that service is down | Not applicable | Falls back to polling | Stops |
| Client complexity | Convergent merge, tested by simulation | Same | Simpler client, plus a whole server codebase |

A server would buy roughly ten seconds of propagation latency and a simpler
merge model. It would cost a second infrastructure with its own failure modes,
which is the owner's third priority. At family or small-office scale the
B2-only design meets all three priorities.

The notify relay stays possible later without changing the design. Brain's
existing receiver server could play that role with no new infrastructure.

## 4. Architecture

```text
 editors, agents, Finder          brain task commands
          |                               |
   file watcher (FSEvents)          changed-path hints
          \_______________   ____________/
                          v v
                   durable requests
                          |
   +----------------------v-----------------------+
   | sync runner (one per workspace, one flock)   |
   |  capture -> publish -> discover -> resolve   |
   |                      -> materialize          |
   +------+--------------------------+------------+
          |                          |
   local ledger (SQLite)      rclone rcd (one process)
   index, registers, outbox          |
   staged blobs (APFS clones)        v
                              B2: brain-sync-v2/
                              objects/  logs/  heads/
```

### 4.1 Boundaries

| Unit | Owns | Must not |
| --- | --- | --- |
| `crates/brain-sync` | Model, ledger, capture, transport, publish, discover, resolve, materialize, runner, scheduler | Know about tasks, the TUI, workspaces, or brain config types |
| `brain::sync` (thin) | Building engine config from the workspace `sync` block, the selector, command and TUI wiring | Contain merge or transport logic |
| Table adapter (in brain) | Parsing and writing `tasks.csv` and `habits.csv`, schema column order, domain rules (habit dedup, display IDs, relationships), the task-store lock | Decide winners |
| Legacy `src/sync` | Unchanged until retirement | Be called for a workspace bound to v2 |

The engine depends only on `std`, `rusqlite`, `serde`, `serde_json`, `sha2`,
`sha1`, `uuid`, `anyhow`, and `rustix` (new, for exchange without `unsafe`).
It receives plain paths, IDs and two traits: `Remote` and `TableAdapter`. It
reports the paths it installed to a callback, so Brain can react without the
engine knowing why.

### 4.2 Data model

A **target** is one independently mergeable thing:

| Target | Meaning |
| --- | --- |
| `File(path)` | One ordinary file's content |
| `Row(table, row)` | Presence of one table row |
| `Field(table, row, field)` | One cell of a table row |
| `Meta(path, key)` | One user-owned key of a `.METADATA.json` |

A **revision** is an immutable batch of mutations from one replica. A
**mutation** sets one target to a value and names the revisions it **observed**:
the ones whose value was on disk when the edit was made.

```text
Revision { id, stream, seq, replica, actor, at, mutations, ext }
Mutation { target, value, observed: [revision id], at }
Value    = Blob { sha256, len } | Text(string) | Present | Deleted
```

- `id` is the SHA-256 of the canonical encoding of the revision's content:
  every field except `stream` and `seq`. Those two are assigned when the
  revision is published, so a revision waiting on a long upload holds no place
  in the stream.
- A mutation's `at` is its edit time in milliseconds: the file's modification
  time, clamped to be later than what it observed and no later than now. A
  deletion uses the time it was detected. One revision batches many targets,
  so each mutation carries its own. The revision's `at` is its capture time
  and decides nothing.
- A `.METADATA.json` has no presence target of its own. It exists while at
  least one of its keys has a winner that is not `Deleted`.
- A file mutation also carries the modification time so it can be restored on
  other replicas. It is not part of value equality.
- `ext` and unknown fields are preserved, never rejected. New required
  behavior is declared in the store's `format.json`, not by breaking parsing.

**Register.** Per target, the ledger keeps the candidates: mutations not
observed by any other known mutation on that target. Inserting a mutation
removes the candidates it observed. A mutation that arrives after something
that observed it is never added. Delivery order therefore does not matter, and
no dependency ordering is needed.

**Winner.** One candidate: it wins. Several candidates with equal values: no
conflict. Several with different values: the greatest `(at, replica, id)` wins
on every replica. The others are **losers**: kept, listed, restorable.
Restoring a loser or dismissing a conflict writes a revision that observes
every candidate, which closes the conflict on every replica.

**Why this is accurate.** Causality comes only from observation, never from
clocks. An edit made on top of a version always replaces it, whatever the
clocks say. Clocks only break ties between edits that never saw each other,
and the loser of a tie is never destroyed.

| Case | Outcome |
| --- | --- |
| R1: upload B, save C, pull | C observed B. C stays. |
| R2: two same-day task edits | Second observed first. Second stays. |
| R3: two Macs edit different fields | Different targets. Both survive. |
| R4: editor saves while an incoming change is being installed | Install revalidates, captures the save first. Both are candidates. The newer wins. The other is restorable. |
| Delete against a concurrent edit | Newest wins. The loser is restorable. |
| Row delete against a concurrent field edit | The row survives if any field edit is newer than the delete. |

**Shown set.** For each target the ledger records which candidates were
considered when the on-disk value was last written. A local edit observes
exactly that set. So an edit made after an automatic resolution collapses the
conflict, and an edit made by an editor that never saw an incoming change does
not falsely claim to have seen it.

### 4.3 Local ledger

One SQLite database per workspace per machine, under the machine state
directory. It is never synced.

| Table | Holds |
| --- | --- |
| `meta` | Workspace, replica, current stream, schema version |
| `entries` | Per path: size, mtime, inode, digest. The stat-gated index. |
| `candidates`, `observed` | Registers, with the shown flag |
| `revisions`, `mutations` | Known history, indexed by target |
| `outbox` | Local revisions not yet published |
| `cursors` | Per remote stream: last sequence consumed |
| `blobs` | Per digest: staged local path, known-remote flag |
| `pending` | Per path problems: unreadable, invalid CSV, changing, unsupported |
| `requests`, `attempts` | Durable sync requests and their outcomes |
| `leases` | Editor protection |
| `applies` | Journal of in-flight replacements |

Every write is one short transaction. Network and hashing never run inside a
transaction or under the task-store lock.

Staged blobs are created with `std::fs::copy`, which is a copy-on-write clone
on APFS: instant and free. Nothing is duplicated on disk and nothing large is
read into memory.

### 4.4 Remote layout

Inside the workspace's existing bucket, under `<legacy path>/brain-sync-v2/`:

```text
format.json                              protocol, workspace UUID, required features
objects/<aa>/<sha256>                    immutable file content
logs/<stream>/<first>-<last>.<hash>.jsonl   immutable segments of revisions
heads/<stream>.json                      mutable, written only by the stream's owner
```

- A **stream** belongs to one ledger for its whole life, not to one process.
  Two Macs mean two streams, not one per sync.
- A **segment** carries every revision from one publish. Large backlogs are
  split at 5,000 mutations.
- A **head** names its stream's last sequence and its most recent segments. A
  reader that is not far behind fetches exactly the segments it lacks without
  listing.
- Publish order is blobs, then segment, then head. A crash between steps leaves
  nothing visible that is incomplete. The next publish repairs the head.
- Nothing immutable is ever overwritten. rclone's `Immutable` option turns an
  attempted overwrite with different bytes into an error.

Legacy clients never read this prefix once the workspace manifest's minimum
version is raised (section 5).

History is retained. Checkpoints and garbage collection are deferred. The
layout and tolerant parsing leave room for them.

### 4.5 Pipeline

Each stage is incremental and restartable.

| Stage | Input | Work | Cost |
| --- | --- | --- | --- |
| Capture | Path hints, or a reconcile scan | `lstat`, compare with the index. Unchanged: skip without reading. Changed: stream-hash, clone the blob, record a revision. A bad path becomes a `pending` row and capture continues. | Changed files only |
| Publish | Outbox | Upload missing blobs in one batch, then the segment, then the head | Three remote calls for a small edit |
| Discover | Poll or request | List `heads/`. For changed heads, fetch new segments. Insert each segment in its own transaction. | One call when idle |
| Resolve | Targets dirtied by discover or capture | Pick winners. Record losers. | Dirty targets only |
| Materialize | Targets whose winner differs from disk | Download the winner's blob to a staging file on the workspace volume, verify its digest while streaming, then guarded exchange | Changed files only |

- **No stage waits for a transfer.** Every upload and download is a job on the
  rclone daemon. The runner starts it and checks on it between other work.
  Files over 8 MB use their own job slot in each direction, so a
  multi-gigabyte transfer never delays a note or a task edit. A spike confirmed
  that the daemon serves small copies, lists and stats while a large job runs,
  reports the job's progress, and stops it cleanly on request.
- A file over that threshold is recorded as its own revision. A revision is
  published once its blobs are durable. One that is still uploading holds back
  only later revisions of the same target.
- A reconcile scan runs at runner start, on explicit `brain sync`, after a
  watcher overflow, and periodically. It is stat-only: about 11,000 `lstat`
  calls take tens of milliseconds.
- Blobs are fetched lazily, only for winners that must be written. A new
  replica never downloads superseded versions.
- **Guarded exchange** (ported): re-check the file's fingerprint, atomically
  swap the staged file in, keep the displaced file until the ledger commits.
  If the file changed in the meantime, capture it first and resolve again.
- **Unknown is not empty.** A missing or unreadable root, or a scan that would
  tombstone more than `max_delete_percent` of the index, emits no tombstones
  without an explicit override. A pass that deletes ten items or fewer is
  never held back.
- **First contact.** A ledger discovers before it first captures, so a joining
  Mac sees the remote versions before it looks at its own files.
- Excludes are the legacy list, including the generated skill directories,
  plus the user's `exclude` and `max_size`, without the two conflict-copy
  patterns. A file that becomes excluded is not
  a deletion.

### 4.6 Tables

The engine treats a table as rows with a key and named fields. Brain supplies
a `TableAdapter` for `tasks/tasks.csv` and `tasks/habits.csv`:

| Adapter duty | Detail |
| --- | --- |
| Read | Parse the CSV into `(row key, field, value)`. Invalid CSV becomes a `pending` row. It is left on disk untouched and is not overwritten. A missing table file is invalid, never empty. |
| Diff | Emit mutations only for fields that differ from the shown value |
| Write | Under the task-store lock, write winners back. Keep the schema's column order and the file's existing row order. Append new rows. |
| Domain rules | After writing: habit dedup, display-ID reconcile, relationship rewrite, regenerate derived metadata and counters |

The task-store lock is held only for the local read and the local write.

`.METADATA.json` files go through an adapter of the same kind. Every top-level
key is a `Meta` target except `tasks`, which each Mac regenerates from the task
tables. The ID counter files and `tasks/SCHEMA.json` are not synced: after a
table write the adapter raises the local counter past the highest ID ever seen
in the table's history.

A later project can move tasks and habits into SQLite by replacing this
adapter. The engine does not change.

### 4.7 Runner, scheduling, watcher

**Runner.** At most one per workspace, elected by one `flock`. There is no
socket and no control protocol.

- A client inserts a durable request row, then tries the lock. If it gets the
  lock, no runner is alive and it starts one (detached). If not, the live
  runner sees the row on its next ledger check, at most 250 ms later.
- A runner exits when it has no requests, no pending work, and no live TUI
  lease for 60 s. A request that arrives during exit is picked up by the
  client's lock retry.
- `brain sync` in a terminal starts a detached runner when none is alive and
  follows it with live progress. It never becomes the runner, so interrupting
  it stops the watching and not the sync.
- The runner owns the `rclone rcd` child and stops it on exit. The lock file
  records the runner's process ID, so the installer can ask runners to stop
  before it takes its exclusive guard.
- The runner is one loop that never blocks on a transfer (4.5). Polls, small
  publishes and installs continue during a long upload or download.
- The election lock only decides which process is the runner. A runner is
  alive whenever a TUI is open, so holding the lock says nothing about whether
  other work may proceed, and no other code asks (4.12).

**Scheduler** (ported, pure, tested on a virtual clock).

| Trigger | Behavior |
| --- | --- |
| Local change | Capture and publish after `debounce_ms` of quiet, at most 30 s after the first change |
| Remote poll | Every 5 s for 2 min after any activity, then 15 s for 15 min, then 60 s, then 300 s |
| Failure | Retry with backoff from 5 s to 300 s. Requests stay durable. |
| Reconcile scan | Runner start, explicit sync, watcher overflow, hourly while a TUI is open |

**Watcher.** FSEvents through `notify`'s native backend, filtered by the
exclude set, feeding path hints. The periodic stat-only reconcile covers
events FSEvents drops, which is why the legacy code polled. The one-second
tree walk is removed.

### 4.8 Transport

A `Remote` trait with a small surface. `list`, `stat` and `delete` are direct
calls with a timeout. Every upload, download and server-side copy is a job that
is started and then polled. Two implementations:

| Implementation | Use |
| --- | --- |
| `RcloneDaemon` | Production. Starts `rclone rcd` on a unix socket with the workspace's existing `BRAIN:` or `BRAINCRYPT:` remote in its environment. Calls `operations/list`, `operations/stat`, `operations/copyfile`, `sync/copy`, `operations/deletefile` as JSON over HTTP on the socket. |
| `MemoryRemote` | Tests and simulation, with fault injection |

A local spike confirmed the daemon starts in about 200 ms and serves list with
hashes, single copy, remote-to-remote copy, batched copy from a file list, and
immutable-overwrite refusal, each in under 10 ms locally. Any rclone version
that supports `rcd` works. There is no version pin.

Fallback if B2 behavior through the daemon disappoints in Milestone 1: the same
trait over batched CLI invocations, two to three processes per publish.

Credentials stay in the environment of the daemon process, never in arguments
or files.

### 4.9 Editor protection

Kept, simplified. A lease on a path defers incoming replacement of that path.
It never blocks capture or publish.

| Source | Lease lifetime |
| --- | --- |
| Terminal editor launched by Brain | From launch until the editor process exits |
| GUI editor launched by Brain | None automatically. The user can protect it. |
| `brain sync protect <path>` and `unprotect` | Until unprotected. Palette commands with a path picker. |

When a lease ends the path is revalidated: a saved edit is captured and
resolved against whatever arrived.

### 4.10 Commands and surfaces

| Surface | Under v2 |
| --- | --- |
| `brain sync` | Request capture, publish, discover, materialize. Wait with phase progress. |
| `--push`, `--pull` | Publish only, or discover and materialize only |
| `--if-idle` | Accepted for compatibility. Requests always coalesce. |
| `brain sync status` | Protocol, phase, last successful check, publish and apply, pending count, open conflicts. Read-only. |
| `brain sync conflicts [--json]` | Targets with losers awaiting review: winner, losers, replica, time |
| `brain sync restore <path>` | Make a loser the current version everywhere. Guided picker when arguments are omitted. |
| `brain sync conflicts --dismiss` | Mark reviewed, on every replica |
| `brain sync setup` | Same guided setup. Creates the v2 store in an empty location or joins an existing one. |
| `brain sync repair` | Full reconcile scan plus a full remote listing check |
| `brain check` | Dry run: what would publish, what would apply |
| TUI | Footer sync state and conflict count. Palette: Sync brain now, Show sync status, Review sync conflicts, Protect file, Unprotect file. |
| Receiver | Requests a discover, waits at most 3 s, then starts on local state. Never replies that it is syncing. Completion enqueues a publish. |
| Agent sessions, daily triage, skill installs | Take no sync lock and are never refused or queued because of sync (4.12) |
| `brain share` | Keeps its own upload path in the bucket. Independent of the v2 layout. |

No keep-both conflict files are created. Appendix B maps every legacy
contract.

### 4.11 Failure handling

| Failure | Behavior |
| --- | --- |
| Crash at any point | Requests, outbox and the apply journal are durable. The next runner resumes. No stage needs to be redone from the start. |
| Network down | Local work continues. Requests retry with backoff. |
| One unreadable or invalid file | Recorded in `pending`, shown in status. Everything else syncs. |
| Remote object missing or corrupt | That target is deferred and reported. Other targets proceed. |
| Unknown `format.json` protocol or required feature | Refuse to write or apply. Local files untouched. |
| State directory lost | A new stream is minted. Local files are reconciled against the remote as in a join (section 5). |
| Machine cloned | The replica is bound to the hardware UUID. A mismatch mints a new replica and stream. |
| Filesystem without atomic exchange | Incoming replacement is deferred and reported. Never a blind overwrite. |

### 4.12 Nothing waits for sync

**Rule.** Sync never needs a quiet workspace. Capture skips a file that is
still changing and returns to it. Install re-checks a file before swapping it
in. So nothing has to be kept out while sync works, and no code outside the
engine takes, tests or waits on a sync lock. Sync is a background service, not
a mode the app enters.

The legacy engine needs the opposite: `rclone bisync` compares two listings and
breaks if the tree moves underneath it. Every case below follows from that.

| Today | Cause | Under v2 |
| --- | --- | --- |
| Starting an agent session is refused while a sync runs: the brain panel, manual sessions, receiver work | Every launch reconciles the skill package under the workspace sync lock | The launch takes only the skills install lock. There is no sync lock to take. |
| Daily triage "is waiting for workspace sync" | Same lock. The start is queued until the lock is free. | Starts at once. The queue is removed. |
| Reopening Brain right after quitting cannot start its agent | The startup pull takes the lock as Brain opens, and a detached sync from the previous session may still hold it | Same fix. A runner that outlives the TUI blocks nothing. |
| A receiver message waits and gets "re-syncing all documents first" | The message waits for any running sync, and for a pull when the last one is over 2 h old | The runner keeps local state seconds fresh. The receiver requests a discover, waits at most 3 s, then starts on local state. The reply never mentions sync. |
| After an interrupted pull, agent sessions are refused until a manual pull or repair | A "receiving" marker in the sync journal | No such state. Each file is installed atomically and the apply journal resumes in the runner. |
| Startup can wait up to 30 s when skills need a refresh | Same lock | No wait |
| Task commands wait | Sync holds the task-store lock for the whole run | Held only for the local read and write (4.6) |
| A large upload makes all of the above last minutes | The lock is held for the whole transfer | Transfers are background jobs (4.5) |
| `brain sync setup` and `brain workspace migrate` fail with "another sync owns this workspace" | Same lock | They ask the runner to stop, then proceed |
| `brain share` is refused with "a sync or share is already running" | Same lock | Takes no sync lock |

**Skill sources from the other Mac.** Extension and plugin sources still sync.
When an install touches them, the applied-paths callback re-renders the skill
package under the skills install lock, as the post-pull step does today. A
launch that lands while such files are still arriving uses the package
published at that moment. If a local re-render is in progress it waits for
that, never for a transfer. It is never refused.

All of this applies to a workspace bound to v2. A workspace still on the
legacy protocol behaves as it does today, and the legacy lock code is deleted
at retirement.

**What still waits, on purpose.**

| Action | Wait |
| --- | --- |
| `brain sync` typed in a terminal | Shows progress until the requested work is done. Ctrl-C stops watching, not the sync. |
| Installing a new Brain version | The installer stops runners first. Seconds. |
| The one-time cut-over | None for the owner. It runs in the runner while the app stays usable. |

**Enforcement.**

- A guard test fails the build when code outside `brain::sync` refers to the
  runner's lock.
- System tests hold a transfer in flight on a fake remote and then, through
  the real binary: open the TUI, start an agent session, start daily triage,
  deliver a receiver message, run a task command, quit and reopen. Each must
  complete before the transfer is released.
- A system test kills the runner in the middle of an install. The next agent
  session starts with no manual sync.

## 5. Migration and cut-over

Follows the house rule: automatic at startup, with `up` and `down`.

**Binding.** Two keys in the workspace's existing `sync` block: `protocol`
(absent means legacy) and `v2_path`. Older binaries ignore unknown keys there.

**`up`** is cheap, offline and idempotent. For each workspace with sync
configured it sets `protocol = 2`. It also adds the store's prefix to the
workspace's `exclude` list. The store sits inside the legacy sync root, and
the exclude keeps a legacy sync, by any version, from ever treating it as
files. The heavy work happens in the runner as ordinary sync work with
progress.

**First runner on the first Mac (genesis):**

1. Raise the legacy manifest's minimum Brain version, before anything is
   written under the store's prefix. A Mac still on the old version then
   refuses to sync instead of mixing engines. The manifest as it was before
   the most recent raise is saved in the store for rollback.
2. Create `format.json`.
3. Capture the whole tree, hashing each file once. Estimated at a few minutes
   for 156 GB. The rehearsal measures it.
4. For each blob, if the legacy remote already holds identical bytes at the
   file's old path (same SHA-1 and size), copy it server-side into `objects/`.
   Otherwise upload. Small files publish first so notes and tasks are usable
   within minutes.
5. Publish segments and the head. The work is resumable: blobs already present
   are skipped.

**First runner on the second Mac (join):** discover first, then capture. A
local file whose digest equals the remote winner is adopted with no new
revision and no download. A file that differs becomes a candidate stamped with
its modification time, so the newer one wins and the other is restorable.

The procedure is to sync both Macs with the legacy engine first. Then a join
finds no differences.

**Legacy conflict copies.** Before genesis, copies byte-identical to their
original are removed. Differing copies are kept as ordinary files and listed in
the migration report.

**`down`** removes the `protocol` key and restores the manifest's previous
minimum version. The legacy remote files, listings and baselines were never
touched, so the older binary resumes where it left off and sees v2-era edits as
ordinary local changes. The v2 state is kept. Rollback applies to every Mac
together: a Mac on v2 and a Mac on legacy share no data path.

**Retirement.** After both Macs have run v2 cleanly, a later change deletes the
legacy engine and its couplings. Deleting the legacy files from the bucket is a
separate explicit command.

## 6. Verification

| Layer | What it proves | Runs |
| --- | --- | --- |
| Pure model tests | Register rules for every delivery order. Incremental registers equal the ported reference reducer. | Every change, milliseconds |
| Simulation | Random edits, deletes, syncs, crashes and clock skew across 2 to 4 replicas on `MemoryRemote`. Invariants: all replicas converge, every saved edit is current or restorable, nothing is resurrected. Seeded and replayable. | Every change, seconds |
| Engine integration | The pipeline against real files and a local-directory rclone remote through the daemon | Every task |
| System tests | The real `brain` binary, two home directories, one local remote. R1 to R4 and the three controls as black-box flows. The flows of 4.12 with a transfer held in flight. Crash recovery by killing the runner. | Every milestone |
| Scale and performance | Synthetic 10,000 and 100,000-file workspaces and a sparse 4 GB file. Section 7 budgets. | Opt-in, every milestone from M2 |
| Real B2 | The same harness against the nonproduction bucket, plain and crypt | Opt-in, M1 and M7 |
| Rehearsal | A copy-on-write clone of the real workspace migrated against a local remote seeded like the legacy bucket. Byte-for-byte tree comparison. Then a second clone joins with zero conflicts and zero downloads. | M6 |
| Cut-over checklist | The real switch on both Macs, with the rollback steps written down | M8 |

**Test hygiene.** No test asserts on elapsed wall-clock time. Tests wait for a
condition with a generous liveness timeout. Performance is measured only in the
opt-in harness.

## 7. Performance budgets

Measured by the harness on a local remote and on real B2. A miss blocks the
milestone that owns it.

| Operation | Budget | Legacy |
| --- | --- | --- |
| Opening Brain, starting an agent session or daily triage while a sync runs | No wait on sync. Zero sync locks taken. | Refused or queued until the sync ends |
| Receiver message while a sync runs | Work starts within 3 s. No "syncing" reply. | Waits for the whole sync |
| Small edit while a 4 GB transfer is in flight | Durable in the remote within 3 s after the debounce | Queued behind the transfer |
| Sync overhead added to a local task command | Under 20 ms, zero network calls | Waits on the sync lock |
| No-change `brain sync`, runner warm | Under 1 s | 7.2 s |
| No-change `brain sync`, cold start | Under 2.5 s | 7.2 s |
| Small edit: end of debounce to durable in remote | Under 1.5 s | 23.8 s for a pull with changes, nine processes |
| Idle poll | One remote call, zero downloads | Full bidirectional listing |
| Change on Mac A visible on Mac B, both in use | Under 15 s | Up to 5 min |
| Reconcile scan, 10,000 unchanged files | Under 100 ms, zero file reads | Not applicable |
| Peak memory while syncing a 4 GB file | Under 150 MB | Not applicable |
| Cost of one small edit with 50,000 revisions of history | Same as with none | Not applicable |
| Runner idle CPU | Under 0.5 percent | One-second tree walk |

B2 figures are targets until Milestone 1 measures them.

## 8. Delivery

### Milestones

Each ends in a demonstrated, measured result. Hour figures are budgets for
agent work, not promises.

| # | Milestone | Exit criterion | Budget |
| --- | --- | --- | --- |
| M0 | Foundation | Cargo workspace with `crates/brain-sync`. Fast test loop. Old branch archived as a tag. | 3 h |
| M1 | Walking skeleton | Two replicas converge on whole small files through the real rclone daemon on a local remote. R1 passes at engine level. Daemon latency measured on real B2. | 9 h |
| M2 | Scale and durability | Streaming blobs, stat-gated capture, guarded exchange, lazy fetch, per-path pending. Transfers as daemon jobs with separate small and large slots: a small edit publishes while a 4 GB upload is in flight. The 4 GB and 100,000-file tests pass in budget. Crash recovery proven. | 14 h |
| M3 | Tables and conflicts | CSV adapter with order preserved. Newest-wins, losers, restore. The simulation suite passes, including R2 to R4. | 11 h |
| M4 | Runner and scheduling | Runner, durable requests, scheduler, FSEvents watcher, adaptive polling, status model | 7 h |
| M5 | Brain integration | Selector, command and TUI wiring, task hints, receiver, editor leases, setup. Agent launch, skill installs and the receiver freed from the sync lock. R1 to R4 and the flows of 4.12 pass as system tests through the binary. | 13 h |
| M6 | Migration | `up` and `down`, genesis with server-side reuse, join, conflict-copy cleanup. Rehearsal passes on a clone of the real workspace. | 9 h |
| M7 | Proof and performance | Every budget in section 7 met on real B2. Docs rewritten. Final branch review. | 7 h |
| M8 | Cut-over and retirement | Both Macs on v2. After a clean period, legacy sync code deleted. | 6 h |

About 79 hours of agent work in total, with the first end-to-end proof after
about 12. M2 and M3 can overlap once M1 fixes the crate's interfaces.

### Process rules

These exist because the first rebuild spent most of its effort on ritual.

1. **One fresh controller session per milestone.** It starts from the plan and
   a handoff of at most 80 lines.
2. **The controller is thin.** It reads commit summaries, test exit codes and
   reviewer verdicts. It does not re-verify subagent output, hash files, or
   keep evidence archives.
3. **Implementers edit files directly** and commit in the worktree.
4. **Red, then green.** The implementer runs the failing test and then the
   passing one. Nobody proves chronology.
5. **One review per milestone**, plus a unit review for anything touching the
   ledger schema, the wire format or file replacement. One fix round.
   Reviewers report product defects only.
6. **New requirements go to a backlog**, not into the current task. The owner
   decides which become work.
7. **Budget tripwire.** At 1.5 times a milestone's budget the controller stops
   and reports options. It does not decompose further on its own.
8. **Standing permissions:** fix test fixtures, and delete or rewrite any test
   that asserts on wall-clock time.
9. **Test loop.** Engine tests in the debug profile during a task. The full
   release suite and strict Clippy once per milestone.
10. **Docs.** One engine document, `docs/sync-engine.md`, updated per
    milestone. User-facing docs change in M5 and M7, when behavior becomes
    reachable, and replace the legacy sync sections.

## 9. Out of scope

| Deferred | Why it can wait |
| --- | --- |
| Tasks and habits in SQLite | The table adapter isolates it. Its own spec. |
| Push notifications between Macs | Polling meets the budget. The relay needs no design change. |
| Checkpoints, history compaction, remote garbage collection | Replay of a year of history takes minutes. The format leaves room. |
| Automatic text merge for concurrent prose edits | Newest-wins with restore covers it. Possible later because the common ancestor is known. |
| File permission bits and empty directories | Not preserved by the legacy engine either |
| A native B2 client without rclone | The `Remote` trait allows it later |
| General version history browsing beyond conflicts | History is retained. Only the commands are deferred. |
| Cancelling a large upload that a newer save has superseded | The newer version uploads after it. Wasteful only when a very large file is saved repeatedly. |

## Appendix A: reuse map

"Archive" is the tag on the stopped branch. Paths are at commit `e687c22d`
unless a later commit is named.

| Port | From | Change on the way in |
| --- | --- | --- |
| Model, canonical codec, reference reducer and its permutation tests | `src/sync/protocol/` | Drop `deny_unknown_fields`. Add `at` and `ext`. Remove the dependency on capture classification. The reducer becomes the test oracle. |
| CSV field extraction and diff | `src/sync/capture/{fields,diff}.rs` | Move behind `TableAdapter` |
| Exclusion policy and max-size parsing | `src/sync/capture/policy.rs` | Drop the conflict-copy patterns |
| Path safety, no-follow reads, stable-read check | `src/sync/capture/{path,scan,snapshot}.rs` | Per-path errors become `pending`. Replace the quadratic case-alias check. |
| Tombstone rules and the max-delete guard | `src/sync/capture/{batch,prepared}.rs` | Keep the rules, not the pipeline |
| Atomic exchange and its contention tests | `src/sync/apply/platform.rs`, `apply/tests/` | One retained copy. Leaf-directory fsync only. |
| Row and field selection, counters, derived metadata | `src/sync/projection/` | Dirty targets only. Preserve column and row order. |
| Scheduler and virtual-clock tests | `src/sync/worker/scheduler.rs`, `tests/sync_v2/scheduler*.rs` | New polling tiers |
| Status model and read-only reader | `src/sync/status/` | New ledger tables |
| `Integration` routing and its six call sites | `src/sync/integration/`, `src/command/{sync,tasks,backlog}.rs`, `src/tui/` | Client becomes the new engine's |
| Lease gate, atomic release, protect commands, palette rows | `src/sync/edit/application.rs`, `src/sync/ledger/edit.rs`, `src/command/sync/protection*.rs`, `src/tui/protection/` | Rewrite launch supervision. One owner kind: process ID plus start time. |
| Manifest minimum-version setter | Commit `ec0489f7`, `src/workspace/manifest.rs` | As is |

Reused from `main` unchanged: remote construction (`src/sync/remote.rs`),
`SyncConfig`, the exclude list, CSV domain rules in `src/sync/csv_merge/`,
counters, and the startup migration framework.

Not ported: the ledger's whole-history APIs, the capture batch pipeline, the
rclone adapter, publish and discover, grouped task application, the worker
process layer and request lanes, and everything in `src/sync/upgrade/`. Also
not ported: the task mutation-effects commits (about 5,400 lines), because a
task command now hints the two table paths and the stat-only reconcile finds
the rest, and the TUI's background sync thread, because a status read and a
request are cheap enough for the UI thread.

## Appendix B: legacy contract mapping

| Legacy contract | v2 |
| --- | --- |
| Bidirectional `brain sync`, newest wins | Kept. Newest-wins is now exact and convergent. |
| `--push` never deletes remotely | Retired. Deletes are tombstones under the max-delete guard. |
| `--pull` makes the remote win | Retired. No direction ever overrides causality. |
| Startup pull, 5-minute pull, change push after `debounce_ms` | Runner start discover, adaptive polling, change publish after `debounce_ms` |
| Receiver freshness pull after 2 h, completion push | Discover request with a wait of at most 3 s, completion enqueue |
| Receiver "re-syncing all documents first" reply | Retired |
| Detached `--if-idle` children | Detached runner. Requests are durable and coalesce. |
| Per-workspace sync lock, held for the whole run | Retired. The runner's election lock is a separate file that only elects the runner (4.12). |
| Agent launch and skill installs under the sync lock, queued skill-session starts | Retired. Skills install lock only. |
| Receive phase: an interrupted pull blocks agent launches | Retired. Installs are per file and resume from the apply journal. |
| Package reconciliation after a pull | Applied-paths callback. No gate. |
| Task-store lock held across both lanes | Held only for the local read and write |
| `sync` block fields | All kept. `protocol` and `v2_path` added. |
| `--max-delete` guard | Applied to tombstone batches |
| `RCLONE_TEST` access markers, `--resync`, auto-resume | Retired with bisync |
| Keep-both conflict copies and friendly renaming | Retired. Losers live in history. |
| `sync conflicts --json` shape | New, versioned shape |
| `sync resolve` deletes copies | Replaced by `restore` and `--dismiss`. `resolve` stays as the guided entry. |
| Sync journal (`journal.db`) | Ledger `attempts`. Status and the triage nudge read the last materialize generation. |
| Remote identity through the workspace manifest | Kept, plus `format.json` in the v2 store |
| Empty-remote claims and explicit adoption | Create on empty. Refuse on a mismatched workspace UUID. |
| rclone crypt | Kept through the same remote construction |
| CSV three-way merge with date and value tie-breaks | Field registers. Domain rules kept in the adapter. |
| Task-removal receipts | Row tombstones |
| Skills pipeline rewriting bisync listings | Retired with legacy |
| `brain workspace migrate` using legacy sync | Reviewed at retirement (M8) |

## Appendix C: risks to retire first

| Risk | Retired in | How |
| --- | --- | --- |
| The rclone daemon behaves differently on B2 than locally: latency, server-side copy, hashes under crypt | M1 | Measure on the nonproduction bucket before building on it. Fallback is defined in 4.8. |
| Server-side copy cannot match legacy objects, for example missing SHA-1 on large files | M6 | Fall back to upload per file. Measure how many files fall back in the rehearsal. |
| Join produces conflicts on identical trees | M1 | It is the walking skeleton's first two-replica test. |
| FSEvents misses changes | M4 | Periodic reconcile scan. Test with events deliberately dropped. |
| A task command writes a file its fixed hints do not name | M5 | The watcher and the stat-only reconcile find it. |
| A code path outside the engine still waits on sync | M5 | The guard test and the held-transfer system tests of 4.12. |
| Publishing out of capture order or job handling complicates crash recovery | M2 | Kill the runner during a held large upload. The simulation delivers revisions in every order. |
| Preserving CSV row and column order breaks a domain rule | M3 | Golden-file tests from real task files with personal data removed. |
