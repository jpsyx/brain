---
id: BR-60
title: Add optional indeterminate habit status
status: backlog
priority: none
assignee: jpsyx
labels: [feature]
estimate:
project: PROJ-4
milestone: MS-15
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-60: Add optional indeterminate habit status

## Description

Add a new status for certain habits: `indeterminate`. A user can configure
whether a habit allows indeterminate. If it does, the habit's default state is
`indeterminate` rather than incomplete, for the case where the user forgot to
mark it either way. An agent can then ask, for example: "No caffeine status is
not determined for days {x, y, z}, did you drink caffeine on any of those
days?" Based on the responses, the agent can mark some days yes and others no.

Default habit config is yes/no only. The user must specifically configure a
habit, or ask that a habit be created that way, if it should support
indeterminate state. If a habit supports indeterminate state, that is the
default state of the habit.

Today habit rows use the same yes/no completion model as tasks: open
occurrences are `not_started` until marked `done`. There is no third state for
"unknown."

## Acceptance criteria

- [ ] Default habit configuration remains yes/no. New habits do not allow indeterminate unless configured or requested that way.
- [ ] A habit can be configured to allow `indeterminate`.
- [ ] If a habit allows indeterminate, its default state is `indeterminate` rather than incomplete.
- [ ] An agent can list undetermined days for such a habit, ask the user, and mark some days done and others not done from the answers.
- [ ] Yes/no habits never enter `indeterminate`.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tasks/set/plan.rs` — valid statuses today are `not_started`, `in_progress`, `waiting`, `done`, and `backlog`. Indeterminate is a new habit status and must not leak onto ordinary tasks.
- `src/tasks/complete/` and `src/tasks/skip.rs` — completion and daily skip currently treat an open habit as not done. Indeterminate habits need a third outcome that is neither done nor a silent miss.
- `src/server/routes/habits/` and the TUI habits view — both surfaces currently show due habits as incomplete until marked. They must show indeterminate separately from incomplete when a habit allows it.
- `src/tasks/add.rs` — create is where a requested indeterminate-capable habit would opt in. Default create stays yes/no.
- `docs/product-manager/tasks/BR-59-send-opt-in-per-habit-sms-follow-ups.md` — SMS follow-up can ask about unanswered days; indeterminate is the status those days sit in when the habit allows it.

### Log

- 2026-12-26 created as part of PROJ-4.
