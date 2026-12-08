---
id: BR-37
title: Speed up workspace_setup_startup tests
status: backlog
priority: low
assignee: jpsyx
labels: [tech-debt]
estimate: 2
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-08
updated: 2026-12-08
---

# BR-37: Speed up workspace_setup_startup tests

## Description

`tests/workspace_setup_startup.rs` takes about 30 s even with the plain-fsync test switch, much slower than comparable files. Find what dominates (startup migrations per fresh home, skill installs, sleeps or polling) and remove the waste without weakening what the tests prove.

## Acceptance criteria

- [ ] The file runs well under its current 30 s with the same assertions.
- [ ] No timeout is raised to get there.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `tests/workspace_setup_startup.rs`: The tests; one detaches its child from the terminal with `setsid`.
- `docs/testing.md`: Plain fsync under cargo, and the rule against spin waits.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
