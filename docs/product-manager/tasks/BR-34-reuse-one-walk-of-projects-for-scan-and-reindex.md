---
id: BR-34
title: Reuse one walk of projects/ for scan and reindex
status: backlog
priority: low
assignee: jpsyx
labels: [tech-debt]
estimate: 3
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-08
updated: 2026-12-08
---

# BR-34: Reuse one walk of projects/ for scan and reindex

## Description

`project::scan` (used by `brain project list` and `brain stats`) walks `projects/` and `archive/projects/` with its own skip rules, next to `rebuild_projects` in the reindex walk and `metadata_paths` in the sync engine. Three walks of the same folders can disagree about which records exist.

## Acceptance criteria

- [ ] `rebuild_projects` reuses `project::scan` (or one shared walker), so the lookup CSV and `brain project list` list the same records.
- [ ] Existing reindex and project list tests stay green.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `src/project/scan.rs`: The tolerant scan that also reports unreadable records.
- `src/reindex/walk.rs`: `rebuild_projects`, the lookup rebuild walk.
- `src/sync/v2/table/projects.rs`: `metadata_paths`, the sync engine's walk; check whether it can share too.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
