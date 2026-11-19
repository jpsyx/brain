# Sync engine

The engine in `crates/brain-sync`. Design: `docs/superpowers/specs/2026-11-18-sync-engine-design.md`.

## Status
Under construction on `feat/sync-engine`. Legacy sync still ships. See the plan's progress file.

## Crate boundary

The repository is a Cargo workspace. The root package is `brain`; its one
member is `crates/brain-sync`, which keeps `version = "0.0.0"` and
`publish = false` so the root manifest stays the single version source. Both
crates share the workspace lints (`unsafe_code = "forbid"`, clippy `pedantic`
and `nursery`).

| Unit | Owns | Must not |
| --- | --- | --- |
| `crates/brain-sync` | Model, ledger, capture, transport, publish, discover, resolve, materialize, runner, scheduler | Know about tasks, the TUI, workspaces, or Brain config types |
| `brain::sync` (thin) | Building engine config from the workspace `sync` block, the selector, command and TUI wiring | Contain merge or transport logic |
| Table adapter (in Brain) | Parsing and writing `tasks.csv` and `habits.csv`, schema column order, domain rules (habit dedup, display IDs, relationships), the task-store lock | Decide winners |
| Legacy `src/sync` | Unchanged until retirement | Be called for a workspace bound to v2 |

The engine depends only on `std`, `rusqlite`, `serde`, `serde_json`, `sha2`,
`sha1`, `uuid`, `anyhow`, and `rustix` (for atomic exchange without `unsafe`).
It receives plain paths, IDs and two traits: `Remote` and `TableAdapter`. It
reports the paths it installed to a callback, so Brain can react without the
engine knowing why.

## Wire format

Code: `crates/brain-sync/src/model/`. A revision is one JSON object. In a
segment file each revision is one line.

| Field | Type | Notes |
| --- | --- | --- |
| `id` | 64 lowercase hex | SHA-256 of the canonical bytes of the object without `id`, `stream` and `seq` |
| `stream` | UUID string | Assigned at publish |
| `seq` | integer, from 1 | Assigned at publish, contiguous per stream |
| `replica` | UUID string | The writing ledger's replica |
| `actor` | string | Brain user ID |
| `at` | integer | Capture time, ms since the epoch. Informational. |
| `mutations` | array | At most one per target, in the order the writer gave |
| any other key | any JSON | Preserved, included in the id |

A mutation:

| Field | Type | Notes |
| --- | --- | --- |
| `target` | object | `{"file":"<path>"}`, `{"row":{"table":"<path>","row":"<key>"}}`, `{"field":{"table":"<path>","row":"<key>","field":"<name>"}}`, `{"meta":{"path":"<path>","key":"<key>"}}` |
| `value` | string or object | `"present"`, `"deleted"`, `{"text":"<string>"}`, `{"blob":{"sha256":"<hex>","len":<n>}}` |
| `observed` | array of revision ids | Sorted ascending, no duplicates, always present |
| `at` | integer | Edit time, ms. Breaks ties between edits that never saw each other. |
| `mtime_ms` | integer | Only on file mutations with a blob value. Omitted otherwise. |
| any other key | any JSON | Preserved |

UUIDs are lowercase and hyphenated. Paths are workspace-relative with `/`
separators and no empty, `.` or `..` component.

**Canonical bytes.** Compact JSON with object keys sorted by code point at
every depth, arrays in order, strings escaped as `serde_json` escapes them,
integers only. A float anywhere is an error. The writer sorts keys itself and
never relies on `serde_json`'s map order. A target's canonical bytes are also
its ledger key.

**Integers only** means every number is within the `i64` or `u64` range and
written without a fraction or an exponent. `1.0`, `1e3` and
`18446744073709551616` are all `Malformed`, wherever they appear, including
unknown keys. A duplicate key in any object, at any depth, is also
`Malformed`. `encode_line` refuses a revision whose `id` is not the digest of
its content.

**Decoding.** `decode_line` first checks the stated `id` against the raw
content, so a corrupt or forged line is a `Mismatch`. It then reads the typed
revision:

