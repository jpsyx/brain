---
id: BR-63
title: "Starting a pane can block forever on macOS when the child exits at once"
status: backlog
priority: high
assignee: jpsyx
labels: [bug]
estimate: 3
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2027-01-01
updated: 2027-01-01
---

# BR-63: Starting a pane can block forever on macOS when the child exits at once

## Description

`handle_fast_exit_before_attach` in `src/pty_pane/shutdown.rs` runs before the reader starts, so a child that prints and exits at once can block pane start forever. Seen during the ratatui 0.30 upgrade; the behavior predates it. Due with the pane migration to the terminal toolkit.

## Acceptance criteria

- [ ] Pane start returns for a child that prints and exits at once, with the exit observer delayed.

## Notes

### Pointers (as of 2027-01-01)

- `src/pty_pane/shutdown.rs` and pane start.

### Log

- 2027-01-01 created.
