# Sync Engine M0: Foundation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Read sections 2 to 5 of [the master plan](2026-11-18-sync-engine.md) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Cargo workspace with an empty `crates/brain-sync` crate and a fast test loop, with the stopped branch archived as a tag and its worktree removed.

**Architecture:** The root stays the `brain` package and gains a `[workspace]` table with one member. Lints move to the workspace so both crates share them.

**Tech Stack:** Cargo workspaces, `wt`, git tags.

**Budget:** 3 h. **Gate:** see the end of this file.

---

### M0.1: Archive the stopped branch and retire its worktree

**Kind:** ordinary (handles credentials and deletes a worktree). **Unit review:** no.

The stopped branch `test/sync-repro` holds files that exist nowhere else: untracked reproduction tests, untracked handoff notes, one uncommitted paragraph in `docs/testing.md`, and a `.env` with nonproduction B2 credentials. `.env` is ignored for every worktree of this repository through `.git/info/exclude`.

**Files:**
- Create: `tests/sync_repro.rs`, `tests/sync_repro/{csv,files,support}.rs` (copied)
- Modify: `docs/testing.md` (one paragraph), `.gitignore`
- Create: `docs/superpowers/plans/2026-11-18-sync-engine-progress.md`

- [ ] **Step 1: Load the `using-wt` skill and resolve both worktrees**

```sh
OLD="$(wt path test/sync-repro)"
NEW="$(wt path feat/sync-engine)"
test -d "$OLD" && test -d "$NEW" && echo ok
```

Expected: `ok`.

- [ ] **Step 2: Copy the credentials file without printing it**

```sh
cp -p "$OLD/.env" "$NEW/.env" && chmod 600 "$NEW/.env"
cmp -s "$OLD/.env" "$NEW/.env" && echo identical
git -C "$NEW" check-ignore -q .env && echo ignored
```

Expected: `identical` and `ignored`. Never `cat` the file.

- [ ] **Step 3: Pin the ignore rule in the repository**

Append to `.gitignore` in the new worktree:

```gitignore

# Local credentials for opt-in sync tests against a nonproduction bucket.
/.env
```

- [ ] **Step 4: Carry over the reproduction tests**

```sh
cp "$OLD/tests/sync_repro.rs" "$NEW/tests/sync_repro.rs"
cp -R "$OLD/tests/sync_repro" "$NEW/tests/sync_repro"
git -C "$OLD" diff -- docs/testing.md | git -C "$NEW" apply
```

If `git apply` fails, add the paragraph by hand: it is the nine added lines in `git -C "$OLD" diff -- docs/testing.md`, placed after the sentence that ends "performs no remote write."

- [ ] **Step 5: Verify the carried tests compile and the default ones pass**

Run: `cargo test --test sync_repro`

Expected: 2 passed, 5 ignored. These tests reproduce legacy bugs R1 to R4. They stay ignored until M8 deletes them with the legacy engine. M5.10 writes their v2 equivalents. If the file does not compile because a legacy function's signature differs on this branch, adapt the call and keep the scenario.

- [ ] **Step 6: Commit what remains on the old branch, then tag it**

```sh
git -C "$OLD" add docs/superpowers/handoffs docs/superpowers/plans docs/superpowers/specs \
  docs/investigations docs/testing.md tests/sync_repro.rs tests/sync_repro
git -C "$OLD" status --short
```

Expected: only staged additions and the `docs/testing.md` change. No `.env`, no `.superpowers`. Then bump the patch version in `$OLD/Cargo.toml`, run `(cd "$OLD" && cargo metadata --format-version 1 > /dev/null)`, stage both manifest files, and:

```sh
git -C "$OLD" commit -m "chore(sync): archive the stopped provenance rebuild

Co-Authored-By: Claude <noreply@anthropic.com>"
git -C "$OLD" tag archive/sync-provenance
git -C "$NEW" rev-parse --verify archive/sync-provenance^{commit}
git -C "$NEW" cat-file -e e687c22d^{commit} && echo reference-reachable
```

Expected: a commit hash, then `reference-reachable`. Later units read ported code with `git show archive/sync-provenance:<path>` or `git show e687c22d:<path>`.

- [ ] **Step 7: Remove the old worktree and its branch**

```sh
rm -f "$OLD/.env"
cd "$(wt rm test/sync-repro)"
git worktree list
git tag -l 'archive/*'
```

Expected: the list no longer shows `test/sync-repro`, and the tag is still listed. If `wt rm` refuses, stop and report its message. Do not force it and do not use raw `git worktree` commands.

- [ ] **Step 8: Create the progress file**

`docs/superpowers/plans/2026-11-18-sync-engine-progress.md`:

```markdown
# Sync engine: progress

One entry per milestone, at most 80 lines each. Format: section 2.6 of the plan.

## M0 Foundation
Started: <date time>  Finished:  Budget: 3 h  Spent:
| Unit | Commit | Note |
| --- | --- | --- |

## Backlog
```

- [ ] **Step 9: Commit**

```sh
git add .gitignore tests/sync_repro.rs tests/sync_repro docs/testing.md \
  docs/superpowers/plans/2026-11-18-sync-engine-progress.md Cargo.toml Cargo.lock
git commit -m "test(sync): carry over the legacy lost-edit reproductions

Co-Authored-By: Claude <noreply@anthropic.com>"
```

