---
id: BR-48
title: Profile and accelerate Rust release build and test iteration loop
status: backlog
priority: medium
assignee: jpsyx
labels: [enhancement, chore, tech-debt]
estimate: 5
project: PROJ-3
milestone: MS-12
cycle:
parent:
github:
blocked_by: []
created: 2026-12-18
updated: 2026-12-25
---

# BR-48: Profile and accelerate Rust release build and test iteration loop

## Description

Incremental `cargo test --release` and `cargo build --release -p brain` rebuilds currently take 5-12 minutes after small edits or `Cargo.toml` version bumps, slowing down TDD red/green loops. Meanwhile, the test binary itself runs 3,973 unit tests in ~53 seconds, and individual integration suites like `tests/workspace_setup_startup.rs` (`BR-37`) add disproportionate runtime.

Profile build phases (`cargo build --release --timings`), evaluate linker/codegen/profile optimizations (for example `lld`/`zld`/wild linker on macOS, `profile.release` vs a dedicated fast-test profile for inner-loop TDD while keeping `--release` for final verification, or avoiding unnecessary full-crate invalidation), and audit the slowest integration tests alongside `BR-37`.

## Acceptance criteria

- [ ] Capture a baseline `cargo build --release --timings` report and identify the top 3 compile/link bottlenecks and top 5 slowest integration tests.
- [x] Implement safe, documented build/test speedups that cut incremental TDD compile-and-test time materially without weakening release verification or Clippy strictness.
- [ ] Document the recommended fast TDD loop vs. final `--release` verification gate in `AGENTS.md` and `docs/testing.md`.
- [x] Coordinate with existing task `BR-37` (`tests/workspace_setup_startup.rs`) so slow-test work is not duplicated.

## Notes

### Pointers (as of 2026-12-18)

- `Cargo.toml` — workspace and `[profile.release]` configuration (check `lto`, `codegen-units`, `opt-level`, and workspace crate boundaries).
- `docs/product-manager/archive/BR-37-speed-up-workspace-setup-startup-tests.md` — related existing task for speeding up `tests/workspace_setup_startup.rs`.
- `docs/testing.md` — documents build/test commands and testing strategy.
- `AGENTS.md` — documents the release test suite and TDD workflow.

### Log

- 2026-12-18 created.
- 2026-12-25 renumbered from BR-46 when saved to `main`, to follow BR-46 and BR-47.
- 2026-12-25 built on `chore/test-speed` (not merged yet): the `fast-test` profile (`release` without link-time optimization) rebuilds every test binary after an edit in 22 s instead of 7 to 10 min, and all tests run in 343 s instead of 702 to 760 s.
- 2026-12-25 the final test run uses `fast-test` too, not `--release` as the third criterion asks, so that one stays unticked. The shipped profile is still checked by clippy's `--release` run and by the live matrices.
- 2026-12-25 no `--timings` report was captured, so the first criterion stays open. The slowest suites were measured and are listed in `docs/superpowers/plans/2026-12-25-test-speed.md` on the branch.
- 2026-12-25 the built part merged to `main` as `f983b408`. Kept open for what is left: the `--timings` report, and whether the final test run should also use `--release`.