| Error | When |
| --- | --- |
| `Mismatch` | The id is not the digest of the content |
| `Unsupported` | A target or value kind the engine does not know, or an unknown key inside a known kind. The id is authentic. |
| `Malformed` | Anything else: not JSON, a duplicate key, a missing or mistyped field, a number that is not a plain integer, two mutations on one target, an unsafe path, unsorted `observed`, a `seq` of 0, `mtime_ms` where it does not belong, or content that is not in its canonical form |

Unknown keys on the revision and on each mutation are kept in `ext` and
written back, so a line from a newer writer re-encodes byte for byte. New
required behavior is announced in the store's `format.json`, never by breaking
parsing.

**Golden example.** Content:

```json
{"actor":"member","at":1763500000000,"mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"replica":"11111111-1111-4111-8111-111111111111"}
```

Its id is `b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c`.
Placed in stream `22222222-2222-4222-8222-222222222222` at sequence 1, its
segment line is the same object with `id`, `seq` and `stream` added in sorted
position:

```json
{"actor":"member","at":1763500000000,"id":"b8ab4e4a680bf20404d4a5cc947131bd04df8973f858b7d048efcdfab6bb0b2c","mutations":[{"at":1763499990000,"mtime_ms":1763499990000,"observed":[],"target":{"file":"notes/a.md"},"value":{"blob":{"len":6,"sha256":"5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03"}}}],"replica":"11111111-1111-4111-8111-111111111111","seq":1,"stream":"22222222-2222-4222-8222-222222222222"}
```

The blob is the bytes `hello\n`. The test
`golden_revision_has_the_documented_id` pins all of this.

## Ledger

Code: `crates/brain-sync/src/ledger/`. One SQLite database per workspace per
machine, `<state_dir>/ledger.db`, opened with WAL, `synchronous = NORMAL` and
`busy_timeout = 5000`. It is never synced.

**Identity.** `Ledger::open(state_dir, workspace, hardware)` mints a replica
and a stream on first open and stores them in `meta` with the workspace and
the hardware ID.

| On open | Effect |
| --- | --- |
| Same workspace and hardware | Nothing changes |
| Another workspace | Refused, naming both IDs |
| Another hardware ID (state directory copied to a cloned machine) | New replica and stream, `next_seq` back to 1, `own_segments` cleared, `seq` and `segment` cleared on every outbox row. Everything else is kept, so the unpublished outbox is placed again under the new stream. |
| No state directory (lost) | A fresh ledger with a new replica and stream |
| Schema newer than this engine | Refused |

**Schema.** Forward-only steps in `schema.rs`, keyed by `meta.schema_version`.
Later milestones append steps and never edit one. Version 1 (M1):

| Table | Holds |
| --- | --- |
| `meta` | `schema_version`, `workspace`, `replica`, `stream`, `hardware`, `next_seq`, `next_ord` |
| `entries` | Stat gate: per path, size, `mtime_ns`, inode and SHA-256 |
| `revisions` | Every known revision: id, replica, `at`, actor, placement once known, and `body`, the canonical content its id is the digest of |
| `mutations` | Every known mutation by `(target, rev)`, with its owning document, replica, `at`, value and `mtime_ms` |
| `candidates` | Per target, the mutations no known mutation on it has observed |
| `observed` | Every `(target, rev)` pair some known mutation observed |
| `shown` | Per target, the revisions the disk content was written from |
| `disk` | Per target, the value last known on disk |
| `dirty` | Targets whose candidates changed, once each |
| `outbox` | Local revisions not yet published, by `ord`, with `seq` and `segment` once placed |
| `own_segments` | This stream's segments, for writing its head |
| `cursors` | Per remote stream: last sequence consumed, head modification time and size |
| `blobs` | Per digest: length, staged copy exists, known durable on the remote |

Ids are stored as raw bytes. Targets are stored by their canonical JSON (the
target key) and values as their canonical JSON. A row, field or meta target
also stores its owning document path, so per-document queries use an index.

**Registers.** `insert_revision` applies the algorithm of plan contract 5.3 in
one transaction: record the revision and its mutations, remember every
observed pair and drop it from the candidates, add each mutation as a
candidate unless its pair was already observed, and mark its targets dirty. A
known revision changes nothing. The candidates therefore match the reference
reducer (`testing::oracle`) for every delivery order, which the tests check
for every permutation of four hand-built histories and for 200 random ones.

