---
id: BR-56
title: Add a HabitKit-style streak dashboard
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
blocked_by: [BR-54, BR-55]
created: 2026-12-26
updated: 2026-12-26
---

# BR-56: Add a HabitKit-style streak dashboard

## Description

Add a dashboard of streaks: simple streaks, with squares like HabitKit
(https://habitkit.app/), nothing more complex.

The current habits page is a due-today card list grouped by time of day and
priority. It is not a streak history. The dashboard should show streakable
habits as a simple square grid of success over time.

## Acceptance criteria

- [ ] Streakable habits appear on a dashboard as simple HabitKit-style squares.
- [ ] Each square represents the habit's streak unit, including weekly-target habits whose squares are weeks rather than days.
- [ ] The dashboard stays simple: squares and streaks, not charts or extra analytics.
- [ ] Habits that are not streakable do not appear as streak rows.
- [ ] The dashboard is reachable from the existing habits surface or an equally direct Brain path.

## Notes

### Pointers (as of 2026-12-26)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/server/routes/habits/view.rs`, `web/habits/index.html`, `web/habits/app.js`, and `web/habits/style.css` — the current browser habits page. A streak dashboard is a new view next to this card list, not a restyle of due-today cards.
- `docs/features.md` — `brain habits` opens today's habits page through the shared local server. Dashboard routing should follow that same local habits server.
- `docs/product-manager/tasks/BR-55-count-streaks-in-cadence-aware-units.md` — square units come from cadence-aware streak counting.
- HabitKit (https://habitkit.app/) — visual reference for simple streak squares. Match that simplicity; do not copy a larger product surface.

### Log

- 2026-12-26 created as part of PROJ-4.
