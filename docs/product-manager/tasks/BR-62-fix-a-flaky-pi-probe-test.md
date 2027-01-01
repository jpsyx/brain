---
id: BR-62
title: "The pi probe test sometimes reports that pi is unavailable"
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
created: 2027-01-01
updated: 2027-01-01
---

# BR-62: The pi probe test sometimes reports that pi is unavailable

## Description

`a_build_missing_a_flag_brain_appends_names_that_flag` sometimes fails with "pi is unavailable: the configured command could not run". The probe module failed 1 of 20 runs on the upgrade branch and 4 of 60 on commit 1596f2e6, so it predates the upgrade.

## Acceptance criteria

- [ ] The probe module passes many repeated runs with no such failure.

## Notes

### Pointers (as of 2027-01-01)

- The pi probe module and its tests.

### Log

- 2027-01-01 created.
