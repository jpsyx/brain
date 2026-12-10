---
id: BR-42
title: Run pi's model-catalog probe with the launch environment
status: backlog
priority: none
assignee: jpsyx
labels: [bug]
estimate:
project:
milestone:
cycle:
parent:
github:
blocked_by: []
created: 2026-12-10
updated: 2026-12-10
---

# BR-42: Run pi's model-catalog probe with the launch environment

## Description

pi's probe checks `pi --list-models` with brain's full environment, but the brain panel launches pi with only an allowlist. A provider key exported in the shell therefore passes the probe and is then missing in the panel, so pi opens and fails on its first turn. Pigeon's probe runs its catalog step with the same allowlist a launch gets, so a passing probe means a working launch. Do the same for pi.

## Acceptance criteria

- [ ] pi's catalog step runs with the panel's launch environment, not brain's full environment, with a test that a key present only outside the allowlist fails the probe.
- [ ] The probe's failure message says the key must reach the panel, and how.
- [ ] `docs/integrations.md` describes the probe's environment for pi.
- [ ] `docs/integrations.md` stops saying brain forwards pi's `PI_*` variables to the child: the launch passes only the allowlist (plus `OPENCODE_*` for OpenCode and `PIGEON_*`, `OLLAMA_HOST`, `OLLAMA_API_KEY` for Pigeon). Either correct the sentence or forward `PI_*` deliberately, with a test.

## Notes

### Pointers (as of 2026-12-10)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/agent/pi/probe.rs`: the `--list-models` step and its `NO_MODELS` message; its tests in `src/agent/pi/probe/tests.rs` use a fake `pi` script.
- `src/agent/frontend.rs`: `launch_environment`, the allowlist a panel launch gets.
- `src/agent/pigeon/`: Pigeon's probe runs its catalog step with that environment; the model to copy.
- `docs/superpowers/specs/2026-12-08-pigeon-m3-inside-brain-design.md`: section 5.3 (the probe) and section 12.

### Log

- 2026-12-10 created from the Pigeon milestone 3 spec, section 12.
