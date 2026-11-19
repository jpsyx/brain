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
## Remote layout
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
