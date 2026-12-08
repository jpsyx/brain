# Pigeon Roadmap

The authoritative list of everything planned for Pigeon, brain's own agent:
milestones by ID and name in dependency order, their sub-milestones, what each
one delivers, and the gate that says it is done.

**Goal:** make Pigeon the default agent in the brain TUI, doing brain work
better, faster, and cheaper than a general coding agent, on a small local
model.

**Architecture:** [`docs/pigeon-architecture.md`](../../pigeon-architecture.md)
is the living description of the end state: every part of the agent and
whether it is built yet.

**Design:** [`docs/superpowers/specs/2026-12-06-pigeon-agent-design.md`](../specs/2026-12-06-pigeon-agent-design.md)
holds the full design of milestone 1 and the measurements behind it.

**How detailed this is.** Milestone 1 was specified and planned task by task, and is done.
Milestones 2 to 5 are scoped here at the sub-milestone level only. Each gets
its own spec and plan before any of it is built, and its sub-milestones may
change when that spec is written. Keep this file current when a milestone
lands or its scope moves.

## Status and what is next

| ID | Milestone | Status |
| --- | --- | --- |
| M0 | Foundations | Done |
| M1 | Everyday requests | Done and merged to `main` (2026-12-08). Gate met 2026-12-07 after the whole-branch review fixes; then the avandar code review was applied, the architecture doc reconciled with the code as built, and the walkthrough written ([`docs/code-walkthroughs/2026-12-06_m1-pigeon-everyday-requests.md`](../../code-walkthroughs/2026-12-06_m1-pigeon-everyday-requests.md)). The gate was not re-run after the review's TypeScript reorganization, which left the model-facing text unchanged; follow-ups are BR-32 to BR-38. M1a built. M1b built; final runs: `inkling-2-mini` 42/42 (100%), 2.45 mean calls, 0 provider errors; `inkling-2-small` 42/42 (100%), 2.45 mean calls, 0 false successes. The earlier 93% on the mini model was a provider error caused by Pigeon's tool names (a shared `tasks_` prefix), fixed by renaming the tools verb first (see `docs/pigeon.md`) |
| M2 | Look and setup | Scoped here only |
| M3 | Inside brain | Scoped here only |
| M4 | Workflows | Scoped here only |
| M5 | Default | Scoped here only |

**Build order:** M1a, M1b, M3 together with M2.3, the rest of M2, M4, M5.
Milestone IDs are stable names, not the order: M3 is built before M2 so that
Pigeon is in daily use sooner and real use informs the look (decided
2026-12-06).

**Next:** M3 together with M2.3 (Pigeon inside brain, and automatic model setup).

## Dependency order

```
M0 ──▶ M1a ──▶ M1b ──▶ M3 + M2.3 ──▶ M2 (rest) ──▶ M4 ──▶ M5
```

M2, M3, and M4 each depend only on M1, so this order is a choice, not a
constraint. Two ties shaped it: Pigeon needs a model without hand-edited
files before it is launched from brain, so M2.3 moves up with M3; and M4's
workflow skills finish through the completion tool from M3.7. M5 needs all
three.

---

## M0 Foundations (done)

| ID | Sub-milestone | Delivered |
| --- | --- | --- |
| M0.1 | Current engine | pi 1.8.0 in `@avandar/aiviary-core` and in `pigeon/` |
| M0.2 | Research | Every bundled skill labelled step by step (code, fact, judgement, needs the person); pi's extension API mapped; the brain-panel frontend contract mapped; a sample of recorded use classified |
| M0.3 | Experiment | A sandbox workspace, eight everyday requests, and a throwaway prototype, measured on three models |
| M0.4 | Target model | `inkling-2-mini` running on a local Ollama |

## M1 Everyday requests (done, merged 2026-12-08)

Task changes, recall from notes, and counts, in one or two model calls.

### M1a Brain commands (Rust)

Plan: [`2026-12-06-pigeon-m1a-brain-commands.md`](2026-12-06-pigeon-m1a-brain-commands.md)

