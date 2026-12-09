---
id: BR-38
title: Clear the strict lint and format gate on a chore branch
status: in-progress
priority: medium
assignee: jpsyx
labels: [chore]
estimate: 5
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-08
updated: 2026-12-08
---

# BR-38: Clear the strict lint and format gate on a chore branch

## Description

`cargo clippy --release --all-targets -- -D warnings` fails with about 300 findings and `cargo fmt --check` with about 64 files. They come from a newer Rust toolchain (cargo 1.100), for example `assert!(x.is_empty())` and the deprecated `Atomic::fetch_update`, in code the Pigeon branch did not touch. AGENTS.md requires both gates to pass before finishing a plan, so this blocks that step for every branch.

## Acceptance criteria

- [ ] On its own `chore/` branch: both commands pass for the whole workspace.
- [ ] No behavior change; the full release suite stays green.
- [ ] A version bump, per AGENTS.md.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.

- `Cargo.toml`: `[lints]` sets pedantic and nursery to warn; decide fixes versus a justified allow per lint.
- `crates/brain-sync/tests/`: Holds many of the `assert!(..is_empty())` and `fetch_update` findings.
- `AGENTS.md`: The Build, run, test and Finishing a plan sections define the gates.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 dispatched to a Claude Haiku 5.5 agent (effort max) in an Orca worktree on branch `chore/lint-cleanup`, based on `main`; it merges to `main` and closes this task when clippy, fmt, and the full release suite are green.