`record_local` is the same insert plus, in the same transaction, the disk value
and shown set of each target (the new value, and `{the new revision}`) and the
next outbox row. It refuses a revision by another replica.

**No transaction spans I/O.** Every write is one short transaction. No
function in the module touches the network or reads a workspace file, and
hashing happens before the ledger is called, so no transaction is held across
a network call or a hash of file content.

## Remote layout

Code: `crates/brain-sync/src/layout.rs`. Every key is relative to the v2 root,
`<legacy remote>/brain-sync-v2`, inside the workspace's existing bucket.

| Key | Holds | Written |
| --- | --- | --- |
| `format.json` | `protocol`, `workspace`, `required` features, `created_by`, `created_at` | Once, immutably. Never overwritten. |
| `objects/<first two hex>/<64 hex>` | File content, named by its SHA-256 | Immutably |
| `logs/<stream>/<first:016>-<last:016>.<16 hex>.jsonl` | A segment: one revision per line, sequences `first` to `last`. The hex is the start of the SHA-256 of the segment's bytes. | Immutably |
| `heads/<stream>.json` | The stream's last sequence and its 64 most recent segments, newest last | Overwritten, by the stream's owner only |

```json
// format.json
{"protocol":2,"workspace":"<uuid>","required":[],"created_by":"<replica uuid>","created_at":1763500000000}

// heads/<stream>.json
{"stream":"<uuid>","replica":"<uuid>","last_seq":42,
 "segments":[{"first":40,"last":42,"name":"logs/<uuid>/...jsonl"}]}
```

A stream belongs to one ledger for its whole life. A segment holds at most
5,000 mutations; a larger publish is split on revision boundaries. Publish order
is blobs, then segment, then head, so a crash between steps leaves nothing
visible that is incomplete. The local staging directory mirrors `objects/`
exactly, so a batch upload maps one to one.

### Transport

Code: `crates/brain-sync/src/remote/`. The `Remote` trait has two
implementations that pass one shared contract,
`crates/brain-sync/tests/support/contract.rs`: `testing::MemoryRemote` and
`remote::daemon::RcloneDaemon`. `list`, `stat` and `delete` are direct calls.
Every upload and download is a job: starting it never waits for the transfer,
and `job()` polls it. A job that ends on an immutable violation is reported as
`Err(RemoteError::Immutable)` on every poll after it ends.

**The daemon.** `RcloneDaemon::start` runs

```sh
rclone rcd --rc-addr unix://<socket> --rc-no-auth --rc-job-expire-duration 10m \
  --log-file <state_dir>/rcd.log --log-level NOTICE
```

with the remote's `RCLONE_CONFIG_*` variables added to its environment and
nowhere else: never in arguments, never in files. Its stdout and stderr go to
null. `start` waits up to 10 s for a successful `rc/noop`. Dropping the daemon
sends `core/quit`, waits up to 3 s, then kills and reaps the child and removes
the socket directory.

The socket is `<temp dir>/brain-rcd-<16 hex>/rcd.sock`, the hex being the start
of the SHA-256 of the absolute state directory, or the same under `/tmp` when
that path would pass 100 bytes (macOS allows 104). The directory is created
with mode 0700. An existing one with another owner or mode is refused, and a
stale socket in it is removed.

The client speaks HTTP/1.0 over `std::os::unix::net::UnixStream`: one
`POST /<command>` with a JSON body per connection, then read to end of stream,
with 30 s read and write timeouts. The daemon answers with a `Content-Length`
and closes, so no chunked decoding is needed.

