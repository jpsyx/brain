---
id: BR-50
title: Find why one receiver recovery case ended while Brain was starting
status: backlog
priority: low
assignee: jpsyx
labels: [bug, server]
estimate: 2
project: PROJ-3
milestone: MS-11
cycle:
parent:
github:
blocked_by: []
created: 2026-12-25
updated: 2026-12-26
---

# BR-50: Find why one receiver recovery case ended while Brain was starting

## Description

In the live M1 matrix on `c649abc6`, `A03:claude:sms:interrupted-recovery`
failed once after 10.1 s with `stage=wait_ready`. The case may wait 365 s, so
Brain itself exited before the first session was ready. It then passed three
times in a row alone. The row keeps neither the exit code nor the screen, so
the cause is unknown.

## Acceptance criteria

- [ ] A live case whose Brain exits early reports the exit code and a short, private-data-free reason.
- [ ] The cause is named from that evidence, or the flake is closed after the matrices stop showing it.

## Notes

### Pointers (as of 2026-12-25)

High-level guide to where and how to complete this, not a detailed plan.

- `tests/fixtures/m1/receiver_recovery.py`: `run_a03_interrupted_accepted_recovery` builds the failure reason. `run_pty` already returns the exit code and output, and the reason drops both.
- `tests/fixtures/m1/diagnostics.py`: the allowlist that keeps private text out of a report.
- `src/server/lifecycle/process/mod.rs`: a candidate, not a finding. Startup allows the shared server 2 s to come up.
- Not reproduced: the startup alone passed 50 of 50 times on 0.123.0 (38 with no added load, 12 under heavy load) and 12 of 12 on 0.122.100 under the same load.

### Log

- 2026-12-25 created from the live gate of BR-44.
- 2026-12-26 passed on the first try in the next live gate (`8a4140fb`), under a heavier load.
