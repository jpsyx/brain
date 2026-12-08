---
id: BR-35
title: Tighten the Pigeon eval checks that can pass or fail wrongly
status: backlog
priority: medium
assignee: jpsyx
labels: [bug]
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

# BR-35: Tighten the Pigeon eval checks that can pass or fail wrongly

## Description

Two eval checks can misjudge a run. `mentionsCount` accepts any whole-number token, so an answer with a numbered list ("2. ...") passes `count-projects` or `count-tasks` with a wrong total. The `no-hand-edit` bash pattern treats read-only commands such as `cat tasks/tasks.csv 2>/dev/null` or `awk ... tasks.csv` as hand edits; the before/after file check already catches real edits.

## Acceptance criteria

- [ ] A wrong total inside a numbered list fails the count scenarios; a correct total still passes.
- [ ] A read-only `cat`, `awk` or `grep` of `tasks.csv` no longer fails `no-hand-edit`; a real edit still does.
- [ ] The M1 gate is rerun on both models after the change and the numbers recorded.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `pigeon/evals/checks.ts`: `mentionsCount` and the CSV helpers.
- `pigeon/evals/scenarios.ts`: The count and `no-hand-edit` scenarios.
- `docs/pigeon.md`: Records the gate numbers; update after the rerun.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
