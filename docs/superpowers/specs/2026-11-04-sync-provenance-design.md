# Workspace sync with causal history

> **Superseded on 2026-11-18** by [the sync engine design](2026-11-18-sync-engine-design.md).
> Kept as the record of the first design. Its causal model was retained; its
> migration, worker, and transport sections were not.

**Status:** Design for review. No implementation is authorized by this document.
**Evidence:** Brain 0.110.0, commit `fdfd7449`, macOS, rclone 1.75.2.
**Companion:** [Implementation plan](../plans/2026-11-04-sync-provenance.md).

## Problem and outcome

Sync can replace a saved edit with an earlier upload from the same machine.
Two machines can also erase independent task changes by publishing snapshots
that were computed before either upload. These are correctness failures, not
merely an inconvenient sync frequency. The four failing reproductions and
three controls are recorded in the
[investigation](../../investigations/2026-11-04-sync-self-conflicts.md).

The intended outcome is local editing that stays responsive while sync tracks
which changes follow which, preserves concurrent changes, and survives Brain
upgrades. Markdown and CSV remain normal editable files. SQLite stores local
sync bookkeeping; it does not become a shared database uploaded between Macs.

Pablo selected **auto-apply when safe; defer while Brain knows a file is being
edited**. This is the editor policy throughout this design.

## Current behavior and evidence

The TUI starts a pull, watches local changes with a default 3-second debounce
(a 1-second polling watcher on macOS), and requests another pull every five
minutes. Receiver freshness can request a pull after two hours. Explicit sync
is another trigger. These triggers can overlap with foreground operations.
The sync coordinator holds task-store ownership across network work, which
can make task commands wait even though their own work is local. These facts
come from `src/sync/{watch,periodic,freshness,trigger}.rs`,
`src/tui/runtime/builder.rs`, and `src/sync/command/mod.rs`. The reproductions
establish data failures; they do not yet measure real-workspace latency.

| Evidence | Missing guarantee | Required result |
| --- | --- | --- |
| R1: Markdown A, upload B, save C, pull restores B | Upload ancestry is separate from bisync listings | C remains primary; B is recognized as its ancestor |
| R2: Same-day CSV Zebra draft, then Apple final, restores Zebra | Date/value ordering substitutes for provenance | Apple final survives regardless of spelling or clock |
| R3: Two publishers download the same task, then change different fields | Shared mutable remote snapshots permit lost publication | Both field changes survive either publication order |
| R4: An editor saves after CSV planning but before installation | The local input snapshot is never revalidated | Preserve the save and replan or defer installation |

R1 is a real-rclone local-remote test. R2-R4 exercise the production CSV
operation with a deterministic in-memory transport. None reconstructs a
particular historical incident on the two physical Macs.

## Alternatives and scope

| Approach | Benefits | Limits | Decision |
| --- | --- | --- | --- |
| Local SQLite ledger plus immutable remote revisions | Explicit ancestry, concurrent publication, offline work, direct files | New protocol and migration required | Recommended |
| Repair the existing copy/bisync and CSV snapshot pipeline | Smaller initial diff | Still needs remote coordination and a shared provenance model; interval changes cannot fix R3/R4 | Retain only as a legacy reader during migration |
| Central service or database as authoritative task store | One serialization point | Service availability, hosting, and a changed direct-file workflow | Outside this change |

This is one coordinated sync replacement, developed in four gated packages:
revision model and ledger, transport and file application, scheduling and UI,
then migration and activation. The legacy path remains the default until all
gates pass. Do not ship a partially activated protocol or dual-write both
protocols. Unrelated server, agent, task UI, and registry refactors are excluded.

The first release excludes automatic text merging, rename detection, remote
garbage collection, a central sync server, and indefinite compatibility with
old writable clients. Genuine concurrent edits remain visible conflicts.

## Required invariants

1. **Ancestry beats timestamps.** A descendant replaces its ancestors. Wall
   clocks, modification times, dates, and lexical value order never establish
   causality. User identity is attribution, not evidence that edits are equal.
2. **Publication cannot erase another publication.** Every committed revision
   has a unique immutable key. Concurrent writers never replace a shared
   authoritative snapshot or depend on a single mutable remote head.
3. **Capture, publication, receipt, and application are distinct.** Downloading
   or uploading a revision does not say that its value is on disk locally.
4. **Saved competing content is retained.** Revalidate before application and
   retain the displaced file during replacement. A contention outcome is
   reported, never counted as a clean synchronization.
5. **No network under a local write lock.** Task ownership and SQLite write
   transactions cover bounded local capture/application only.
