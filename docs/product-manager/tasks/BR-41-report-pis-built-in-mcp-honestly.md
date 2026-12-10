---
id: BR-41
title: Report pi's built-in MCP honestly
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

# BR-41: Report pi's built-in MCP honestly

## Description

pi 1.8.0 has built-in MCP (`/mcp`, `--no-mcp`, its own config, and a trusted project's `.pi/mcp.json`), but brain still reports pi as a frontend without MCP. Under a capability plan, brain cannot then tell whether a selected MCP is really available. Pigeon is launched with `--no-mcp` under a capability plan, which makes "this launch has no MCP" literally true and reports a selected MCP as unavailable. Do the same for pi, or teach brain to wire selected MCPs into pi, and make the capability report match what pi can do.

## Acceptance criteria

- [ ] pi's capability evidence no longer claims pi has no MCP mechanism when it has one.
- [ ] Under a capability plan, pi's launch either passes `--no-mcp` (a selected MCP reported unavailable) or delivers the selected MCPs, with tests either way.
- [ ] `docs/integrations.md` and `docs/adding-an-agent-frontend.md` state pi's MCP behavior.

## Notes

### Pointers (as of 2026-12-10)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `src/agent/pi.rs`: `capability_evidence`, and `capability_evidence_never_claims_an_mcp_mechanism_pi_does_not_have` in `src/agent/pi/frontend_tests.rs`, which pins today's claim.
- `src/agent/pi_engine/command.rs`: `--no-mcp` is already an option there, set only for Pigeon.
- `src/agent/pigeon.rs`: how Pigeon reports capabilities honestly under a plan; the model to copy.
- `docs/superpowers/specs/2026-12-08-pigeon-m3-inside-brain-design.md`: section 5.1 ("Capabilities, reported honestly") and section 12.

### Log

- 2026-12-10 created from the Pigeon milestone 3 spec, section 12.
