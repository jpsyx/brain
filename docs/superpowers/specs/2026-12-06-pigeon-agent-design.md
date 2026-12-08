# Pigeon agent: architecture and milestone 1 (everyday requests): design

- **Date:** 2026-12-06
- **Status:** Design. Forks A1 to A4 resolved with the user; awaiting spec
  review before the milestone 1 plan.
- **Scope:** the overall shape of Pigeon as brain's own agent, the milestones
  that get it to "default agent in the brain TUI", and the full design of
  milestone 1: answering everyday requests (task changes, recall from notes,
  counts) in one or two model calls on a small model. Milestone 1 adds four
  non-interactive capabilities to the `brain` CLI, a set of pi extensions under
  `pigeon/`, and an eval suite. It does not register Pigeon as a brain-panel
  frontend and does not change any bundled skill.

Pigeon stays work in progress through this milestone: nothing in `src/` launches
it yet. See [`docs/pigeon.md`](../../pigeon.md) for what exists today.

---

## 1. Goal and how it is measured

Brain work should succeed on a small, cheap model, and take fewer steps on any
model. "Better, faster, cheaper" is measured, not asserted:

| Measure | Meaning |
| --- | --- |
| Correct | A scripted check on the workspace or the answer passes |
| Model calls | Trips around the agent loop for one request |
| Input tokens | Tokens sent across all calls of a request (fresh plus cached) |
| False success | The answer claims a change the workspace does not show |

Milestone 1 is accepted against the targets in section 11.

## 2. Evidence this design rests on

Two sources. Neither contains or needs any workspace's private content.

**Recorded use.** A small local sample (one full transcript, five short
sessions, 94 logged prompts) showed that about 70% of requests are core brain
work, over half are read-only, and the most common kinds are recalling a fact
from a note, asking for a count, and adding tasks. One recorded "add a task"
took 9 model calls and about a million re-read tokens; 98% of the text tools
returned was instructions and orientation rather than workspace data.

**A sandbox experiment.** Eight requests of those kinds were run against a
seeded scratch workspace, comparing the current scaffold (pi's general tools
plus brain's rendered skills) with a throwaway prototype (brain-specific
prompt, injected facts, seven typed tools). One pass per cell:

| Model | Version | Correct | Model calls | Input tokens | Seconds |
| --- | --- | --- | --- | --- | --- |
| `inkling-2-mini` (the target: 26B, local) | Current | 8/8 | 60 | 663,811 | 446 |
| `inkling-2-mini` | Prototype | 8/8 | 20 | 144,079 | 99 |
| `inkling-2-small` (large, hosted) | Current | 8/8 | 62 | 1,016,794 | 62 |
| `inkling-2-small` | Prototype | 8/8 | 21 | 151,610 | 19 |
| `gpt-oss:20b` (smallest, hosted) | Current | 2/8 | 41 | 237,048 | 38 |
| `gpt-oss:20b` | Prototype | 6/8 | 22 | 111,148 | 18 |

On the target model both versions were correct, and the prototype took a
third of the model calls and under a quarter of the time: about 12 seconds a
request against 56. On the smallest model the current scaffold produced
false successes and wrote invented values into a note. The prototype's two misses were a date copied
wrongly from an injected calendar and a malformed call to pi's general `edit`
tool. Both point at the same rule: anything code can decide, code decides.

## 3. Resolved design forks

| ID | Question | Decision |
| --- | --- | --- |
| A1 | Which models Pigeon is tuned and tested on | The target is `inkling-2-mini`, a 26B open-weights model served by a local Ollama. `inkling-2-small` on Ollama's cloud is the fast reference. |
| A2 | Where new logic lives | In the `brain` CLI, as non-interactive commands with machine-readable output. Pigeon's tools are thin wrappers. |
| A3 | How Pigeon treats bundled skills | Tools first. Skills are left unchanged and still load for multi-step work. Shortening them is a later milestone and goes through the skill pipeline with every extension hook kept. |
| A4 | What is built first | Everyday requests (this spec). |

## 4. Architecture

Pigeon is a branded launcher around the pi coding agent (through
`@avandar/aiviary-core`) plus a handful of small pi extensions. pi owns the
agent loop, model providers, terminal interface, sessions, and compaction, and
is never forked.

