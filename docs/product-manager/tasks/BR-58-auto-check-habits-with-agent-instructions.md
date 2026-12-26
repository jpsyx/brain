---
id: BR-58
title: Auto-check habits with agent instructions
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

# BR-58: Auto-check habits with agent instructions

## Description

Auto-mark habits as complete as much as possible. Habits can be given agent
instructions for how to check whether a habit was completed. That may involve
looking at Apple Health metrics, logging into some app for the user to check
whether they did something, and similar checks. This will likely need
background agent dispatch to auto-check habits.

Completion today is a user or CLI mark: `brain tasks complete`, the TUI, and
the habits page. Managed Morning Triage has its own complete path. There is no
per-habit instruction that an agent runs in the background to decide the mark.

## Acceptance criteria

- [ ] A habit can store agent instructions for checking whether it was completed.
- [ ] Brain can dispatch a background agent to run those instructions and mark the habit complete when the check succeeds.
- [ ] Habits without instructions stay manual.
- [ ] A failed or inconclusive check does not mark the habit complete.
- [ ] Auto-check uses existing habit completion, so recurrence, agenda, and managed-triage rules still apply.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tasks/complete/` — native habit completion and next-occurrence spawn. Auto-check should mark through this path rather than writing `status=done` by hand.
- `src/server/routes/habits/` — the habits page already posts done for a due habit. Auto-check is another writer of the same completion, not a second completion model.
- `src/tui/app_brain/` and receiver job dispatch — Brain already launches agent work for receiver jobs. Background habit checks will likely need a similar dispatch, without treating this as a receiver SMS job.
- `docs/features.md` — current complete, habits, and agent-frontend behavior. Auto-check instructions need a documented place on the habit.
- `docs/product-manager/projects/PROJ-1-rearchitect-receiver-processing.md` — durable agent jobs exist for inbound SMS/email. Reuse the isolation lessons; do not fold habit checks into inbound receiver conversations.

### Log

- 2026-12-26 created as part of PROJ-4.
