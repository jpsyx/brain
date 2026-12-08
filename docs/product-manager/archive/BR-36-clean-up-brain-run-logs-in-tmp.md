---
id: BR-36
title: Clean up brain run logs in /tmp
status: done
priority: medium
assignee: jpsyx
labels: [bug]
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

# BR-36: Clean up brain run logs in /tmp

## Description

Every `brain` invocation writes `/tmp/<timestamp>-<pid>.log` and nothing ever removes them. One machine had about 9,900 after a few days of tests and use. They hold redacted but private operational detail and grow without bound.

## Acceptance criteria

- [x] Old run logs are pruned by age or count (for example on startup, or by moving them under a brain-owned directory with rotation).
- [x] Logs keep 0600 permissions and redaction.
- [x] Tests that locate a run log by pid keep working.

## Notes

### Pointers (as of 2026-12-08)

High-level guide to where and how to complete this, not a detailed plan.
The code merged to `main` in `8f7aaac6` (2026-12-08).

- `src/logging.rs`: `log_path_for` and `init` decide the path; add the retention rule here.
- `tests/receiver_setup_security.rs`: Finds a log by scanning `/tmp` for the pid suffix; adjust if the location moves.
- `docs/architecture.md`: Describes the run log; document the retention rule.

### Log

- 2026-12-08 created from the Pigeon M1 branch review.
- 2026-12-08 the Pigeon M1 branch merged to `main` (`8f7aaac6`); pointers now refer to `main`.
- 2026-12-08 closed: done by main's logging work (`ca363e3e`, merged before the Pigeon branch), which moved run logs to `~/.cache/brain/logs/` with 10-day and 500 MiB retention, 0600 files, and pid-bearing names that `tests/receiver_setup_security.rs` now finds. Logs written to `/tmp` before that change are not removed; delete them by hand if they matter.