| Method | rc call | Parameters and replies |
| --- | --- | --- |
| `list` | `operations/list` | `fs`, `remote` the prefix, `opt: {filesOnly: true, showHash: true, hashTypes: ["sha1"]}`. One level. HTTP 404 `directory not found` is an empty list. Entries are sorted by key. |
| `stat` | `operations/stat` | Same `opt`. `{"item": null}` is `None`. |
| `delete` | `operations/deletefile` | HTTP 404 `object not found` is success |
| `start_put` | `operations/copyfile` | `srcFs` the file's directory, `srcRemote` its name, `dstFs`, `dstRemote`, `_async: true`. `Immutable` adds `_config: {Immutable: true, CheckSum: true, NoUpdateModTime: true}`. `Overwrite` adds `_config: {IgnoreTimes: true}`. |
| `start_put_objects` | `sync/copy` | `srcFs` the staging objects directory, `dstFs` `<fs>/objects`, `_filter: {FilesFromRaw: ["<list file>"]}`, `_async: true`, the immutable `_config`. With no names, an async `rc/noop` instead. |
| `start_get` | `operations/copyfile` | `srcFs` the remote, `dstFs` the destination's directory (created by rclone), `_async: true`, `_config: {IgnoreTimes: true}` |
| `job` | `job/status`, then `core/stats` with `group: "job/<id>"` while it runs | `finished`, `success`, `error`; `bytes`, `totalBytes`. HTTP 500 `job not found` is `Failed("unknown job")`. |
| `cancel` | `job/stop` | HTTP 500 `job not found` is `NotFound` |
| `generation` | `job/list` | `executeId`, which changes when the daemon restarts |

Errors: a connection failure or timeout is `Unavailable`. Any rc error text
containing `immutable file modified` is `Immutable`. Another HTTP 404 is
`NotFound`, anything else `Other`. `RcloneDaemon::rc_raw` makes any rc call,
for tests and diagnostics.

Behavior of rclone 1.76 that the mapping relies on, each verified against a
real daemon on a local directory and pinned by the shared contract where it is
observable:

- `_config` applies to one call. `Immutable` with `CheckSum` and
  `NoUpdateModTime` accepts the same bytes again and refuses different bytes,
  whether the size differs or not, and leaves the stored bytes unchanged.
- An async job reports an immutable violation through `job/status` (HTTP 200,
  `success: false`, `error: "immutable file modified"`), not through an HTTP
  error.
- Without `IgnoreTimes`, a copy skips a destination of the same size and
  modification time even when its bytes differ. Overwrites and gets set it.
- rclone reads a `FilesFromRaw` list file when it accepts the call, so the
  list file is removed as soon as the start returns. An empty `FilesFromRaw`
  array is no filter at all and would copy every staged file; it is never sent.
- `ModTime` is RFC 3339 with nanoseconds and the local offset. It is read to
  the millisecond.
- Every rc call, including `rc/noop` and `job/status`, gets a job id and is
  kept for the expiry duration.

`tests/support/mod.rs` provides `local_daemon(remote_dir, state_dir)`, a daemon
whose fs is a plain directory path. It returns `None` and prints the skip line
when `rclone` is not on `PATH`.

## Pipeline

## Running the tests

| Purpose | Command |
| --- | --- |
| Engine tests (the fast loop) | `cargo test -p brain-sync` |
| One engine test file | `cargo test -p brain-sync --test <file>` |
| One Brain test file | `cargo test --test <file>` |
| Brain unit tests of one module | `cargo test --lib <module path>::` |
| Opt-in tests | add `-- --ignored`, with the environment the test names |
| Full suite | `cargo test --release --workspace` |
| Lint | `cargo clippy --release --workspace --all-targets -- -D warnings` |

Never run two builds or test runs at the same time in one checkout. Tests that
need `rclone` skip with `skipping: rclone not on PATH` when it is missing.

Never run the built binary against your real home directory. Set `HOME` and
`XDG_CONFIG_HOME` to a scratch directory for every manual run. Keep
`RUSTUP_HOME` and `CARGO_HOME` pointed at the real toolchain so `run.sh` can
still build:

```sh
SCRATCH="$(mktemp -d)"
RUSTUP_HOME="$HOME/.rustup" CARGO_HOME="$HOME/.cargo" \
  HOME="$SCRATCH" XDG_CONFIG_HOME="$SCRATCH/config" ./run.sh --version
```

Tip: when piping `git diff` into `git apply`, use
`git diff --no-ext-diff --no-color`. An external diff tool or colored output
produces text `git apply` cannot read.

## Measured performance