---

### M0.2: Cargo workspace and the engine crate

**Kind:** ordinary. **Unit review:** no.

**Files:**
- Modify: `Cargo.toml`, `run.sh`
- Create: `crates/brain-sync/Cargo.toml`, `crates/brain-sync/src/lib.rs`, `crates/brain-sync/tests/smoke.rs`
- Create: `docs/sync-engine.md`
- Modify: `docs/architecture.md`, `docs/testing.md`

- [ ] **Step 1: Write the failing smoke test**

`crates/brain-sync/tests/smoke.rs`:

```rust
#[test]
fn the_engine_reports_the_protocol_it_speaks() {
    assert_eq!(brain_sync::PROTOCOL, 2);
}
```

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test -p brain-sync`

Expected: an error that package `brain-sync` is not found.

- [ ] **Step 3: Turn the root into a workspace**

In the root `Cargo.toml`, add above `[package]`:

```toml
[workspace]
members = ["crates/brain-sync"]
resolver = "3"
```

Replace the root's `[lints.rust]` and `[lints.clippy]` tables with:

```toml
[lints]
workspace = true

[workspace.lints.rust]
unsafe_code = "forbid"

[workspace.lints.clippy]
```

and move every existing clippy entry, with its comments, under `[workspace.lints.clippy]` unchanged. Keep the `description` line exactly as it is.

- [ ] **Step 4: Create the crate**

`crates/brain-sync/Cargo.toml`:

```toml
[package]
name = "brain-sync"
version = "0.0.0"
edition = "2024"
rust-version = "1.85"
description = "Brain's offline-first sync engine."
license = "MIT"
publish = false

[dependencies]

[dev-dependencies]
tempfile = "3"

[lints]
workspace = true
```

`crates/brain-sync/src/lib.rs`:

```rust
//! Brain's sync engine. It knows files, tables and a remote object store, and
//! nothing about tasks, the TUI, workspaces or Brain's configuration types.

/// The store protocol this engine reads and writes.
pub const PROTOCOL: u32 = 2;
```

- [ ] **Step 5: Run the smoke test and the root build**

Run: `cargo test -p brain-sync`
Expected: 1 passed.

Run: `cargo build --release --bin brain`
Expected: success. This is the command `install.sh` uses.

- [ ] **Step 6: Make `run.sh` rebuild when the crate changes**

Replace the two-branch check in `run.sh` with:

```bash
CRATES_DIR="$SCRIPT_DIR/crates"

needs_build=0
if [[ ! -x "$BIN" || "$MANIFEST" -nt "$BIN" ]]; then
  needs_build=1
elif [[ -n "$(find "$SRC_DIR" "$CRATES_DIR" \( -name '*.rs' -o -name 'Cargo.toml' \) -newer "$BIN" -print -quit 2>/dev/null)" ]]; then
  needs_build=1
fi
```

Verify with a scratch home, never the real one:

```sh
SCRATCH="$(mktemp -d)"
HOME="$SCRATCH" XDG_CONFIG_HOME="$SCRATCH/config" ./run.sh --version
touch crates/brain-sync/src/lib.rs
HOME="$SCRATCH" XDG_CONFIG_HOME="$SCRATCH/config" ./run.sh --version 2>&1 | head -1
```

Expected: the second run prints `Building brain CLI…` first.

- [ ] **Step 7: Run the guard tests that read the manifest and the tree**

Run: `cargo test --test workspace_docs --test module_structure --test install_script`

Expected: all pass.

- [ ] **Step 8: Write the docs**

`docs/sync-engine.md`, the engine's single document. Start it with these sections, each a few lines for now:

```markdown
# Sync engine

The engine in `crates/brain-sync`. Design: `docs/superpowers/specs/2026-11-18-sync-engine-design.md`.

## Status
Under construction on `feat/sync-engine`. Legacy sync still ships. See the plan's progress file.

## Crate boundary
## Wire format
## Ledger
## Remote layout
## Pipeline
## Running the tests
## Measured performance
```

Fill "Crate boundary" from design 4.1 and "Running the tests" from section 2.7 of the plan. In `docs/architecture.md`, add the workspace and the crate to the module list. In `docs/testing.md`, add one paragraph under "Commands" naming `cargo test -p brain-sync` as the engine's fast loop and `cargo test --release --workspace` as the full suite.

- [ ] **Step 9: Commit**

```sh
git add Cargo.toml Cargo.lock run.sh crates docs/sync-engine.md docs/architecture.md docs/testing.md
git commit -m "feat(sync): add the brain-sync crate to a Cargo workspace

Co-Authored-By: Claude <noreply@anthropic.com>"
```

---

## Milestone gate

- [ ] `cargo test --release --workspace` passes.
- [ ] `cargo clippy --release --workspace --all-targets -- -D warnings` passes.
- [ ] `git tag -l archive/sync-provenance` prints the tag, and `git worktree list` shows only `main` and `feat/sync-engine`.
- [ ] `git check-ignore -q .env && test -f .env` succeeds in the worktree.
- [ ] Milestone review (section 2.4 of the master plan), one fix round.
- [ ] Progress file entry completed.
