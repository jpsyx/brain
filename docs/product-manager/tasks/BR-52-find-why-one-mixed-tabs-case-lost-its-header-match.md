---
id: BR-52
title: Find why one mixed-tabs case lost its header match
status: backlog
priority: low
assignee: jpsyx
labels: [bug, tech-debt]
estimate: 1
project: PROJ-3
milestone: MS-11
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-52: Find why one mixed-tabs case lost its header match

## Description

In the live M2 matrix on `b9a2ab39`, `P06:claude` failed once and then passed
three times in a row alone. Two of its eight navigation checks were false:
`alt_lbracket_returned` and `alt9_alt1_safe`. Another project's tests were
loading the Mac at the time (load averages of 45 to 90).

Both checks compare the first screen line with `hdr_main`, a copy taken once,
right after `Alt+1`. Every check that looks for tab names instead passed. So a
copy taken before that line settled would explain the row, but this was not
reproduced.

## Acceptance criteria

- [ ] The failure reason shows the header lines that were compared.
- [ ] The cause is named from that evidence, and the checks name the selected tab instead of comparing whole lines if the copy is the cause.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan.

- `tests/fixtures/m1/m2_p06_mixed.py`: the `nav_and_legacy` stage records `hdr_main` and compares it.
- `docs/product-manager/tasks/BR-51-find-why-one-startup-view-case-failed-its-second-phase.md`: another case that flaked under load, worth looking at together.

### Log

- 2026-12-26 created from the live gate of 0.123.1.
