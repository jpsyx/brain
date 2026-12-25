---
id: BR-46
title: Add bounded test-only lease scaling for black-box receiver E2E runs
status: done
priority: high
assignee: jpsyx
labels: [enhancement, chore, server]
estimate: 5
project: PROJ-3
milestone: MS-10
cycle:
parent:
github:
blocked_by: []
created: 2026-12-18
updated: 2026-12-25
---

# BR-46: Add bounded test-only lease scaling for black-box receiver E2E runs

## Description

`src/state/receiver/recovery_policy.rs` hardcodes `RECEIVER_ACCEPTANCE_LEASE_MS = 90_000` (90s) and `RECEIVER_PROGRESS_LEASE_MS = 300_000` (5 minutes). When the black-box acceptance harness (`scripts/check_m1_trust.py` / `tests/fixtures/m1/receiver_recovery.py`) drives 24 real wall-clock fault cases (`pre-accept-retry`, `interrupted-recovery`, `forced-failure` across 4 frontends x 2 channels), pure wall-clock sleeping dominates ~30+ minutes of the ~40-minute matrix run.

Design and implement a safe, explicitly bounded mechanism (for example, a compile-time/feature-gated or strictly validated test-only env override with minimum floor and production default preservation) so black-box E2E tests can run real pre-acceptance retries, interrupted same-session recovery, and forced terminal exhaustion in seconds instead of 5+ minutes per case, without ever affecting production binaries or normal user runs.

## Acceptance criteria

- [x] Production defaults remain `90_000 ms` acceptance lease and `300_000 ms` progress lease with zero behavioral change for ordinary `brain` runs.
- [ ] Black-box E2E runs of `pre-accept-retry`, `interrupted-recovery`, and `forced-failure` complete in seconds per case while still exercising real `brain --with-receiver`, real installed frontends, real SQLite reconciliation, and real provider delivery.
- [x] Security/isolation invariants are preserved: no unguarded ambient env var can weaken production recovery leases (document the exact trust boundary in `docs/testing.md` and `docs/decisions.md`).
- [ ] Red/Green TDD unit tests cover floor/ceiling validation and default preservation; `cargo test --release` and `cargo clippy --release --all-targets -- -D warnings` pass.

## Notes

### Pointers (as of 2026-12-18)

- `src/state/receiver/recovery_policy.rs` — defines `RECEIVER_LAUNCH_LEASE_MS`, `RECEIVER_ACCEPTANCE_LEASE_MS`, `RECEIVER_PROGRESS_LEASE_MS`, and `RECEIVER_ABSOLUTE_WORK_LEASE_MS`, plus the pure `decide_receiver_recovery` policy.
- `src/state/receiver/store/reconciliation.rs` — defines `PRE_ACCEPTANCE_RETRY_DELAY_MS` (`5_000 ms`) and schedules pre-acceptance retries.
- `tests/fixtures/m1/receiver_recovery.py` — drives `pre-accept-retry`, `interrupted-recovery`, and `forced-failure` across all 4 frontends x 2 channels.
- `docs/testing.md` — documents the M1 prompt-free trust acceptance harness and lease behavior.

### Log

- 2026-12-18 created.
- 2026-12-25 renumbered from BR-44 when saved to `main`, where BR-44 is already another task.
- 2026-12-25 built on `chore/test-speed` (not merged yet) as a compile-time feature, `test-leases`, so a shipped binary has neither the short leases nor a way to ask for them. Recovery cases take 23 to 67 s instead of 105 to 337 s.
- 2026-12-25 two criteria are left unticked on purpose. Two cases still wait out the shipped leases (up to 314 s) to prove them end to end, and there is no floor or ceiling to test because nothing is read at run time.
- 2026-12-25 done. Merged to `main` as `f983b408` (v0.122.99). The two unticked criteria are deliberate, as noted above.
