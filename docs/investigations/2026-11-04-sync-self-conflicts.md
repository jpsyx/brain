# Reproducing sync conflicts with earlier local edits

The current sync protocol can restore an earlier local upload over a later
edit, even with only one machine. Four isolated tests reproduce lost-edit
behavior; three control cases pass. These are reproduction results, not fixes.

Tested on 2026-11-04 against commit `fdfd7449` (Brain 0.110.0), using
rclone 1.75.2 on macOS. All workspace files, baselines, and locks are temporary.
No live workspace, cloud bucket, registry, or remote computer is accessed.

## Results

| Case | Expected | Observed |
| --- | --- | --- |
| Markdown edited after an upload | Latest text stays primary; no conflict | Earlier text becomes primary; latest text moves to a conflict copy |
| Task edited twice on the same day | Latest task name survives | Earlier uploaded name replaces it; zero soft conflicts reported |
| Two machines publish independent task fields from overlapping snapshots | Both edits survive | Second publisher erases the first edit; later pulls propagate the loss |
| External editor saves after CSV inputs were read | Preserve the save or refuse stale installation | Prepared older content overwrites the save; zero soft conflicts reported |

The full reproduction command exits 101 with **3 passed and 4 failed**.
Each failure is an assertion about saved content after successful sync work,
not a schema, transport, or setup error.

## Markdown reproduction

1. Establish matching local and remote version A with a bisync baseline.
2. Save version B locally and upload it using Brain's production push arguments.
3. Save version C locally, with a later modification time and different size.
4. Run Brain's production pull arguments against the same remote directory.

The primary file becomes `B: saved draft`. The conflict copy contains
`C: final text written after the upload`. There is exactly one local conflict
copy. No second machine writes anything during this test.

`tests/sync_repro/files.rs` uses the real rclone executable with Brain's
`push_args` and `bisync_args` builders. Remote storage is another temporary
local directory, with an empty rclone configuration and isolated environment.
Fixed modification times remove sleeps and timestamp ambiguity. The control
omits step 2's upload; C then remains primary, reaches the remote, and creates
no conflict.

The upload uses `copy --update`, which does not advance bisync's listings.
The later pull sees both C and B as changes since A and uses
`--conflict-resolve path2`. This chooses the remote B, although B originated
from the same local edit history. The test directly reproduces the reported
primary-file rollback and false self-conflict.

## Task CSV reproductions

`tests/sync_repro/csv.rs` calls the real CSV operation,
`sync_csvs_with_transport`. It retains production
schema checks, task-store ownership, three-way merge, local writes, and
baseline updates. Only remote download/publication is replaced by in-memory
snapshots, allowing an exact interleaving without network timing.

**Earlier upload wins over a later same-day edit.** Starting from `Initial`,
save and push `Zebra draft`, then save `Apple final` and pull. All rows have
the same `last_touched` date. The local result is `Zebra draft`, with one
merged row and zero soft conflicts. Push leaves the previous merge baseline
unchanged. When both names differ from that baseline, the equal-date
tie-break chooses the lexicographically greater name. The control fully
reconciles each edit; `Apple final` survives.

**Overlapping publications lose an independent edit.** Two contexts represent
the same workspace UUID and person on separate machine-local homes. Both can
hold their production sync locks simultaneously. Machine A changes the task
name; B changes its notes. Both download the original remote snapshot before
either publishes. A publishes first, then B publishes its independently merged
snapshot. Subsequent pulls on both machines preserve B's notes but restore the
task name to `Initial`, losing A's change. The control lets B download after
A publishes; both fields survive. This proves a stale-publication failure at
the merge transport boundary, not a live two-host or B2 concurrency experiment.

**An editor save races with installation.** Remote habits have changed while
local tasks have changed. After the operation reads and prepares both tables,
the tasks publication callback simulates an editor saving new habit notes.
The operation then installs its already-prepared habits table. It replaces
the new notes, "Editor saved this", with "initial", and returns success with zero soft
conflicts. In the production adapter that callback stages an upload; the
test inserts a direct filesystem save at that boundary. The editor does not
participate in Brain's advisory lock. No unsaved editor buffer is modeled.

## Running and maintaining the tests

From the repository root, with rclone available:

```sh
cargo test --release --test sync_repro -- --include-ignored --nocapture
```

For CSV cases only, without rclone:

```sh
cargo test --release --test sync_repro csv:: -- --include-ignored --nocapture
```

The four known-bug assertions are deliberately ignored in the default suite.
The real-rclone control is also opt-in because it requires an external tool.
The two CSV controls run normally. Each known-bug assertion should be enabled
as its corresponding fix lands; do not change its expected content to accept
the current loss.

The default reproduction target passes with two tests and five explicit skips.
Focused release Clippy with `-D warnings`, formatting, and whitespace checks
also pass. The full repository suite was not run for this reproduction-only
change.

The tests and this record are left uncommitted on `test/sync-repro`.
No production behavior, version, or installed binary was changed.

## Implications for a fix

The evidence supports retaining acknowledged upload ancestry, rejecting or
reconciling stale remote publications, and validating local snapshots before
installation. A longer interval alone would reduce opportunities for these
failures without making the operations correct. Merely preferring local or
newer content would not repair all four cases.

These tests establish reproducible failure paths, not a reconstruction of a
specific historical incident. They do not measure sync latency or reproduce
editor-specific warnings. Lock duration and scheduling remain separate work.
