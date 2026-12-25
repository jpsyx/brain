---
id: BR-47
title: Stream per-case progress and optimize M1 acceptance matrix runner
status: backlog
priority: medium
assignee: jpsyx
labels: [enhancement, chore]
estimate: 3
project: PROJ-3
milestone: MS-11
cycle:
parent:
github:
blocked_by: []
created: 2026-12-18
updated: 2026-12-25
---

# BR-47: Stream per-case progress and optimize M1 acceptance matrix runner

## Description

`scripts/check_m1_trust.py --matrix all` runs 92 live cases silently until the entire run finishes (often 40+ minutes), making it hard to tell whether the suite is progressing or stalled. In addition, each case independently repeats setup steps (version probing, disposable workspace scaffolding, and sequential fast-case execution).

Add live per-case progress output (to stderr or a progress log, keeping stdout/JSONL clean), parallelize independent fast cases safely (like A02/A04/A05/A06-A08) with configurable `--workers`, and expose targeted filtering flags (for example `--frontend`, `--scenario`, or `--resume`) for faster local iteration while keeping `--matrix all` strict.

## Acceptance criteria

- [x] `scripts/check_m1_trust.py --matrix all` streams concise per-case completion lines (`[k/N] PASS/FAIL case_id elapsed_ms`) in real time without polluting the mode-0600 JSONL output.
- [ ] Independent fast matrix cases can run concurrently with a configurable worker cap without introducing port, HOME, or CPU-starvation flakes.
- [x] `python3 -B -m unittest discover -s tests/fixtures/m1 -v` covers any new CLI flags and progress/filtering behavior.
- [x] `docs/testing.md` documents the runner options and progress output.

## Notes

### Pointers (as of 2026-12-18)

- `scripts/check_m1_trust.py` — CLI entry point for `--native-controls` and `--matrix`.
- `tests/fixtures/m1/matrix.py` — orchestrates `fast_cases`, `a01_cases` (2 workers), and `slow_a03` (4 workers) via `ThreadPoolExecutor`.
- `tests/fixtures/m1/evidence.py` — defines `expected_case_keys()` (92 rows) and strict `validate_matrix_coverage()`.
- `tests/fixtures/m1/test_fixture.py` — offline unit tests for the fixture harness.

### Log

- 2026-12-18 created.
- 2026-12-25 renumbered from BR-45 when saved to `main`, where BR-45 is already another task.
- 2026-12-25 partly built on `chore/test-speed` (not merged yet): a line per finished case, `--cases`, and a failed case is rerun alone and must pass three times. Not built: a configurable worker count, because more workers are a last resort, and `--resume`, which was not among the approved fixes.
- 2026-12-25 still slow: M2 runs its 74 fast cases one after another, which is 21 of its 25 minutes.
- 2026-12-25 the built part merged to `main` as `f983b408`. Kept open for what is left: M2 runs 74 cases one after another, and a stopped run cannot be resumed.
