---
id: BR-66
title: "Fix a flaky spawn failure test"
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

# BR-66: Fix a flaky spawn failure test

## Description

`post_spawn_failed_shutdown_and_mark_spawned_failure_retains_bundle_lock` fails intermittently under load: 13 of 1200 runs before the ratatui 0.30 upgrade, 3 of 1200 after.

## Acceptance criteria

- [ ] The test passes 1200 loaded runs, with the cause explained.

## Notes

### Pointers (as of 2027-01-01)

- Search `tests/` and `src/` for the test name.

### Log

- 2027-01-01 created.
