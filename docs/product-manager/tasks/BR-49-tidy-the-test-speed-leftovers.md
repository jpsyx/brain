---
id: BR-49
title: Tidy the small leftovers from the test speed work
status: backlog
priority: low
assignee: jpsyx
labels: [tech-debt]
estimate: 1
project: PROJ-3
milestone: MS-11
cycle:
parent:
github:
blocked_by: []
created: 2026-12-25
updated: 2026-12-25
---

# BR-49: Tidy the small leftovers from the test speed work

## Description

The review of `chore/test-speed` found three minor things. None is a risk, but
each touches code that calls for a new run of the live matrices, so do them
together with the next change that needs one anyway.

## Acceptance criteria

- [ ] `scripts/check_m2_sessions.py --cases ,` is refused, as M1 already does, instead of running all 88 cases.
- [ ] `BRAIN_TEST_SKILL_WAIT_MS=0` no longer makes Brain give up on a skill update before trying the lock once.
- [ ] The two outdated fixture comments are corrected: what a live case costs and which rows have a full unit-test table (`pairs.py`), and the 300 s wait (`m2_p13_recovery.py`).

## Notes

### Pointers (as of 2026-12-25)

High-level guide to where and how to complete this, not a detailed plan.

- `scripts/check_m2_sessions.py`: an empty case list is treated as no selection. `scripts/check_m1_trust.py` shows the check to copy.
- `src/skills/reconcile/lock.rs`: `wait_until` checks the deadline before its first attempt. An existing test pins that an expired wait never takes the lock, so a floor in `wait_budget` is the simpler fix.
- `tests/fixtures/m1/pairs.py` and `tests/fixtures/m1/m2_p13_recovery.py`: the comments. With `--lease-brain`, `P13` waits 30 s.
- `docs/code-walkthroughs/2026-12-25_test-speed.md` on the branch: sections 5.3, 6.1 and 12.

### Log

- 2026-12-25 created from the test speed walkthrough.
