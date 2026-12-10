---
id: BR-43
title: Decide which parts of Pigeon should run on local inkling-2-mini and which need inkling-2-small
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

# BR-43: Decide which parts of Pigeon should run on local inkling-2-mini and which need inkling-2-small

## Description

During Pigeon milestone 3 acceptance, inkling-2-mini (local) and inkling-2-small were measured on the same suites. Small passed every gated target; mini missed some: the channels suite scored 15/18, the skill session finished before writing its answer (0/3), and one milestone 1 case was a false success caused by a refusal with a curly apostrophe that the check did not recognize. Acceptance therefore gates on `ollama-cloud/inkling-2-small` and reports mini alongside it (owner decision).

Measure each capability separately (recall, task changes, channel replies, skill sessions, launch latency) and decide which parts of the agent can use the local model and which need the larger one, including a per-scenario model route if that is worthwhile.

## Acceptance criteria

- [ ] A per-capability result table for both models (recall, task changes, channel replies, skill sessions, launch latency).
- [ ] A decision recorded in `docs/decisions.md`: which capabilities run on mini, which need small, and whether a per-scenario model route is worth building.
- [ ] A follow-up task for any change the decision calls for.

## Notes

### Pointers (as of 2026-12-10)

High-level guide to where and how to complete this, not a detailed plan
(references drift before the task is picked up). 1-2 sentences per item.

- `pigeon/evals/suites/suites.ts` and `pigeon/evals/run.ts`: the suites and the runner; per-capability scoring likely means grouping or tagging cases here.
- `pigeon/evals/report/verdict.ts`: how a run is judged against the gated model and how the other model is reported.
- `pigeon/evals/results/`: the recorded milestone 3 results for both models, the baseline for the comparison.
- `pigeon/src/models/chooseModel/` and `pigeon/src/models/modelIds.ts`: where the default model is chosen; a per-scenario route would start here.
- `docs/pigeon.md` ("Which model it uses", "Measuring it"): the current model policy and how to run the evals.

### Log

- 2026-12-10 created at the owner's request during Pigeon milestone 3 acceptance.
