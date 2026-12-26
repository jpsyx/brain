---
id: BR-53
title: Add an every-weekday habit cadence
status: backlog
priority: none
assignee: jpsyx
labels: [feature]
estimate:
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-26
updated: 2026-12-26
---

# BR-53: Add an every-weekday habit cadence

## Description

Habit recurrence today accepts only the units `days`, `weeks`, and `months`.
There is no weekday-only interval, so a habit cannot mean Monday through Friday
and skip Saturday and Sunday.

`brain tasks add --habit` requires `--interval` and `--unit`, and `--unit` is
rejected unless it is `days`, `weeks`, or `months`. Completion and defer then
advance `due_date` with those same three units. `brain tasks set` can edit a
habit's name, due date, priority, status, notes, project, Linear issue,
duration, and ideal time, but it cannot change a habit's interval or unit.

The motivating case is managed Morning Triage (`system_key=brain.triage.daily`).
It is still defined as interval `1` and unit `days`, so it appears every
calendar day, including weekends. It should become a weekday habit and should
not appear on Saturday or Sunday.

This task is planning only. Do not change live habit data as part of logging it.

## Acceptance criteria

- [ ] A habit can be created with an every-weekday cadence: due Monday through Friday, never Saturday or Sunday.
- [ ] Completing or deferring a weekday habit advances to the next weekday, skipping the weekend.
- [ ] Today's habits views, the habits page, skip, and agenda treat a weekday habit as not due on Saturday or Sunday.
- [ ] Existing `days`, `weeks`, and `months` habits keep their current recurrence.
- [ ] Managed Morning Triage uses the weekday cadence and does not appear on weekends.
- [ ] Invalid units are still refused; weekday is an explicit supported cadence, not a silent alias of `1 days`.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tasks/add.rs` — habit create requires `--interval` and `--unit`, and `--unit` is accepted only as `days`, `weeks`, or `months`. Weekday cadence has to enter here or through an equivalent create path.
- `src/tasks/complete/complete_ops.rs` — `add_interval` / `next_due` advance a completed habit by days, weeks, or months and reject any other `recur_unit`. Completion spawn is the catch-up path a weekday unit must share.
- `src/tasks/habits/defer.rs` and `src/tasks/skip.rs` — defer and skip reuse the same recurrence maths. Skip currently special-cases only daily (`recur_interval == 1` and `recur_unit == days`).
- `src/tasks/set/plan.rs` — `brain tasks set` edits habit fields but has no interval or unit fields, so an existing habit cannot be switched onto a weekday cadence through set today.
- `src/tasks/triage_habits/model.rs` — Morning Triage is `brain.triage.daily` with interval `1` and unit `days`. Changing managed triage to weekdays belongs with this cadence, not with a one-off CSV edit.
- `src/tasks/schema/columns.rs` and `docs/features.md` — habits store `recur_interval` and `recur_unit`; the CLI and skip docs describe the current units. Schema, CLI, TUI habits view, and the browser habits page all need to agree on the new cadence.
- `src/server/routes/habits/` and `web/habits/` — the habits page lists due habits from the same CSV. Weekend due-filtering has to match the TUI.

### Log

- 2026-12-26 created. Standalone from PROJ-4: weekday cadence is unsupported today, and Morning Triage is the motivating case.
