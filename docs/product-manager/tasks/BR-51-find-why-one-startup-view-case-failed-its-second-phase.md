---
id: BR-51
title: Find why one startup-view case failed its second phase
status: backlog
priority: low
assignee: jpsyx
labels: [bug, tech-debt]
estimate: 2
project: PROJ-3
milestone: MS-11
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-51: Find why one startup-view case failed its second phase

## Description

In the live M2 matrix on `b31eca8a`, `P02:claude:unset:empty` failed once with
`seed=True bare=False del=False rest=False ready=6`. It then passed three times
in a row alone. `bare` is the phase that opens Brain with
`--no-manual-sessions` and restarts it. The phases after it count as failed when
it does, so nothing else is known to have gone wrong. Other checks were running
on the same Mac at that moment. The row does not say which of that phase's
conditions was false, so the cause is unknown.

## Acceptance criteria

- [ ] The failure reason names each condition of the phase that was false, and whether the phase ran out of time.
- [ ] The cause is named from that evidence, or the flake is closed after the matrices stop showing it.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan.

- `tests/fixtures/m1/m2_p02_startup.py`: `bare_ok` joins nine conditions into one flag. `step2` sends each key after a fixed delay of 0.4 to 1.2 s, and the whole phase may take 25 s. A key sent before the palette is ready is a candidate, not a finding.
- `docs/testing.md`: the rules on waiting for a state instead of a fixed time, and against fixing flakes with longer timeouts.

### Log

- 2026-12-26 created from the live gate of the Codex start fix (0.122.104). BR-50 is taken on the BR-44 branch, so this one skips it.