```
you ──▶ pi's loop ──▶ model
          ▲   │
          │   ▼
   ┌──────┴─────────────────────────────────────────────┐
   │ Pigeon's extensions (pigeon/extensions/*.ts)       │
   │  prompt     identity and routing rules             │
   │  context    facts injected before every request    │
   │  tools      typed tools: tasks, notes, projects    │
   │  guard      checks every tool call before it runs  │
   └──────┬─────────────────────────────────────────────┘
          ▼
     brain CLI  (the only place brain logic lives)
```

| Layer | Owner | Job |
| --- | --- | --- |
| Engine | pi 1.8 | Loop, providers, TUI, sessions |
| Identity and rules | `pigeon/extensions/prompt.ts` | Replace pi's "coding assistant" preamble; say which tool answers which request and when a skill is worth loading |
| Injected facts | `pigeon/extensions/context.ts` | Date, workspace layout, task categories, counts |
| Tools | `pigeon/extensions/{tasks,notes,projects}.ts` | Typed wrappers over `brain` commands |
| Guardrails | `pigeon/extensions/guard.ts` | Refuse hand edits to generated files |
| Skills | the workspace's rendered `.agents/skills` | Multi-step workflows, loaded on demand, unchanged |
| Look | later milestone | Status line, tool renderings |
| Evals | `pigeon/evals/` | The measured request set |

**The structural rule.** Brain logic belongs in the `brain` command. A Pigeon
tool validates and normalizes its arguments, runs one `brain` command, and
shapes the output for the model. If a tool would need to parse a brain file or
know a brain rule, the missing piece is a `brain` command. Every other agent
frontend and every person at a terminal then gets the same capability, which
is the repository's "a flag for every action" rule.

## 5. Milestones

Each milestone gets its own spec, plan, and review cycle. The sub-milestones
of every milestone, their dependencies, and their gates are in
[`docs/superpowers/plans/2026-12-06-pigeon-roadmap.md`](../plans/2026-12-06-pigeon-roadmap.md),
which is the list to keep current.

| Milestone | Delivers |
| --- | --- |
| M0 Foundations (done) | pi 1.8.0, the research and experiment above |
| **M1 Everyday requests (this spec)** | New `brain` commands, Pigeon's prompt, facts, tools, and guard, the eval suite |
| M2 Look and setup | Status line, tool renderings, first-run model setup for local and cloud Ollama |
| M3 Inside brain | Pigeon as a registered brain-panel frontend, following `docs/adding-an-agent-frontend.md`, including the receiver channels |
| M4 Workflows | Shortened todo, triage, and agenda skills; the planning arithmetic moved into `brain` commands; a tool for the skill-session completion signal |
| M5 Default | A published or bundled core so a fresh clone runs Pigeon, then the default-frontend switch |

## 6. Milestone 1 design

### 6.1 New `brain` capabilities (Rust)

All four follow the house rules: a pure core with unit tests written first, a
thin command shell, themed human output by default, `--json` for machines,
stdout reserved for the intentional output, and the docs updated in the same
change.

#### 6.1.1 One due-date grammar for add, set, and defer

Today `tasks set --due` accepts `YYYY-MM-DD`, `today`, `tomorrow`, or empty;
`tasks add --due` stores whatever string it is given, so `--due tomorrow`
writes the word `tomorrow` into `due_date`. `tasks defer` has its own
`+Nd`/date parsing, and the view selector has a third grammar with weekday
names.

A new pure function `resolve_due_phrase(raw, today) -> Result<Option<NaiveDate>>`
(new module `src/tasks/due_phrase.rs`) becomes the single grammar:

