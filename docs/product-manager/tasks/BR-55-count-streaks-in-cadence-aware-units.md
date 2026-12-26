---
id: BR-55
title: Count streaks in cadence-aware units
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
blocked_by: [BR-54]
created: 2026-12-26
updated: 2026-12-26
---

# BR-55: Count streaks in cadence-aware units

## Description

Streaks must handle different cadences and targets. Example: workouts are not
daily, and a workout goal is defined by how many times it happens per week.
Completions can still be counted, but a streak is how many successive weeks the
goal was met. A habit completion and a streak unit are not necessarily the same
unit.

Today habit recurrence is `days`, `weeks`, or `months`, and `brain tasks streak`
counts consecutive calendar days for a name. Neither model can say "this habit
succeeded this week because the weekly target was met."

## Acceptance criteria

- [ ] A streakable daily habit counts successive successful days.
- [ ] A streakable habit with a weekly target counts successive weeks in which the target was met, even when individual completions are not daily.
- [ ] Completions remain countable separately from the streak unit.
- [ ] Missing a required day or missing a weekly target breaks the streak according to that habit's cadence, not according to a single global day rule.
- [ ] Habits that are not streakable are not given a streak.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/tasks/complete/complete_ops.rs` — habit completion records `completed_date` and spawns the next occurrence from `recur_interval` / `recur_unit`. Streak evaluation needs that history, not only the open row.
- `src/tasks/habits/cleanup.rs` — completed occurrences older than a week are swept. Cadence-aware streaks cannot depend on rows that cleanup already deleted unless history is kept elsewhere.
- `src/tasks/streak.rs` — current streak maths is consecutive days for a name. Weekly-target streaks need a different unit than this counter.
- `src/tasks/skip.rs` — skip already distinguishes daily from non-daily habits. Streak success/failure should follow a similar cadence split, plus weekly targets.
- `docs/product-manager/tasks/BR-54-allow-configuring-which-habits-are-streakable.md` — streakable config this counting depends on.
- `docs/product-manager/tasks/BR-53-add-an-every-weekday-habit-cadence.md` — weekday cadence is a separate task; once it exists, weekday habits will need a matching streak unit.

### Log

- 2026-12-26 created as part of PROJ-4.
