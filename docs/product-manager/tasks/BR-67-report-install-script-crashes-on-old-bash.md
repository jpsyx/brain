---
id: BR-67
title: "Report installer crashes on macOS bash 3.2"
status: backlog
priority: low
assignee: jpsyx
labels: [bug]
estimate: 1
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2027-01-01
updated: 2027-01-01
---

# BR-67: Report installer crashes on macOS bash 3.2

## Description

On macOS bash 3.2, `install.sh` can exit 0 when it crashes.

## Acceptance criteria

- [ ] A crashing installer exits with a nonzero status on bash 3.2.

## Notes

### Pointers (as of 2027-01-01)

- `install.sh` and `tests/install_script.rs`.

### Log

- 2027-01-01 created.