| ID | Sub-milestone | Delivers | Status |
| --- | --- | --- | --- |
| M1a.1 | One due-date grammar | `tasks add`, `set`, and `defer` read "tomorrow", "friday", "next friday", "in 2 weeks". `add` stops storing a phrase as the date. The resolved date appears in `--json` | Done |
| M1a.2 | `brain project list` | Projects with status, priority, due date, and counts, with `--json` | Done |
| M1a.3 | `brain stats` | One cheap snapshot: task, habit, project, note, and in-basket counts, and the task categories in use | Done |
| M1a.4 | `brain search` | Notes found by content and by path without the TUI, with `--json` | Done |

### M1b Pigeon extensions and evals (TypeScript)

Plan: [`2026-12-06-pigeon-m1b-pigeon-extensions.md`](2026-12-06-pigeon-m1b-pigeon-extensions.md)

| ID | Sub-milestone | Delivers | Status |
| --- | --- | --- | --- |
| M1b.1 | Plumbing | Run a `brain` command without ever throwing; read its JSON tolerantly | Done |
| M1b.2 | Identity and facts | Pigeon's own preamble and rules in place of pi's coding prompt; stable facts in the prompt, the clock and counts in a hidden note per request | Done |
| M1b.3 | Task tools | `list_tasks`, `add_tasks`, `update_task`, `complete_task`, `defer_task` | Done |
| M1b.4 | Note and project tools, guard | `search_notes`, `append_note`, `list_projects`; hand edits to generated files refused | Done |
| M1b.5 | Eval suite | A seeded sandbox, fourteen scripted requests, a runner, a report, and targets | Done |
| M1b.6 | Acceptance | The suite run on the target and reference models, tuning, docs | Done |

**Gate:** on `inkling-2-mini`, at least 90% of runs correct, no false
successes, at most 2.5 model calls per request on average, no skill file read
for an everyday request, first model call under 8,000 tokens. On
`inkling-2-small`, the same with 100% correct.

## M2 Look and setup

What a person sees, and getting a model connected without editing files.

| ID | Sub-milestone | Delivers |
| --- | --- | --- |
| M2.1 | Status line | A footer for a brain user in place of pi's folder and git branch: workspace and acting person, tasks due today, overdue, and MIT, in-basket size, sync state, then model and context use. Refreshed after every request. Needs sync state added to `brain stats` |
| M2.2 | Tool renderings | Each tool call shown as one plain line (a task added, a task completed, a search and its match count) in place of raw arguments. Skill reads shown collapsed |
| M2.3 | Model setup (built with M3) | Local Ollama models discovered and registered automatically; Ollama's cloud registered when its key is set; a clear first-run message when no model is reachable; a warning when the local model loads with a context smaller than the prompt |
| M2.4 | Header and working message | Today's summary under the banner at startup; working messages that say what is happening ("searching notes") |
| M2.5 | Render tests | Every piece of output above is a pure function with a test, so the look cannot drift silently |

**Gate:** screenshots reviewed by the owner; `pnpm check` green; the M1 eval
numbers unchanged.

## M3 Inside brain

Pigeon as an agent the brain panel can launch, following
[`docs/adding-an-agent-frontend.md`](../../adding-an-agent-frontend.md).

| ID | Sub-milestone | Delivers |
| --- | --- | --- |
| M3.1 | Frontend facts | The written facts the frontend contract asks for: version probe, session ids and resume, prompt delivery, where sessions live (`~/.pigeon/agent`), environment handling, which launch flags pass through the launcher untouched |
| M3.2 | Adapter | An `AgentKind` for Pigeon and its adapter, sharing pi's command shape, keystrokes, and completion strategy, with session discovery under Pigeon's own home |
| M3.3 | Lifecycle bridge | The session-start and session-stop bridge for Pigeon, its installation and health checks, and Pigeon added to the bridge scripts' frontend lists |
| M3.4 | Selectors and migration | A `--pigeon` flag, `pigeon_cmd`, `default_agent_frontend=pigeon` as an accepted value, a compatibility probe, and a startup migration with `up` and `down` |
| M3.5 | Launch instructions | Workspace instructions delivered once, not twice; capability-selected skills honored; the channel's response policy reaching Pigeon intact |
| M3.6 | Receiver channels | Text-message and email requests answered through Pigeon, with channel-aware reply length, and a latency check |
| M3.7 | Completion tool | A tool that sends the skill-session completion signal, so a one-shot session ends reliably without the model composing a shell command |
| M3.8 | Parity tests and docs | The adapter contract test row, registry tests, and the full docs set |

