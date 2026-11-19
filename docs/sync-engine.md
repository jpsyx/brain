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
