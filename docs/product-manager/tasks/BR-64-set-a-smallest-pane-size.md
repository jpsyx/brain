---
id: BR-64
title: "Very small panes can panic the terminal reader"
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

# BR-64: Very small panes can panic the terminal reader

## Description

One-row or one-column panes, and U+17D8 in two columns, can panic the `vt100` reader, largely as before the ratatui 0.30 upgrade. Due with the pane migration to the terminal toolkit.

## Acceptance criteria

- [ ] A smallest pane size is set, and no pane size or input panics the reader.

## Notes

### Pointers (as of 2027-01-01)

- `src/pty_pane/` sizing.

### Log

- 2027-01-01 created.
