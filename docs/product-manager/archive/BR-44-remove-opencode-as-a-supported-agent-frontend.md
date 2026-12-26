---
id: BR-44
title: Remove OpenCode entirely as a supported agent frontend
status: done
priority: none
assignee: jpsyx
labels: [tech-debt, chore]
estimate: 8
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-23
updated: 2026-12-26
---

# BR-44: Remove OpenCode entirely as a supported agent frontend

## Description

Drop OpenCode from Brain, leaving Claude, Codex, and pi. Decided during the
multi-TUI M2 closeout, where OpenCode startup probes exceeded the 2-second limit
on a busy Mac. M2 drops the dedicated OpenCode tests and acceptance cases only; the
product code, and shared tests that loop over all frontends, stay until this
task.

## Acceptance criteria

- [x] `--open-code` / `-oc`, `opencode_cmd`, and the `opencode`
      `default_agent_frontend` value are gone, with a clear error or migration
      for machines that still set them.
- [x] The OpenCode adapter, plugin, hooks, and probes are removed.
- [x] A migration with `up` and `down` cleans up installed plugin artifacts and
      saved OpenCode sessions.
- [x] Docs and the four-frontend rules name three frontends.

## Notes

### Pointers (as of 2026-12-23)

- `src/agent/opencode.rs`, `src/agent/opencode/`: the adapter and probes.
- `src/agent/registry.rs`: the frontend registry that other seams consume.
- `scripts/opencode_brain_plugin.js`: the lifecycle plugin.
- `src/startup_migration/`: superseded plugin assets live under `assets/`;
  older migrations still reference them, so decide their fate with the new one.
- `docs/adding-an-agent-frontend.md`: run it in reverse to find every seam.
- `tests/fixtures/m1/manual.py` and `tests/fixtures/opencode/`: leftover OpenCode
  branches and fakes still used by shared tests.
- `CLAUDE.md`: the "Claude, Codex, OpenCode, and pi" rule.

### Log

- 2026-12-23 created.
- 2026-12-25 built on `chore/remove-opencode` (v0.123.0, not merged). The flags, `opencode_cmd` and an OpenCode default are refused by name, and the first run after the update clears the stored values, removes the files Brain installed, and archives saved sessions. A downgrade puts all of it back.
- 2026-12-25 the older migrations keep their frozen OpenCode files, because their `down` steps still write them for the releases that expect them.
- 2026-12-25 the live matrices passed on `c649abc6`: M1 56 of 56 and M2 88 of 88. One M1 case failed once and then passed three times alone; BR-50 tracks it.
- 2026-12-26 `main` had reached 0.123.1, so this ships as 0.124.0. The gate passed again on the merged code (`8a4140fb`): M1 56 of 56 and M2 88 of 88, with no retries.
- 2026-12-26 done. Merged to `main` as `919c99a5` (v0.124.0).
