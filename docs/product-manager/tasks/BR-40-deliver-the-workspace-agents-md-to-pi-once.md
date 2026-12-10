---
id: BR-40
title: Deliver the workspace AGENTS.md to pi once
status: backlog
priority: none
assignee: jpsyx
labels: [enhancement]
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

# BR-40: Deliver the workspace AGENTS.md to pi once

## Description

When brain launches pi, the workspace `AGENTS.md` reaches the model twice: once inside brain's appended launch instructions and once as a context file pi loads itself. Pigeon avoids this with `--no-context-files` (Pigeon milestone 3). The same flag would fix pi, but it would also drop pi's user-level instructions (an `AGENTS.md` in pi's home or above the workspace) in brain launches. Decide whether that trade is right for pi, then make the change or record why not.

## Acceptance criteria

- [ ] A decision recorded in `docs/decisions.md`: pi in brain launches gets `--no-context-files`, or it keeps its context files and the duplicate is accepted, with the reason.
- [ ] If adopted: pi's launch passes `--no-context-files`, its contract-suite row and launch tests cover it, and `docs/integrations.md` states the cost the way `docs/pigeon.md` does for Pigeon.

## Notes

### Pointers (as of 2026-12-10)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/agent/pi_engine/command.rs`: the launch-argument builder shared by pi and Pigeon; `--no-context-files` is already an option there, set only for Pigeon.
- `src/agent/pi.rs`: pi's `launch_spec` and `command_for`; switching the option on is a small change here plus its tests.
- `docs/superpowers/specs/2026-12-08-pigeon-m3-inside-brain-design.md`: section 5.4 (instructions delivered once) and section 12 (this follow-up).
- `docs/pigeon.md`, "Inside brain": the wording of the cost for Pigeon, to mirror for pi.

### Log

- 2026-12-10 created from the Pigeon milestone 3 spec, section 12.
