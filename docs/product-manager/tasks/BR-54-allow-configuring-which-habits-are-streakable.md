---
id: BR-54
title: Allow configuring which habits are streakable
status: backlog
priority: none
assignee: jpsyx
labels: [feature]
estimate:
project: PROJ-4
milestone: MS-13
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-54: Allow configuring which habits are streakable

## Description

Allow configuring which habits are streakable, so streaks can be tracked.
Streak tracking is opt-in per habit. A habit that is not configured as
streakable does not grow a streak.

Brain already has `brain tasks streak <name>`, a generic named-day counter that
stores dates and counts consecutive days. That command is deliberately not tied
to habits. This task is about habit-level configuration: which habit rows
participate in streak tracking.

## Acceptance criteria

- [ ] A habit can be configured as streakable or not streakable.
- [ ] Only streakable habits are tracked as streaks.
- [ ] Existing habits stay not streakable until configured.
- [ ] The configuration survives create, edit, complete, and sync of the habit row.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tasks/schema/columns.rs` and `src/workspace/initialize.rs` — current habit columns live here, including `recur_interval` and `recur_unit`. A streakable flag would be a schema addition next to those fields, not a side file unless a later design chooses otherwise.
- `src/tasks/add.rs` and `src/tasks/set/plan.rs` — create and edit are the native write paths. `tasks set` currently cannot change interval or unit, so new habit config needs an explicit write surface.
- `src/tasks/streak.rs` — existing named-day streaks. Read it so habit streaks do not silently reuse a generic day counter that cannot express habit identity.
- `docs/features.md` — CLI and habits behavior. Any new habit config has to show up on the documented create/edit path.
- `docs/product-manager/projects/PROJ-4-configurable-habit-streaks-and-completion.md` — parent project. Cadence-aware counting is BR-55 and depends on knowing which habits are streakable.

### Log

- 2026-12-26 created as part of PROJ-4.
