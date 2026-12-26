---
id: BR-57
title: Show the streak dashboard in the TUI
status: backlog
priority: none
assignee: jpsyx
labels: [feature]
estimate:
project: PROJ-4
milestone: MS-14
cycle:
parent:
github:
blocked_by: [BR-56]
created: 2026-12-26
updated: 2026-12-26
---

# BR-57: Show the streak dashboard in the TUI

## Description

The same streak dashboard must also be visible in the TUI. The TUI already has
a habits sub-view of due habit rows, and a command to open the browser habits
page. Neither shows streak squares.

The TUI dashboard should show the same streakable habits and the same square
history as the browser dashboard, adapted to the terminal.

## Acceptance criteria

- [ ] The TUI can show the same streak dashboard as the browser view.
- [ ] TUI squares represent the same streak units and success/failure as the browser dashboard.
- [ ] The existing habits list remains available; the dashboard is an additional view of streaks.
- [ ] Habits that are not streakable do not appear as streak rows in the TUI dashboard.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tui/state/tasks.rs` and `src/tui/handlers/tasks_view.rs` — the TUI habits sub-view is a task-list view over habit rows (`h` / `View::Habits`). A streak dashboard is a different rendering of history, not another due-today list.
- `src/tui/app_actions/commands.rs` and `src/tui/state/context.rs` — `Open habits in browser` already jumps to the local habits page. The TUI dashboard should not be only a browser launch.
- `docs/features.md` and `docs/keybindings.md` — current habits view and keys. A new dashboard view needs a documented way in.
- `docs/product-manager/tasks/BR-56-add-a-habitkit-style-streak-dashboard.md` — browser dashboard this TUI view must match.

### Log

- 2026-12-26 created as part of PROJ-4.