6. **Requests survive busy workers and crashes.** A newer dirty generation is
   not cleared by completion of an older generation.
7. **Unknown is not empty.** Failed reads, incomplete listings, unsupported
   schemas, missing dependencies, and permission errors cannot imply deletion.
8. **Migration is automatic and recoverable.** Help/version are side-effect
   free; every local migration has `up` and `down`; unsafe downgrade is refused
   before binary replacement. Remote activation has its own durable journal.

## Architecture and ownership

```text
Plain files / Brain task writes / editor leases
                  |
           capture changed paths
                  v
      Local durable SQLite ledger
       revisions, outbox, requests
          |                 ^
   publish immutable    discover revisions
          v                 |
        Isolated v2 remote storage
                  |
        pure projection / conflicts
                  v
      guarded local apply + recovery
```

| Component | Owns | Must not own |
| --- | --- | --- |
| `sync/protocol/` | Revision validation, ancestry, field reduction, projection plans | Filesystem, subprocesses, clocks for conflict ordering |
| `sync/ledger/` | Durable revisions, materialized basis, outbox, cursors, journals | Remote I/O while a transaction is open |
| `sync/transport/` | Immutable object transfer, discovery, digest verification | Conflict winners or local file writes |
| `sync/capture/` | Stable saved-file snapshots and changed-field extraction | Pretending downloaded values were observed in the editor |
| `sync/apply/` | Expected-generation checks, retained replacements, recovery | Uploads or unguarded overwrites |
| `sync/worker/` | One workspace worker, durable request generations, scheduling | Merge policy or shared HTTP server lifetime |
| `sync/upgrade/` | Legacy import and protocol activation state machine | Implicit fallback to legacy writes after activation |

Existing typed CSV parsing, UUID validation, identity checks, exclusions,
counter reconciliation, themed output, and recoverable task transactions are
reused where their contracts fit. Legacy merge winner selection and rclone
bisync are not the v2 authority. Module glue remains thin and focused.

The existing exclude/max-size policy classifies capture and projection alike.
An exclusion change is not a deletion. Preserve the max-delete percentage
guard for proposed tombstone batches, with its existing explicit override.
Only a successfully inspected, previously materialized path can become a
tombstone. Reject traversal, absolute paths, symlink escapes, and case-folding
collisions before any filesystem action; ambiguous names remain staged.

### Local durable state

Store the ledger and recovery payloads below
`$XDG_STATE_HOME/brain/workspaces/<uuid>/sync/`, defaulting to
`~/.local/state/brain/workspaces/<uuid>/sync/`. Resolve this through an explicit
workspace path constructor; do not read ambient environment in pure logic.
Existing cache paths remain caches. Deleting cache must not delete unsent edits,
tombstones, protected-file state, or migration evidence.

The ledger contains workspace/protocol identity; immutable revisions; per-path
materialized fingerprints and observed field revisions; pending payloads and
outbox acknowledgments; remote discovery cursors; staged incoming candidates;
conflicts; dirty generations; edit leases; and apply/upgrade journals. SQLite
transactions make related bookkeeping durable together. Payloads are fsynced
before rows claim they exist. Startup reconciles orphan payloads and journaled
operations. Do not sync the SQLite file, WAL, lock files, or local identity.

Capturing a saved local B records both its revision and B's displayed basis
in one transaction. A subsequent captured C therefore observes B even if B
has not uploaded yet. Acknowledging or downloading B never advances that basis
over C. Watcher echoes of an applied projection produce no new revision.

A durable replica ID attributes a machine installation. Each worker incarnation
gets a fresh stream ID. Revision IDs are content hashes of canonical descriptors
including stream identity and sequence; replay uses the same ID. A cloned local
database may replay identical outbox objects, but future workers cannot collide
on mutable stream state. Actor/person IDs remain independent of replica IDs.

### Wire protocol and discovery

Use protocol **2**, initial ledger schema **1**, and the existing task CSV
schema **2**. These version spaces are independent of the Brain crate version.
The first activating release is a minor release after 0.110.0; freeze its actual
version as the compatibility floor at release time, never infer it from a
moving `CARGO_PKG_VERSION` on subsequent patch releases.

Within a verified, isolated remote root:

```text
identity.json                         fixed workspace/protocol identity
objects/<digest>                      immutable payloads
commits/<stream>/<sequence>-<digest>   immutable revision descriptors
tips/<stream>                         advisory discovery hints
```

Upload and verify all referenced payloads before publishing a descriptor.
Only a verified descriptor with its validated dependencies is eligible for
projection. On an ambiguous upload result, read and verify the exact immutable
key before acknowledging it. An existing different value at an immutable key
is corruption, not permission to overwrite. Advance discovery cursors only
over complete validated chains. Missing objects defer application and retry.

