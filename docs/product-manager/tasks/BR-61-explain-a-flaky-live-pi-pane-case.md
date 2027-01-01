---
id: BR-61
title: "A live pi pane case failed once"
status: backlog
priority: low
assignee: jpsyx
labels: [bug]
estimate: 2
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2027-01-01
updated: 2027-01-01
---

# BR-61: A live pi pane case failed once

## Description

Live M2 case `P06:pi` failed once (`alt_lbracket_returned=False`, `alt9_alt1_safe=False`) on commit 33f8d9ec, then passed 3 times alone. It was not seen on two other full runs. Found during the ratatui 0.30 upgrade.

## Acceptance criteria

- [ ] The cause is found and the case passes reliably, or the case is removed.

## Notes

### Pointers (as of 2027-01-01)

- The live M2 pane cases and the `pi` frontend.

### Log

- 2027-01-01 created.
