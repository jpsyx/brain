---
id: BR-44
title: Remove OpenCode entirely as a supported agent frontend
status: backlog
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
updated: 2026-12-23
---

# BR-44: Remove OpenCode entirely as a supported agent frontend

## Description

Drop OpenCode from Brain, leaving Claude, Codex, and pi. Decided during the
multi-TUI M2 closeout, where OpenCode startup probes exceeded the 2-second limit
on a busy Mac. M2 drops the dedicated OpenCode tests and acceptance cases only; the
product code, and shared tests that loop over all frontends, stay until this
task.

## Acceptance criteria

- [ ] `--open-code` / `-oc`, `opencode_cmd`, and the `opencode`
      `default_agent_frontend` value are gone, with a clear error or migration
      for machines that still set them.
- [ ] The OpenCode adapter, plugin, hooks, and probes are removed.
- [ ] A migration with `up` and `down` cleans up installed plugin artifacts and
      saved OpenCode sessions.
- [ ] Docs and the four-frontend rules name three frontends.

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
