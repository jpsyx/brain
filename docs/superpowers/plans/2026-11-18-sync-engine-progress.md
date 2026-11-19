# Sync engine: progress

One entry per milestone, at most 80 lines each. Format: section 2.6 of the plan.

## M0 Foundation
Started: 2026-11-19 10:53 EST  Finished: 2026-11-19 12:11 EST  Budget: 3 h  Spent: 1.3 h
| Unit | Commit | Note |
| --- | --- | --- |
| M0.1 | 980e41d8 | archived the old branch as tag archive/sync-provenance, carried over sync_repro tests, removed old worktree |
| M0.2 | 747f4403, f87866fb | workspace with default-members, brain-sync crate, run.sh rebuilds on crates/ changes, tests for run.sh and installer, docs |
Gate: cargo test --release --workspace (4533 passed) and clippy -D warnings passed. Milestone review: 1 Important and 4 Minor fixed in f87866fb.
Contract changes: none.
For the next milestone:
- A scratch HOME breaks rustup. For manual rebuilds also set RUSTUP_HOME and CARGO_HOME to the real toolchain (see docs/sync-engine.md).
- Pipe diffs into git apply with git diff --no-ext-diff --no-color.
- Plain cargo test and clippy at the root now cover both crates (default-members).
- fmt differences in src/skills/reconcile.rs and tests/brain_skill_contract/agenda.rs predate M0; leave them.

## Backlog