| Input | Result |
| --- | --- |
| empty | `None`: no due date on `add`, clear the date on `set` |
| `YYYY-MM-DD` | that date |
| `today`, `tomorrow` | today, today + 1 |
| a weekday name or abbreviation | the next such day, today included (the selector's existing rule) |
| `next <weekday>` | the next such day, today excluded (the selector's existing rule) |
| `in N days`, `in N weeks` | today plus N days or weeks |
| anything else | an error that lists the accepted forms |

The weekday arithmetic is the code already in `src/tasks/selector.rs`,
extracted so both callers share it. `tasks add` and `tasks set` call the new
function; `add` now rejects an unparseable date instead of storing it.
`tasks defer` keeps `+Nd` exactly as it is, relative to the task's current due
date, and hands every other target to the new function. `+Nd` is deliberately
not part of the shared grammar, so it never means two things.

The `--json` output reports the resolved date so a caller can show the weekday
it landed on, without changing any existing field:

- `tasks add --json`: each object in `created[]` gains `"due"`, the stored
  `YYYY-MM-DD`, or `null` when the task has no due date.
- `tasks set --json`: a new top-level `"due"`, the row's due date after the
  edit, or `null` when it is empty.

This is a behavior fix as well as a feature: a row holding a non-date in
`due_date` is unreadable to every view.

#### 6.1.2 `brain search`

```
brain search <terms...> [--json] [--limit <n>] [--in <bucket>]...
```

Finds notes by content and by path, without the TUI. It walks `projects/`,
`areas/`, `resources/`, `archive/`, `capture/`, and the root `scratch.md`,
skipping dot-directories and files that are not text (`.md`, `.txt`, `.csv`,
with a size cap). Matching is case-insensitive and deterministic: every term
must appear on the same line, or all in the file's relative path. Results are
ordered by bucket (active before `archive/`), then path, then line.

`--json` prints one object:

```json
{"query": "oil change", "total": 2, "truncated": false, "hits": [
  {"path": "areas/home/car-maintenance.md", "line": 7, "text": "| 2026-09-14 | Oil change | ...", "bucket": "areas"},
  {"path": "resources/cars/oil-change-intervals/notes.md", "line": null, "text": null, "bucket": "resources"}
]}
```

A hit with `line: null` is a path-only match. The human form prints grouped,
themed `path:line  text` rows and a count. With no terms on a terminal the
command asks for them; otherwise it errors with usage. Pure core in
`src/search/` (`matcher` for the line and path predicates, `walk` for the
bounded traversal, `report` for ordering and truncation); command in
`src/command/search.rs`. No new dependency.

#### 6.1.3 `brain project list`

```
brain project list [--json] [--status <status>]... [--archived]
```

Lists projects from each `projects/<slug>/.METADATA.json` (and
`archive/projects/` with `--archived`): slug, title, status, priority, due,
and a count by status. "Open" means any status other than `done`. `--json`
prints `{"total", "open", "by_status": {...}, "projects": [{slug, title,
status, priority, due, archived}]}`. The human form is a themed table with the
counts as its heading.

#### 6.1.4 `brain stats`

```
brain stats [--json]
```

One cheap, read-only snapshot of the workspace, for an agent's context and a
status line:

```json
{"workspace": "scratch", "date": "2026-12-06",
 "tasks": {"open": 6, "due_today": 1, "overdue": 1, "mit": 1, "waiting": 0, "backlog": 0,
           "types": ["finance", "personal", "work"]},
 "habits": {"due_today": 1, "done_today": 0},
 "projects": {"open": 2, "by_status": {"in-progress": 1, "not-started": 1, "done": 1}},
 "notes": {"projects": 3, "areas": 2, "resources": 2, "archive": 0, "capture": 0},
 "inbox": {"capture_items": 0, "scratch_lines": 2}}
```

Every number comes from a function that already exists for a view or a scan,
or from a bounded file count. It takes no sync lock and contacts no remote.
The human form is a short themed summary. `tasks.types` is the set of
categories in use, which is how a caller offers valid categories without
hardcoding any.

### 6.2 Pigeon's extensions (TypeScript)

Pigeon's launcher already loads every `pigeon/extensions/*.ts` after the
branding extension. Each extension is a thin shell; every decision worth
testing lives in a pure function under `pigeon/src/` with a Vitest test written
first.

```
pigeon/
  extensions/
    prompt.ts      installs the identity and rules
    context.ts     injects <now> and <workspace> before each request
    tasks.ts       tasks_list, tasks_add, task_update, task_complete, task_defer
    notes.ts       notes_search, note_append
    projects.ts    projects_list
    guard.ts       blocks hand edits to generated files
  src/
    brain/         runBrain (exec wrapper), parsers for the JSON shapes above
    prompt/        the identity and rules text, and the section builders
    tools/         argument normalizers and result formatters, one file per tool family
    guard/         the protected-path predicate
  evals/           see 6.3
```

#### 6.2.1 Prompt

`pigeon/SYSTEM.md` is appended to pi's default prompt today, which leaves pi's
"You are a coding assistant" preamble, its coding rules, and a pointer to pi's
own documentation in front of the model. The prompt extension instead sets the
prompt's custom preamble in `before_agent_start`, which drops those three
sections, and adds one `rules` section. `SYSTEM.md` is removed; its content
moves into `pigeon/src/prompt/`.

Anything the launcher or brain appends with `--append-system-prompt` is left
untouched. That is how a brain panel delivers the acting person, the channel,
and the response policy.

The rules section is about a dozen lines and says only what the tools cannot:

- Which tool answers which kind of request (tasks, recall, counts).
- Dates are passed to tools as the person wrote them ("next friday"); the tool
  resolves them.
- A request to add, complete, or change a task is permission to do it. Ask
  before deleting.
- Read a skill only for multi-step work, and name those kinds of work.
- The workspace instructions are already present; do not re-read them.
- Answer in one to three plain sentences with task ids.

The rules name no skill outside the bundled set and no workspace-specific
path.

#### 6.2.2 Injected facts

Before each request the context extension makes one `brain stats --json` call
and reads the clock. What it learns goes to two places, split by how often it
changes:

- **Stable facts** go in a `<workspace>` section of the system prompt: the
  workspace name and the task categories in use. These change rarely.
- **Volatile facts** go in one short hidden message added to that request: the
  weekday, date, and local time, and the counts of tasks (open, due today,
  overdue, MIT), habits, open projects, and in-basket items.

The split exists for the prompt cache. Providers, and a local model's own
cache, reuse work for the part of the context that is identical to the
previous call, starting from the top. A clock in the system prompt would
change the top of the context on every request and throw that reuse away,
which on a local model means re-reading the whole prompt. A message at the
end leaves everything above it untouched. A hidden message returned from
`before_agent_start` was confirmed to reach the model.

Folder listings are left out on purpose: recall goes through `notes_search`,
and a listing would grow with the workspace.

If `brain stats` fails, the message carries only the clock and the request
proceeds: injected facts are an optimization, never a precondition.

#### 6.2.3 Tools

| Tool | Arguments | Runs | Returns to the model |
| --- | --- | --- | --- |
| `tasks_list` | `view?` (today, past_due, week, mit, all, backlog, habits), `search?` | `brain tasks <view> --no-tui [--search]` | The plain listing with blank lines removed, capped, each row led by its id |
| `tasks_add` | `tasks[]`: `name`, `priority`, `due?`, `type?`, `mit?`, `hard_deadline?`, `duration_minutes?`, `notes?`, `project?` | `brain tasks add ... --json` once per task | One line per task: id, name, priority, resolved date with weekday |
| `task_update` | `id`, then any of `name`, `due`, `priority`, `status`, `notes`, `project`, `duration_minutes` | `brain tasks set <id> ... --json` | The fields that changed, before and after |
| `task_complete` | `ids[]` | `brain tasks complete <id>` | One confirmation line per id |
| `task_defer` | `id`, `to` | `brain tasks defer <id> <to>` | The new date, and any penalty brain applied |
| `notes_search` | `query`, `limit?` | `brain search <terms> --json` | `path:line: text` rows, capped, with a hint when truncated |
| `note_append` | `path`, `text` | file append inside the workspace, through pi's file mutation queue | The path and the appended line count |
| `projects_list` | `status?` | `brain project list --json` | The count line, then one row per project |

Design rules, each traced to an observed failure:

1. **Flat, small argument shapes.** The small model could not form a call to
   pi's nested `edit` tool. `note_append` exists so the common "log this in
   that note" needs two strings. It only appends at the end of a file; any
   other change to a note still goes through pi's `edit`.
2. **Accept loosely, then validate.** `prepareArguments` lower-cases
   priorities and statuses and trims ids, so `P2` is not a wasted round trip.
3. **Never ask the model for arithmetic.** Date phrases pass through to
   `brain`, and the result echoes the weekday so a wrong date is visible.
4. **Do not invite guesses.** `type` is optional and defaults to
   `unassigned`. Its description points at the categories in `<workspace>`.
5. **Small results, id first.** Every result line starts with the id or path
   the next call would need. Long output is capped with a line saying how to
   narrow it.
6. **Errors teach.** A failure returns what was wrong and the valid choices,
   taken from the `brain` error.

pi's built-in `read`, `bash`, `edit`, and `write` stay available. Skills need
them, and removing them belongs with the skill work in M4.

#### 6.2.4 Guard

A `tool_call` handler refuses `edit`, `write`, and `note_append` on files brain
generates or owns: `tasks/*.csv`, any `*-lookup.csv`, the root `AGENTS.md`,
and everything under `.agents/`, `.brain/`, and the per-frontend skill
directories. The refusal names the tool or command to use instead.

The guard does not restrict writes outside the workspace. A workspace's own
skills may legitimately write elsewhere, and Pigeon assumes nothing about
them. Only `note_append`, which is a notes tool, confines itself to the
workspace root. The guard is a backstop for the file tools, not a sandbox:
`bash` can still write anywhere, and the spec does not claim otherwise.

### 6.3 Eval suite

`pigeon/evals/` turns the experiment into a kept, repeatable measurement.

- **Sandbox.** A temporary `HOME` and `XDG_CONFIG_HOME`, a workspace created
  and seeded only through `brain` commands plus a few invented notes, and a
  snapshot restored before every scenario. Nothing touches a real workspace or
  registry. The seed data is generic and fictional.
- **Scenarios.** Each has an id, a prompt, and a `check` over the final answer
  and the workspace. Milestone 1 ships at least twelve: single and multiple
  task adds with relative dates, list today, complete by name, defer, update,
  two recall questions, two count questions, a note append, a date question,
  and one that tempts a hand edit of the task file.
- **Runner.** `pnpm eval --model <id> [--repeat <n>] [--only <id>]` runs
  Pigeon headless in JSON mode with stdin closed, and records per run:
  correct, model calls, tool calls, tool errors, tokens, seconds, and whether
  a skill file was read. It writes one summary file per model.
- **Report.** A table per model and a comparison against the previous summary.
  A false success is reported separately from an ordinary miss.
- **Models.** The runner writes its own provider file into a temporary Pigeon
  home: a local Ollama endpoint and, when `OLLAMA_API_KEY` is set, Ollama's
  cloud. No key is written to disk.

Evals need a model and the network, so they are not part of `pnpm check`. The
pure parts (event-stream metrics, checks, report formatting) are unit tested.

### 6.4 Not in milestone 1

- Registering Pigeon with the brain panel, the `--pigeon` flag, or any change
  under `src/agent/`.
- Any change to a bundled skill's text, or to the skill pipeline.
- A status line, tool renderers, or model onboarding.
- Setters on `tasks set` for the fields only `tasks add` can write (category,
  start date, hard deadline, blockers). Their flag names collide with the
  global list filters, which needs its own design in M4.
- Triage, agenda, capture processing, sync, and contacts tools.

## 7. Core versus extension

Pigeon follows the house rule for skills: core knows nothing about
extensions.

- No path, file name, skill name, service, or product that belongs to one
  workspace's extensions appears in Pigeon's code, prompt, tool descriptions,
  or eval data.
- Pigeon loads whatever skills the workspace renders, bundled or plugin, and
  treats them alike.
- What Pigeon does for skills is generic and helps one it has never seen: the
  facts skills begin by looking up are already present, task commands are
  typed tools, and generated files are guarded whichever skill is running.
- With no extensions installed, every mechanism above behaves identically.

A test scans `pigeon/` for a short list of terms that would indicate
workspace-specific content, in the spirit of the existing seed-data guard.

## 8. Docs to update in the same change

| Change | Docs |
| --- | --- |
| Due-date grammar | `docs/features.md`, `docs/data-model.md`. Skill text is not touched: every form the skills describe today keeps working |
| `brain search` | `docs/features.md`, `docs/architecture.md` (new module), `docs/glossary.md` (search view versus search command) |
| `brain project list` | `docs/features.md` |
| `brain stats` | `docs/features.md`, `docs/architecture.md` |
| Pigeon extensions and evals | `docs/pigeon.md` |
| The tools-first and logic-in-brain choices | `docs/decisions.md` |

## 9. Testing

- **Rust:** red-green on each pure core first (`resolve_due_phrase`, the
  search matcher and ordering, project list aggregation, stats assembly),
  then one integration test per command over a temporary workspace. A
  regression test pins that `tasks add --due tomorrow` stores a date.
- **TypeScript:** red-green on argument normalizers, result formatters, the
  protected-path predicate, the prompt builders (including a size budget), and
  the eval metrics. Extensions themselves stay thin enough not to need a pi
  harness.
- **Evals:** the acceptance run in section 11.

## 10. Phase decomposition for the plan

Each phase is a red-green slice that leaves the tree green.

1. Due-date grammar: extract, extend, wire into add, set, defer.
2. `brain project list`.
3. `brain stats`.
4. `brain search`.
5. Pigeon: `runBrain` and JSON parsers; the prompt extension; remove
   `SYSTEM.md`.
6. Pigeon: the context extension.
7. Pigeon: task tools.
8. Pigeon: note and project tools.
9. Pigeon: the guard.
10. Eval suite: sandbox, scenarios, runner, report.
11. Acceptance run, tuning within the design rules, docs.

Phases 1 to 4 are independent of each other. Phases 5 to 9 depend on 2 to 4
only through the JSON shapes fixed in this spec, so they can proceed against
those shapes.

## 11. Acceptance criteria

Measured by the eval suite, three repeats per scenario.

| Criterion | Small model | `inkling-2-small` |
| --- | --- | --- |
| Correct | at least 90% | 100% |
| False successes | 0 | 0 |
| Mean model calls per request | at most 2.5 | at most 2.5 |
| Requests that read a skill file | 0 of the everyday scenarios | 0 |

And:

- The first model call of a request (system prompt, tool definitions, facts,
  and the request itself) stays under 8,000 tokens in the sandbox workspace.
  The eval report shows the largest one. A prototype of this design measured
  about 7,000, of which roughly half is the workspace's own instructions and
  skill index rather than anything Pigeon adds.
- `cargo test --release` and `cargo clippy --release --all-targets -- -D
  warnings` pass; `pnpm check` passes in `pigeon/`.
- Every new command works with flags alone and prints themed output for a
  person.
- The workspace-specific-terms scan passes.

"Small model" is `inkling-2-mini` on a local Ollama.

## 12. Open questions and risks

- **Local model speed.** `inkling-2-mini` needs Ollama 0.40 or newer. On an
  M4 Pro it took 8 to 13 seconds per everyday request with the prototype,
  against 1 to 3 seconds for the hosted reference. Fewer model calls matter
  more on local hardware, not less.
- **Local context window.** A local Ollama chooses how much context to load
  from the machine's memory. If that is ever smaller than Pigeon's prompt the
  prompt is cut silently, so the eval plan checks it before measuring.
- **Invented tool names.** In a one-off probe with a single tool defined,
  `inkling-2-mini` called a tool that did not exist. It did not recur in the
  eight-request run, and pi returns an error the model can recover from, but
  it is the kind of failure the tool-error count in the eval report exists to
  show.
- **Duplicate workspace instructions.** A brain panel passes the workspace
  contract through `--append-system-prompt`, and pi also loads the root
  `AGENTS.md` as a context file. Whether that doubles the text for the
  existing pi frontend needs checking in M3; it does not affect M1, where
  Pigeon is launched directly.
- **Search quality.** Same-line matching is simple and predictable but misses
  a fact split across lines. If recall scenarios show it, the fix is a
  whole-file fallback in `brain search`, not logic in Pigeon.
- **Model variance.** Single runs differ. Three repeats is a floor chosen for
  time; a flaky scenario gets more.
