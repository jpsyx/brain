---
id: BR-32
title: Share one predicate between brain stats and the task views
status: backlog
priority: low
assignee: jpsyx
labels: [tech-debt]
estimate: 2
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-08
updated: 2026-12-08
---

# BR-32: Share one predicate between brain stats and the task views

## Description

`brain stats` counts open, due, overdue and MIT tasks by re-composing the task views' filters (`View::selector`, `view_filter`, and its own copy of the hide-done, hide-deferred rule) instead of calling one shared predicate. If `build_view` gains a new default-hidden rule, the stats counts silently drift from what `brain tasks <view>` shows.

## Acceptance criteria

- [ ] `brain stats` and `build_view` decide "listed by default" through one shared `pub(crate)` function.
- [ ] A test fails if the two ever disagree for the same task, view and date.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `src/stats/snapshot.rs`: `shown_in` copies the filter chain; replace it with the shared predicate.
- `src/tasks/view/build.rs`: `build_view` and the private `keeps_visibility`; extract the predicate here.
- `docs/decisions.md`: The `brain stats` counts what the views show entry explains the current rule.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
