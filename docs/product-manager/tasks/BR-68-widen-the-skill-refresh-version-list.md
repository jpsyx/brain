---
id: BR-68
title: "Widen the skill refresh version list"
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

# BR-68: Widen the skill refresh version list

## Description

The skill refresh version list accepts only 0.101.0, 0.105.3 and the build's own version, so a downgrade is refused. A rollback needs a revert with a new version.

## Acceptance criteria

- [ ] The accepted versions are decided and documented, with tests.

## Notes

### Pointers (as of 2027-01-01)

- The skill refresh version list used by `install.sh`.

### Log

- 2027-01-01 created.
