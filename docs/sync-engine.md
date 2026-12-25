# Sync engine

The engine in `crates/brain-sync`. Design: `docs/superpowers/specs/2026-11-18-sync-engine-design.md`.

## Status
Shipped. From Brain 0.112.0, the startup migration binds every workspace whose `sync` block is enabled and complete to this engine, unless the block pins `"protocol": 1`. The first runner then builds or joins the store. The legacy `rclone bisync` engine stays only for a workspace pinned with `"protocol": 1` and for rollback, until it is retired (plan M8).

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

**Durable commits** (final review I3). `NORMAL` lets a power cut undo the
last commits, which is harmless for any commit whose effects are redone from
the ledger. Two commits are followed by an effect outside it and go through
`Ledger::durably` instead, which commits with `synchronous = FULL` and
`fullfsync` on (the WAL flushed with `F_FULLFSYNC` on macOS) and then
restores `NORMAL`: a placement (`Ledger::place`), whose segment is uploaded
right after, so an undone placement would place the same sequences again
under another name; and an install group's apply rows
(`Ledger::begin_applies`, one transaction per group), which precede the
swaps, so an undone row would leave a displaced file unnamed. Each commit
before a durable one is durable with it.

**Identity.** `Ledger::open(state_dir, workspace, hardware)` mints a replica
and a stream on first open and stores them in `meta` with the workspace and
the hardware ID.

The hardware ID is `machine_identity` (`src/sync/v2/config.rs`):
`IOPlatformUUID` from `ioreg` on macOS, `/etc/machine-id` on Linux, and
elsewhere a UUID created once at `~/.cache/brain/machine-id`. macOS never
falls back to that file. When `ioreg` fails or names no `IOPlatformUUID`, the
engine does not open and the command or runner stops with the reason: the
cached UUID differs from the hardware one, so a transient failure would look
like a cloned machine and rebind the ledger on each flip.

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
| `meta` | `schema_version`, `workspace`, `replica`, `stream`, `hardware`, `next_seq`, `next_ord`, `contacted` once the first discover cycle completed, and `policy`, the capture policy's fingerprint (M2 review) |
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

Version 2 (M2.1) adds:

| Table | Holds |
| --- | --- |
| `pending` | Problems the engine reports instead of failing, keyed by `(path, kind)` with a detail and `since`, the time the problem was first reported. See "Pending rows". |
| `applies` | The journal of in-flight file replacements, used by the guarded exchange of M2.4. Version 3 adds the step-2 fingerprint (`prior_size`, `prior_mtime_ns`, `prior_inode`, `prior_sha256`) |
| `documents` | Version 6 (M3.2): the journal of guarded document writes in flight: the path, the desired cells as JSON, the file's fingerprint before the write (`prior_size`, `prior_mtime_ns`, `prior_inode`, NULL when absent) and when it started. Version 7 (M3.2 review) adds what the adapter wrote (`written`, JSON) and the fingerprint right after (`after_size`, `after_mtime_ns`, `after_inode`), set once the adapter returns. See "Documents and adapters" |

Version 4 (M2 review) adds the indexes `entries_sha256` on `entries(sha256)`,
for re-staging a lost blob from a workspace file with that content, and
`own_segments_name` on `own_segments(name)`, for the publish pump's check of
which placed segments are durable.

Version 5 (M2 review) adds `dirty.mark`, indexed, and `meta.mark`, the newest
mark given: see the Resolve stage under "Pipeline".

Version 8 (M4.2) adds the runner's tables: `requests`, `attempts`, `status`,
`transfers` and `frontends`. See "Runner". Version 9 (M5.7) adds
`requests.counts`.

Version 10 (M5.8) adds `leases`: one row per protected `path` and `owner`
with its `created` time. See "Editor protection".

Version 11 (M6.2) adds `blobs.sha1`, each blob's SHA-1 taken during genesis,
and `legacy_objects` (`path`, `size`, `sha1`, `mod_time_ms`), the listing of
the legacy tree. Genesis drops both when it is done, so they exist only while
one runs. Its record stays in `meta`: `genesis` (`running`, `captured` or
`done`), `genesis_started`, `genesis_finished`, `genesis_listed`, and
`genesis_copied_hash`, `genesis_copied_time` and `genesis_uploaded`, each
`<objects> <bytes>`. `put_blob` keeps a recorded SHA-1. See "Genesis (M6.2)".

Version 12 (M6.3) adds the record of a join: `join_paths` (`path`, `found`:
`adopted`, `installed`, `published` or `differing`, and `newer`: `local` or
`remote` for a difference) and `join_rows` (the target key of each table row
only this replica held). `meta` holds `join` (`running`, `captured` or
`done`), `join_started` and `join_finished`. All of it stays once the join is
done. See "Join (M6.3)".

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
next outbox row. It refuses a revision by another replica, and one with a
mutation that does not observe every revision shown for its target.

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

A stream belongs to one ledger for its whole life. A revision holds at most
1,000 mutations and a segment at most 5,000; a larger publish is split on
revision boundaries into several segments. Publish order is blobs, then each
segment of the placement in sequence order, then one head after the last of
them, so a crash between steps leaves nothing visible that is incomplete.
Segment files are written and read one line at a time, so no stage holds a
whole segment in memory. The local staging directory mirrors `objects/`
exactly, so a batch upload maps one to one.

### Transport

Code: `crates/brain-sync/src/remote/`. The `Remote` trait has two
implementations that pass one shared contract,
`crates/brain-sync/tests/support/contract.rs`: `testing::MemoryRemote` and
`remote::daemon::RcloneDaemon`. `list`, `stat` and `delete` are direct calls,
for listings that stay small (`heads/` holds one key per stream). Every upload
and download is a job: starting it never waits for the transfer, and `job()`
polls it. So is a listing that grows with history: a stream's log
(`start_list_names`, M7.5) and the legacy tree (`start_list_legacy`, M6.2).
A job that ends on an immutable violation is reported as
`Err(RemoteError::Immutable)` on every poll after it ends.

**The daemon.** `RcloneDaemon::start` runs

```sh
rclone rcd --rc-addr unix://<socket> --rc-no-auth --rc-job-expire-duration 10m \
  --log-file <state_dir>/rcd.log --log-level NOTICE
```

with the remote's `RCLONE_CONFIG_*` variables added to its environment and
nowhere else: never in arguments, never in files. Its stdout and stderr go to
null. `start` waits up to 10 s until `core/pid` answers with its own child's
pid. Dropping the daemon sends its child `SIGTERM`, waits up to 3 s, then
kills and reaps the child and removes the socket directory. rclone cleans up
the same way as for `core/quit` (it removes partial files), without the 1.5 s
it sleeps after answering that call.

The socket is `<temp dir>/brain-rcd-<16 hex>/rcd.sock`, the hex being the start
of the SHA-256 of the absolute state directory, or the same under `/tmp` when
that path would pass 100 bytes (macOS allows 104). The directory is created
with mode 0700. An existing one with another owner or mode is refused. A
leftover socket in it is first sent `core/quit` (best effort), so a daemon
whose owner crashed is not orphaned; once that daemon has removed its socket,
or after 3 s, the socket is removed. rclone exits 1.5 s after `core/quit`, so
a start that replaces a stale daemon takes that much longer. A crashed
owner's daemon can also still be starting during that check and bind the
socket after it, so the new daemon cannot bind and exits, or another pid
answers. `start` then waits for that daemon to answer `core/quit`, lets it
remove its socket, and spawns again, at most three daemons in all. Code:
`crates/brain-sync/src/remote/daemon/socket.rs`.

The client speaks HTTP/1.0 over `std::os::unix::net::UnixStream`: one
`POST /<command>` with a JSON body per connection, then read to end of stream,
with 30 s read and write timeouts. The daemon answers with a `Content-Length`
and closes, so no chunked decoding is needed. `job/status` is read as a
stream, never whole (M7.5, `remote/daemon/status.rs`): the job's state is
taken and its output skipped, or, for a listing job's names, handed over one
`Path` at a time, so a finished listing of a long log is never held in
memory, neither as bytes nor as a JSON tree.

| Method | rc call | Parameters and replies |
| --- | --- | --- |
| `list` | `operations/list` | `fs`, `remote` the prefix, `opt: {filesOnly: true, showHash: true, hashTypes: ["sha1"]}`. One level. HTTP 404 `directory not found` is an empty list. Entries are sorted by key. |
| `stat` | `operations/stat` | Same `opt`. `{"item": null}` is `None`. |
| `delete` | `operations/deletefile` | HTTP 404 `object not found` is success |
| `start_put` | `operations/copyfile` | `srcFs` the file's directory, `srcRemote` its name, `dstFs`, `dstRemote`, `_async: true`. `Immutable` adds `_config: {Immutable: true, CheckSum: true, NoUpdateModTime: true}`. `Overwrite` adds `_config: {IgnoreTimes: true, NoCheckDest: true}` (M7.1: skips a redundant destination stat before an unconditional head overwrite). |
| `start_put_objects` | `operations/copyfile` (1 object) or `sync/copy` (2+) | A single object uses `operations/copyfile` on the cached `dstFs` with `dstRemote: "objects/<name>"`, avoiding a second backend instance (M7.1). Multiple objects use `sync/copy` with `srcFs` the staging objects directory, `dstFs` `<fs>/objects`, `_filter: {FilesFromRaw: ["<list file>"]}`, `_async: true`, and the immutable `_config`. With no names, an async `rc/noop` instead. |
| `start_get` | `operations/copyfile` | `srcFs` the remote, `dstFs` the destination's directory (created by rclone), `_async: true`, `_config: {IgnoreTimes: true, NoCheckDest: true}` |
| `start_get_objects` | `sync/copy` | `srcFs` `<fs>/objects`, `dstFs` the destination directory, the same list file as `start_put_objects`, `_async: true`, `_config: {NoTraverse: true}` (M8 fix: rclone fetches each listed name directly instead of listing `objects/` first). A listed name the remote lacks is skipped and the job still ends `Done` (checked on a local directory and a local crypt remote, rclone 1.76, and exercised on real B2 in M7.1). With no names, an async `rc/noop` instead. (M2 review) |
| `job` | `job/status`, then `core/stats` with `group: "job/<id>"` while it runs | `finished`, `success`, `error` (the status read as a stream, its output skipped); `bytes`, `totalBytes`. HTTP 500 `job not found` is `Failed("unknown job")`. A listing job (`start_list_names`) that failed with `directory not found` is `Done`: a missing prefix lists nothing. |
| `cancel` | `job/stop` | HTTP 500 `job not found` is `NotFound` |
| `generation` | `job/list` | `executeId`, which changes when the daemon restarts |
| `remote_counts` (M7.1) | local atomic counters | Cumulative remote calls (`list`, `stat`, `delete`, listing jobs, puts, gets, legacy calls) and downloads (`start_get`, `start_get_objects` object count, legacy gets, hashless verify downloads). Excludes local daemon calls (`job/status`, `core/stats`, `job/list`, `job/stop`, `rc/noop`, `operations/fsinfo`). |
| `start_list_names`, `listed_names` (M7.5) | `operations/list` with `_async: true`; then, once `job` reports it `Done`, `job/status` read as a stream | `fs`, `remote` the prefix, `opt: {filesOnly: true, noModTime: true, noMimeType: true}`: one level, names only, so no backend reads hashes or times for it. `listed_names` hands each `output.list[].Path` to its caller as it is read and holds none of them; a listing whose error says `directory not found` names nothing. A job because a stream's whole log can outlast one call's 30 s read timeout and its reply grows with the log. |
| `start_list_legacy`, `legacy_listing` (M6.2) | `operations/list` with `_async: true`; then, once `job` reports it `Done`, `job/status` | `fs` the legacy root, `opt` as `list` with `recurse: true`, and `_filter: {ExcludeRule: ["/<store prefix>/**"]}` when the store lies inside the legacy root, so its objects are never walked. A job, because rclone answers a listing only once it has walked the whole tree, which on a large bucket outlasts one call's 30 s read timeout. `legacy_listing` reads `output.list` from the finished job's status; a listing whose error says `directory not found` is empty. |
| `stat_legacy` (M6.2) | `operations/stat` | `fs` the legacy root, the same `opt` as `stat` |
| `start_copy_from_legacy` (M6.2) | `operations/copyfile` | `srcFs` the legacy root, `dstFs` the v2 root, `_async: true`, the immutable `_config`. Not verified on a remote without hashes: genesis copies only what it matched, and an object's key names its SHA-256. |
| `start_get_legacy`, `start_put_legacy` (M6.2) | `operations/copyfile` | Between the legacy root and a local file, `_async: true`, `_config: {IgnoreTimes: true}`. Only genesis writes the legacy tree, and only its workspace manifest. |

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
- With a `FilesFromRaw` list, `NoTraverse` makes a copy address each listed
  name directly, about one API call per name. Without it the copy lists the
  source directories first. B2 has no real directories, so listing a store's
  `objects/` scans every object in it: 10.1 s at 7,600 objects on the
  owner's bucket (timing measured on B2, 2026-12-06), against 0.09 s for one
  `objects/<aa>/` prefix.
  Every batch download paid that scan, whatever its size, until the M8 fix.
  The lookups are bounded by the batch, at most 500 names, instead of
  growing with the store. Pinned by
  `crates/brain-sync/tests/daemon_get_objects.rs`, which downloads from an
  `objects/` directory that cannot be listed.
- rclone reads a `FilesFromRaw` list file when it accepts the call, so the
  list file is removed as soon as the start returns. An empty `FilesFromRaw`
  array is no filter at all and would copy every staged file; it is never sent.
- `ModTime` is RFC 3339 with nanoseconds and the local offset. It is read to
  the millisecond.
- Every rc call, including `rc/noop` and `job/status`, gets a job id and is
  kept for the expiry duration.
- A crypt remote has no hashes (`operations/fsinfo` lists none), so
  `CheckSum` falls back to comparing sizes: different bytes of the same size
  at an immutable key end `Done` with nothing transferred. The daemon asks
  `operations/fsinfo` once. On a remote without hashes, an `Immutable`
  `start_put` of a key that is not an object's, whose job ends with zero
  `transfers` in its `core/stats` group, is not done yet: the daemon downloads
  the stored object into the state directory, compares it with the source byte
  for byte, and only then reports `Done`, or `Immutable` on a difference.
  `job()` reports `Running` meanwhile and keeps the verdict for later polls.
  Found on B2 in M1.8 and pinned by
  `remote_contract::daemon_on_a_local_crypt_directory`. Objects need no such
  check, through `start_put` or `start_put_objects` alike: an object's key is
  its content's SHA-256, so a put that finds it present ends `Done` with no
  download. Consequence: on a crypt remote a stored object of the same size but
  different bytes is not detected by a put. Rclone still refuses one of another
  size (`remote_contract::a_different_object_of_another_size_is_still_refused_on_crypt`),
  and a reader checks each download against its digest before it is staged
  (`materialize/fetch.rs`).
- Server-side bytes count in a job's `bytes` as well as in
  `serverSideCopyBytes`. A copy moved nothing through the daemon when the
  two are equal.

`tests/support/mod.rs` provides `local_daemon(remote_dir, state_dir)`, a daemon
whose fs is a plain directory path, `local_copying_daemon`, the same with
`:local,no_clone=true:` so a copy writes real bytes instead of a clone (M2.8),
and `local_crypt_daemon`, the same behind a crypt remote. All three return `None` and print the skip line when `rclone` is not on
`PATH`.

## Pipeline

