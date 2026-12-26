---
id: PROJ-4
name: Configurable habit streaks and completion
status: backlog
health: on-track
lead: jpsyx
members: [jpsyx]
initiative:
target_date:
github:
created: 2026-12-26
updated: 2026-12-26
---

# PROJ-4: Configurable habit streaks and completion

## Goal

Habits can opt into streak tracking, and those streaks stay honest across
different cadences and targets. A simple HabitKit-style square dashboard shows
the streaks in the browser and in the TUI. Completion can be filled in as much
as possible by agent checks, optional end-of-day SMS, and an opt-in
indeterminate status, while the default habit remains yes/no.

## Scope

In scope:

- Configure which habits are streakable, so streaks can be tracked.
- Count streaks in the unit that matches the habit's cadence and target. A
  workout goal of N times per week is a weekly streak of met goals, not a daily
  completion streak. A habit completion and a streak unit are not necessarily
  the same unit.
- A dashboard of streaks: simple squares like HabitKit
  (https://habitkit.app/), nothing more complex.
- The same dashboard visible in the TUI.
- Auto-mark habits complete when possible. A habit can carry agent instructions
  for checking completion, including Apple Health metrics, logging into an app
  for the user, and similar checks. This will likely need background agent
  dispatch.
- Opt-in per-habit SMS follow-up at a user-chosen time, and only if a receiver
  server is configured. Example: "No caffeine" asks whether the day was
  caffeine-free; the agent marks the habit from the response.
- Optional `indeterminate` status, configured per habit. Default habit config
  stays yes/no. If a habit allows indeterminate, that is its default state, for
  the case where the user forgot to mark it either way. An agent can then ask
  about the undetermined days and mark some yes and others no.

Out of scope:

- Implementing this project as part of logging it.
- Changing live `~/brain` habit data while planning.
- Making every habit streakable, SMS-followed, or indeterminate by default.
- A dashboard more complex than HabitKit-style squares.
- Receiver SMS job durability and routing, which PROJ-1 already covered as a
  different concern.
- Every-weekday habit cadence, tracked separately as BR-53.

## Milestones

- **MS-13 — Streakable habits and cadence-aware units** (target: , status: planned)
  - Habits can opt into streaks, and a streak is counted in the unit that matches the habit's cadence and target.
  - Tasks: BR-54, BR-55
- **MS-14 — HabitKit-style streak dashboards** (target: , status: planned)
  - Streaks appear as simple squares in a browser dashboard and in the TUI.
  - Tasks: BR-56, BR-57
- **MS-15 — Habit completion follow-up** (target: , status: planned)
  - Habits can be auto-checked, optionally followed up by SMS, and optionally left indeterminate until answered.
  - Tasks: BR-58, BR-59, BR-60

## Status updates

- **2026-12-26 — on-track**: Project logged from Pablo's habit-streak request. Tasks BR-54 through BR-60 cover streak config, cadence-aware units, both dashboards, auto-check, SMS follow-up, and optional indeterminate status. No implementation yet.
