---
id: BR-33
title: Merge search::Bucket into entry::Bucket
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

# BR-33: Merge search::Bucket into entry::Bucket

## Description

`brain search` added `search::Bucket` (projects, areas, resources, capture, scratch, archive) next to the existing `entry::Bucket`, with a different order, label case, and an extra `Scratch` variant. Two types with one name and different meanings will drift.

## Acceptance criteria

- [ ] One bucket type, or two clearly named ones with the reason recorded in `docs/decisions.md`.
- [ ] `brain search` JSON output (`bucket` values and hit order) is unchanged.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `src/search/bucket.rs`: The new type, its `ALL` order and labels pinned by tests.
- `src/entry.rs`: The original `Bucket` used by the brain-directory picker.
- `docs/data-model.md`: Documents both bucket models; update with the result.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