Code: `crates/brain-sync/src/engine/` (the facade), `capture/`, `publish/`,
`discover/`, `resolve.rs` and `materialize/`. An `Engine` is opened with an
`EngineConfig`, a `Remote` and a `Clock`. Besides the workspace, root, state
and staging directories, hardware ID and actor, the config carries `excludes`
(rclone-style patterns), `max_size` (bytes, or none), `max_delete_percent`
(the delete guard's percentage, `DEFAULT_MAX_DELETE_PERCENT` = 50) and
`large_threshold` (bytes, `DEFAULT_LARGE_THRESHOLD` = 8 MiB; see
"Transfers") and `legacy_reuse` (M6.2: start a genesis, see "Genesis
(M6.2)"). `Engine::open` creates the local
directories below and refuses a staging directory on another device than the
workspace root. Table adapters join the signature in M3.

| Path | Holds |
| --- | --- |
| `<state_dir>/ledger.db` | The ledger |
| `<state_dir>/outgoing/` | `format.json`, segment and head files being uploaded |
| `<state_dir>/incoming/` | `format.json`, head and segment files being downloaded |
| `<staging_dir>/objects/<aa>/<hex>` | Staged blobs, mirroring the remote's `objects/`. Kept only while needed (below) |
| `<staging_dir>/incoming/` | Blobs being downloaded (`<hex>.part`), files being staged |
| `<staging_dir>/install/` | Files about to be installed, and after an exchange the file each one replaced, until the ledger commits |
| `<staging_dir>/displaced/` | Files a deletion moved aside, until the ledger commits |

**What staging keeps** (`src/staging.rs`, M2 review). A staged blob is a copy
kept only while an upload of a blob the remote lacks, or the install of a
winner, still needs it. Capture drops a copy it staged first for a file that
turned out unchanged (the value `disk` holds) or
adopted. Materialize drops a downloaded copy once it installed it and no other
plan of the pump writes it. The publish pump drops the copies of the blobs a
head made durable. The engine drops the rest when it opens (see "Crash
recovery"). A copy dropped too early is only fetched or staged again.

**One step.** `Engine::step(&Work)` runs the five stages in order and never
waits for a transfer: every upload and download is a remote job that a pump
starts on one step and harvests on a later one, in the transfer slots (see
"Transfers"). Each pump reads the ledger and its own jobs, commits what
finished jobs completed, then starts the next job when its slot is free. A
failed control job (`format.json`, a head or a segment), or a poll that fails
with an error other than `Unavailable`, is the step's error, and the work
starts again on a later step once a poll shows the job ended. A poll the
remote could not answer is asked again later, and the job keeps its slot (see
"A failed poll" under "Transfers"). A failed blob job is not an error: its
objects wait, then are tried again.

| Stage | Reads | Writes |
| --- | --- | --- |
| Capture | `Hints`: the hinted paths; a hinted directory is walked like the root, and a hinted directory or missing path also checks every file and document `disk` knows below it, so a removed or renamed directory's files are found deleted (M4.2). `Reconcile`: a walk of the root (see "Capture policy") plus every file the ledger thinks is on disk and every hint. `entries`, `disk`, candidates, `shown`. | Skipped paths: nothing. Unchanged stat: nothing, and nothing is read. Changed stat: clones the file into staging, hashes the clone while streaming, checks the read was stable, moves it to `objects/<aa>/<hex>` and records the blob. A value equal to `disk`: the entry only. A digest equal to the entry's is not enough (M3.5): a crash after a local revision and before its entries leaves the entry behind `disk`, so saving the entry's old bytes again is an edit. A value equal to the winner's: adoption (`disk`, `shown`, entry). Otherwise a mutation observing `shown`, with `at = clamp_at(mtime, newest shown at, now)`; a missing file is `Deleted` with `at = clamp_at(now, ...)`. A directory at the path, or a file where a parent directory should be, also means the file is gone. One revision per pass, cut at 1,000 mutations, plus one revision for each changed file over `large_threshold`, recorded with `record_local`, then the entries. A path it cannot read becomes a `pending` row and the pass goes on. A root it cannot list, and tombstones the delete guard holds, are recorded as below ("Tombstones and the delete guard"). `StepReport::hashed` counts the files read. |
| Publish | The outbox in `ord` order, `blobs`, `own_segments` | 1. Outbox blobs the remote lacks, in `ord` order: small ones in `start_put_objects` batches in the small upload slot, large ones one `start_put` at a time in the large upload slot; when a job is done, `remote = 1`. 2. Placement: every revision that is ready and not held (see "Transfers") gets the next sequence, in `ord` order, filling segments of at most 5,000 mutations cut on revision boundaries. Each segment's name is computed by hashing its lines without writing them, then every segment's `seq` and `segment` and `next_seq` are recorded in one transaction. 3. The first placed segment not yet in `own_segments` is written line by line from its outbox rows to `outgoing/` (same sequences, bytes and name on every rebuild) and put with `Immutable`; when done, `own_segments` gains it, its file is deleted, and the next one starts. 4. Once every segment of the placement is durable, the head (64 newest segments, `last_seq` the placement's last) is written to a temporary file, renamed over `outgoing/head.json` (never rewritten in place, so an upload still reading the previous file sends whole bytes), and put with `Overwrite`. 5. Head done: every placed revision up to its `last_seq` gets its stream and sequence and leaves the outbox, the head file is deleted, and their staged blobs that the remote holds are unlinked (`staged = 0`). A placement resumes after a restart at its first segment that is not durable. Before its first segment of a session the pump reads its own head; a head ahead of the ledger (its `last_seq` at least `next_seq`, or a segment it lists that `own_segments` lacks, looked up by name) moves the ledger to a new stream, keeping its replica, so no sequence is reused. A blob that is not staged is staged again from its workspace file when that file's entry still has the digest; otherwise its revision waits, and so does every later revision sharing a target with one that waits, counted in `StepReport::deferred`; the rest of the step runs. A lost blob stops counting once the remote holds it, however it got there (a blob job, a download of the same content, a repair): each pump forgets such blobs before placement, even while the upload scan rests (M7.6 B4; before, a blob the resting scan no longer looked at kept its revision counted after it was published, and the pass never settled). The count is the last placement's, so a step settles on it only while nothing that placement read has changed since: a lost blob that arrives later in the step, by a download of the same content, keeps the pass going until the next placement takes its revision (M7.6 B5). |
| Discover | `list("heads")`, `cursors` | One cycle at a time, one fetch at a time in the control download slot, stream after stream. Each other stream whose head `(mod_time_ms, size)` changed: get the head, pick the segments past the cursor from its list, get them, and insert each in sequence order with its cursor in one transaction, reading the file line by line. When the head's list does not reach back to the cursor (a new reader, or one more than 64 publishes behind), the stream is handed to a **catch-up** that lives beside the cycle, not in it (M7.6 B9, `discover/catch_up.rs`): the head is not consumed and no row is written. The catch-up lists the stream's log by name with `start_list_names("logs/<stream>")`, a job in the listing slot (M7.5, final review I4; before, one direct `list` call held the step for the whole listing), taking its first-come turn there with a genesis and repair, and leaving the queue when it is dropped (M7.6 B11, see "Listing turns" under Transfers). No step waits for it. Its names are read back one at a time, and only those of segments that end past the cursor and start by the head's `last_seq` are kept, and at most `CATCH_UP_WINDOW` (50,000) of them, the smallest by sequence, so memory is bounded (about 8 MB per lagging stream) whatever the gap or the history (M7.6 B10; before, every name past the cursor was kept, about 100 MB per million segments). A window that had to drop names applies every kept segment but its last; the head read that follows hands the stream over again from the new cursor, so a gap of `G` segments takes about `G / 49,999` listings, each as long as a full listing of the log. A gap or an overlap far past the cursor no longer refuses the whole stream at once: the valid prefix before it is applied first, then the stream stops at the defect with the same row. When the listing ends, the segments it picked (the whole gap, or a window's front of it) are kept in memory and the engine starts a cycle on the next step, without waiting for a poll (plan D8: unless listing `heads/` failed at a cycle's start and the failed-transfer retry delay of the key `heads/`, 1 s doubling to 60 s, has not passed, so a failing `heads/` is not listed on every step; only a failed `heads/` listing sets that delay, never a ledger error, and a cycle a poll or a request asks for does not wait): the stream joins it with its listed segments instead of its head, then its head is fetched again with the new cursor, and either feeds the rest or hands the stream over again. After first contact a cycle applies at most `CATCH_UP_SLICE` (16) of a catch-up's segments, taken from the front; the engine starts the next slice's cycle on the next step, so a long catch-up never keeps one cycle running for hours, and the other streams' heads are read between slices. A slice that fails or cannot be read drops its catch-up: the head, still unconsumed, hands the stream over again from the durable cursor on the next cycle a poll or a request starts. A slice whose segment fails is reported as a stream its cycle stopped, and the stream then waits like a failed catch-up listing before it is handed over again, so a segment that keeps failing does not list the whole log again on every poll (M7.6 slice review A1). A cycle the engine starts by itself for a slice is never `checked` (see "Checked"), so the runner's polls keep their cadence during a catch-up and retry parked blobs (slice review I1). Before first contact a catch-up's segments are applied whole. While a catch-up exists the pass does not settle, with one exception after first contact: while the last cycle start failed to list `heads/` (the network or the key is gone), a ready catch-up does not hold the pass, which settles with that `discover_error`; the catch-up is kept and the next cycle that lists `heads/` applies it (whole-spec review I-B; before, a pass offline between two slices never settled). After first contact a handed-over stream does not keep its cycle open: the cycle completes, polls and requests start new cycles that discover the other streams' changes, and they skip a stream whose catch-up is still queued or listing. Before first contact the cycle waits for every handed-over stream (C16) and applies its segments in the same cycle once the listing ends. A listing that fails, or whose names cannot be read, waits a failed transfer's retry delay (1 s, doubling to 60 s, on the engine's clock); a lost one runs again at once. Before first contact each failure is the step's error, once, and the catch-up waits to list again. After it the catch-up is dropped and the failure is reported once, with the end of a cycle, never in the middle of one (M7.6 review I1, `discover/failures.rs`): the running cycle carries it, or, when none runs, the engine starts one for it on the next step, whose `heads/` listing carries it if it fails. So a `discover_error` still means a cycle ended without consuming every stream (see "A failed discover"), and a cycle that carries a failed catch-up never reports `checked`. The failures of several streams are all reported, apart from the streams the cycle itself stopped. The head stays unconsumed, so a later cycle hands the stream over again, but only once the stream has waited after its failure: 5 s after its first failure, doubling to 300 s (the poll's own backoff, on the engine's clock). A cycle that reads its head meanwhile stops it as a failed stream, so no `checked` resets the runner's poll backoff while it waits, and a listing that keeps failing runs about as rarely as it did inside the cycle (M7.5); a cycle the engine started by itself for a slice skips the stream instead, since it is never `checked` and failing it would only report the same failure again on every slice (whole-spec review minor 2). A catch-up, or a slice, that finds the stream unreadable makes it wait the same way, 5 s doubling to 300 s, but its `unreadable_revision` row is the report, so no `discover_error` comes of it: a cycle that reads the head meanwhile marks the stream unreadable again, completes, and does not list the log, so a log with a hole is listed at most every 300 s instead of on every cycle (whole-spec review I-A). A slice inserted in full, a consumed head, or a stream gone from `heads/` forgets its failures; a listing that ends does not (M7.6 slice review A1). Waiting for the listing slot is never an error. A segment is inserted as soon as it and every segment before it are downloaded, so a failed download leaves the earlier segments committed and the cursor at the last of them. When every changed head is consumed, its `(mod_time_ms, size)` is stored and the stream's `unreadable_revision` row is cleared. A line of a target or value kind this engine does not know (`Unsupported`, an authentic revision) is an `unreadable_revision` row at `<stream>:<seq>` in the segment's transaction, and the cursor moves past it (C11). A line that is `Malformed` or `Mismatch`, a gap or a short segment, a head that does not parse, names another stream or has a `last_seq` below the cursor, or segments that do not cover the gap, or two segments that overlap past the cursor (two placements of one sequence, the last segment included, M7.5 review F2; neither is chosen), stop that stream for the cycle: the segment's transaction keeps nothing, the stream gets an `unreadable_revision` row at `<stream>`, its head is not marked consumed, so the next cycle reads it again, and the other streams proceed. Such a stream does not keep the cycle from completing, so first contact never waits on it. A catch-up whose listed segments do not cover the gap writes that row when its listing ends and is dropped; one whose stream is no longer under `heads/` is dropped when the next cycle starts. A failed job stops its stream too and is the step's error once the others finish. |
| Resolve | `dirty` file targets marked since resolve last looked, candidates, `disk` | Each insertion that makes a target dirty gives it a newer mark (`dirty.mark`, from `meta.mark`), and each step resolves only the targets marked since the last, so its cost follows what changed (M2 review); a plan is resolved again right before it is fetched or installed. A target the policy skips (its path, a winner over `max_size`, or a file on disk over it) is made clean without writing. Winner's value already on disk: `shown` gains every candidate with that value and the target is clean. A path with no disk value holds `Deleted` only while nothing is there; a file found there is left for capture to record as a concurrent edit, so a joiner's copy of a remotely deleted file never claims to have seen the deletion. Otherwise a plan for materialize. Other target kinds wait for M3. |
| Materialize | The plans, `entries`, `blobs` | A step looks only at plans that can move: those whose download arrived, those that fit a free download slot, and at most 1,000 others (new, hinted back to capture, or blocked by a `pending` row), round-robin; the plans it installs go in one group (see "Installing a file"). 1. Revalidate, looking at each ancestor without following a link: a regular file whose `lstat` no longer matches its entry (or that exists with no entry) is hinted for capture and skipped, so nothing local is overwritten and an identical local file is adopted, not downloaded; when capture already reports that file unreadable or unsupported it is left alone, not hinted. A directory, link or special file in the way, a file where a parent directory must go, or a name in any directory on the path's way that differs only by case from the path's own component there (every ancestor, not only the file name: final review I6, so `Projects/a.md` never lands in or reads a local `projects/`) is an `unsupported` row, and nothing is hinted to capture; for a deletion, a directory or a blocked path counts as absent. The target stays dirty and is retried within the step's budget. 2. A blob that is not staged is fetched lazily, only for a winner that must be written. Before first contact no download starts while a discover cycle runs, since the cycle may supersede the winner, so a joining replica never downloads a superseded version. After first contact nothing in discover holds a download (M7.6 B12; before, a cycle that fetched a head or a segment held every download for its whole length). Within one step discover still runs before resolve and materialize, so a segment inserted in that step is resolved before any download starts; a version a later segment supersedes may already be downloading or installed, which costs bandwidth and an extra install, never correctness: winners are decided by observation, and an edit made on top of the intermediate install is resolved newest-wins with the loser restorable, like an edit made between two polls. A small blob goes in a `start_get_objects` batch of at most 500 blobs or 16 MiB to `<staging>/incoming/objects/` in the small download slot, a large one to `<hex>.part` in the large slot, one at a time; each is verified by SHA-256 and staged. A blob a batch did not deliver is parked when `stat` says the remote lacks it, and otherwise waits like a failed download. A download that does not match is deleted and waits like a failed one (1 s, doubling to 60 s, per object) before it is tried again; meanwhile the other plans proceed. A blob spoiled three times in a row, or a failed download whose object `stat` says is absent, is parked: every plan that needs it gets a `missing_object` row and does not count as waiting, until the next discover cycle that a poll or a request starts tries it again (a cycle that only applies a catch-up's next slice does not, so a long catch-up does not `stat` parked blobs every few seconds; M7.6 B9). 3. Install by guarded exchange (see "Installing a file"). A `Deleted` winner with no file there only updates the ledger. A failed install is an `unreadable` row and the other plans go on; the target stays dirty. The installed paths go to `StepReport::applied` and to the `on_applied` callback, once per step. A step that settled then calls the `on_settled` callback (M5.6), after its `on_applied`, so Brain's applied-path hooks run once per pass. |

**Store check.** Before the first publish or discover of a session, the
engine stats `format.json`. Absent: it writes one with an `Immutable` put (and
reads the other replica's when that put loses a race). Present: it fetches it
and requires `protocol` 2, this workspace, and an empty `required` list. A
mismatch is an error on every later step of the session: publish, discover and
materialize stop and no local file is touched.

**First contact (C16).** Until the first discover cycle of a ledger's life
completes, capture does not run, and asking for capture asks for that cycle.
The ledger records it as `meta.contacted`. A joining replica therefore sees the
remote winners before it looks at its own files and adopts identical ones.

**Requests are remembered.** A reconcile or discover asked for while it cannot
run yet (the store check is still in flight, or first contact has not
happened) runs on a later step. Hints from `Engine::hint` and from
materialize's revalidation wait for the next step that captures.

**Checked.** `StepReport::checked` is true in the step a discover cycle
completed (M4.2): the runner times its polls by it and records `last_check`.
After first contact a cycle completes even while a stream it handed to a catch-up is still being listed (M7.6 B9). After first contact only a cycle that a poll or a request asked for (`Work::discover`) is `checked`: one the engine starts by itself to apply a catch-up's next slice, or to report a failed catch-up, is not, so the runner does not take it for a poll and keeps polling on its usual cadence during a catch-up (M7.6 slice review I1; before, every slice's cycle pushed the next poll back, and a parked blob waited for the whole catch-up).

**Settled.** A step reports `settled` when, for the work it was asked for, no
store check, reconcile, hint, outbox revision, discover cycle, catch-up or download is
left, and no plan waits for a download. `run_until_settled` steps until then, sleeping 5 ms between steps, and
returns an error when the timeout passes. It passes discover and a reconcile
capture on the first pass only and hint captures after that; its report sums
the steps. Revisions counted in `deferred` do not keep a step from settling.

### Transfers

Code: `crates/brain-sync/src/transfer/`, used by every pump. Design D11.

Transfers run in six slots, one job each: control, small and large, for
uploads and for downloads, plus a listing slot.

| Slot | Carries |
| --- | --- |
| Control | `format.json`, heads and segments |
| Small | Blobs of at most `large_threshold` bytes, in batches of at most 500 blobs or 16 MiB (a single bigger blob goes alone): uploads with `start_put_objects`, downloads with `start_get_objects` (M2 review; before, each download was one `start_get`). |
| Large | Blobs over `large_threshold`, one `start_put` or `start_get` each |
| Listing | A genesis's listing of the legacy tree (M6.2), a catch-up's listing of a stream's log (M7.5, M7.6 B9) and repair's listing of each stream's log (M7.6 B11), one at a time in first-come turns, apart from the control slot so fetches go on meanwhile |

A multi-gigabyte transfer therefore never delays a note: small blobs, heads
and segments keep moving in their own slots.

**Listing turns** (M7.6 B11). The listing slot has three users, so they take
it in first-come turns (`Transfers::queue`, `turn`, `leave`,
`transfer/turns.rs`). A waiter asks on every step it wants the slot and keeps
its place while it asks; one whose retry delay has not passed is skipped, not
waited for; one that did not ask during a whole step leaves the queue;
starting a job leaves it. The step's pump order (publish, discover, repair)
would otherwise let a chain of catch-up windows take the slot each time it
frees and starve a repair. Before first contact only a catch-up can want the
slot.

The control download slot serves the store check, the publisher's check of
its own head, and discover. Discover fetches one head or segment after
another; when the publisher waits for the slot, discover lets it go first
once its current fetch ends, so a publish never waits for a whole discover
cycle. Such a claim lasts one step: a pump that still waits asks again.

**The upload scan.** Finding blobs to upload costs what it starts, not the
size of the outbox. The scan resumes where the last one stopped, reads one
outbox revision at a time, and examines at most 1,000 blobs per step. Once it
has gone all the way round without starting anything, it rests until a blob
job ends, a local revision is recorded, or a skipped blob's retry time
comes; a new round begins at the start of the revision the scan is in.

**Large files.** Capture records each changed file over `large_threshold` as a
revision of its own, so a long upload holds back nothing but later revisions
of that file.

**Changes that must wait** (M2 review). A change to a target that an unplaced
outbox revision changes waits for that revision anyway. Capture therefore
groups a pass's small changes by the set of unplaced revisions their target
waits for, and records each group as its own revisions (cut at 1,000
mutations). Renaming or deleting a file while its large upload runs, in the
same pass as an unrelated edit, leaves the edit free to publish: only the
deletion waits for the upload.

**Placement.** An outbox revision is *ready* when all its blobs are remote. It
is *held* while an earlier outbox revision (lower `ord`) that shares a target
with it has not been placed. Each placement takes every ready revision that
is not held, in `ord` order, and gives them the next sequences, contiguous
from `next_seq`; the ledger refuses a placement that skips or reuses one.
Sequences therefore follow publish order, not capture order. A new placement
starts only when the previous one's head is durable.

A placement reads every outbox revision, so it runs again only once something
it reads has changed since the last one (M7.6 B5; before, it ran on every step
that nothing was placed, so a long upload decoded the whole outbox each step):
a local revision was recorded (`next_ord`), the ledger moved to a new stream,
a recorded blob turned remote by any route (an upload, a repair, a download of
the same content; the ledger counts these in memory), or a blob became lost or
stopped being lost. The first placement of a session always runs.

**Polling.** A running job is polled at the next step, then at doubling
intervals, since every poll of the daemon leaves a job entry behind for ten
minutes. Control and small slots (`ControlUp`, `ControlDown`, `SmallUp`,
`SmallDown`) poll at 25 ms doubling to 100 ms so short control puts and small
edits settle without polling lag (M7.1); large and listing slots (`LargeUp`,
`LargeDown`, `Listing`) double from 50 ms to 1 s. `StepReport::transfers` lists each running job with
its direction, label (the workspace path, `<n> files` for a batch, or the
store key of a control object), bytes and total; `in_flight` counts them.
The test hook `Hooks::unpaced_polls` (M3.5) polls every running job on every
step instead, so a seeded simulation does not depend on wall-clock time.

**Generation.** Each job records the remote's generation when it starts, read
at most once per step. When a poll is due, the engine reads it again and
forgets every job started under another generation, so a job started just
after a restart is kept. Each pump then starts what is still needed: a lost segment or head is put again
with the same bytes, a lost blob is uploaded or downloaded again.

**A failed poll** (final review B8). A job leaves its slot only once a poll
shows it ended, so the work that replaces it never overlaps it. Before, any
failed poll freed the slot with the rclone job still running: an old head
upload could then finish after the next one and put the head back to an older
`last_seq`.

| `job()` answers | The job | The slot | The pump sees |
| --- | --- | --- | --- |
| `Unavailable` (the daemon did not answer in time) | May still run | Kept; polled again at the slot's next interval | `Running` |
| `Immutable` | Ended on the violation (contract 5.6) | Free | `Failed` |
| Another error (`Other`, `NotFound`) | Unknown | Held. The engine tells the job to stop with `cancel` (`job/stop`), asking again while the remote does not take it. rclone's `job/stop` only asks: the job ends when rclone notices, and its upload may land meanwhile. So the engine then polls the job, and frees the slot once `job()` reports it ended (`Done`, `Failed`, including an unknown job, `Immutable` or `NotFound`), or once `cancel` says the daemon does not know it. Each try waits for the slot's next interval and runs at the start of a step, without failing it | `Failed`, at once, as before |

A job told to stop that ends `Done` landed before its slot was free, so
before the work that replaces it started. No pump polls a job that is being
stopped, and no step waits for a stop. A
daemon that cannot be reached fails the generation read at the start of the
step, so a held slot never hides an unreachable remote; a restarted daemon
changes the generation, which forgets the job and frees its slot. Pumps
already find a busy slot at times, so each one that saw `Failed` starts its
work again once the slot is free: the publisher puts the head or segment
again, and the other pumps retry as they do after a failed job. The in-memory
remote models this with `fail_polls`, `fail_cancels`, `delay_stops` and
`end_stops` (a stop that only asks, as `job/stop` does), and `run_jobs` (a
daemon finishes its jobs whether anyone polls them or not), in
`tests/transfer_jobs.rs`.

**Retries.** A failed blob job is not an error. Each of its objects waits 1 s
on the engine's clock, then 2 s, doubling to at most 60 s after each further
failure, and the other objects proceed meanwhile. A blob that moves clears its
count. While a blob waits, its revision is not published and the step is not
settled. A transfer that cannot even start (the remote call fails) is the
step's error, and the upload scan looks at that blob again on the next step
(M4.2: before, it moved past it and rested until the next local edit). A
listing in the listing slot (the legacy tree, a stream's log) waits the same
delays after it fails or cannot start. A legacy listing's failure is never
an error; a stream's log listing that fails is the step's error before first
contact and a discover error after it (see Discover); a repair listing that
fails is the step's error, once per failure (see Repair).

**Shutdown.** `Engine::shutdown` cancels every running job, best effort. A
later step starts what is still needed again.

### Installing a file

Code: `crates/brain-sync/src/materialize/{install,settle,exchange,recover}.rs`, the
journal in `ledger/applies.rs`, step 6 in `capture/displaced.rs`. Nothing is
ever renamed over a file: every move is a `rustix::fs::renameat_with` with
`EXCHANGE` or `NOREPLACE`, between directories opened without following a
link below the root (missing parents are created on the way).

For a `File` target whose winner differs from `disk`:

1. **Protected.** A path with a live lease (see [Editor protection](#editor-protection))
   gets a `protected` row and is left alone. A document is checked the same
   way before its adapter writes.
2. **Revalidate.** The path's `lstat` must match its entry, or the path must
   be absent when it has none (see the Materialize row above). Otherwise it is
   hinted and capture goes first.
3. **Prepare.** The staged blob is cloned to `<staging>/install/<uuid>`, given
   the modification time `mtime_ms`, and made durable (below). Missing parent
   directories of an absent target are created now, and made durable with it.
   Its stat is the entry the path gets. A deletion has no install file.
4. **Journal.** An `applies` row is committed: the path, the revision, the
   install path, the install file's inode, state `prepared`, and the path's
   entry as step 2 found it (its fingerprint; none when the path was absent).
   A deletion records `<staging>/displaced/<uuid>` and the target's inode,
   state `removing`.
5. **Swap.** A present target is exchanged with the install file
   (`EXCHANGE`). An absent one receives it with `NOREPLACE`. A deletion moves
   the target to its displaced path with `NOREPLACE`. `NOTSUP`, `OPNOTSUPP`,
   `NOSYS`, `INVAL` or `XDEV` mean the filesystem cannot do it: the path gets
   a `no_exchange` row, the install file and the journal row are removed, and
   the target keeps its bytes. `EXIST` (a file appeared) or `NOENT` (it
   vanished) hints the path and cleans up the same way. Any other error cleans
   up and is an `unreadable` row.
6. **Check what was displaced.** The file the swap moved out (now at the
   install or displaced path) is compared with the journaled step-2
   fingerprint by size, mtime and inode, never with the `entries` row of the
   moment, which a capture may have changed since. When it differs, an editor wrote between steps 2 and 5: it is staged
   as a blob and becomes a local revision observing `shown`, with `at` from
   its modification time. Both versions are then candidates, and the newer
   one wins. A directory or link swapped out this way is put back where it
   was and the install is abandoned.
7. **Commit.** The target's parent directory and the staging directory are
   made durable (below). One transaction records the displaced edit (if any), the entry,
   `disk` the winner's value, `shown` every candidate except the displaced
   edit, deletes the journal row, and makes the target clean, or leaves it
   dirty when an edit was displaced so resolve installs the newer version.
   Then the displaced file is unlinked, a deletion's empty parent directories
   are removed up to the root, and the path counts as applied.

**Durability, per group** (M2 review). A pump installs the plans it found
ready as one group, step by step: every install file is prepared, then every
row journaled, then every swap made, then every displaced file checked, then
every row committed. On macOS `sync_all` is `F_FULLFSYNC`: `fsync` and then a
flush of the drive's whole write cache, about 7 ms each on an M4 Max, and an
install used three. Now each install file, each new directory's parent, each
swapped target's parent and each staging directory is sent to the drive with
a plain `fsync`, and the drive is flushed once (`F_FULLFSYNC` through
`brain_sync::durable::flush_drive`) after step 3 for the whole group, before any
journal row or swap, and once before the first commit of step 7. Each
install therefore sees the same order of durable writes as before: its data
and directories are durable before its swap, and its swap is durable before
its ledger commit. Only the number of drive flushes changes, from three per
file to two per group. Recovery settles one row at a time the same way. On
other systems `fsync` is already durable and the drive flush is one more
`fsync`.

**Recovery.** When the engine opens, and at the start of a step that finds
rows a failed step left (before capture looks at their paths), each
`applies` row is resolved from what its install path holds. Only the
engine's own rename puts anything there, and only the swap takes the
prepared file away:

| Found | Action |
| --- | --- |
| `prepared`: the install path holds the recorded inode. `removing`: the displaced path is empty. | The swap did not happen. Remove the install file and the row. The target is still dirty and is retried. |
| Anything else | The swap happened. Run steps 6 and 7, judging the displaced file (if any) by the journaled fingerprint. The entry is rebuilt from the revision's size and mtime and the recorded inode; if the target changed after the swap, the entry no longer matches and capture records the change as an edit made after the install. |

A row whose recovery fails stays, and its path gets an `unreadable` row. At
open, files in `install/` and `displaced/` that no row names are left over
from a crash before step 4 or after step 7. They are moved to
`<staging_dir>/quarantine/` as `<ms>-<name>` and never deleted (final review
I3): a file there may be a displaced version the user saved, whose row a
lost commit took. The folder is made when first needed and is safe to empty
by hand.

### Capture policy

Code: `crates/brain-sync/src/capture/{policy,glob,path,scan,stage}.rs`.

**The walk** uses `read_dir` and `DirEntry::file_type`, never follows a
symbolic link and never leaves the root. A hinted path, or a file the ledger
thinks is on disk that the walk did not find, is looked at by `lstat`ing each
ancestor first, so a link in the middle of a path is never followed either.

**Skipped paths**, in this order: the staging directory and anything in it, or
a component starting with `.brain-`; a path an exclude matches; a file larger
than `max_size`. A skipped path is never captured, never tombstoned and never
installed over. A file the ledger knows that becomes skipped stays in `disk`
and produces no mutation, so excluding a file is not a deletion. Resolve
clears a skipped target's dirty mark without writing. The ledger keeps a
fingerprint of the policy (`excludes`, `max_size`, the staging directory) in
`meta.policy`; when the engine opens with a different one, every target with a
candidate is dirty again in one transaction, so a file that stops being
skipped is installed (M2 review). `SkipRules::new(&config).skips(path,
is_directory)` (M5.1) answers the same first two questions for a caller
outside capture, such as Brain's watcher dropping hints.

**Exclude patterns** (rclone style, matched by hand in `glob.rs`):

| Syntax | Matches |
| --- | --- |
| leading `/` | Anchored at the root. Without it the pattern matches at any depth. |
| trailing `/` or `/**` | A directory and everything in it |
| `**/` | Zero or more directories |
| `**` | Any characters |
| `*` | Any characters except `/` |
| `?` | One character except `/` |
| `{a,b}` | Either alternative. Not nested. |
| `[...]` | One character of the class; `!` or `^` first negates, `a-z` is a range |

A pattern that matches an ancestor directory matches everything below it. A
pattern that does not compile (an unclosed `{` or `[`, a `\` escape, a `/`
inside `[]`) excludes nothing and is reported once, as an `unsupported` row for
the path `.`, when the engine opens.

**Stable read.** The `lstat` taken before the clone and the one taken after
the hash must agree on device, inode, size, modification time and change
time, and the clone must hold the whole size. Otherwise the clone is
discarded, the path is reported `changing` and hinted again, so the next step
reads it once more.

**Case collisions.** Two names in one directory that are equal under
`to_lowercase` are both `unsupported` and nothing at or below them is captured.
Before installing, materialize lists the target's directory (once per step)
and refuses a target whose directory holds a different name equal to it under
`to_lowercase`.

### Tombstones and the delete guard

Code: `crates/brain-sync/src/capture/tombstone.rs`. Design 4.5, "Unknown is not
empty".

- **A root capture cannot list** (missing, not a directory, unreadable) emits
  nothing: no tombstone and no other mutation. The pass records one
  `unreadable` row for `.` and ends, and the step goes on. A reconcile finds
  this through its walk; a hinted pass lists the root first. The row clears on
  the next pass that lists the root.
- **Entities.** An entity is a `File` target or a `Row` target (M3.2).
  `live` is the number of files whose `disk` value is not `Deleted` plus the
  rows whose `disk` value is `Present`, counted only when the pass would
  record more than ten tombstones. `deletes` is the number of file and row
  tombstones the pass would record; field and `Meta` deletions are not
  counted and never held.
- **The guard.** The pass records its tombstones when `deletes <= 10`, or
  `deletes * 100 <= live * max_delete_percent`, or `Work::confirm_deletes` is
  set. Otherwise it records none of them, still records every other mutation,
  and writes one `delete_guard` row for `.` whose detail is the count. The
  held paths keep their entries and `disk` values, so the next reconcile finds
  them again. A document with a held row tombstone keeps its old entry for
  the same reason.
- **Clearing.** A reconcile pass that holds nothing back (it recorded the
  tombstones, or found nothing to delete) clears the row. A hinted pass sees
  only its hints, so it can set the row but never clears it.
- **While the row is open** every local absence capture has not recorded is
  held with the others (M2 review). A hinted pass does not tombstone an
  absent path, since it sees too few paths to judge a mass deletion; the next
  reconcile counts it, or a confirmed step records it. Materialize does not
  send an absent path with an entry back to capture either: the winner is
  newer than that unconfirmed absence, so a remote edit re-creates the file
  and a remote deletion is recorded as agreeing with it. Without this, a
  hinted pass recorded the held deletion with `at` set to the detection time,
  which beat any older edit made elsewhere and deleted it everywhere. A
  hinted pass holds a document's row tombstones the same way, and a guarded
  document write that would record a row tombstone the guard holds is not
  made (see "Documents and adapters").
- **Exempt.** A path the policy skips, and a missing file whose last known
  `disk` value is larger than `max_size`, is never tombstoned.

### Pending rows

Code: `crates/brain-sync/src/ledger/pending.rs`. `Engine::pending()` lists
every row, by path and kind, for status. A path is workspace-relative, `.` for
the workspace as a whole, or `<stream>:<seq>` for a revision (M2.6). A row
that is reported again keeps its `since`.

| Kind | Reported by | When | Cleared |
| --- | --- | --- | --- |
| `unreadable` | Capture, materialize | Listing a directory, `lstat`, opening or reading a file failed; an install, or the recovery of an interrupted one, failed | Capture reads the path cleanly, or materialize installs it |
| `changing` | Capture | The file changed while it was read | The next clean capture of the path |
| `unsupported` | Capture, materialize, open | A symbolic link or special file at the path or an ancestor, a name that is not UTF-8, a name that differs from another only by case, something in a winner's way; for `.`, refused exclude patterns | As `unreadable`; `.` when the engine opens with valid patterns |
| `invalid_table` | Capture, materialize | A document's adapter says the file does not parse, or a required table is missing (M3.2). The document is never written while the row is open | Capture reads the document cleanly |
| `missing_object` | Materialize | The winner's blob is absent from the remote, or three downloads in a row did not match its digest; tried again on each discover cycle | Materialize installs the path, or resolve settles it without an install |
| `unreadable_revision` | Discover | At `<stream>:<seq>`: a revision of a target or value kind this engine does not know; the cursor moved past it. At `<stream>`: a segment line that is `Malformed` or `Mismatch`, a gap, or a head that does not parse or went back; the stream stops for the cycle | `<stream>`: a cycle that consumes the stream. `<stream>:<seq>`: never, today |
| `no_exchange` | Materialize | The filesystem cannot swap or create without replacing atomically, so the file was not installed | As `missing_object` |
| `protected` | Materialize | A live lease protects the path (M5.8) | As `missing_object`, or the lease check when the lease ends |
| `delete_guard` | Capture | For `.`: a pass held back its tombstones; the detail is how many | A reconcile pass that holds nothing back |

For `.`, `unreadable` means the root could not be listed; it clears on the next
pass that lists it.

**Settled without an install** (M2 review): when resolve finds the winner
already on disk, or no winner, it clears the path's `missing_object`,
`no_exchange` and `protected` rows, which only an install would otherwise
clear. When the path is now skipped it clears its capture rows too, since
capture never looks at it again. An `unreadable` row an install wrote is a
capture kind, so the next reconcile settles it.

A reconcile pass replaces every capture-kind row except `.`'s with what it
found; a hinted pass clears the rows of the paths it found clean. Problems
never stop a step or keep `run_until_settled` from settling: a target with a
row stays dirty and is retried cheaply on each step, and a stream with a row
is read again on each discover cycle. `invalid_table` is a capture kind, so a
reconcile replaces it like the others.

### Crash recovery

Design 4.11: a crash at any point loses nothing and repeats nothing. What a
step has committed to the ledger is the truth; everything else is redone.

When the engine opens it first recovers the apply journal (see "Installing a
file") and the document journal (see "Documents and adapters"), then clears what a dead process left (`src/engine/sweep.rs`):

- Every file in `<state>/outgoing/`, `<state>/incoming/` and
  `<staging>/incoming/`. No ledger row refers to them: a placed segment is
  rebuilt from its outbox rows, a head is written again, and a download
  starts again.
- Files in `<staging>/install/` and `<staging>/displaced/` that no `applies`
  row names.
- A staged blob in `<staging>/objects/` that nothing needs (M2 review): it
  has no `blobs` row, or the winner of no dirty target writes it and no
  outbox revision both refers to it and lacks it on the remote. Its row is
  set to `staged = 0`. A needed copy is kept, and marked `staged = 1` if a
  crash came before its row was written. A `blobs` row with `staged = 1`
  whose file is gone is set to `staged = 0`; capture, or the publish pump
  from the workspace file, stages it again when a revision still needs it.

A killed runner leaves its rclone daemon running. The next `RcloneDaemon::start`
on the same state directory finds it answering on the socket and quits it
before starting fresh (see "Transport").

**Test hooks.** `testing::Hooks::crash_at` makes a step return
`Err(testing::Crashed)` the first time it reaches a `CrashPoint`, with no
cleanup. A point after a transfer is reached when the job is done and before
the ledger records it.

| Point | Where |
| --- | --- |
| `AfterStage` | Capture: a blob is staged, its `blobs` row is not written |
| `AfterLocalRevision` | Capture: a local revision is recorded, its paths' index entries are not |
| `AfterBlobPut` | Publish: a blob upload is done, not marked remote |
| `AfterPlace` | Publish: outbox revisions are placed, no segment is written |
| `AfterSegmentPut` | Publish: a segment upload is done, not in `own_segments` |
| `AfterHeadPut` | Publish: the head upload is done, the outbox is not completed |
| `AfterSegmentInsert` | Discover: a segment and its cursor are committed, its file is still in `incoming/` |
| `AfterBlobGet` | Materialize: a download is done, not verified or staged |
| `AfterApplyJournal`, `AfterSwap`, `AfterApplyCommit` | Install, see "Installing a file" |
| `AfterTableWrite` | Document write: the adapter wrote the file, the ledger does not know it yet. Not in `CrashPoint::ALL`, which lists the points a file meets; `tests/tables.rs` covers it |

`tests/recovery.rs` crashes at every point (`CrashPoint::ALL`), reopens and
settles both replicas: the trees agree, every stream's sequences run from 1
with no gap or repeat, no revision is published twice, and the transient
directories are empty. It also kills the `engine` example process at random
times through the real daemon.

**The `engine` example.** `crates/brain-sync/examples/engine.rs` runs one
engine on a local-directory remote through the daemon:

```sh
engine <root> <state_dir> <staging_dir> <remote_dir> [--once]
```

`<remote_dir>` may instead be an rclone connection string starting with `:`,
such as `:local,no_clone=true:/abs/dir`, used as the daemon's fs as given (the
scale harness, M2.8).

It loops `step` with all work and prints one line per step that did
something. With `--once` it exits when settled (or fails after two minutes).
Without it, once settled it waits 100 ms, doubling to 1 s, and reconciles and
discovers again; a failed step is reported and retried after the same
backoff. Every run uses one fixed workspace id and takes its hardware id from
the state directory. Run it with a scratch `HOME`, as for the binary:

```sh
cargo build -p brain-sync --example engine
SCRATCH="$(mktemp -d)" && mkdir "$SCRATCH/root"
HOME="$SCRATCH" XDG_CONFIG_HOME="$SCRATCH/config" \
  target/debug/examples/engine "$SCRATCH/root" "$SCRATCH/state" \
  "$SCRATCH/staging" "$SCRATCH/remote" --once
```

The recovery test builds the example itself, with the cargo that built the
tests, so `cargo test --profile fast-test -p brain-sync --test recovery` works alone.

## Documents and adapters

Code: `crates/brain-sync/src/table.rs` (contract and pure rules),
`src/capture/document.rs`, `src/materialize/document/`, `src/ledger/documents.rs`.
Plan unit M3.2, contracts 5.3 and 5.9, design 4.2 and 4.6.

**Claims.** `Engine::open` takes `Vec<Box<dyn TableAdapter>>`. A path an
adapter claims is a document: it is never a `File` target and no blob of it
is uploaded. Claims are tested before excludes and size limits, so an
exclude or `max_size` never hides a claimed file. The reconcile walk does not
descend into an excluded directory, so a document there is found only when
hinted or already known in `disk`. A full pass also looks at every document
with a cell on disk, so a removed document is noticed.

A document is cells (`Cells = BTreeMap<Target, Value>`). A table's cells are
`Row` targets with `Present` and `Field` targets with `Text`; a metadata
document's cells are `Meta` targets with `Text`.

**Capture of a document.**

1. Stat gate through `entries`. Changed: the file's bytes are hashed in place
   (nothing is staged). The cells are always diffed with `disk`, even when the
   digest equals the entry's: a crash after a local revision leaves the entry
   behind `disk` (M3.5).
2. `adapter.read`: `Ok(None)` (absent) is no cells; `Invalid` is an
   `invalid_table` row and nothing is recorded; `Busy` hints the path again;
   an I/O error is an `unreadable` row. The read must be stable (the file's
   fingerprint before the hash equals the one after the read), or the path is
   `changing`.
3. The cell diff against the document's cells in `disk` (`table::diff`):
   a cell that is new or has another value becomes a mutation with that value;
   a cell that is gone becomes `Deleted`, except a `Field` whose row is gone
   from the file too, which emits nothing (the row's tombstone covers it, and
   a field left over from an earlier row deletion is not deleted again).
4. A changed cell the document's candidates already want is adopted, as for
   files: a `Field` or `Meta` cell equal to its winner, and a `Row` cell
   equal to what the row rule wants (`Present` for a visible row, `Deleted`
   otherwise). A row a newer field edit keeps visible has a `Deleted` winner,
   so deleting it again is a new tombstone, not an adoption. Every other one
   observes its target's `shown` set, with
   `at = clamp_at(file mtime, newest shown at, now)`; a removed document uses
   the detection time. A **row tombstone** also observes the `shown` sets of
   the row's fields on disk and is clamped above them: a deletion is later
   than every field value it saw, and an edit it never saw can be told apart
   (see "Conflicts", rows).
5. The document's entry is stored once all its mutations are recorded, and
   not at all while a row tombstone is held, so the next pass finds it again.

**The row rule** (contract 5.3, `table::desired`). A row is visible when its
`Row` winner is `Present`, or when it is `Deleted` and some field of the row
has a winner whose `at` is later than the deletion's. The desired cells of a
document are each visible row's `Row: Present` and its fields whose winner is
`Text`, and each `Meta` key whose winner is `Text`. A hidden row's fields are
not written. A document needs a write when its desired cells differ from its
cells on disk (`disk` without `Deleted` values, and without fields of rows
that are not present), apart from fills no candidate knows: a `Field` the
desired cells leave out that is the empty text on disk and has no candidate
is the adapter's own (`table::agrees`, M3 review), so a local edit of a
filled table never makes the engine write it again. When they agree, each dirty target of the document
shows every candidate whose value its `disk` value is, and the document is
clean.

**The guarded write** (`materialize/document/`). Materialize queues every
document with a newly dirty target and, when it needs a write, is not
protected, has no `invalid_table` row and passes the path checks, calls
`adapter.write`.

*Path checks* (`document/safety.rs`), the same a file install makes: a
symbolic link or special file at the path or an ancestor, a file where a
directory should be, a directory at the path, or a name in any directory on
its way that differs from the path's component there only by case is reported as an `unsupported` (or
`unreadable`) row and nothing is written. While capture reports `unsupported`
or `unreadable` at the path or an ancestor, the write waits. A write therefore
never follows a link out of the root, and never reads a file there to
publish it.

Under the adapter's own store lock:

1. `decide(current)` first walks the path again; if it is no longer safe,
   it records nothing and returns `Busy`. When the file is absent and the
   ledger knows cells of the document, it asks `adapter.read`: an `Invalid`
   answer (a required table that is missing) is returned as `Invalid`,
   recording nothing, so a missing table never becomes row tombstones on the
   write path either (C19). An absent file whose cells the ledger never knew
   (a joining Mac) is an empty table and is created. `decide` then diffs the
   cells the adapter just read against `disk` and records the differences as
   local revisions, exactly as capture would, so a save made since capture
   last looked is captured first (R4). If those include row tombstones the
   delete guard holds, or the guard row is open, it records nothing, returns
   `Busy`, and the document is hinted for capture. Otherwise it recomputes
   the desired cells, journals them in `documents` with the file's
   fingerprint, and returns them.
2. The adapter writes atomically, applies its domain rules and returns the
   cells as written. Writing an empty map removes the file, except a table
   whose absence is invalid, which keeps its header. A file that no longer
   holds what the adapter read is never replaced (design R4, M3 review):
   `table::replace_if_unchanged(path, read, bytes)` writes a synced
   `.brain-sync-<uuid>.tmp` sibling, swaps it in with `renameat_with`
   `EXCHANGE` (`NOREPLACE` when the file was absent), and compares the file
   it displaced with the bytes read; when they differ (an editor saved after
   the read), it swaps the save back, unless the path was replaced again
   since, and the write answers `Busy`. `replace_if_unchanged_dated(path,
   read, bytes, modified)` does the same with the temporary file's
   modification time set to `modified` before the swap, for a write that is
   no edit of the document (Brain's regenerated project lists, M6.7b
   review). `remove_if_unchanged` moves the file
   aside, compares, and moves a save back the same way. A replacement or
   removal that went through then flushes the file's folder, so the rename
   survives a power cut (final review I3). The engine then
   writes the document on a later pump, and that write's `decide` captures
   the save first. Where the filesystem cannot exchange, the bytes are
   compared just before a plain rename. A crash between the swap and the
   swap back leaves the save in the temporary file, which the next write's
   sweep (Brain's adapters) removes: that window is a few system calls. The
   engine then journals the written cells and the file's new fingerprint.
3. Each written cell that differs from what `decide` returned is an edit of
   the domain rules: a local mutation that observes every candidate of its
   target, dated `clamp_at(newest + 1, newest, now)`, where `newest` is the
   newest candidate `at` of the cells involved (the target's own candidates
   and, for a `Field`, its row's `Row` candidates), or `now` when there is
   none (final review I5). Dated `now`, a rule that rewrote a cell of a row
   it had just received (Brain renumbering a display ID) would be newer than
   a deletion of that row made elsewhere before the rewrite, and the row
   rule would bring the row back. The cost: a rewrite loses to a concurrent
   edit of the same cell made after what it observed, and the rule runs
   again on the next write. A `Field`
   `decide` left out that the adapter wrote as empty text is no edit (an
   adapter whose rows all carry the same columns fills them): published, it
   would override a value this replica has not seen yet. Its `disk` value is
   the empty text. In one
   transaction (`Ledger::finish_document`): every target of the document on
   disk or written gets `disk` the written value (`Deleted` when absent); a
   written cell shows every candidate, and a cell left out (such as a field
   of a hidden row) shows only the candidates that delete it; the domain
   edits are recorded; the entry is
   refreshed from a stable read of the file that finds exactly the written
   cells (otherwise the entry is removed and capture looks again); no target
   of the document stays dirty; the journal row is gone. The path is
   reported as applied.

The engine makes no network call and holds no lock of its own while the
adapter holds its lock. `TableHistory::texts(field)` returns every `Text`
value any known mutation of the document holds for that field name, plus
those recorded inside `decide`. A store that is `Busy` keeps the step from
settling until it is written; an invalid document waits for capture to clear
its row; a guard-blocked one waits for the guard row to clear.

*Retries* (M3 review). A write that fails (an I/O error, or the ledger
failing inside `decide`) records an `unreadable` row at the document's path,
`writing the table: <why>`, and is tried again on every pump: the path check
does not wait on that row, since it is the write's own. The step settles
with the row reported, as for a file whose install fails, and a successful
write clears it. The engine cannot tell which adapters share a store lock,
and each wait for a busy lock is bounded (30 s for Brain's): after the first
`Busy` from `write`, the pump writes no other document that step. Those left
over stay queued and keep the step unsettled, and documents whose store was
busy last time are tried after the others, so a step waits at most one bound
and one stuck store never holds back another's documents.

**Crash safety.** A journal row means the write may have happened. Recovery
(at open, and at the start of a step that finds rows) finishes it only when
the file is provably the adapter's:

| Journal row | File now | Recovery |
| --- | --- | --- |
| Written cells journaled | Fingerprint equals the one journaled after the write | Step 3 with the journaled written cells, so the domain rules' edits observe what they were made on |
| Written cells journaled | Changed since | Row dropped |
| No written cells (died before the adapter returned) | Fingerprint equals the one before the write, or still absent | Row dropped: the adapter did not write |
| No written cells | Changed, and holds exactly the desired cells apart from fills | Step 3 with the file's cells as written: its fills are no edits |
| No written cells | Changed otherwise | Row dropped |

A dropped row leaves the entry as it was before the write and the document
dirty. It first records the fills the adapter wrote as on disk
(`Ledger::keep_fills`: `disk` the empty text, `shown` every candidate, as a
finished write gives them): the fills of the journaled written cells, or,
when the adapter never returned, each empty field of the file the desired
cells leave out. The next capture, or the next write's `decide`, diffs the
file against `disk` as it was: cells the winners already hold are adopted,
a fill is no change, and anything else, such as a person's save made while
Brain was down, is an ordinary edit that observes only what was shown. A
remote edit the file does not hold is never reverted, and a fill never
overrides a value the replica has not seen. The one cost: a domain rule's
edit in a file a person then changed again is recorded as an edit beside the
remote value, and the newer wins.

**Test adapter.** `testing::LineTable::new(path)` claims one path. Its file
has one cell per line, `row<TAB>field<TAB>value`, and `row<TAB><TAB>` for the
row itself; any other line, an empty row name, a repeated cell or a field
whose row has no line makes it invalid, on read and on write. Writing keeps the order of existing lines and appends new cells
sorted by row and field, through `replace_if_unchanged` (a removal through
`remove_if_unchanged`), and returns without touching the file when `decide`
returns the current cells. `required()` makes an absent file invalid; `uppercase(field)`
uppercases that field on write, standing in for a domain rule; `fill(field)`
gives every row that field on write, empty where `decide` left it out,
standing in for a table with fixed columns (`tests/table_columns.rs`).
`tests/tables.rs`, `tests/table_rows.rs` and `tests/table_safety.rs` run two
replicas with it on `data/table.txt`. `tests/support/wrapped.rs` wraps it
with switches a test flips: answer `Busy`, fail a write, die after `decide`
or after the rename, save the file between `decide` and the rename, count
write calls, and record what `decide` returned (`table_safety.rs`,
`table_columns.rs`, and `table_pumps.rs` for the pump's retries).

### Brain's task tables

Code: `src/sync/v2/table/` in the `brain` crate. Plan unit M3.3, design 4.6
and D7, clarifications C4 and C19.

`CsvTable::tasks(workspace)` claims `tasks/tasks.csv` and
`CsvTable::habits(workspace)` claims `tasks/habits.csv`. A row is keyed by its
`task_uuid` cell (`Row: Present`); every other column is a `Field` with the
cell's text.

**Read.** Invalid when the file is absent (C19: a missing table is never
empty), `tasks/SCHEMA.json` does not declare the current schema, the CSV does
not parse, the header has no `task_uuid`, a `task_uuid` repeats or is not a
canonical non-nil UUID, a column name is not ASCII letters, digits, `_` or
`-`, or `csv_merge::validate_for_merge` refuses the table.

**Write**, under `TaskStoreOwner` (a lock held past 30 s is `Busy`):

1. Read the file as `read` does; an invalid file is `Invalid` and nothing is
   written. An absent file is passed to `decide` as no cells, and created
   with only the columns its cells have, in the schema's order, so it adds no
   column the table it came from lacks; the engine refuses it unless the ledger
   knows no rows of the table, so only a joining Mac has it created.
2. When `decide` returns the current cells, return without touching the file.
3. Lay the cells out on the file: its columns in their order, then new ones
   appended in the schema's order; its rows in their order, rows no longer
   desired removed, new rows appended sorted by `task_uuid`. A missing cell is
   empty. Writing no rows keeps the header, since an absent table is invalid.
4. The domain rules, each the legacy merge's own function: the habit
   duplicate rule (habits only; the surviving row keeps its own `task_uuid`),
   display-ID reconciliation with a floor of the highest display number in
   the table or in `history.texts("task_id")`, then the relationship rewrite.
   The first two act only on rows the write brings together (M6.7d,
   `rules::brought_together`): a group of rows sharing a display ID, or a
   habit's name and due date, is reworked only when it holds a row the file
   already held with those cells and a row that arrives with them (a new
   row, or one whose cells there changed). A group whose rows the file
   already held is left as it is, and so is one whose rows all arrive
   together, as every row does on a joining Mac: it came that way from the
   Mac that wrote the file, which keeps it. Reworking it there made the two
   Macs' tables differ and published an edit nobody made, which a third Mac
   joining without a common base then met as a conflict. The Macs whose own
   rows collide resolve a collision, and the others receive the result.
   A row whose cells there are all empty, a task without a display ID or a
   habit row with neither a name nor a due date, belongs to no group and is
   never reworked (M6.7d review): grouping ID-less tasks under the empty ID
   renumbered one the file held untouched whenever another arrived, and
   every Mac receiving that row then published the edit. A group the write
   does bring together is reworked whole, a duplicate the file already held
   included, and a held reference to a display ID the file held twice names
   the later UUID (`display_identities`), so it follows that row.
   A reference cell the file already held is resolved against the file's own
   IDs, and any other reference against the IDs that arrived with the write,
   so a reference follows the row it was written beside when two rows share a
   display ID.
5. Check the laid-out table as `read` checks a file: cells from another Mac
   can hold a row key that is not a canonical UUID, or a column a schema
   without `forward_compatible_columns` refuses. Such a table is `Invalid`
   and nothing is written.
6. Write the CSV with the settings every task writer uses, through
   `replace_if_unchanged` with the bytes step 1 read, only when the bytes
   differ: a save since that read is kept and the write is `Busy`.
   A write first removes every `.brain-sync-*.tmp` file in the directory,
   which only a write that died before its rename leaves; every such write
   holds the task-store lock, so none is in flight.
7. Raise the table's counter (`tasks/.tasks_next_id`, `tasks/.habits_next_id`,
   never synced: C4) to at least one past the highest display number seen.
8. Regenerate the `tasks` list of each project's `.METADATA.json` under
   `projects/` and `archive/projects/`. Both tables name projects. While the
   other table is valid, a list is regenerated from both, as the legacy merge
   does. While it is absent or invalid its rows are unknown, never empty: the
   list keeps the IDs of the other table's namespace (`H…` for habits, `T…`
   for tasks) as listed, and only the written table's IDs follow it, so a
   list is never emptied of the other table's IDs and never goes stale for
   the written one. A list that does not change leaves the file untouched;
   one that does replaces only the `tasks` value, keeping the top-level key
   order and every other value byte for byte (`ordered_json.rs`, which the
   metadata adapter of M3.4 reuses). A project document without a `tasks`
   key gains one, empty or not, since Brain's own writers always give a
   project one (M6.7b). A link on the way, to a project directory or to its
   document, is never followed. The folders and the document are found by
   their names letter for letter, as `is_project` compares a path: on a
   disk that ignores case, `Projects/<name>/.METADATA.json` is not a project
   document and keeps its own `tasks` key. A `tasks` value that is not a
   list of IDs (`["T1", 7]`, `"T1"`, `null`) was written by no Brain writer:
   its document is left as it is and the skip logged, never emptied of the
   IDs of a table that is unknown. A regenerated list is no edit of its
   document: the file keeps its modification time, to the nanosecond
   (`replace_if_unchanged_dated`), read with the bytes as one version (a
   file that changes while it is read is skipped and logged). The engine
   dates a key edit it captures in a document by that time, so a rewrite
   dated now would make an older key edit saved beside a stale list, still
   uncaptured, beat a newer edit from another Mac. Steps 7 and 8 are
   derived local state: a failure is logged and never reported as a failed
   write.

The lock is released when `write` returns. Golden tests on invented fixtures
(`tests/fixtures/sync_engine/`) check that an unchanged table is never
rewritten and that a one-cell change rewrites only that cell, quoted commas,
embedded newlines and non-ASCII text included.

### Brain's metadata documents

Code: `src/sync/v2/table/metadata.rs`. Plan units M3.4 and M6.7b, design
4.2 (`Meta`), clarifications C2 and C3. `adapters(workspace)` returns this
adapter beside the two table adapters.

`MetadataTable::new(workspace)` claims every path whose file name is
`.METADATA.json`: projects, archived projects, resources, anywhere. A
**project document** is `projects/<name>/.METADATA.json` or
`archive/projects/<name>/.METADATA.json`, letter for letter, and nothing
deeper.

**Cells.** Each top-level key is one `Meta { path, key }` cell, except a
project document's `tasks`. The cell's text is `canonical_bytes` of the
value (keys sorted at every depth, no whitespace), so two Macs that format a
value differently hold the same cell. A value canonical JSON cannot hold (a
fractional number such as Python's `1.0`, or an integer past 64 bits,
contract 5.1) is kept verbatim: its cell text is the value's own bytes,
never parsed into a number and printed again, so nothing is rounded. A
project's `tasks` is never a cell: each Mac regenerates a project's list
from its own task tables, so a change to that list alone never publishes
anything. Any other document's `tasks` (an area's, a resource's) is a key
like the others, synced and merged as one (M6.7b: it was lost when only
project documents regenerate the key). There is no presence cell (C2): a
document exists while one of its keys has a `Text` winner. An absent file
is no cells.
The file is `Invalid` when it is not one JSON object, or when a key repeats
at any depth (a repeated key would otherwise be dropped without a word).
Such a document is reported and never overwritten, like an invalid table.

**Write**, under `TaskStoreOwner` (a lock held past 30 s is `Busy`):

1. Read the file as `read` does, keeping the top-level key order
   (`ordered_json.rs`). An invalid file is `Invalid` and nothing is written.
2. When `decide` returns the current cells, return without touching the file.
3. When nothing is desired, remove the file, whatever its `tasks` list
   holds: a document exists only while a key has a `Text` winner (C2), and
   a project's `tasks` is derived, never a key the engine knows. Keeping the
   list would leave a ghost of a deleted or archived project on every other
   Mac.
4. Otherwise lay the cells out on the file: its keys in their order, each
   unchanged value byte for byte, undesired keys dropped, a project's
   `tasks` kept where it is, new keys appended sorted. A canonical cell text
   is written pretty; a verbatim one (a text `canonical_bytes` refuses, with
   distinct keys at every depth) is written as its own bytes, so reading the
   file back finds the same text and the write echoes no mutation. Any other
   text, or a file `read` would refuse, is `Invalid` and nothing is written.
   A `tasks` cell of a project document from another Mac is ignored.
5. For a project document, regenerate `tasks` as a table write does (step 8
   above): from each valid table, keeping a listed ID only while some table
   is absent or invalid and no valid table owns it. A document without a
   list gains one, appended after its other keys, even when no task names
   the project: a Mac that creates a project's document gives it `"tasks":
   []`, as `brain project create` and the legacy sync do (M6.7b). A
   `tasks` value that is not a list of IDs is kept as it is, and logged,
   while the other keys are written.
6. Write pretty JSON with a trailing newline through
   `replace_if_unchanged` with the bytes step 1 read (a removal through
   `remove_if_unchanged`), only when the bytes differ: a save since that
   read is kept and the write is `Busy`. Regenerating another project's
   `tasks` list compares the same way, and a counter raise too.
   A write or a removal first sweeps the `.brain-sync-*.tmp` files a dead
   write left in the directory, as the table adapter does.

**At runner start** (M6.7b). A Mac regenerates a list only after a table
write or a write of the project's document, while a Mac that installs a
project's document derives the list from its tables. A list left stale or
missing on one Mac (by an older writer, by hand, or by a task command, which
writes the table without touching the lists) would therefore stay there and
nowhere else. So Brain's
runner, once its engine has opened (after the document crash recovery) and
before the runner loop, regenerates every project's list from both tables
as they are on disk (`table::regenerate_project_lists`), as the legacy sync
did on each sync. It takes the task-store lock with the adapters' 30 s
bound; a busy store or a failure is logged and the next start or table
write tries again. Only a document whose list differs is written, through
`replace_if_unchanged` like any adapter write, and the write keeps the key
order and every other value; its top-level pairs are written one per line
indented two spaces, so a document laid out otherwise is laid out again
only when its list changes. Since a project's `tasks` is no cell, the next
capture publishes nothing for it. Links are never followed. A start that
finds every list right writes nothing. A rewritten document keeps its
modification time (step 8 above): the regeneration runs before the first
capture, so a key edited while the runner was down, or a joining Mac's old
document beside a stale list (a join has no common base for a metadata
document, so the times alone decide), is still dated by its own save and
loses to a newer edit from another Mac.

**Known limit: a ledger older than M6.7b.** Before M6.7b the adapter
skipped `tasks` in every document, so a ledger that captured an area's or a
resource's document then holds its cells without `tasks`. Capture's stat
gate sees an unchanged file and never reads it again, so that `tasks` key
is published only once the file is next edited. Fixing it would take a
ledger migration that re-reads every `.METADATA.json`. None is made: no v2
ledger written before M6.7b outlives that change outside tests and
rehearsals.

Tests: `src/sync/v2/table/tests/metadata.rs`, `metadata_write.rs` and
`metadata_numbers.rs` (the adapter alone), `projects.rs` and
`projects_start.rs` (the lists after a table write and at start: the
modification time kept, a malformed list left alone, a folder or document
cased otherwise never written), `projects_edit_time.rs` (two engines: a
joining Mac's older status beside a stale list, and a status edited while
the runner was down, each lose to a newer status from the other Mac), and
`metadata_engine.rs` (two engines on a `MemoryRemote`: different keys merge,
a removal travels, a newer key edit brings a removed document back with that
key only, a resource merges like a project, a project's `tasks`-only edit
publishes nothing while an area's `tasks` travels and merges, an archived
project leaves no document behind, and verbatim numbers reach the other Mac
with the same bytes). `tests/sync_engine/fresh_join.rs` joins a new Mac to a
genesis and checks the `tasks` family by JSON value: a project's empty list,
an area's own `tasks`, and the genesis Mac's stale and missing lists
regenerated at start. It also checks that the joined Mac's whole tree
equals the genesis Mac's in content with the rehearsal's compare, its row
order and metadata layout aside (decision R, see [Join](#join-m63)), and
that a changed cell, a changed JSON value or a duplicated row still
differs. `tests/sync_engine/join.rs` joins a legacy Mac whose project
document holds an old status beside a stale list through the real runner:
the store's newer status is current on both Macs, and the join notes the
document as newer remotely.

## Conflicts

Code: `crates/brain-sync/src/conflicts/` (`mod` lists conflicts, `choice`
checks a choice against what was reviewed and records it).

A target is in conflict while its candidates hold two or more distinct values
(design D2). Two candidates with equal values, such as the same bytes saved on
two Macs, are not a conflict. Materialize writes the winner, or for a document
what the row rule shows, on every replica; the conflict API only lets a person
look at the losers and pick one.

| Call | Effect |
| --- | --- |
| `Engine::conflicts()` | Every open conflict as `Conflict { target, winner, losers, field_candidates }`, sorted by target. `losers` holds every candidate whose value differs from the winner's, newest `(at, replica, rev)` first. A `Deleted` candidate is listed like any other. `field_candidates` is empty except for a `Row` (see below). |
| `Engine::restore(target, loser)` | Records a local revision with the loser's value (and, for a file, its modification time) that observes every candidate, with `at = clamp_at(now, newest candidate at, now)`. Fails when `loser` is not a current candidate of `target`. |
| `Engine::dismiss(target)` | Records a local revision with the winner's value that observes every candidate. |

Restore and dismiss record nothing when the target is no longer in conflict,
so a repeated request is harmless.

`Engine::restore_seen(target, loser, seen)` and `Engine::dismiss_seen(target,
seen)` make the same choices against a reviewed conflict, `Seen { winner,
losers, field_candidates }` (M5 review, M7.6); `restore` and `dismiss` pass
`Seen::default()`, which checks nothing. Each part given must still hold when
the choice is served: the conflict is open, its listed winner is
`seen.winner`, its listed losers are exactly `seen.losers`, and for a row its
`Conflict::field_candidates` (the sorted revisions of every candidate of the
row's fields, which a choice on the row observes) are exactly
`seen.field_candidates`, each compared as a set. Otherwise the call records
nothing and fails with the typed `ConflictChanged` (`Closed`, `Winner`,
`Losers { added, gone }` or `Fields { added, gone }`), whose message ends
`review it again`; the runner keeps only that message as the outcome. Each
set matters on its own: a version from a third Mac that arrives after the
review and loses to the same winner, or an edit of one of a row's fields,
would otherwise be observed by the choice and leave without anyone seeing
it.

Neither touches the workspace: the revision
goes through the outbox like any capture, resolve then sees a single candidate,
and materialize writes its value on every replica, fetching a restored blob
only now (lazy fetch). Unlike a capture, the disk value and the shown set stay
as they were until materialize writes or finds the value. A restored blob that
a placed revision already carries is marked remote, so publishing the restore
never waits to upload it.

The ledger finds conflicted targets with one grouped query over `candidates`
and reads the candidates of those targets only.

**Rows** (M3.2, milestone review of M3). Conflicts of document cells follow
the row rule, so what the API lists is what the replicas show, and choosing
never brings back a row nobody sees:

| Row state | Listed |
| --- | --- |
| `Row` winner `Present`, a `Deleted` candidate beside it | An ordinary conflict: winner `Present`, the deletions are losers |
| `Row` winner `Deleted`, kept visible by a newer field edit | Winner: that field edit's revision with the value `Present` (what the row rule shows). Losers: every `Deleted` candidate. A deletion that lost to a newer edit is restorable, as a file's is (design 4.2). |
| `Row` winner `Deleted`, hidden, and a field of the row has a `Text` winner not later than the deletion that no `Row` mutation observed | Winner: the deletion. Losers: each such edit's revision with the value `Present`, and any `Present` candidate |
| Field conflict in a visible row | An ordinary conflict on the `Field` |
| Field conflict in a hidden row | Not listed: the row is not shown |

Restoring or dismissing a `Row` records a `Row` mutation that observes every
`Row` candidate, every listed loser and the listed winner, and every candidate
of the row's fields, with `at` clamped above all of them, as a captured row
tombstone is. Restoring a lost deletion therefore hides the row everywhere;
dismissing a visible row's conflict records `Present` and the row stays; a
hidden row's restore brings it back with its fields' winners, and its dismiss
keeps it deleted. Restore and dismiss on a field of a hidden row record
nothing, like any target that is not in conflict.

`Engine::conflicts()` looks at each document once: the documents with a
conflicted cell or a `Deleted` row candidate. Their candidates are read once
and grouped by row in one pass (`table::fields_by_row`: a row's fields are
adjacent in the target order), and a hidden row's observed set is read with
one cached query. Measured on the review's case (1,500 rows of 24 fields,
500 rows deleted, debug build, M3 review): 844 ms before, 266 ms after, most
of it reading the document's 37,500 candidates. No test asserts the time.

## Runner

Code: `crates/brain-sync/src/runner/` (`election`, `serve`, `requests`,
`pass`, `report`, `summary`, `failure`), `client/` (`mod`, `lease`, `stop`), `ledger/requests.rs`, `ledger/activity.rs`,
`scheduler.rs`. Plan units M4.1 and M4.2, design 4.7 and 4.12. One runner
per workspace keeps local and remote state fresh on its own. There is no
socket and no control protocol: clients write rows and the runner reads
them.

**The lock file.** `runner::try_lock(state_dir, version)` takes a
non-blocking exclusive `flock` on `<state_dir>/runner.lock`, empties the file
at once, and writes `{"pid", "started_ms", "version"}` into it. Dropping the
lock empties the file before it lets go. A second runner fails the lock
(after ten tries 10 ms apart, so an `owner` probe's instant of shared hold
never turns a starting runner away) and exits at once.
`runner::owner(state_dir)` takes the lock shared for an instant: `None` when
it can, otherwise what the file says. An empty file is read again, probing
the lock each time, so `owner` never reports a gone runner's process. It
never creates a file. The kernel drops the lock when its
holder dies, so a held lock always names a live process. Rust opens files
close-on-exec, so the rclone daemon never inherits it. The lock only decides
which process is the runner; nothing else asks about it (design 4.12).

**Request rows.** `client::enqueue(state_dir, kind, args)` inserts one row
into `requests`; `args` is JSON, `{"paths":[...],"confirm_deletes":false,"target":null,"revision":null,"winner":null,"losers":null,"field_candidates":null,"runner":null}`.
Every field is optional and a field the runner does not know is ignored, so a
new optional field reaches an older runner harmlessly.
Client functions open the ledger with every schema step applied and bind no
identity, so they work before any engine has opened it, and they never start
an engine or touch the remote.

| Request | Work of the pass that serves it |
| --- | --- |
| `Sync` | Reconcile capture, publish, discover, materialize |
| `Publish` | Capture of the given paths, or a reconcile when none are given, and publish |
| `Discover` | Discover and materialize |
| `Reconcile` | Reconcile capture and publish |
| `Repair` | As `Sync`; M5.2 adds its remote check |
| `Restore`, `Dismiss` | Served between steps by `Engine::restore_seen` / `Engine::dismiss_seen`, checked against the request's `winner`, `losers` and `field_candidates` (see Conflicts); a pass then publishes the revision |
| `Stop` | Ends the runner. `runner` names the start time (`RunnerInfo::started_ms`) of the runner it is meant for; another runner marks it done and goes on. Without it, it stops whichever runner reads it. |

A row is done when `done` is set; `outcome` is then `done`, or the error of
a request that cannot be served (an unknown kind, unreadable arguments, a
restore of a revision that is no longer a candidate, a choice whose conflict
changed since it was reviewed). While a row waits,
`outcome` holds the error of the last pass that covered it and failed. Done
rows are deleted after 24 h. `attempts` records each finished pass, each
poll outside a pass, each mid-pass joined `publish` whose head put finished
while a larger transfer remained in flight (M7.1), and each failed step
(`pass`, `poll`, or `publish`; `done` or `failed`), keeping its newest 200
rows. Finished rows carry a JSON `AttemptDetail` in `detail` (`calls`,
`downloads`, `captured`, `published`, `discovered`, `applied`), read via
`client::attempts`. A pass's `done` stamp is later than the previous pass's,
even within one millisecond.

**The loop.** `runner::run(engine, lock, hints, options)` is one thread.
Each tick:

1. Read the request rows newer than the last one seen, and drain the hints
   channel (a closed channel is no hints). Requested and hinted paths wait in
   the runner until a pass starts, so the debounce holds. Feed the scheduler.
2. Count the `frontends` rows with a heartbeat in the last 30 s.
3. A `Stop` row or the `stop` flag ends the loop: the runner marks itself
   exiting, shuts the engine down, marks the `Stop` rows done, and returns
   `Stopped` or `Signal`.
4. When a capture or a reconcile is due, hand the waiting paths to
   `Engine::hint`. With no pass running, start one with the work every open
   request asks for. With one running, the new work joins it: its next step
   captures the hints, or reconciles, so a long transfer never holds up a new
   edit. A `Discover` request that arrives while a pass is running also joins
   its next step (M7.1), so callers such as the receiver do not wait for a
   long transfer or the next scheduled poll. When a poll is due, ask for a
   discover cycle. Publish and materialize are always on. A step between passes
   captures the hints the engine raised itself, such as a path an install found
   changed (a local edit the watcher missed), so it never waits for the next
   pass; the runner's own hints still wait for the debounce (M4 review).
5. Step the engine while a pass or a poll runs, or while the last step did
   not settle and no backoff is pending. A pass is the span from the step
   that started it to the step that reports settled. It serves only the
   requests read before it started, even when their work joined it; the
   requests read during a pass are asked for again when it settles, so any
   number made during one pass are served by the next. A step error records
   a failed attempt, puts the error on the pass's requests, and backs off
   (5 s doubling to 300 s, `RunOptions::retry` in tests). Stepping, and the
   pass's work, resume at the retry time; transfers still running are then
   polled again.
6. Write `status` and `transfers` when the phase changes or a discover cycle
   finishes (`last_check` flushes immediately so freshness waiters wake
   without a 1 s reporting delay, M7.1), and at most once a second otherwise
   (keys: `phase`, `error`, `backoff_until`, `started`, `last_check`,
   `last_publish`, `last_apply`, `exiting`). A step that settles, and during a
   pass a step after something was installed (at most once a second), also
   writes `conflicts` and `apply_generation` (see Status model); a settled step
   writes them before the pass's requests are marked done.
7. The runner exits when all of these hold. The scheduler's exit is due:
   no frontend is alive, no pass is active, and no work waits (no
   unprocessed change, no requested capture, no reconcile, including the
   work a failed pass gave back), all unchanged for `idle_exit`. And the
   loop is idle: no pass and no poll runs, no request row is open, no
   transfer was in flight at the last step, and the last step settled or
   failed with neither a pass nor a transfer in flight (a failed poll alone
   never keeps the runner alive; M4 review). It then marks itself exiting,
   looks for requests once more, shuts the engine down and returns `Idle`.
   A failed pass, including the reconcile every runner starts with, gives
   its work back and keeps the runner retrying (5 s doubling to 300 s) with
   or without a frontend: an empty outbox does not show that a capture
   which failed saw every change, so exiting could strand an edit until
   the next runner starts, and a retry every 300 s costs nothing.
8. Sleep until the next deadline, at most `tick` (250 ms in production), or
   25 ms while a transfer is in flight (M7.1).

`run` then drops the engine so the rclone daemon quits, and only then
releases the lock, so a new runner never meets this one's daemon. A test `Crashed` error ends the run at once with no
cleanup, as the process would have died there.

**What keeps it alive and what stops it.**

| Client call | Effect |
| --- | --- |
| `ensure_runner(state_dir, spawn)` | No owner: calls `spawn` and waits up to 5 s (counted from the spawn) for an owner (true). Owner alive and not exiting: false. Two clients may both spawn; the second runner fails the lock and exits. |
| `wait(state_dir, id, timeout, progress)` | Reads the row and the status every 100 ms and calls `progress` when the status changed. `Done`; `Failed(error)` as soon as a pass covering the request failed (the runner keeps retrying), or when no runner has held the lock for 5 s while the row waits; or `TimedOut`. |
| `wait_starting(state_dir, id, timeout, starting, progress)` | `wait`, except that the 5 s without a runner count only while `starting()` is false. Brain's follower passes "the runner process this process started is still alive": a runner goes through Brain's whole start-up before it takes the lock, which can take longer than 5 s on a loaded machine (M5.10). |
| `hold_open(state_dir)` | A `frontends` row for this process, refreshed every 10 s from a thread; a beat that cannot open the ledger, or whose heartbeat fails, opens it again at the next beat. A row older than 30 s is dead. Leases of one process on one state directory share the row, counted, and the last to drop deletes it. |
| `runner_exiting(state_dir)` (M5.1) | True when a process holds the lock and has marked itself exiting with its own mark. Brain's `submit` starts a new runner then instead of waiting in `ensure_runner`, and that runner waits up to 5 s for the lock. |
| `stop_runner(state_dir, timeout)` | No owner: returns. Otherwise a `Stop` row naming the owner's start time, then waits until that runner no longer holds the lock; at the timeout `SIGTERM`, 2 s later `SIGKILL`, each sent only while the lock file still names the same process and start time. It returns once the runner it asked is gone, even if a newer one took the lock. It refuses to signal the calling process. |

**A failed discover** (M5.2, the M4 review backlog). Once the ledger has
made first contact, an error of the discover stage (listing `heads/`, a
failed head or segment fetch, a catch-up listing that failed or whose names could not be read, which is reported with the end of a cycle, or a stream that still waits after a failed catch-up when its head is read; waiting for the listing slot is never an error) does not fail the step: `Engine::step` ends
the cycle and reports `StepReport::discover_error`, and capture, publish and
installs go on. The runner (`runner/failure.rs`) then backs off the poll
only (`ScheduleEvent::PollFailed`: the first retry, doubling to 300 s, which
activity never pulls earlier), records a failed `poll` attempt or keeps the
error on the running pass, and shows the backoff in the status. When the
pass ends, its requests that asked for a discover (`Sync`, `Discover`,
`Repair`) get the error as their outcome and wait, while the others are
done; the waiting ones are marked done at the first settled step after a
later discover cycle completes, and the runner does not exit idle while any
waits. Before first contact a discover failure stays the step's error,
because capture waits for that cycle; a failed catch-up listing is reported so
while the cycle itself waits for it to run again (M7.5 review F1, M7.6 B9). `run_until_settled` still returns the
error. `tests/discover_failure.rs` covers both levels.

**Repair** (M5.2, `crates/brain-sync/src/repair/`). `Engine::request_repair`
asks for the remote check of `brain sync repair`; the runner calls it when a
pass serving a `Repair` request starts. It runs on the steps after the
pass's reconcile capture, with at most one direct remote call per step, and the pass does
not settle until it reports `StepReport::repaired`:

| Stage | What it does |
| --- | --- |
| Streams | Lists `heads/` with one direct call, then each stream's `logs/<stream>` with a listing job in the listing slot (`the repair listing of logs/<stream>/`, M7.6 B11; before, a direct call that timed out on a long history), taking its turn; no step waits for it. Each name's `(first, last)`, clipped to 1 to the bound, is merged into disjoint covered ranges (`repair/coverage.rs`), one entry per fragment, and it reports the sequences from 1 to the last this Mac knows (the cursor for another stream, the newest durable segment for its own) that no segment covers. A name is read with discover's segment parser (`publish::segment::span`), which is stricter than repair's own before M7.6: it needs 16-character decimal sequences, a 16-character hash, the `.jsonl` suffix and 1 <= first <= last, so a malformed name covers nothing and its sequences are reported as a gap. A listing that fails to start or to finish, or whose names cannot be read, is the step's error once and runs again after the retry delay; a start that fails reading the remote's generation is the step's error and runs again on the next step, with no delay, since the listing did not fail. A repair never gives up. |
| Own head | Stats this stream's head; fetches it with a job when present. A missing head, or one whose `last_seq` is below the newest durable segment, is written again by the publisher (`Publisher::rewrite_head`, only after the session's own-head check and with no placement in flight) |
| Objects | For each current file winner with a blob value, lists `objects/<aa>` once per prefix. A missing object is marked not remote; when this Mac has its bytes (a staged copy, or a workspace file whose index entry and stat still match) it is uploaded again in its upload slot, otherwise its path is reported |

The runner stores the `RepairReport` as JSON in `status.repair`;
`Status::last_repair` reads it. `tests/repair.rs` covers the three stages.

**Pass counts** (M5.2). Each pass sums its steps' `captured`, `published`,
`discovered` and applied paths (`runner::PassCounts`) and writes them as
JSON to `status.last_pass` before it marks its requests done;
`Status::last_pass` reads them. The same JSON goes into each served request's
`requests.counts` column (schema step 9, M5.7) as it is marked done, and
`client::served_counts` reads it back. `brain sync` prints the counts of the
pass that served its own request: `last_pass` alone is not enough, because a
pass a watcher hint starts right after may end before the follower reads it.

**Applied-path hooks** (M5.6). `Engine::on_applied` gets each step's installed
paths and `Engine::on_settled` each step that settled. An install that crash
recovery finishes, at open or at the start of a later step, is reported as
applied by the next step that runs, so a caller hears of every finished
install. Brain's runner (`src/sync/v2/hooks/`) writes a durable mark in the
state directory when a skill source is applied and re-renders the skill
package on a thread of its own once per settled pass while the mark stands,
under the skills install lock only; a failed or interrupted render stays due
for the next pass or the next runner. The runner loop never waits for it. No
other Brain surface takes a lock because of sync: see "Nothing waits for
sync" in the design and `src/sync/v2/quiet.rs`.

**Preview** (M5.2, `crates/brain-sync/src/preview.rs`). `preview(config,
adapters)` is `brain check`: the capture walk with `lstat` only, against
`Ledger::open_read_only` (no binding, no schema step, nothing created). It
returns the paths whose stat differs from the index or that it lacks, the
indexed paths that are gone, and the paths whose winner differs from the
disk value (a field of a row whose winner is a deletion is left out).

**Exit races.** Before it exits, the runner sets `status.exiting` to
`<pid>:<started_ms>`; an idle exit then reads the requests once more. A
request made before that read is served. A client that made one after sees
the mark in `ensure_runner`, waits (up to 5 s) for the lock to be free, and
starts a new runner. A client honours the mark only when it names the
process holding the lock; a new runner clears it when it starts.

**Durability.** Requests, the outbox and the journals are rows, so a runner
that dies at any point leaves its work to the next one, which reads every
open row when it starts. `tests/runner.rs` crashes a runner at a
`CrashPoint`, and `tests/runner_process.rs` kills the `engine` example in
`--runner` mode while its passes fail; a new runner serves the same request.
`tests/runner_process.rs` also stops a lock holder that ignores `Stop` (and
one that ignores `SIGTERM`) with `stop_runner`; it needs `python3`.

**The `engine` example as a runner.** `engine <root> <state_dir>
<staging_dir> <remote_dir> --runner` takes the lock (or prints that another
process holds it and exits), starts the daemon, and runs the loop with
production pacing and a 1 s debounce. Opening the engine is tried up to five
times, a second apart: a runner killed while its daemon started leaves a
daemon that holds the socket before it answers (see the plan's Backlog). It
has no watcher and no signal handler: `SIGTERM` ends it the default way, and
the next daemon start replaces the daemon it leaves.

**Idle CPU** (M4 gate, budget under 0.5 percent). Measured on 2026-11-20 on
an Apple M4 Max (16 cores, macOS 26.3.1) with rclone v1.76.0: the release
`engine` example in `--runner` mode on 10,000 small files in 200 directories,
with a local-directory remote. The first pass published everything in about
7 s; once `status.phase` read `idle` and 20 s more had passed, `ps -o %cpu=`
was sampled every 5 s for 60 s (13 samples) on the runner and on its rclone
daemon child, and `ps -o time=` was read before and after. A `frontends` row
refreshed every 10 s, as `hold_open` does, kept the 60 s idle exit from
ending the runner. The window fell within two minutes of the first pass, so
the scheduler was in its 5 s poll band, the busiest idle state.

| Process | `%cpu` mean | `%cpu` max | CPU time over 60 s | Share |
| --- | ---: | ---: | ---: | ---: |
| Runner | 0.02 | 0.2 | 0.06 s | 0.10 % |
| rclone daemon | 0.02 | 0.2 | 0.02 s | 0.03 % |

Together 0.08 s of CPU in 60 s, 0.13 percent: within budget. macOS `%cpu`
is a decayed average, so the CPU-time share is the trustworthy figure; its
resolution is 10 ms.

## Watcher

Code: `src/sync/v2/watch.rs`, tests in `src/sync/v2/watch/tests.rs`. Plan
unit M4.4, design 4.7 and Appendix C. The watcher lives in Brain, not in the
engine crate; it only feeds the runner's `hints` channel.

`spawn(root, skipped, hints, overflow)` canonicalizes the root (so `/var`
and `/private/var` on macOS, or a symlinked root, both work) and watches it
recursively with `notify::RecommendedWatcher`: FSEvents on macOS, inotify on
Linux. One thread turns events into hints:

| Step | Rule |
| --- | --- |
| Kind | An access that cannot change a file (an open, a read, a close after reading: inotify reports them) sends no path; a close after writing and every other kind do (M4 review). |
| Relative path | Each event path is made relative to the canonical root. The root itself, paths outside it, and paths that are not a valid `RelPath` are dropped. |
| Skip | Paths `skipped` accepts (the exclude set) are dropped. The runner's `skipped` (M5.1) is `SkipRules::skips`, with a path that is not a regular file (a directory, or a path already gone) matched as a directory, so a skipped directory's own path such as `.git` is dropped too. |
| Batch | After the first event the thread collects for 50 ms, removes duplicates and sends one `Vec<RelPath>`. Nothing is sent for a batch that is empty after filtering. |
| Overflow | An event with the rescan flag (FSEvents' must-scan-subdirectories, user or kernel dropped) or any watcher error calls `overflow` once for its batch. The runner (M5.1) records a `Reconcile` request for it. |
| Stop | Dropping the `WatchHandle` stops the native watcher, ends the thread and joins it. The thread also ends when the `hints` receiver is gone. |

The watcher decides nothing about debounce; the scheduler owns that. A new
directory may be hinted as the directory alone (a directory moved in, or
inotify before it watches the new directory) or as its files. Both work,
because the engine walks a hinted directory.

**Why FSEvents is safe here.** The legacy watcher polls once a second on
macOS because FSEvents can silently omit valid changes. The v2 runner does
not depend on the watcher for correctness: its stat-only reconcile runs at
start, on an explicit sync or repair, after an overflow, and every 60 min
while a TUI is open, and it finds every change a dropped event hid. A missed
hint therefore delays a capture until the next reconcile; it never loses
one. The tests make real file events in a temp directory reached through a
symlink and wait for each condition with a 30 s limit; a burst of 2,000 files
must be hinted in full or report an overflow.

## Status model

Code: `crates/brain-sync/src/ledger/status.rs`, `runner/summary.rs`,
`client::status`. Plan unit M4.3, design 4.10 (`brain sync status`) and
Appendix B. `client::status(state_dir)` answers what a workspace's sync is
doing and what it last did, from any process:

| Field | Source |
| --- | --- |
| `prepared` | False until an engine has opened the ledger (`meta.workspace` is set). A missing ledger, or one only a client's request row created, is unprepared. |
| `protocol` | The engine's store protocol, `brain_sync::PROTOCOL` |
| `runner` | `runner::owner`: the lock holder's pid, start time and version |
| `phase` | `Idle`, `Capturing`, `Publishing`, `Discovering`, `Applying`, `Backoff { until_ms, error }` from the `status` rows; `Stopped` when no process holds the lock, whatever the rows say |
| `last_check_ms`, `last_publish_ms`, `last_apply_ms` | The `status` rows. A new runner keeps the times an earlier one wrote until it has its own. |
| `outbox` | Rows in `outbox`: local revisions waiting to publish |
| `pending` | Every `pending` row |
| `conflicts` | The count the runner last wrote (see below) |
| `transfers` | The running transfers; empty when no runner is alive |
| `last_pass` | The counts of the last pass that ended (M5.2). For one request's counts use `client::served_counts`. |
| `last_repair` | The report of the last repair (M5.2) |
| `leases` | Every editor lease as `(path, LeaseOwner)` (M5.8), also before an engine opened the ledger |
| `apply_generation` | Rises when the runner installed something: at most once a second during a pass, and at the end of a pass that installed since the last rise, however many paths. It continues across runners. Brain reloads when it changes. |

**Read-only.** `status` opens `ledger.db` with `SQLITE_OPEN_READ_ONLY` in one
read transaction, and only when the file exists, so it never creates the
state directory or the ledger. The election lock is touched only by
`owner`'s instant shared probe, and no runner is started. On an existing
ledger with no open connection, SQLite may create its `-wal` and `-shm`
side files, as any reader does. Tables an older schema lacks read as empty.

**The phase.** The runner derives it each tick (`runner::report`): a backoff
first, then the first step of a pass (`Capturing`, written before the step
runs), a running upload (`Publishing`), a discover cycle not yet completed
(`Discovering`), and any other unsettled work or running download
(`Applying`). `tests/status.rs` sees each one with holds on the remote and
a capture held in the `after_clone` hook.

**When the counts are written** (`runner::summary`). At the end of each
pass (a step that settles), and, so a long upload never hides a remote
install, after any unsettled step once something was installed and the
generation last rose a second ago or more. Counting conflicts calls
`Engine::conflicts`, which reads every candidate of a document with a
deleted row, so it runs only at those writes, and only when a step since
the last count captured, discovered, installed or failed, or a `Restore` or
`Dismiss` was served; a runner's first settled step always counts. A served `Restore` or `Dismiss` row is
done before the pass that publishes it ends, so its new count shows a
moment after the row is done.

**Listing conflicts** (M5.3). `client::conflicts(state_dir)` returns the
conflicts `Engine::conflicts` would list, read through
`Ledger::open_read_only`, with the ledger's replica so a caller can tell this
Mac's versions from others'. It creates nothing and starts nothing; before an
engine bound the ledger the list is empty and the replica `None`. Choosing a
version stays a `Restore` or `Dismiss` request, so the runner remains the
only writer.

`wait`'s progress callback receives the same `Status`, read through its
request connection.

## Editor protection

Code: `crates/brain-sync/src/lease.rs`, `ledger/leases.rs`,
`engine/leases.rs`, the check in `materialize/install.rs` (`protected`) and
`materialize/document/mod.rs`, the runner's timer in `runner/requests.rs`.
Plan unit M5.8, design 4.9.

A lease is a `leases` row (schema step 10): a path and an owner, `manual` or
`pid:<pid>:<start>`. `lease::protect(state_dir, path, owner)` adds one (twice
is once), `unprotect` removes the path's manual leases and returns how many,
and `leases` lists them; all three go through a `Board`, so they work before
an engine opened the ledger and from any process.

| Rule | How |
| --- | --- |
| A live lease blocks installs | Materialize asks `Leases::live` before it installs a file or writes a document. A live path gets a `protected` row; its plan is blocked and looked at again on later pumps, like `missing_object`. |
| A process lease is live while its process is | The `ProcessProbe` returns the start time of a process ID, `None` when it is gone. `SystemProbe` runs `ps -o lstart= -p <pid>` with `LC_ALL=C`, words joined by single spaces; a `ps` that cannot run counts as gone. A recorded start that differs (a recycled ID) is not live. An install trusts a live answer for 5 s; `Engine::set_probe` swaps the probe in tests. |
| Leases are checked | When an install needs the path, and by the runner every 5 s and before each pass starts (`Engine::check_leases`). |
| A lease ends | By `unprotect`, or when the check finds its process gone. The check removes dead rows, clears the `protected` row of every path with no lease left, hints the path and marks its targets dirty (`Ledger::redirty_path`), and returns those paths; the runner counts them as a local change. |
| Capture and publish never wait | Capture does not read leases. A save under a lease is a local revision like any other; once the lease ends, resolve sees both candidates and the newer wins, the other restorable. |

`Status::leases` and `brain sync status` list every lease with its owner.

## Simulation

Code: `crates/brain-sync/src/testing/sim/`, `tests/simulation.rs`. Plan unit
M3.5, design 6 (simulation row) and 1 (correctness criteria).

A seeded world of 2 to 4 replicas shares one `MemoryRemote`. Each replica has
its own directories, a `ManualClock` with a fixed skew of up to ten minutes
either way, and a `LineTable` on `data/table.txt`. The large threshold is 64
bytes, so both the small and the large slots carry blobs. The delete guard
keeps its default: with 6 files and 4 rows no pass deletes more than ten
entities.

**Operations.** 200 per run, each chosen by weight from the seed's
generator alone, never from the world's state, so one seed always makes the
same operations. An edit whose subject is missing does nothing.

| Operation | Weight | Detail |
| --- | --- | --- |
| Save a file | 18 | One of 6 paths, content one of 3 tokens repeated 1, 2 or 16 times (equal content happens; the longest are large blobs), saved in place or through a rename. The modification time is the replica's clock plus a sub-millisecond part no install has. The path is hinted, as the watcher would. |
| Delete a file | 6 | |
| Set a cell | 12 | 4 rows, 3 fields, 3 values, of a row the replica's table has |
| Add a row | 6 | The row line and its first field |
| Delete a row | 4 | The row line and its field lines. A table left with no lines is removed, as the adapter does. |
| Step a replica | 36 | One `step` with a random capture (none, hints or reconcile) and a random subset of publish, discover and materialize |
| Hold or release a key prefix | 4 | `objects/`, `logs/`, `heads/` or `format.json` |
| Fail the next 1 to 3 remote calls | 3 | `MemoryRemote::fail_next` |
| Crash a replica | 3 | A random `CrashPoint` (all of `ALL` and `AfterTableWrite`), steps with all work until it fires (at most 40), then a new engine on the same directories. A point not reached is a plain restart. |
| Advance the clocks | 8 | 1 ms to 2 minutes |

Every engine runs with the `unpaced_polls` test hook: each step polls every
running job, so a run does not depend on wall-clock time between steps.
Replica and stream ids are still random, so a tie between two edits with the
same `at` can break either way when a seed is replayed.

A step error the run did not inject (a test crash or `injected failure`) fails
the run.

**Quiescence.** After the 200th operation: release every hold, clear the
injected failures and the hooks, advance the clocks two minutes so every
object waiting after a failed transfer is due, then run each replica to
settled (all work, a reconcile first), round after round, until a whole
round captures, publishes, discovers and applies nothing. More than 20 rounds
fails the run.

**Invariants** at quiescence:

1. Every replica's tree is identical: each file byte for byte, the table by
   its cells (an adapter keeps each replica's line order, contract 5.9). The
   tree shows the winners: each file holds its winner's blob, no file sits
   where a winner is `Deleted` or no candidate exists, and the table holds
   the row rule's desired cells.
2. Every replica's candidates are identical for every target and equal the
   oracle (`testing::oracle::reduce`) over every revision in the remote.
3. Every revision any replica recorded is in the remote's segments exactly
   once, and every stream's sequences run from 1 without a gap.
4. No saved edit is lost. Every save the run made is logged with its target
   and value (a file's digest, a cell's text, a row's `Present`). Unless a
   later operation on the same replica replaced that target before that
   replica next ran capture, some mutation in the remote has that target and
   value. "Ran capture" means a step that returned `Ok`, had made first
   contact, and asked for capture: a reconcile (or one still owed) sees every
   edit, a hinted capture sees the edits hinted since the engine opened. A
   table edit replaces the cells it changed, and deleting a row replaces the
   row and its fields.
5. Nothing is resurrected. No replica has a file whose winner is `Deleted`,
   and no candidate is observed by a known mutation on its target.

**Running and replaying.** `seeds_1_to_100` runs in the default suite and
`soak` (ignored) runs seeds 1 to 5,000; both spread the seeds over every core.
Measured in release on an Apple M4 Max: 100 seeds in about 20 s, the soak in
about 15 minutes (5.6 seeds per second), bound by the installs' drive flushes
rather than by CPU. A failure names its seed. Replay one seed, printing every operation, what each
step reported and each quiescence round:

```sh
SIM_SEED=<n> cargo test --profile fast-test -p brain-sync --test simulation replay -- --nocapture
```

## Migration

Plan milestone M6, design 5. A Mac moves to the engine by installing Brain
0.112.0 (`SYNC_ENGINE_VERSION`) or later; nothing is run by hand.

### Binding (M6.1)

`src/startup_migration/sync_engine.rs` is an ordinary startup migration with
`up` and `down`, and `src/sync/v2/binding.rs` holds its pure rules.

| Step | What happens |
| --- | --- |
| `up`, every invocation | Each enabled and complete `sync` block gains `/<v2_path>/**` in `exclude` once. One with no `protocol` key also gains `protocol` 2 and `v2_path` (`brain-sync-v2` unless set). A `protocol` of any value stays, so `1` pins the legacy engine. Offline; the registry lock is taken only when a block changes. |
| Next runner | Genesis or join, as ordinary runner work (M6.2, M6.3). |
| `down`, a downgrade below 0.112.0 | Stops each bound workspace's runner, enabled or not. Then, workspace by workspace: reads the saved legacy manifest, `<store>/legacy-manifest.json` or else `<state_dir>/legacy-manifest.json`, and the legacy root's `.config/workspace.json` before it writes anything of that workspace; decides with `restore/decide.rs` (below) and writes what it decided (`copyto --ignore-times`, then a read-back); records the store's path in `<state_dir>/store-path`; and removes `protocol` and `v2_path`. The exclude and `<cache>/sync-v2/` stay. A workspace that fails stays bound and the others go on (M6 review). |
| `up` after a downgrade | A block with no `v2_path` is bound to the path in `<state_dir>/store-path` when there is one, so the kept ledger, which marks blobs uploaded under that store, never points at another (M6 review). |
| Installer | `brain __migrate` and the skills refresh route stop every runner that has a `sync-v2` state directory before they take the exclusive invocation guard (C9). |
| `enabled: false` on a bound block | The binding stays, but nothing syncs. `sync::v2::engine_active` (switched on, configured, protocol 2) gates every surface that starts a runner, records a request or binds the TUI: the runner exits without taking its lock, task commands leave no hint, the TUI starts neither the engine nor the legacy services, startup sends no request, and `brain check` falls back to the "not configured" guidance. `brain sync` and the conflict commands that ask the runner refuse with a pointer to `brain sync setup`; `status`, `setup`, `conflicts --json`, `protect` and `unprotect` still work. `Protocol::of` alone still routes `down`. |

**The TUI follows the binding (M7.6 B2).** A running shell re-reads its
workspace's `sync` block at most every 500 ms
(`tui/sync_engine/source.rs`: a `stat` of the machine registry, a read only
when its modification time, size or inode changed) and moves to what
`engine_active` and `Protocol::of` now say, through the same planner as at
launch (`tui/sync_engine/mode.rs`). A registry that cannot be read is no
answer. Leaving an engine drains it, both ways, so the two never sync the
tree at once. Leaving the engine drops the frontend lease and enqueues one
`Stop` naming the runner (`client::ask_stop`), never waiting; the next mode,
the engine again included, starts on the first status poll that shows no
runner, and a status that cannot be read keeps the drain waiting. Leaving
the legacy engine stops its watcher and puller; the runner starts (the
lease and one `Discover`) on the first poll that finds no live legacy sync
(`current.json` with a live owner). Section 7 of the cut-over runbook still
asks to quit Brain before a pin or an unpin; an open TUI is safe either way.

`<state_dir>/legacy-manifest.json` is the copy the raising Mac keeps of the
manifest as it was before its most recent raise (M6.2, M7.6 B3); `down` uses
it when the store
has none, because genesis raises the manifest before it writes the store's
copy. With neither copy, a remote manifest whose minimum is
`SYNC_ENGINE_VERSION` or later refuses that workspace's downgrade when the
legacy engine synced its bucket: every downgrade target is older, so
unbinding would leave an older Brain refused. The message says where the
original is: the Mac that built the store keeps it at
`sync-v2/legacy-manifest.json` in that workspace's cache. A legacy root
whose top level (`rclone lsf`) holds nothing but `.config/` and the store is
a bucket `brain sync setup` set up under the new engine (genesis's
fresh-store rule): it has no original, so the workspace is unbound with its
remote untouched, and a warning says an older Brain cannot sync it.

**What `down` writes (M7.6 B3).** `restore/decide.rs` decides from the
remote manifest's `minimum_brain_version`:

| Remote minimum | `down` |
| --- | --- |
| No manifest, or a blank one | Writes nothing |
| Unreadable | Refuses that workspace, with or without a saved copy, and names the remedy: copy `<v2_path>/legacy-manifest.json` over `.config/workspace.json` |
| Below `SYNC_ENGINE_VERSION` | Writes nothing: never raised, already restored by the other Mac, or changed since a restore |
| `SYNC_ENGINE_VERSION`, a saved copy | Puts the copy's minimum back and keeps every other field: the copy's exact bytes when nothing else changed, otherwise the remote's fields with that minimum, validated and written like the raise, with one line saying the other changes were kept |
| Above it, a saved copy | Refuses: a newer Brain raised it, and every rollback target is older (owner answer Q2) |
| Raised, no saved copy | The rules above: unbound with its remote untouched when the bucket holds only `.config/` and the store, otherwise refused |

A saved copy whose own minimum is the engine's Brain or later is refused as
corrupt; Brain never keeps one.

`down` concludes that the store saved nothing only from a store listing that
succeeded (rclone exit 0 without the file, or 3/4 for a missing directory or
file). A failure while reading, including a saved copy that is invalid or
names another workspace and a bound block without a bucket or credentials
(sync switched off still counts as reachable), changes nothing of that
workspace, and a write that fails later leaves it bound too. Either way the
other workspaces still return; the downgrade then fails, naming each
workspace that stays on the new engine with its reason and the ones already
returned, and says to fix it and run the downgrade again.

### Genesis (M6.2)

The first runner of a ledger chooses its mode before its engine opens
(`src/sync/v2/migrate/mod.rs`). The ledger decides first: an unfinished
genesis resumes, and a ledger that made contact or finished its genesis is
ordinary. On a first contact the remote decides:

| `format.json` | Legacy `.config/workspace.json` | Mode |
| --- | --- | --- |
| absent | present | Genesis |
| absent | absent | Fresh store: the engine creates `format.json` |
| present | any | Join (M6.3) |

**Every runner start** (`migrate/manifest.rs`), whatever the mode and
before the engine opens, makes the legacy remote manifest require the new
engine (C21). A downgrade puts back the minimum it had, and the store
remains, so upgrading again is a join or an ordinary start, not a genesis:
without this a Mac left on an older Brain could sync with the legacy engine
beside a Mac on the new one. The Mac that raises keeps the manifest exactly
as it found it, the pre-raise manifest, in two copies a downgrade reads;
both are refreshed at every raise (M7.6 B3), so a rollback can be repeated:

1. The legacy remote manifest is fetched (`start_get_legacy`) and checked
   to belong to this workspace. One whose minimum is `SYNC_ENGINE_VERSION`
   or later is left alone and no copy is written: an older Brain refuses it
   already.
2. A re-raise, where the store already holds `legacy-manifest.json` (a
   downgrade restored the manifest since), overwrites it with the pre-raise
   manifest and reads it back. A raise that then fails leaves a copy equal
   to the unraised remote, which `down` leaves alone.
3. The pre-raise manifest replaces `<state_dir>/legacy-manifest.json`, mode
   0600.
4. It is written back with `minimum_brain_version` raised to
   `SYNC_ENGINE_VERSION` (`start_put_legacy`), then read back. On a first
   contact nothing is under the store's prefix yet.
5. A first raise saves the pre-raise manifest in the store only now, and
   reads it back (C21).

On a first contact a failure stops the runner with nothing written. On an
established store (an ordinary start or a resumed genesis) a failure is
logged and the runner goes on, so a Mac offline at start still captures;
the next start raises it. A resumed genesis whose manifest had to be raised
again was rolled back meanwhile: Brain drops its listing
(`brain_sync::genesis::forget_listing`), and the engine lists the legacy
tree again.

**Genesis, Brain's part** (`migrate/genesis.rs`). Legacy conflict copies
are tidied first ([below](#legacy-conflict-copies-m64)). A manifest that step 1 found already raised needs
a saved copy: the copy this Mac kept, saved in the store only when the store
holds none (this Mac's copy can be older than one another Mac saved since),
or else the store's `legacy-manifest.json`, taken back into the state
directory. With neither,
a legacy tree that holds nothing outside `.config/` is a bucket `brain sync
setup` just wrote its manifest (and ownership claims) into, with its own
version: nothing is kept or saved, and the engine opens without
`legacy_reuse`, building a fresh store. A populated legacy tree means a
migration lost the only copy of its original (a state directory lost
between steps 4 and 5): the runner refuses, naming the path and saying to
finish the migration on the Mac that started it, since nothing could roll
it back (see `docs/decisions.md`). Telling the two apart lists the legacy
tree, for at most two minutes; a tree that takes longer is populated. A
manifest of another workspace, or one this Brain cannot read, fails with
nothing written.

**The engine's part** (`crates/brain-sync/src/genesis/`), with
`EngineConfig::legacy_reuse` set. A ledger that never made contact records
`meta.genesis = running` when its engine opens; from then on every engine on
that ledger resumes it, whatever the setting.

1. The store check creates `format.json` as usual.
2. Capture runs as usual, and the same streaming read that takes a file's
   SHA-256 also takes its SHA-1, stored on the blob row. A reconcile capture
   that read the whole root moves `meta.genesis` to `captured`; a pass that
   could not list the root does not.
3. Once the outbox holds something, `start_list_legacy` runs as a job in
   the listing slot, taking its first-come turn there with catch-ups and
   repair (M7.6 B11), polled like any transfer, so a step never waits for
   it, discover cycles go on, and a stop is answered at once. No blob is copied
   or uploaded until the listing is kept in `legacy_objects` and
   `meta.genesis_listed`, so a restart never lists again; revisions with no
   blob are placed meanwhile. A failed listing is not the step's error: it
   is tried again after a failed transfer's retry delay. The job is polled
   on every step, whatever the step asks, so one that outlives the genesis
   (repair uploaded the held blobs and genesis ended) is polled until it
   ends and its entries dropped; before, nothing polled it again and it held
   the listing slot for the session, so no catch-up or repair listing ran.
4. For each blob the remote lacks, a legacy file at a path whose entry holds
   the blob matches when the sizes are equal and the SHA-1s are equal, or,
   for a legacy file listed without a SHA-1 (crypt, a large B2 file), the
   modification times are equal to the millisecond. A match is a
   `start_copy_from_legacy` job, alone in the small or the large upload slot
   by size, so a large copy never holds notes back. Anything else is
   uploaded as usual. A failed copy is uploaded instead, at once.
5. A finished copy counts as remote only once it is checked
   (`genesis/check.rs`): the object `stat` shows has the blob's size, and
   its SHA-1 when the remote lists one equals the blob's; without one to
   compare, `stat_legacy` must show the source unchanged since its listing
   (size, modification time, SHA-1). The legacy file may have changed
   between its listing and its copy. A rejected copy's object is deleted,
   again on each scan until it is gone, and the blob is uploaded. A crypt
   remote shows neither SHA-1, so a source changed to the same size and
   time is not caught there.
6. Once the phase is `captured`, no blob job runs and the outbox is empty,
   `meta.genesis` becomes `done`, `legacy_objects` is dropped and
   `blobs.sha1` too.

A crash resumes: a blob already remote is skipped, the listing is kept, and
a copy in flight is started again. Nothing under the legacy root is written
or deleted apart from `.config/workspace.json` in step 3.

**Report.** While a genesis runs, the runner rewrites
`<state_dir>/migration-report.json` every second from
`brain_sync::genesis::progress` (`migrate/report/`): `mode`, `started_ms`,
`finished_ms`, the distinct file contents captured (`files`, `bytes`), how
many the store holds (`in_store`), `copied_by_hash`, `copied_by_time` and
`uploaded` (files and bytes each), `pending` rows by kind,
`legacy_listed`, and `legacy_copies` (M6.4). `brain sync status` shows one `Migration` row from it:
progress while it runs, a summary once it is done.

**Usability during genesis (M7.0).** Opening the TUI and launching an agent
session stay usable while a genesis is in flight, whether the genesis was
already running or opening Brain itself started it.
`tests/sync_engine/never_blocks.rs` pins both paths
(`the_tui_opens_and_starts_its_agent_during_a_genesis` and
`opening_the_tui_starts_a_genesis_while_its_agent_stays_usable`) using the
held-transfer technique of M5.10 (a 4 MiB file copied at 32 KiB/s): the TUI
opens, launches its stub agent, quits, and reopens with a fresh agent session
while the genesis copy is still in flight and the object has not arrived in
the store yet.

### Portable files before first contact (M5 backlog, M6 review, M7.0)

`sync::v2::contact` answers whether Brain may write portable files of its
own into a root yet. A workspace bound to the new engine with sync on
waits while its ledger has not made first contact (C16) and while a join it
started still installs (`brain_sync::join::progress` running); an
unreadable ledger waits too. A legacy `sync` block this binary's start-up
binds (`binding::bound_at_start`: ready, with no `protocol` key) counts as
bound already (M6.7d): the start-up migrations run in version order, so the
lifecycle and skill migrations among them run before the one that binds the
block, and otherwise saw a legacy workspace, which never waits.

| Writer | Waits | While waiting |
| --- | --- | --- |
| The access mode (`access::ensure_portable_access_mode`, from workspace bootstrap and the registry-only bootstrap) | On every such root (`contact::awaiting`) | Skipped; a missing mode reads as `unrestricted`. The first command after that adds it when the remote's config has none. |
| The managed package, whose `AGENTS.md` is portable (`InstallIdentity::awaits_contact`, `contact::package_waits`) | On an empty root only (M5's emptiness rule), from the first command until its owed seed is written (`workspace::initialize::engine_seed`: contact made, the runner idle, nothing left to install) | Not published (`skills::reconcile::synchronize_locked` returns unchanged). An agent launch composes the instructions and extension snapshot in memory from the root and the last receipt (`skills::generation`), writing nothing. The first refresh afterwards publishes, adopting the `AGENTS.md` the join installed. |
| Agent lifecycle files (`.claude/settings.json`, `.claude/brain-hooks/*`, `.codex/hooks.json`, `.brain/hooks/*`, `.opencode/plugins/brain.js`), from `startup_migration::lifecycle`, `startup_migration::receiver_lifecycle_observation`, `tui::runtime::builder`, and `tui::app_actions::triage` | On every such root (`contact::awaiting` / `contact::awaiting_record`, including blocks `bound_at_start`) | Skipped; nothing is written before first contact or while a join installs. Once first contact and any join complete, Brain regenerates only what is missing (`startup_migration::install_missing_workspace_hooks` right after `brain sync` completes first contact, and normal reconciliation on subsequent commands). Customized copies installed from the store survive with no conflict: existing static files are not overwritten during post-contact missing-only regeneration, and existing `.claude/settings.json` / `.codex/hooks.json` files that already carry Brain's hooks keep their exact bytes, formatting, and hook order. |

`tests/sync_engine/fresh_join_startup.rs` pins both the `AGENTS.md` rule and
the agent lifecycle rule (E1): a joining Mac writes none of the lifecycle
files before first contact (via CLI or TUI), keeps customized copies of
`.claude/settings.json` and `.codex/hooks.json` installed from the store
with no differing path and no conflict, and regenerates any lifecycle files
the store lacked once contact completes.

**Known limit: waiting can come before the binding** (M6.7d review).
`bound_at_start` answers for a block the start binds, but only a start
whose migration stamp already equals this binary's version reconciles every
migration, the binding (0.112) among them. A start that upgrades from a
stamp at 0.112 or later runs only the migrations introduced since. A
complete block without `protocol` that a registry gains after the Mac's
stamp passed 0.112 therefore waits through that start unbound, and the
binding binds it at the next start, once the stamp records this version.
The stamp is written best effort (`run_current_prepared`): while it cannot
be written, every start upgrades again, the binding never runs, and the
root keeps waiting.

A root that already holds a workspace publishes its package as before: it
renders the same `AGENTS.md` as the other Mac, which the join adopts.
Deferring that publish past contact made two Macs each create the file
while the sync installed the other's identical copy, and the package
transaction refused, then moved the installed copy aside on rollback.

### Join (M6.3)

A first contact with a store whose `format.json` exists is a join: the
second Mac of a migration, a Mac that lost its state directory, or a new Mac
with an empty root. Brain's part is the conflict-copy cleanup
([below](#legacy-conflict-copies-m64)) and, like every start, the
legacy manifest raise; after a genesis that raise finds the manifest already
raised and writes nothing. A join changes nothing in the remote but its own
publishes.

The rest is the engine's first-contact rule (C16, contract 5.3): the first
discover cycle completes before the first capture. Each path is then seen
for the first time, by capture, or for a table by the guarded write's
`decide`, which may come first:

| Local path | Store | Outcome | Noted as |
| --- | --- | --- | --- |
| Same bytes, or the same cells | Has it | Adopted: no revision, no download | `adopted` |
| Absent | Has it | Installed. Never read as a deletion: nothing was on disk for it in this ledger | `installed` |
| Present | Knows nothing of it | Published as new | `published` |
| Different bytes or cells | Has it, or deleted it | A candidate stamped with its modification time beside the store's: the newer wins and the other is a conflict loser, restorable on every Mac | `differing`, with `newer` |

**Tables against the legacy baseline** (milestone review). A table's cells
all carry its file's one modification time, so without more the table
written last would win every differing cell and quietly undo the other
Mac's edits. On a first contact with a store, Brain stages the legacy
engine's CSV baselines (`<workspace-cache>/sync/baselines/tasks.csv` and
`habits.csv`, the three-way merge base its last sync left) as
`<sync-v2>/join-base/`, laid out like the root with the root's
`tasks/SCHEMA.json` (`migrate/join_base.rs`), and passes it as
`EngineConfig::join_base`; a resumed join finds it there. For a table the
store knows cells of, the engine reads the base with the table's own
adapter (`capture/first_sight.rs`) and only the cells that differ from it
are edits:

| Local cell | Store's winner | Outcome |
| --- | --- | --- |
| Equals the base | Any, or none | Not an edit: adopted as what is on disk, so the store's value is written, and a row the store no longer has is removed |
| Differs from the base | Equals the base | An edit observing the store's base-equal candidates: it supersedes them whatever the times |
| Differs from the base | Differs from it too | A concurrent edit, the newer current and the other restorable |
| Gone, its row in the base | Any | A tombstone observing the store's base-equal row and fields; a row already gone everywhere records nothing |

A base the adapter cannot read (missing, not the current task schema)
counts as none. Without a base every differing cell is an edit stamped with
the file's modification time: the newer table wins each one, the other is
restorable, and a row the store knows nothing of is published as new, so a
task deleted on the first Mac whose deletion never reached this one comes
back. The runbook's first step (sync both Macs with the legacy engine)
prevents that. `.METADATA.json` documents have no legacy baseline.

For a table, a cell both sides changed makes the table differing; it is
newer locally only when every such local cell wins. A row only this replica
added is published as new and noted in `join_rows`. On an empty root only
what Brain wrote there before the join saw the store can be noted as
differing: its task tables then hold a header and no cells, so they are
never noted, and every other file arrives as an install (M6.7d).

**Layout** (M6.7c, decision R). A joined Mac may lay out a table or a
metadata document differently from the first Mac. A Mac that installs rows
it lacked appends them sorted by `task_uuid` (the table adapter's write,
step 3), and one that installs a document writes its keys sorted, pretty,
with a project's `tasks` last (the metadata adapter's write, steps 4 to 6),
whatever row order, key order or spacing the first Mac's file has. Merging
is cell by cell: a table's rows are keyed by `task_uuid` and its cells by
column name, a document's cells by key with canonical values, so the same
cells in another layout are adopted, never a conflict, and a later edit on
either Mac publishes only the cells it changed. Nothing rewrites,
normalizes or reorders an existing file to match another Mac, and the wire
carries no layout. Row, key and column order carry no meaning in Brain (see
`docs/decisions.md`), with one known display leak: a task view sorted with
`--sort defer` keeps tied tasks in file order, so two Macs can list ties in
another order (a backlog item, unchanged). The rehearsal and
`tests/sync_engine/fresh_join.rs` therefore compare a joined Mac's tree by
content ([Rehearsal](#rehearsal)).

**When it runs** (`crates/brain-sync/src/join/`). The join starts just
before the first discover cycle's completion is recorded, unless a genesis
runs or the ledger knows no revision of another replica. Until it ends,
capture and `decide` note each path they see for the first time (no `disk`
value) before recording anything, keyed by path, so a crash in between
notes it again; an install's commit notes a file or table it created where
nothing was. It moves to `captured` with the first reconcile capture of the
whole root, and to `done` at the end of the first step after that in which
nothing waits to be captured, published, discovered or installed. Later work
is not counted.

**Report.** `migrate::prepare` says whether a genesis or a join is under
way or may start (`Prepared::report`: a genesis that keeps its original, a
resumed one, a first contact with a store, a join a stopped runner left
unfinished), and only then does the runner start its reporter
(`migrate/report/reporter.rs`). It writes `mode: "join"`, `started_ms`,
`finished_ms` and `join`: `adopted`, `installed`, `published`, `differing`
(path to `local` or `remote`) and `local_rows`, from
`brain_sync::join::progress`, every second until the join is done, and stops
early on a ledger that made contact with neither under way (a store that
held no other replica's revisions). `brain sync status` shows the counts and, when
any path differs, where to review the kept versions:

```text
  Migration     joined the store 5 min ago: 412 adopted, 0 installed, 1 published as new, 1 differing (0 newer here, 1 newer in the store)
    both versions are kept; review them with `brain sync conflicts -w family`
```

### Legacy conflict copies (M6.4)

The legacy engine left the losing side of a conflict beside its original,
as `name (conflict <host> <date>).ext` or rclone's raw
`name.__brainconflict__<n>`, and excluded both forms from sync. v2 makes no
conflict copies and no longer excludes those names (C8), so before a
genesis or a join opens its engine, `migrate::legacy_copies::tidy` settles
each one under the root, recognized by `crate::sync::conflicts`
(`parse_conflict_name`, `marker_original`):

| The copy | Outcome | Listed as |
| --- | --- | --- |
| Its original is a regular file beside it with the same bytes, read through to the last byte | Removed | counted in `removed` |
| Its bytes differ from the original's | Kept as an ordinary file, which then syncs like any other | `differs` |
| No regular file at the original's path (absent, a directory, a symlink) | Kept | `no_original` |
| It or its original could not be read, changed while compared, or the copy could not be removed | Kept | `unreadable` |

Nothing is removed unless that comparison found the bytes equal. The walk
follows no symlink: a linked directory is not descended, a linked copy is
not a copy, and a linked original is no original. Each file is opened and
checked to be the file its `lstat` saw, so a link swapped in meanwhile is
never read through.

It runs once per ledger. `<state_dir>/legacy-copies.json` (mode 0600)
records that it ran, with `removed` and `kept` (path to reason); every later
start finds it and does nothing, so a copy made since, by hand or by a
legacy sync after a rollback, is left alone. A crash before the record is
written only repeats the walk, which removes nothing but identical copies.
The cleanup reads and writes only the local root and the state directory,
never the remote.

The reporter copies the record into `migration-report.json` as
`legacy_copies`, with each kept path, and `brain sync status` adds counts
only, under the `Migration` row:

```text
    legacy conflict copies: 3 removed as identical, 2 kept as files (listed in migration-report.json)
```

### Rollout order

The migration is safe only in this order, which the cut-over runbook
follows:

1. Sync both Macs with the legacy engine until neither has anything to do.
2. Upgrade Mac A, then wait until `brain sync status -w <workspace>` on A
   shows the store built (genesis done) before upgrading Mac B. A Mac that
   upgrades while genesis runs joins an unfinished store, and one that
   starts before `format.json` exists runs a genesis of its own.
3. Upgrade Mac B: it joins. Until it does, B is on an older Brain and the
   raised remote manifest refuses its legacy syncs; it stays refused until
   A rolls back.
4. A rollback applies to both Macs. The store exclude is added by the new
   version's `up` and kept by `down`, so a Mac that never ran the new
   version has none: after A rolls back, its legacy sync would download the
   store as files. Upgrade that Mac first, or roll both back, before running
   legacy syncs on an older Brain.
5. `"protocol": 1` pins a workspace to the legacy engine on a Mac running
   Brain 0.112.0 or later, whose version the raised minimum does not block.
   Never pin one Mac while another is on the new engine: the two engines
   would sync the same bucket side by side.
6. Upgrading again after a rollback follows the same order: Mac A first,
   then Mac B once A's `brain sync -w <workspace>` completes. A's first
   runner start saves the bucket's manifest as it is then (M7.6 B3), so a
   change made on the legacy engine survives the next rollback. The kept
   store is rejoined, with no new genesis.

## Rehearsal

The rehearsal (M6.6, design 6) runs the whole migration on copy-on-write
clones of a real workspace, against a local remote seeded the way the legacy
engine left the bucket. It is the opt-in test
`tests/sync_engine/rehearsal.rs`, with its helpers under
`tests/sync_engine/rehearsal/`. The workspace is only read, through
`cp -cR` clones; everything else lives in one scratch directory, removed at
the end, also when the test fails.

```sh
BRAIN_REHEARSAL_ROOT=<workspace root> \
  cargo test --release --test sync_engine rehearsal -- --ignored --nocapture --test-threads 1
```

Run it with `HOME` and `XDG_CONFIG_HOME` pointed at a scratch directory, as
every manual run is (see "Running the tests"). Each Mac it builds has its
own scratch home besides.

| Variable | Meaning |
| --- | --- |
| `BRAIN_REHEARSAL_ROOT` | The workspace root to clone. Unset, the test returns at once with a note. |
| `BRAIN_REHEARSAL_SCRATCH` | Where the scratch directory is made. Default: the system temp directory. It must be on the root's volume, or the test stops: clones work only within one volume. |
| `BRAIN_REHEARSAL_LIMIT_MINUTES` | How long one phase may take before the test fails. Default 240. |
| `BRAIN_REHEARSAL_SHOW_PATHS` | Set to show, in the terminal only, a failed command's output, a backoff's error and the paths where two trees differ, layout-only pairs included. Each may name workspace files. |
| `BRAIN_REHEARSAL_GENERATE` | For the companion test `rehearsal_generates_a_synthetic_root`: a new or empty directory to write a synthetic root into (2,000 invented small files across nested directories, a task store whose rows are not in `task_uuid` order and that holds a display ID twice, two tasks without one and a habit occurrence twice, project and resource metadata in the layouts Brain's writers and people leave, the `AGENTS.md` an older Brain wrote, a `CLAUDE.md` and a skill extension source, one 200 MiB file). Use it to try the rehearsal without real data. |

What it does:

1. **Preflight.** Copies a 512 MiB file through an rclone daemon between two
   scratch directories and reads free space with `df -k` before and after.
   If the copy used about its size, the remote does not clone, and the run
   would need twice the workspace's size free: the test stops and says so.
2. Clones the root to `mac-a/workspace` and `mac-b/workspace`, and to the
   remote's legacy tree, beside a legacy workspace manifest whose minimum is
   a Brain from before the new engine. Each Mac's registry holds a legacy
   `sync` block (no `protocol`) for that tree, through the alias shim, which
   here leaves rclone's cloning on.
3. **Genesis.** Mac A runs an ordinary command, which binds it, then
   `brain sync`. Records how long `brain sync` took, how long until the
   report says done, and the report: contents and bytes, in the store,
   copied server-side by hash and by time, uploaded, legacy files listed,
   legacy conflict copies, pending by kind. Also how many synced files A's
   own start-up wrote that the root lacks, which explains uploads.
4. **A new Mac.** Mac C starts from a root holding only the workspace
   manifest, runs a task command (which creates its empty task store; an
   absent table is invalid, never empty, C19) and `brain sync`, and waits
   until its join is done and its runner idle. Its tree must equal A's in
   content (`rehearsal/content.rs`), leaving out what the engine never
   syncs (the built-in and configured excludes, Brain's own names, files
   over `max_size`, links and non-UTF-8 names). Path, size and SHA-256
   decide first. A pair whose bytes differ is equal in content, and counted
   as `layout only`, only when it is a `.METADATA.json` whose JSON values
   are equal (key order, spacing, escapes and the trailing newline aside)
   or a claimed table (`tasks/tasks.csv`, `tasks/habits.csv`) with the same
   columns and the same rows as cells by column name, in any row or column
   order, a duplicated row counting twice. A side that does not parse (not
   JSON, a repeated key, a ragged row, a repeated column) makes the pair
   differ, and any other file must have the same bytes: a joined Mac may
   lay those two kinds out otherwise ([Join](#join-m63)), never anything
   else. The test asserts 0 differing and 0 only on either side; layout-only
   pairs are allowed, and the record counts them:
   `REHEARSAL Mac C against A: <n> files compared, <n> only on A, <n> only
   on C, <n> differing, <n> layout only`. No conflicts. Each group of paths
   where the trees disagree (differing, layout only, only on A, only on C)
   is then described by category, one line per facet (see below); its
   `kind` facet splits the layout-only pairs into metadata documents and
   claimed tables. The paths C's join noted as differing (a file C held
   before it saw the store, beside another version there) are described
   the same way, as `Mac C's join, differing by <facet>`, with a `newer`
   facet (`here`, `in the store`) for the side whose version won.
5. **The second Mac.** Mac B, a clone like A, joins. Its report must say
   everything adopted: 0 installed, 0 published, 0 differing, 0 task rows
   only on B, and 0 conflicts. Any path its join noted as differing is
   described as C's are.
6. **No change.** `brain sync` on A again, with its duration.

The output is counts, durations and fixed category labels only, on lines
starting `REHEARSAL`. No file name from the workspace is printed, logged or
written to a file, with one exception: when a Mac has pending rows, their
paths are printed to the terminal between `TERMINAL ONLY` markers, beside
the counts by kind. Do not copy them anywhere. `BRAIN_REHEARSAL_SHOW_PATHS`
adds the paths where C and A disagree, under `only on A`, `only on C`,
`differing` and `layout only`, also in the terminal only.

**Where C and A disagree, by category** (`rehearsal/categorize.rs`). For
each non-empty group the record prints
`Mac C against A, <group> by <facet>: <label> <count>, ...`. Every label is
a fixed string of the test, never text read from the workspace, so these
lines are safe to copy into a report. A file counts once per label; the
size and content facets need the file on both sides.

| Facet | Labels |
| --- | --- |
| `kind` | `metadata document` (a `.METADATA.json`), `claimed table` (`tasks/tasks.csv`, `tasks/habits.csv`), `other file` |
| `extension` | `md`, `json`, `csv`, or `other` for any other extension or none; an unknown extension is never printed |
| `size on C` | `equal`; `smaller` or `larger` `by under 1 KiB`, `by under 64 KiB`, `by 64 KiB or more` |
| `key only on A`, `key only on C`, `value differs` | A JSON document's top-level key, named only when Brain's project or resource schema defines it (`name`, `namespace`, `title`, `status`, `priority`, `due`, `directory`, `tasks`, `deleted_backlog_tasks`, `zotero_key`, `authors`, `year`, `item_type`, `type`, `collection`, `tags`, `attachments`); any other is `other key`. Values are never printed. |
| `layout` | A JSON document's `key order differs`, `indentation differs`, `trailing newline differs`, or, when none of those and no key differs, `other spacing or escapes differ` |
| `json` | `not one object on A or C` |
| `table` | Rows compared by `task_uuid`: `same columns in another order`, `columns differ`, `rows only on A`, `rows only on C`, `a row's cells differ`, `row order differs`, or, when the parsed tables are equal, `quoting or line endings differ` |
| `column differs` | For a table whose rows' cells differ, each column a differing cell is in, named only when it is a column of the task or habit header Brain writes (the test's `TASKS_HEADER` and `HABITS_HEADER`); any other is `other column` |
| `rows whose cells differ` | How many rows both tables hold have other cells: `1`, `2 to 9`, `10 to 99`, `100 or more` |
| `Brain-managed name` | Any other file: its path when Brain's own writers use that fixed name (`AGENTS.md`, `CLAUDE.md`, `.config/config.json`, `.config/users.json`, `.config/personalization.json`, `projects/projects-lookup.csv`, `resources/zotero-lookup.csv`, and the agent lifecycle files `.claude/settings.json`, `.codex/hooks.json`, `.opencode/plugins/brain.js`, `.brain/hooks/*` and `.claude/brain-hooks/*` by their exact names), `a skill extension source` (under `.config/extensions/`), `a skill plugin file` (under `.config/plugins/`), or `other file` (`rehearsal/categorize_file.rs`) |
| `content` | Any other file that is not JSON: `differs only in whitespace` or `differs` |
| `bytes that differ` | Any other file: the bytes that differ at the same offset plus the bytes one side has past the other's end, `1`, `under 16`, `under 1 KiB`, `1 KiB or more` |
| `line endings` | Any other file: `differ` when the two hold another number of CRLF line ends, else `same` |
| `newer` | Only for a join's differing paths: `here` (the joined Mac's version won) or `in the store` |

### Real workspace numbers

One run on a copy-on-write clone of the owner's workspace (about 145 GB),
at the commit that closed M6, on the same volume with the local alias shim as
the bucket; nothing was uploaded. Counts and durations only.

| Step | Result |
| --- | --- |
| Mac A's tree | 7,685 synced files, 148,755 MiB, 40 entries left out |
| Genesis (Mac A) | `brain sync` returned after 1,251.8 s (the command waited for the pass), done 1,251.8 s after it started |
| Contents in the store | 6,229 distinct, 145,871 MiB |
| Server-side copies | 6,229 files by hash, 0 by time, 0 uploaded |
| Legacy listing | 11,308 files; legacy conflict copies 0 removed, 5 kept |
| Pending after genesis, Mac A | by kind: unsupported 9 |
| Mac C (empty root) join | settled in 674.2 s: 11 adopted, 7,125 installed, 0 published, 0 differing; pending by kind: none |
| Mac C against Mac A | 7,685 files compared, 0 only on either side, 0 differing, 548 equal in content but laid out differently (546 metadata documents, 2 task tables) |
| Mac B (clone of A) join | `brain sync` returned after 404.7 s, joined in 405.7 s: 7,136 adopted, 0 installed, 0 published, 0 differing, 0 task rows only here, 0 conflicts; pending by kind: unsupported 9 |
| No-change `brain sync` on A | 1.8 s |

The first real run (before the fixes recorded in the M6 progress entry) found
47 and then 2 differing files on Mac C; the second run above is the record.

## Running the tests

| Purpose | Command |
| --- | --- |
| Engine tests (the fast loop) | `cargo test --profile fast-test -p brain-sync` |
| One engine test file | `cargo test --profile fast-test -p brain-sync --test <file>` |
| One Brain test file | `cargo test --profile fast-test --test <file>` |
| Brain unit tests of one module | `cargo test --profile fast-test --lib <module path>::` |
| Opt-in tests | add `-- --ignored`, with the environment the test names |
| Crash recovery, with the kill test (needs `rclone`) | `cargo test --profile fast-test -p brain-sync --test recovery` |
| Runner, requests and client | `cargo test --profile fast-test -p brain-sync --test runner --test runner_rows` |
| The runner as a process: kill and stop escalation (needs `rclone`, `python3`) | `cargo test --profile fast-test -p brain-sync --test runner_process` |
| Simulation soak, seeds 1 to 5,000 | `cargo test -p brain-sync --release --test simulation soak -- --ignored` |
| Replay one simulation seed | `SIM_SEED=<n> cargo test --profile fast-test -p brain-sync --test simulation replay -- --nocapture` |
| Real B2 micro-benchmark (M1.8, needs `.env`) | `cargo test -p brain-sync --test b2 -- --ignored --nocapture --test-threads 1` |
| Real B2 performance budgets (M7.1, needs `.env`) | `cargo test --release --test sync_engine b2 -- --ignored --nocapture --test-threads 1` |
| Scale and performance budgets (needs `rclone`; the 4 GB tests need 8 GB free) | `cargo test -p brain-sync --release --test scale -- --ignored --nocapture --test-threads 1` |
| Migration rehearsal on clones of a workspace (needs `rclone`, APFS; see "Rehearsal") | `BRAIN_REHEARSAL_ROOT=<root> cargo test --release --test sync_engine rehearsal -- --ignored --nocapture --test-threads 1` |
| Full suite | `cargo test --profile fast-test --workspace` |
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

### Budgets on real B2 (M7.1)

Measured on 2026-11-29 on an Apple M4 Max (`Mac16,5`, macOS 26.3.1, arm64) with
rclone v1.76.0, by
`cargo test --release --test sync_engine b2 -- --ignored --nocapture --test-threads 1`
against the nonproduction B2 bucket under `sync-engine-tests/<run uuid>/` (purged
on exit, verified 0 leftover object versions). Measured uplink from the 1 GiB
uploads: 159.9 Mbps plain (53.7 s), 119.7 Mbps crypt (71.8 s). Each timed row is
the median of five runs (twenty runs each for task command overhead). Engine
durations come from `attempts` rows written by the runner; command latency wraps
the process only where the budget is about the command. Batch download
(`start_get_objects`) was exercised on real B2 by syncing 6 files from Mac A to
Mac B in both modes.

| Operation | Budget | Plain B2 | Crypt B2 | Legacy |
| --- | --- | ---: | ---: | --- |
| No-change `brain sync`, runner warm | Under 1 s | 245 ms | 248 ms | 7.2 s |
| No-change `brain sync`, cold start | Under 2.5 s | 1,080 ms | 1,184 ms | 7.2 s |
| Small edit: end of debounce to durable | Under 1.5 s | 3,247 ms (accepted exception) | 3,686 ms (accepted exception) | 23.8 s for a pull with changes, nine processes |
| Idle poll | 1 call, 0 downloads | 1 call, 0 downloads (9 samples) | 1 call, 0 downloads (9 samples) | Full bidirectional listing |
| Change on Mac A visible on Mac B, both in use | Under 15 s | 5.68 s | 5.63 s | Up to 5 min |
| Sync overhead added to a local task command (20 runs) | Under 20 ms, zero rclone | +1.2 ms (37 vs 36 ms), 0 rclone | +0.7 ms (34 vs 34 ms), 0 rclone | Waits on the sync lock |
| Starting an agent session or daily triage during a 200 MB upload | Completes during upload | Pass (during upload) | Pass (during upload) | Refused or queued until the sync ends |
| Receiver run during a 200 MB upload | Starts within 3 s | 159 ms | 164 ms | Waits for the whole sync |
| Small edit while a 1 GB upload is in flight | Under 3 s | 1,121 ms | 1,210 ms | Queued behind the transfer |
| Peak memory during a 1 GB upload (runner / daemon) | Under 150 MB | 16.4 MiB runner (76.5 MiB daemon) | 16.2 MiB runner (668.7 MiB daemon) | Not applicable |
| Runner idle CPU (60 s, frontend lease) | Under 0.5 percent | 0.15 % (0.18 % daemon) | 0.28 % (0.28 % daemon) | One-second tree walk |
| Reconcile scan, 10,000 unchanged files (M2.8) | Under 100 ms, zero file reads | 81 ms, 0 files read | Same (local reconcile) | Not applicable |
| Cost of one small edit with 50,000 revisions of history (M2.8) | Same as with none | 0.44 ms vs 0.42 ms | Same (local ledger) | Not applicable |

**Fixes landed in M7.1.** On the first real-B2 pass, the receiver run during a
200 MB upload missed the 3 s budget (3,128 ms plain, 3,090 ms crypt) because
`Discover` requests did not join an active pass and `Reporter::checked()` waited
up to 1 s to flush `last_check`. Joining `Discover` onto an active pass and
flushing `last_check` immediately cut receiver start time to 159 ms plain and
164 ms crypt (pinned without timing in `crates/brain-sync/tests/runner.rs`).
M7.1 also capped short-slot job polling at 25 to 100 ms with a 25 ms in-flight
runner tick, routed single-object `start_put_objects` through `operations/copyfile`
on the cached remote fs, added `NoCheckDest: true` on unconditional overwrites
and downloads, and switched hot ledger queries (`live_frontends`, `record_attempt`)
to cached prepared statements.

**Why "Small edit: end of debounce to durable" missed 1.5 s.** Twelve of the
thirteen Design 7 rows pass with margin on both plain and encrypted B2. The only
missed row is `Small edit: end of debounce to durable` (3,247 ms plain, samples
`[5097, 4834, 3247, 2891, 3031]`; 3,686 ms crypt, samples
`[1066, 2069, 3698, 3904, 3686]`). A same-day run of the bare `RcloneDaemon`
micro-benchmark (`crates/brain-sync/tests/b2.rs::measure`, with no runner or
watcher) measured `start_put_objects` (1 blob) at 995 ms, segment put at
1,111 ms, and head put at 993 ms (sum `P = 3,101 ms` plain; `2,248 ms` crypt:
624 + 788 + 836 ms). By contrast, in the same harness run, the identical
three-put publish path during the 1 GB upload (on a fresh daemon assigned a
faster B2 storage pod) completed in 1,121 ms plain (`[3230, 2122, 580, 1121, 489]`)
and 1,210 ms crypt (`[620, 1848, 1210, 1223, 994]`). Backblaze B2's
`b2_upload_file` commit latency is bimodal by assigned storage pod (~150 to
350 ms per 1 KB upload on fast pods vs ~800 to 1,100 ms on slow pods). Because
the v2 protocol requires three sequential puts (`blob -> segment -> head`) to
preserve durability invariants, meeting 1.5 s reliably across slow B2 pods is
not achievable without a design change (for example, inlining tiny blobs in
segments or changing transport strategy) or an owner-accepted B2 budget
exception.

**Recorded exception (owner decision, 2026-12-01).** The owner accepted a B2
pod-latency exception for this row. The real-B2 harness
(`tests/sync_engine/b2/measure.rs`) now asserts under 5 s instead of 1.5 s and
still prints the measured value. The 1.5 s design budget stands for a fast pod.
Measured: 3,247 ms plain and 3,686 ms crypt. Cause: three sequential puts
(blob, segment, head) at about 1 s each on a slow B2 storage pod. The other
twelve rows keep their budgets, including the 3 s small edit during a 1 GB
upload. Uploading the blob and the segment in parallel, with the head still
last and no format change, is recorded in the progress file backlog as a
follow-up for the final review, not a blocker.

**Backblaze B2 head-version retention (owner decision; bucket settings unchanged).**
Every publish overwrites `<b2_path>/<v2_path>/heads/<stream>.json`. With B2's
default bucket versioning, each overwrite keeps the superseded head as a hidden
prior file version, so head versions accumulate over time (while `objects/` and
`logs/` are immutable and never overwritten). To prune superseded head versions
without touching the current head or immutable store objects, configure a B2
bucket lifecycle rule on the heads prefix:

```json
{
  "fileNamePrefix": "<b2_path>/<v2_path>/heads/",
  "daysFromUploadingToHiding": null,
  "daysFromHidingToDeleting": 1
}
```

For the default `v2_path`, the prefix is `<b2_path>/brain-sync-v2/heads/`.
Bucket settings were not modified; enabling this rule is recorded as an owner
decision in the backlog.

### Scale harness (M2.8)

Measured on 2026-11-19 on an Apple M4 Max (`Mac16,5`, 128 GB, APFS, macOS
26.3.1) with rclone v1.76.0, by
`cargo test -p brain-sync --release --test scale -- --ignored --nocapture --test-threads 1`.
Fixtures are generated: files of 200 to 4,000 bytes from a seeded generator,
spread over 2,048 leaf directories three levels deep, and a sparse 4 GB file.
Timed figures are the median of five samples. Memory is the peak resident size
of the `engine` example process, sampled every 50 ms with `ps -o rss=`. The
large-file tests use `:local,no_clone=true:` as the remote, so a copy really
writes 4 GB (the test checks the object's allocated blocks).

| Test | Measured | Budget | Result |
| --- | ---: | --- | --- |
| `reconcile_10k_unchanged_files` | 81 ms, 0 files read | Under 100 ms, `hashed == 0` | Pass |
| `reconcile_100k_unchanged_files` | 545 ms, 0 files read | Under 1 s, `hashed == 0` | Pass |
| `first_capture_of_100k_files` | 43.7 s (437 µs per file), 100 revisions | Recorded | |
| `small_edit_with_50k_revisions_of_history` | 0.44 ms with 50,000 revisions, 0.42 ms with none | Under twice the empty ledger, under 50 ms | Pass |
| `a_4gb_file_syncs_within_memory` | Example peak 4.6 MB up, 4.7 MB down | Under 150 MB | Pass |
| `a_small_edit_lands_while_4gb_is_in_flight` | 1,492 ms, capture to head, with the large upload at 6 MB of 4 GB | Under 3 s | Pass |
| `publish_latency_local` | 42 ms, capture to head | Recorded | |

Other figures from the same run. The 4 GB upload took 16.3 s and the download
16.1 s, each with the daemon at about 75 MB peak (no budget). A replica joining
a 50,000-revision history discovered it and installed its 100 current files in
5.6 s. The first reconcile after a large publish is the slowest sample (90 ms
and 720 ms), from a cold page cache.

**Where the reconcile time goes.** At 10,000 files about 32 ms is listing the
2,300 directories and 20 ms is the `lstat` of each file, so the walk is near
the system-call floor; comparing with the index is about 13 ms. The index
lookup uses a cached prepared statement (M2.8); before that the 10,000-file
median was 93 ms.

**First capture**, for the M6 genesis estimate: 437 µs per file, which is
about 5 s for the owner's 11,000 files. Each file is cloned into staging,
hashed, renamed into `objects/` and recorded with its own index and blob rows.
It runs in the background runner; no command waits for it (design 4.12).

The throttled test runs the daemon at `core/bwlimit` 2M, which the small
upload shares with the large one. Without the throttle the same path (blob
batch, segment, head) takes 42 ms.

### Joining a workspace (M2 review)

Measured on 2026-11-19 on the same machine, by
`cargo test -p brain-sync --release --test scale join -- --ignored --nocapture --test-threads 1`.
One replica publishes generated files of 200 to 4,000 bytes; the time is a
second replica's `run_until_settled` from opening to settled: discovering
every revision, downloading every blob and installing every file. Recorded,
with the review's target of roughly linear and 11,000 files well under five
minutes (the 11,000-file tests assert under 300 s).

| Files | Before (memory remote) | After (memory remote) | After (local daemon) |
| ---: | ---: | ---: | ---: |
| 1,000 | 39 s | 0.74 s | |
| 2,000 | 89 s | | |
| 4,000 | 226 s | | |
| 5,000 | | 3.6 s (4.9x the 1,000-file time) | |
| 11,000 | | 8.0 s | 11.1 s |

The "before" figures are the review's. Three things made joining quadratic,
each fixed: one small download per step, every step resolving and
revalidating every dirty target again, and three `F_FULLFSYNC`s per install
(about 21 ms). Downloads now go in batches of up to 500, resolve looks only at
targets marked since it last looked and materialize at plans that can move,
and installs flush the drive twice per group (see "Installing a file").
`tests/join.rs` pins the first two without timing: joining 1,200 files takes
at most three download jobs and at most four resolves per file.

### Real B2 (M1.8)

Measured on 2026-11-19 with rclone v1.76.0 on macOS (arm64), by
`cargo test -p brain-sync --test b2 -- --ignored --nocapture --test-threads 1`
against the nonproduction bucket. Each figure is the median of five runs of one
operation through a warm daemon, from starting the call to the job reported
`Done` (jobs polled with a 10 ms to 50 ms backoff, engine steps 20 ms apart).
These are background transfer times: nothing in Brain waits for them.

The measure test ran four times. The table is the last run, the full-suite run;
the ranges are the four runs' medians.

| Operation | Plain (ms) | Plain range | Crypt (ms) | Crypt range |
| --- | ---: | ---: | ---: | ---: |
| Daemon start to first call | 472 | 472 to 501 | 531 | 513 to 562 |
| `list("heads")` with two heads | 20 | 14 to 41 | 24 | 19 to 143 |
| Segment put (1 KB) | 298 | 143 to 324 | 210 | 210 to 949 |
| Head put | 258 | 203 to 324 | 200 | 191 to 1,177 |
| `start_put_objects`, 1 blob | 307 | 307 to 1,816 | 202 | 198 to 961 |
| `start_put_objects`, 10 blobs | 1,229 | 822 to 1,640 | 1,059 | 1,059 to 1,301 |
| Get (1 KB) | 77 | 38 to 83 | 82 | 78 to 140 |
| Two-replica small edit, capture to materialized | 1,268 | 997 to 1,372 | 978 | 828 to 9,112 |

The two-replica row runs A's capture and publish, then B's discover and
materialize, one after the other: about six B2 round trips.

**Decision rule of M1.8.** P is the plain median of a one-blob
`start_put_objects` plus a segment put plus a head put: the publish path of one
small edit. P was 864 ms in the recorded run, under the 1.5 s budget, so the
daemon transport stays. Across the four runs P was 2,278, 994, 1,010 and 864 ms.
The first run's one-blob median was 1,816 ms; a probe with rclone at DEBUG
showed the rclone job itself taking about 0.8 s for one 1 KB upload while the
next took 0.1 s, so the spread is B2 upload latency, not the daemon or the
polling.

**Hashes.** The legacy listing carries a SHA-1 on plain B2 and none under
crypt, so M6's server-side copy can match legacy objects by SHA-1 only on a
plain remote.

**Other B2 behavior.** A server-side copy of 16 MB from the legacy root reports
one `serverSideCopies` and moves nothing through the daemon, in both modes.
Re-putting an identical object transfers 0 bytes in both modes. A head
overwrite moves the listed modification time to the source file's, to the
millisecond, in both modes. Crypt adds 48 bytes to a 4 KB object.
One crypt run's two-replica median was 9,112 ms against 828 to 2,045 ms in the
other three. It did not recur and its cause is unknown.