Tips accelerate discovery but are not correctness authority. A crash after
descriptor publication and before tip publication is recovered by a complete
commit-metadata audit at worker startup, explicit full sync, and at least daily
while running. Ordinary polls list tips and retrieve unseen commit ranges;
they do not enumerate payloads or download unchanged CSVs. Many retired streams
increase metadata cost; benchmark that explicitly. History compaction is not
part of the first release and no unproven constant-cost claim is made.

The adapter uses rclone as transport only, retaining existing crypt settings
for **all** payloads and descriptors. No plaintext metadata side channel is
introduced. Correctness does not assume remote compare-and-swap support.
The documented [B2 file-version behavior](https://www.backblaze.com/docs/cloud-storage-file-versions)
provides recovery versions, not causal ordering between Brain operations.
The [S3 Put Object documentation](https://www.backblaze.com/apidocs/s3-put-object)
does not establish a conditional-write contract for Brain's current native B2
adapter; this design does not depend on one. Encryption behavior is defined by
the [rclone crypt adapter](https://rclone.org/crypt/).

### Revisions and projection

A revision names its workspace, protocol, stream, sequence, dependency IDs,
actor, and mutations. Each mutation contains its target and the revision IDs
whose values it actually replaces. This observed basis comes from the local
materialized projection, not the set of everything downloaded so far.

For an ordinary file, a mutation carries a payload digest or tombstone. A
descendant dominates its observed ancestors; equal payloads coalesce while
retaining ancestry. Multiple unequal maximal candidates form a conflict.
Preserve the locally materialized candidate as the primary file where possible
and stage alternatives. A new replica uses a stable revision-ID order to pick
a displayed candidate, explicitly still conflicted. Never call that choice a
resolved winner. Renames initially become a delete and create in one revision.

For task/habit CSV, mutations target `(table, row UUID, field)`. Parsing a local
save against its materialized basis emits only fields actually changed. Two
different fields commute; a later same-field change supersedes its observed
predecessor; concurrent unequal same-field values remain explicit conflicts.
Same-day dates and string spelling have no special role. Reopening a completed
task is valid when causally later; concurrent incompatible status edits conflict.
Row deletion versus a concurrent row edit also conflicts. Invalid CSV is kept
on disk and reported as pending-invalid; it is not uploaded as a valid table
and remote content does not overwrite it to make validation succeed.

An ordinary save of a conflicted field supersedes only the candidate actually
shown to that editor. Explicit conflict resolution records all reviewed
candidates as its observed basis. Resolve writes a new revision; it never
deletes history as a substitute for resolution. Existing conflict JSON gains
stable revision IDs, origin replica, ancestry, and staged paths.

Task IDs, counters, and relationship invariants still pass through the current
typed reconciliation rules. A task projection owns task-derived reverse links
inside `.METADATA.json`; ordinary user-owned metadata keys have their own
field mutations. A classifier ensures no file or key has two writable lanes.
Task removals and their existing receipts become causal row tombstones during
import. Group related CSV/schema/derived-metadata application in the existing
recoverable task transaction, extending its expected-generation contract.

### Local replacement and editors

Before applying, compare a fresh content fingerprint with the planned input.
If it changed, capture the new generation and replan. Do not install the stale
candidate. This directly addresses R4. Keep network work outside task ownership.

The final check and replacement still have a race with arbitrary external
writers. On macOS/Linux, use a safe filesystem wrapper for atomic exchange of
the candidate with the original, retaining the displaced inode in a journaled
recovery slot. Creation uses no-replace semantics. Verify the displaced content
and record `Applied`, `Deferred`, or `ContendedRetained`. Unexpected content is
captured as a competing revision and surfaced; never unconditionally restore
over another intervening save. Deletion uses the same retention discipline.
Fsync the intent, staged content, and directory transitions before marking
application complete. Unsupported filesystems defer incoming replacement.

Exchange staging and retained inodes live on the same filesystem as the target,
under an excluded `.brain-sync-recovery` directory. The durable state directory
may be on another volume; store journal references and copied recovery payloads
there without attempting cross-device exchange. Exclude these in-root recovery
directories from capture, legacy transport, and normal workspace browsing.

The proposed direct dependency is `rustix` with its filesystem feature, solely
for the safe exchange/no-replace adapter. Its
[rename API](https://docs.rs/rustix/latest/rustix/fs/fn.renameat_with.html) and
[flags](https://docs.rs/rustix/latest/rustix/fs/struct.RenameFlags.html) expose
the required operations without adding `unsafe` to Brain. An isolated platform
proof and crash tests are release gates, not an assumption that rename is a
compare-and-swap. Retain displaced content until an explicit future retention
policy exists; do not immediately unlink an inode an external editor may hold.

Brain-launched terminal editors run through a lease wrapper for their process
lifetime. GUI openers whose lifetime cannot be observed leave a visible manual
protection lease. `brain sync protect <path>` and `brain sync unprotect <path>`
provide explicit control for editors opened outside Brain, with equivalent
palette actions and picker fallback. Protection allows capturing/uploading
saved edits but stages incoming replacements. Lease recovery uses process
identity, not elapsed time alone; uncertain leases remain protected.

No sync algorithm can observe arbitrary unsaved editor buffers. Files opened
outside Brain without protection can still receive a genuine incoming change
and cause an editor's changed-on-disk warning. Atomic exchange preserves a
displaced saved generation; it does not make arbitrary concurrent writes or
multiple-file reads transactional. Late writes through retained open file
descriptors need recovery inspection and cannot be promised instantaneous
projection. These are explicit limits, not grounds to accept R1-R4.

### Scheduling and responsiveness

One on-demand local worker owns each workspace's sync protocol. Requests enter
the durable ledger before notification. The worker drains a captured request
generation; finishing it cannot clear later requests. It stays while a TUI
lease exists or work is pending and exits after 60 idle seconds otherwise.
It participates in machine invocation/quiescence control so installation can
stop it. It is not part of the shared HTTP server and needs no remote daemon.

Keep the configured local debounce, default **3 seconds**, with a **30-second**
maximum wait during continuous activity. Preserve changed path sets; watcher
overflow and startup use a reconciliation scan. While a TUI is active, remote
metadata polls back off through **30, 60, 120, 300 seconds** without changes,
with bounded jitter, and reset on activity. Repeated startup requests reuse a
successful metadata poll less than **30 seconds** old. A worker without a TUI
completes its queued work and exits rather than polling forever. A daily local
reconciliation scan catches missed watcher events. Benchmarks must demonstrate
the resulting tradeoff before defaults are activated.

Ordinary local commands save locally and enqueue; they do not await transport.
Explicit `brain sync` waits for its requested generation with phase progress.
`--push` publishes captured changes and may fetch dependency metadata; `--pull`
receives and safely applies without forcing remote precedence. Pull-created
local edits remain queued for a later publishing request. Existing `--if-idle`
becomes coalesced scheduling, not dropped work. Receiver operations that require
freshness use a bounded, explicit wait; unrelated task commands do not inherit
that wait. Status distinguishes last successful metadata check, publication,
application, pending/conflicted paths, active phase, and actual completion time.

## Upgrade, interrupted work, and downgrade

### Why a minimum version alone is insufficient

The existing workspace manifest can reject an old Brain at its next check.
It cannot revoke an rclone process that already passed that check. A new SQLite
ledger on one Mac cannot protect a mutable remote still being written by the
other Mac's old process. Therefore v2 uses storage physically outside the
legacy sync root and never mirrors writable v2 state back into that root.

Resolve and validate underlying remote roots, including crypt wrappers. With
a legacy bucket subprefix, use a disjoint sibling prefix deterministically
derived from workspace UUID. With a legacy whole-bucket root, require a separate
bucket. Reject ancestor/descendant aliases; inability to establish disjointness
means no activation. Existing credentials may lack access to the new location.
Automatic migration then remains `needs_configuration`, with local work
available and sync setup explaining the exact missing configuration. Do not
silently broaden credentials or require the user to run a migration command.

### State transitions

1. **Prepared locally:** the new automatic `up` migration records protocol
   intent, creates the durable ledger, and freezes legacy sync writes on this
   machine. Acquire the existing installation/invocation quiescence boundary
   before this transition so an old local worker cannot keep replacing files.
   If quiescence cannot be established, defer the transition without changing
   the active protocol. Detect this need before acquiring the ordinary shared
   invocation guard; perform local preparation under the exclusive guard, then
   return to ordinary shared invocation. Never try to upgrade a held shared
   lock in place. Save current files, legacy baselines/listings, journals,
   removal receipts, and configuration references before cleanup. Secrets stay
   in the existing protected configuration store. This phase works offline.
2. **Imported locally:** capture a coherent snapshot and preserve contradictory
   legacy evidence as candidates. Use reliable legacy bases where available;
   missing ancestry never justifies inventing a deletion or discarding a value.
   Repeated startup resumes the journal, including saves made during migration.
3. **Remote ready:** verify isolated storage and encryption; publish an
   immutable import revision and verify its referenced payloads. Genesis is
   deterministic from workspace UUID and protocol, so simultaneous importers
   can publish separate branches without electing a mutable bootstrap owner.
   Equal imported values coalesce; ambiguous divergent legacy values conflict.
4. **Activated:** durably bind the local registry/ledger to v2 after publication
   is verified. Publish a validated upgrade locator and raise the legacy
   manifest's minimum Brain version while retaining its parseable schema 1.
   A crash before the legacy notice is recoverable and does not endanger v2.
5. **Reconciled:** retire active legacy listings and baselines only after
   verified import and retain the backup. Later invocations repair missing
   managed artifacts without repeating the import or overwriting edits.

An old offline Mac may continue changing its legacy workspace. Its upgrade
imports those local changes conservatively into v2. There is no promise of
live convergence between legacy and v2 clients during this interval. The new
status surface explains that peers must upgrade. A late legacy upload remains
in legacy storage and cannot overwrite v2. Preserve legacy storage for recovery;
do not automatically sweep it into the new protocol on every poll.

Interrupted legacy receive/skill-refresh journals are captured before activation.
Classify them explicitly: safely finished receipts can be reconciled locally;
ambiguous local contents enter import as retained alternatives; a required
unsupported schema transition defers activation with a diagnostic. Never invoke
automatic legacy resync to clear the condition. Existing
`startup_migration/receive.rs` and `skill_refresh/recovery.rs` must dispatch by
protocol and phase so v2 recovery cannot re-enter the old pipeline.

### Version compatibility contract

| Version boundary | Required behavior |
| --- | --- |
| Brain patch/minor version changes, same supported protocol | Normal local up/down migrations; reuse remote history |
| New ledger schema | Transactional local migration with retained backup; refuse unknown schema writes |
| New task schema | Validate readers/writers before projecting the grouped generation; defer incompatible incoming data |
| Unknown remote protocol/workspace identity | Refuse sync writes and application; preserve local files and pending work |
| Downgrade before v2 activation | `down` restores representable legacy state only after quiescence and preservation checks |
| Downgrade after activation to a pre-v2 binary | Refuse before executable replacement; retain installed binary and all data |

A `down` operation is required, but need not pretend causal history can be
losslessly flattened into a pre-v2 client. A compatible downgrade must preserve
pending revisions, conflicts, leases, and journal recovery. Cross-protocol
rollback would require a separately designed export/cutover and is excluded.

Installer preflight examines all registered workspaces, drains or stops workers
through the existing invocation guard, validates target capabilities, and
finishes local recovery before replacement. No network wait may hold task
ownership or partially replace the binary. Failures leave the old installation
usable. Offline upgrade may prepare v2 without remotely activating it. Help and
version must never create databases, touch credentials, or start workers.

## Release gates and observability

Enable v2 only after all four reproduction scenarios pass through the new
production entry point, all three controls stay green, and fault tests cover
upload ambiguity, missing payloads, duplicate deliveries, stale local snapshots,
final replacement contention, and crashes at each durable boundary. Add
permutation tests for concurrent field edits, deletes, conflict resolution,
clock skew, cloned state, and three replicas.

Migration tests use old/new process fixtures, two homes and one workspace UUID,
including an old process paused after its identity check. Resume it after v2
activation and prove it cannot touch v2 data. Exercise pending legacy receives,
offline and read-only roots, restricted credentials, encryption, multiple
workspaces, cache removal, same-version repair, and refused downgrade.

With transport deliberately blocked, local task writes must complete without
waiting for the transport barrier. A no-change ordinary command must perform
zero network calls; an idle remote poll must perform zero payload transfers;
an unchanged watcher event must emit no revision. Record files scanned, bytes
hashed/transferred, metadata calls, phase duration, task-lock hold time, queue
age, and staged/conflict count. Measure representative 1k/10k-file workspaces
and large histories before claiming that sync is faster.

Update the current-behavior docs only when implementation changes their claims:
`features`, `architecture`, `integrations`, `data-model`, `config`, `decisions`,
`testing`, and palette/keybinding documentation where editor protection lands.
This design document describes proposed behavior and does not amend those
contracts prematurely. Keep the legacy reproductions as evidence until their
equivalent v2 assertions are enabled; do not weaken expected content to get green.

## Review outcome

Self-review covered the four failure boundaries, component ownership, local
versus remote versioning, interrupted activation, final filesystem race limits,
and mixed-version isolation. The remaining gates are implementation proofs and
user review, not unresolved choices delegated to an implementer. The paired
plan specifies the proof order. No production code, installed Brain, live
workspace, or remote configuration has been changed by this planning work.
