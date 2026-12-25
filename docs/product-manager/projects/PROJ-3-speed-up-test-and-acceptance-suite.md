---
id: PROJ-3
name: Speed up test and acceptance suite
status: in-progress
health: on-track
lead: jpsyx
members: [jpsyx]
initiative:
target_date:
github:
created: 2026-12-18
updated: 2026-12-25
---

# PROJ-3: Speed up test and acceptance suite

## Goal

Cut end-to-end verification and iteration time for `brain` (currently ~40+ minutes for the 92-row live M1 acceptance matrix plus 5-12 minutes per release test rebuild) down to a fast, observable feedback loop without weakening real-process or real-frontend guarantees.

## Scope

In scope:
- Wall-clock receiver recovery lease overhead (`90s` pre-acceptance, `300s` post-acceptance progress) in black-box E2E acceptance runs (`BR-46`).
- Live acceptance matrix observability, per-case streaming progress, and fixture reuse/parallelism (`BR-47`).
- Release build/test compilation turnaround (`cargo build --release`, `cargo test --release`) and slow Rust integration tests (linking existing `BR-37` for `tests/workspace_setup_startup.rs`) (`BR-48`).

Out of scope:
- Weakening production receiver recovery lease defaults in `src/state/receiver/recovery_policy.rs`.
- Replacing real installed frontend binaries (`claude`, `codex`, `opencode`, `pi`) with mocks in acceptance verification.

## Milestones

- **MS-10 — Fast black-box E2E recovery leases** (target: ) — Reduce the 24 slow wall-clock A03 fault cases from ~30+ minutes to under 3 minutes while keeping real processes and real SQLite reconciliation.
- **MS-11 — Observable, tuned acceptance runner** (target: ) — Stream per-case progress and cut redundant setup overhead across the full matrix.
- **MS-12 — Faster Rust release build & test loop** (target: ) — Profile and cut incremental release compile/link time and slow integration suites (including `BR-37`).

## Status updates

- **2026-12-18 — on-track**: Project created after observing ~40m live M1 92-row matrix runs (dominated by real 90s/300s wall-clock receiver leases) and 5-12m incremental release test rebuilds during M1 verification.
- **2026-12-25: on-track**: BR-37, BR-46, BR-47 and BR-48 are in review on `chore/test-speed`. One full pair of live matrices takes 38 min instead of 74, and the full test command 7 min instead of 19 to 23.
- **2026-12-25: on-track**: The first round merged to `main` as `f983b408`. BR-37 and BR-46 are done; BR-47, BR-48 and BR-49 hold what is left.