**Gate:** `brain --pigeon` launches, resumes a session, completes a receiver
request and a skill session; `brain tasks doctor` is green; the full release
suite and Clippy pass.

## M4 Workflows

The multi-step work: triage, planning a day, capture, projects. Arithmetic
and record-keeping move into `brain` commands; skills shrink to judgement.

| ID | Sub-milestone | Delivers |
| --- | --- | --- |
| M4.1 | Task command gaps | Setters on `tasks set` for the fields only `add` can write (category, start date, hard deadline, blockers, links), completing a task by name, a JSON task listing, and the skill text that names a flag that does not exist corrected |
| M4.2 | Skill variants in the pipeline | `brain skills sync` renders a short variant of a bundled skill for an agent that has the tools, with every extension hook kept, so a workspace's own extensions flow into it unchanged. A tool to load one section of any skill |
| M4.3 | Tasks, complete | The remaining task tools (two-step remove with consent, backlog park and restore, habit skip and defer, "what next" ranking) and a short todo skill |
| M4.4 | Triage | The daily plan computed by a `brain` command (overdue and at-risk work, capacity, spreading across days), applied by another; triage tools; a short triage skill. The weekly sweep's in-basket items as tools |
| M4.5 | Agenda | The day's inputs as data, the agenda file written from a structured plan, the PDF and its page count; a short agenda skill |
| M4.6 | Projects, capture, organize | Project lifecycle tools and batch creation of linked tasks; an in-basket inventory with a ledger and safe removal; saving and moving notes with links repaired; short skills for each |
| M4.7 | Contacts and sync | Tools over the existing contacts and sync commands, with JSON status for sync; short skills |
| M4.8 | Workflow evals | Multi-turn scenarios with a scripted person answering, including a full daily triage and a skill session that must finish |

**Gate:** workflow eval targets met on the target model; every extension hook
of a bundled skill present in its short variant, proven by a test; the M1
numbers unchanged.

## M5 Default

| ID | Sub-milestone | Delivers |
| --- | --- | --- |
| M5.1 | Packaging | A published or bundled core and a built Pigeon, so a fresh clone runs it; `install.sh` installs it with brain, stays idempotent, and names any missing prerequisite |
| M5.2 | Model health | `brain` checks that the configured model is reachable and large enough, and says how to fix it |
| M5.3 | Model routing | Optional: the small local model for everyday requests, a larger one for workflows or after repeated tool errors |
| M5.4 | The switch | Pigeon becomes the default frontend through a migration with `up` and `down`, with a clear fallback when it cannot run |
| M5.5 | Real-use review | A before and after on real request shapes for speed, cost, and correctness, and a retrospective |

**Gate:** a fresh clone installs and runs Pigeon; the default switch migrates
and reverts cleanly; the full release suite passes.

---

## Rules that hold across milestones

- **Logic lives in `brain`.** New agent-facing capability starts as a
  non-interactive `brain` command with `--json`. A Pigeon tool wraps one
  command.
- **Core knows nothing about extensions.** Nothing in Pigeon names a path,
  skill, or service that belongs to one workspace. Mechanisms for skills are
  generic and behave the same with no extensions installed.
- **Measured, not asserted.** A change to Pigeon's prompt or tools is
  accepted on the eval suite's numbers. Each milestone adds scenarios for
  what it builds and must not move the earlier ones.
- **Every frontend still works.** Anything added for Pigeon inside `brain`
  goes through `AgentController`, and the other frontends keep passing their
  contract tests.
- **One milestone, one cycle.** Spec, plan, implementation, review, and a
  code walkthrough, per the repository's finishing steps.
- **The architecture doc moves with the code.** Each milestone's docs task
  updates `docs/pigeon-architecture.md`: the status of every part it built,
  any design that turned out different, and a line in its change log. Before
  the milestone's review, every section it touched is re-read against the
  code as built and every contradicted claim corrected (the reconciliation
  rule in `AGENTS.md`); a status flip alone does not close a milestone.

## Open questions for later specs

- Whether short skill variants (M4.2) should replace the long ones for every
  agent once the task commands are complete, not only for Pigeon.
- Whether model routing (M5.3) is worth its complexity once M4's numbers are
  known.
