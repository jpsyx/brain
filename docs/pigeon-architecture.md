# Pigeon architecture

> **A living document.** It describes Pigeon as it will be when the roadmap is
> finished, not as it is today. Every part carries a status, and the table in
> [section 9](#9-status-by-part) is the quick view. Whoever builds a milestone
> updates this file in the same change: the status of what was built, and any
> design that turned out different. It was first written before any code
> existed, so closing a milestone means re-reading every section the milestone
> touched against the code as built, not only flipping status words, and
> recording each correction in the [change log](#change-log).
>
> **Today:** milestone 1 is built and merged (2026-12-08): the brain commands, Pigeon's prompt, facts,
> everyday tools, guard, and eval suite. Milestones 2 to 5 are scoped, and
> their details here may change when each gets its own spec.

Pigeon is brain's own agent: a program you talk to in plain language that
reads your notes and keeps your tasks, inside the brain TUI, in a terminal, or
over a text message. This document explains how it is put together and why,
for someone who has not built an agent before.

Related: [pigeon.md](pigeon.md) (what exists today and how to run it), the
[roadmap](superpowers/plans/2026-12-06-pigeon-roadmap.md) (what gets built
when), and the [design spec](superpowers/specs/2026-12-06-pigeon-agent-design.md)
(milestone 1 in full, with the measurements behind it).

**Status words used below**

| Word | Meaning |
| --- | --- |
| Built | In the repository and working |
| Planned | Designed and planned task by task; not built yet (none left: M1 is built) |
| Scoped (M2 to M5) | Agreed in outline only; its own spec comes later and may change it |

---

## 1. The whole thing on one page

```
                              you
        ┌──────────────────────┼───────────────────────┐
   brain panel            a terminal           text message or email
   (inside brain)         (`pigeon`)           (brain's receiver)
        └──────────────────────┬───────────────────────┘
                               ▼
 ┌──────────────────────────────────────────────────────────────────┐
 │ PIGEON                                                           │
 │                                                                  │
 │  launcher      starts the engine as "Pigeon": its own home       │
 │                directory, look, and environment                  │
 │                                                                  │
 │  ┌────────────────────────────────────────────────────────────┐  │
 │  │ engine (pi)         the agent loop, sessions, terminal UI  │  │
 │  │                                                            │  │
 │  │    context ──▶ model ──▶ tool call ──▶ run the tool ──┐    │  │
 │  │       ▲                                               │    │  │
 │  │       └──────────────── result ◀──────────────────────┘    │  │
 │  └────────────────────────────────────────────────────────────┘  │
 │                                                                  │
 │  extensions    Pigeon's own code, plugged into the loop:         │
 │                prompt · facts · tools · guard · look ·           │
 │                models · bridge                                   │
 └───────────────┬──────────────────────────────────┬───────────────┘
                 ▼                                  ▼
        the `brain` command                  a model provider
        (all brain logic lives here)         (local Ollama, or a cloud)
                 ▼
        your workspace: notes, tasks, projects, skills
```

Three ideas carry the whole design:

1. **Pigeon does not contain an agent loop.** It borrows one (pi) and shapes
   what goes into it.
2. **Pigeon does not contain brain logic.** Every tool hands the real work to
   the `brain` command. The one exception today is `append_note`, which
   appends to a note itself because brain has no command for it yet
   ([4.6](#46-the-brain-command)).
3. **What is left is the agent itself:** deciding what the model sees, what it
   may do, and what is refused.

## 2. Vocabulary

| Term | Meaning |
| --- | --- |
| Model | The language model. It reads text and writes text, and remembers nothing between calls |
| Harness, or engine | The program that runs the loop around the model. Here it is pi |
| Agent loop | Send the context to the model; if it asks for a tool, run it, add the result, and send again; stop when it answers |
| Context | Everything sent to the model on one call |
| System prompt | The standing instructions at the top of the context |
| Tool | A function the engine can run when the model asks: a name, a description, and a checked argument shape |
| Tool call | The model's structured request to run one tool |
| Skill | A how-to document the model reads on demand. Only its one-line description is always present |
| Extension | A small program plugged into the engine. It can add tools, change the prompt, inspect tool calls, or draw interface |
| Guardrail | Code that checks a tool call before it runs and can refuse it |
| Eval | A fixed set of requests with checkable outcomes, run repeatedly to measure the agent |
| Token | The unit models read and are billed in, roughly four characters of English |
| Prompt cache | Reuse of the work for the part of the context that is identical to the previous call, counted from the top |

## 3. One request, start to finish

You type: *add a p2 task to renew my passport, due next friday.*

```
 you ─▶ (1) engine receives the message
        (2) facts extension: asks `brain stats`, reads the clock
            · stable facts  ─▶ a section of the system prompt
            · changing facts ─▶ a hidden note placed after your message
        (3) engine assembles the context and calls the model        [call 1]
        (4) model replies with a tool call:
              add_tasks { tasks: [{ name: "Renew passport",
                                    priority: "p2", due: "next friday" }] }
        (5) engine checks the arguments against the tool's schema
            (the tool first forgives harmless slips, such as "P2")
        (6) guard extension sees the call; it judges only pi's edit and
            write, so it lets this one through
        (7) the tool runs, at the workspace root:
              brain tasks add --name=… --priority=p2 --type=unassigned
                              --json --due="next friday"
        (8) brain works out the date and writes the task
        (9) the tool returns one line to the model:
              Added T128 Renew passport · p2 · due Fri 2026-12-11
       (10) engine calls the model again with that result            [call 2]
       (11) model answers: "Added T128, due Friday the 11th."
       (12) look extension refreshes the status line                 (from M2)
       (13) bridge extension tells brain the answer is ready         (from M3)
 you ◀─ the answer
```

Two model calls. The model made one decision: which tool, with which words
from your sentence. Everything else was code. The same request with a general
coding agent and a long skill took nine calls when it was measured, because
the agent first had to read the skill, look up the date, read the command's
help, and recover from a wrong flag.

## 4. The parts

Each part below says what it is in any agent, what Pigeon's version is, where
it lives, and its status.

### 4.1 The model and its provider

**In any agent:** the model is a service the engine calls. A provider entry
tells the engine where it is, how to authenticate, and its limits (how much
context it accepts, whether it can think before answering, whether it reads
images).

**In Pigeon:** the target is a small model on your own machine,
`inkling-2-mini` served by a local Ollama, with a faster hosted model as the
reference. The design assumes the model is weak: it will misspell an argument,
copy a date wrongly, lose the thread in a long document, and sometimes claim
success it did not achieve. Every other part exists to make those failures
impossible or visible.

| Piece | Where | Status |
| --- | --- | --- |
| Provider and model settings | `~/.pigeon/agent/models.json` and `settings.json` | Built (by hand today) |
| Models found and registered automatically, with a clear first-run message | `pigeon/extensions/models.ts` | Scoped (M2.3, built with M3) |
| A check that the model is reachable and loads enough context | `brain` | Scoped (M5.2) |
| Routing: the small model for everyday requests, a larger one for long workflows | a virtual model in pi | Scoped (M5.3, optional) |

### 4.2 The engine

**In any agent:** the loop, the conversation store, the terminal interface,
and the plumbing to each provider. Writing this well is a large project of
its own, so most agents borrow one.

**In Pigeon:** [pi](https://pi.dev), used as a library and never forked. pi
gives Pigeon the loop, saved sessions that can be resumed, compaction (a
summary that replaces old conversation when the context fills), a headless
mode that prints events as JSON, and an extension API with hooks at every
step of the loop.

| Piece | Where | Status |
| --- | --- | --- |
| pi 1.8.0 | a dependency of `@avandar/aiviary-core` | Built |

### 4.3 The launcher

**In any agent:** whatever makes the borrowed engine start as *your* program.

**In Pigeon:** `runBird` from `@avandar/aiviary-core`. It gives Pigeon its
own home directory (`~/.pigeon`), so its settings, logins, and sessions are
never shared with plain pi or another agent; drops environment variables
meant for pi; and hands pi Pigeon's extensions.

| Piece | Where | Status |
| --- | --- | --- |
| The `pigeon` command | `pigeon/src/main.ts` | Built |
| Picture, name, colors | `pigeon/src/brand.ts` | Built |
| A build that runs from a fresh clone, installed with brain | packaging | Scoped (M5.1) |

### 4.4 The context

**In any agent:** this is the part that matters most. The model knows only
what is in the context, and pays for all of it on every call. Building an
agent is mostly deciding what goes in, in what order, and what stays out.

**In Pigeon,** one model call sees the following, top to bottom. Sizes are
from the sandbox workspace with a prototype of this design.

| # | What | Comes from | Changes | About |
| --- | --- | --- | --- | --- |
| 1 | Identity: "You are Pigeon…", an assistant for notes and tasks, not a programmer. It replaces pi's own coding-assistant preamble | `pigeon/src/prompt/identity/identity.ts` | never | 80 tokens |
| 2 | Launch instructions: who is acting, which channel, how to format replies | brain, when it starts Pigeon | per session | varies |
| 3 | The workspace's own instructions | the workspace's `AGENTS.md` | rarely | 2,200 tokens |
| 4 | The skill index: one line per skill | the workspace's rendered skills | rarely | 1,700 tokens |
| 5 | Workspace facts: its name, the task categories in use | `brain stats`, set as the prompt's `workspace` section by `pigeon/extensions/context.ts` | rarely | 30 tokens |
| 6 | Rules: which tool answers which request, when a skill is worth reading | `pigeon/src/prompt/identity/identity.ts`, set as pi's `rules` section | never | 420 tokens |
| 7 | Tool definitions | pi's four file and shell tools, plus Pigeon's | never | 2,500 tokens |
| 8 | The conversation so far | the session | grows | varies |
| 9 | Your message, then a hidden note: the date, the time, and the counts | `pigeon/extensions/context.ts` | every request | 60 tokens |

Measured on the built system (M1 acceptance), the whole first model call in the
eval sandbox is 7,100 to 7,200 tokens, under the 8,000 target; the rows above
are per-part estimates from the prototype.

Two rules shape this table.

**Tell it up front.** Anything code can know before the model starts goes in
the context, so the model never spends a call finding it out. That is rows 5
and 9.

**Stable first, changing last.** A provider, and a local model's own cache,
reuses the work for whatever part of the context matches the previous call,
counted from the top. Rows 1 to 7 almost never change, so they are processed
once per session. The clock and the counts change constantly, so they go at
the very end (row 9), where a change costs nothing above it. A clock in the
system prompt would make a local model re-read everything on every request.

Rows 3 and 4 are about half of the standing cost and belong to the
workspace, not to Pigeon. Shortening them is part of milestone 4.

Rows 1 and 6 replace pi's defaults through its custom-prompt option rather
than being appended to them. Appending a `SYSTEM.md`, the first approach,
left pi's coding-assistant preamble, its coding rules, and its pointer to
pi's own documentation in front of the model.

| Piece | Where | Status |
| --- | --- | --- |
| Identity and rules | `pigeon/src/prompt/identity/identity.ts`, installed by `pigeon/extensions/prompt.ts` | Built |
| Facts | `pigeon/src/prompt/facts/facts.ts`, `pigeon/extensions/context.ts` | Built |
| Workspace instructions delivered once when brain launches Pigeon | the brain adapter | Scoped (M3.5) |

### 4.5 Tools

**In any agent:** tools are the agent's hands, and their design decides how
well a weak model performs. A general tool such as a shell can do anything,
which means the model must know everything. A narrow tool can do one thing,
and its definition teaches the model how.

**In Pigeon,** every tool has the same anatomy:

```
 schema              the argument shape, checked before anything runs
 prepare arguments   forgive harmless slips: "P2" → "p2", one task sent
                     without its list
 execute             build one `brain` command, run it
 result              one line per item, the id or path first, capped in
                     length, an error that says what the valid choices are
 rendering           how the call looks to you in the terminal
```

The rules every tool follows, each one traced to a failure seen in testing:

1. **Small, flat arguments.** A small model could not form a call to a
   nested editing tool. "Append this line to that note" takes two strings.
2. **Accept loosely, then check.** A rejected argument costs a whole extra
   model call.
3. **Never ask the model for arithmetic.** "next friday" is passed through
   and `brain` works out the date. The result names the weekday, so a wrong
   date is visible.
4. **Do not invite guesses.** A field the request did not mention is left
   out, not filled with something plausible.
5. **Small results.** Each line starts with what the next call would need.
6. **Errors teach.** A failure says what was wrong and what is valid.

Three more came out of building and measuring milestone 1:

7. **Names start with a verb** (`list_tasks`, not `tasks_list`). On the local
   `inkling-2-mini`, a prefix shared by several tools made Ollama's `inkling2`
   parser reject the model's calls: 6 of 10 replays failed with `tasks_`
   names, and none of 30 with verb-first names. Every name is defined once,
   in `pigeon/src/tools/names.ts`.
8. **A list is done one item at a time, and a partial failure says what
   already happened.** `add_tasks` and `complete_task` run `brain` once per
   item; when one fails, the error names the items already done, so the
   model's retry does not repeat them. The tools that change tasks also tell
   pi to run them one at a time, never alongside another tool call.
9. **Read brain's report wherever brain prints it.** `brain tasks defer` and
   `complete` print their report on stderr, so a tool reads stderr when
   stdout is empty. Changing brain instead would break its rule that stdout
   carries only machine-readable output.

The tools at the end state. Names from milestone 4 on are proposals.

| Family | Tools | Status |
| --- | --- | --- |
| Tasks, everyday | `list_tasks`, `add_tasks`, `update_task`, `complete_task`, `defer_task` | Built |
| Notes, everyday | `search_notes`, `append_note` | Built |
| Projects, everyday | `list_projects` | Built |
| Session | a completion tool that ends a one-shot skill session | Scoped (M3.7) |
| Skills | load one section of a skill by its heading | Scoped (M4.2) |
| Tasks, complete | remove with consent in two steps, backlog park and restore, habit skip and defer, "what next" | Scoped (M4.3) |
| Triage | get the computed daily plan, apply it with your exceptions | Scoped (M4.4) |
| Agenda | get the day's inputs, write the agenda from a structured plan | Scoped (M4.5) |
| Projects, capture, notes | create, update, archive a project; in-basket inventory and safe removal; save and move a note with links repaired | Scoped (M4.6) |
| Contacts and sync | find and edit contacts; run sync, read its status, settle conflicts | Scoped (M4.7) |
| File and shell | pi's own `read`, `bash`, `edit`, `write` | Built (part of pi) |

A long tool list has its own cost: more to read on every call, and more to
choose between. The intended answer, to be settled in milestone 4's spec, is
the same idea skills use: the everyday tools are always on, and a workflow's
tools turn on only while that workflow is running.

Where tool code lives: the schema and logic for a family are in
`pigeon/src/tools/`, one folder per module with a test (`tasks/` holds five
tools, `notes/` two, `listProjects/` one), tested with a fake `brain`. Shared
helpers (`names.ts`, `textResult.ts`, `toolInput.ts`) stay flat. The file in `pigeon/extensions/` only registers them. The
launcher loads only the top-level `extensions/*.ts` files, so extensions stay
flat while `src/` modules each get a folder.

### 4.6 The `brain` command

**In any agent:** tools need something to call. If that something is the
application's own command line or API, the agent stays thin and every other
client gets the same capability.

**In Pigeon,** this is a rule: a tool validates its arguments, runs one
`brain` command, and shapes the output. If a tool would need to parse one of
brain's files or know one of its rules, the missing piece is a `brain`
command. Claude, Codex, and a person at a terminal then get it too.

Every tool runs `brain` through one runner (`pigeon/src/brain/runBrain/`).
It runs at the workspace root, resolved once for each directory Pigeon is
started in: `BRAIN_ROOT` when brain launched Pigeon, else what
`brain env get root` prints there, else the directory itself. Each run gets a
closed stdin and a timeout, so a command that prompts or opens a full-screen
interface cannot hang a tool.

As built, two tools bend the one-command rule. `add_tasks` and
`complete_task` run one command per item (rule 8 in 4.5). `append_note` runs
none: brain has no command that appends to a note, so the tool appends the
line itself, only to an existing ordinary note inside the workspace, never
creating one and never following a symbolic link at the note's own name. A
`brain` command for it would retire the exception.

| Capability | Command | Status |
| --- | --- | --- |
| Append a line to an existing note | none yet: `append_note` writes the file itself | Gap, not yet scheduled |
| Add, change, complete, defer, list tasks | `brain tasks …` | Built |
| One grammar for due dates ("tomorrow", "next friday", "in 2 weeks") | `brain tasks add / set / defer` | Built |
| List projects with counts | `brain project list` | Built |
| A snapshot of counts and categories | `brain stats` | Built |
| Search notes by content and path | `brain search` | Built |
| Sync state in the snapshot | `brain stats` | Scoped (M2.1) |
| Setters for every task field, complete by name, a JSON task listing | `brain tasks …` | Scoped (M4.1) |
| The daily triage plan, computed and applied | `brain triage …` | Scoped (M4.4) |
| The day's agenda inputs; writing the agenda from a plan | `brain tasks …` agenda commands | Scoped (M4.5) |
| JSON for sync status | `brain sync status` | Scoped (M4.7) |

### 4.7 Guardrails

**In any agent:** a sentence in the prompt saying "never do X" is a request.
The engine lets code look at every tool call before it runs and refuse it,
which is a guarantee. Use the prompt to guide and code to forbid.

**In Pigeon:**

| Guard | What it does | Status |
| --- | --- | --- |
| Generated files | Refuses pi's `edit` and `write` on the task files, lookup files (`*-lookup.csv`), the generated `AGENTS.md` and `CLAUDE.md`, and the directories brain generates (`.agents`, `.brain`, and each agent's skill folder), judged where the write would land after pi's path expansion and symbolic links, and names the tool or command to use instead | Built |
| Deletion needs consent | Removing tasks is two steps: a preview you approve, then the removal, matched by a fingerprint the model never has to copy | Scoped (M4.3) |
| Honest completion | A one-shot session reports itself finished through the completion tool, which names the outputs the session promised. brain closes the session only once they exist | Scoped (M3.7) |

The guard is a backstop for the file tools, not a sandbox. A shell command
can still write anywhere, a symbolic link created after the check is not
seen, and writes outside the workspace are left alone on purpose, because a
workspace's own skills may legitimately make them.

### 4.8 Skills

**In any agent:** a skill is a document of instructions loaded only when
needed, so its length costs nothing until then. The trap is a skill that is
mostly command syntax and lookups: that is a tool waiting to be written.

**In Pigeon:** skills belong to the workspace. brain renders its bundled
skills, fills their extension points with the workspace's own additions, and
installs the workspace's plugin skills beside them. Pigeon loads whatever is
there and treats bundled and personal skills alike. It knows nothing about
any particular workspace's extensions.

| Piece | What it means | Status |
| --- | --- | --- |
| Skills on demand | Only the index is in the context; a skill is read for multi-step work, never for a simple task change or a lookup | Built (pi), steered by Pigeon's rules |
| Help for any skill, seen or unseen | The facts skills start by looking up are already present; task commands are typed tools; generated files are guarded whichever skill is running | Built |
| One section at a time | A tool loads a single section, since skills constantly point at sections of each other | Scoped (M4.2) |
| Short variants | brain renders a short version of a bundled skill for an agent that has the tools, with every extension point kept, so a workspace's additions flow in unchanged | Scoped (M4.2 to M4.7) |

The sorting rule for what stays in a skill: if code can do it, it becomes a
tool; if it is a fact, it goes in a tool's definition or the context; if it
needs judgement, it stays in the skill; if it needs you, it stays, with code
enforcing the confirmation where a mistake would be costly. Applied to the
bundled skills, about 3,500 lines of instructions become an estimated 420.

### 4.9 Memory and state

**In any agent:** "memory" is just text that gets put back into the context.
The design question is what is kept, where, and when it is read again.

**In Pigeon** there is no separate memory system, by choice. The workspace is
the memory.

| What | Where it lives | Read again |
| --- | --- | --- |
| What you know and what you have to do | the workspace: notes, tasks, projects | by search and the task tools, every time |
| This conversation | a session file under `~/.pigeon/agent/sessions/` | on resume; old turns are summarized when the context fills |
| Which session belongs to which brain panel, and whether it finished (from M3) | brain's state database | by brain, to resume or deliver an answer |
| The date, time, and counts | computed fresh | every request |
| Standing instructions | the workspace's `AGENTS.md` and Pigeon's rules | every call |

A fact worth keeping is saved as a note, where you can see it, edit it, and
sync it, and where every other agent can find it. Nothing is stored where
only the agent can read it.

### 4.10 The look

**In any agent:** the interface tells you what the agent is doing and whether
to trust it. For a specialized agent it should show the user's world, not the
engine's.

**In Pigeon:**

```
 brain · alex    ☀ 3 today   ⚠ 1 overdue   ★ 1 MIT   in-basket 2    synced 4m ago
 inkling-2-mini · low                              context 2% · ↑12.4k ↓310
```

```
 ＋ T128  Renew passport            p2 · due Fri 11 Dec
 ✓ T1    Call the dentist          done
 ⌕ notes "oil change"            2 matches · areas/home/car-maintenance.md
```

| Piece | Where | Status |
| --- | --- | --- |
| Startup header: picture and name | `pigeon/src/brand.ts`, drawn by the core's branding extension | Built |
| Status line for a brain user | `pigeon/extensions/look.ts` | Scoped (M2.1) |
| One plain line per tool call | renderers on each tool | Scoped (M2.2) |
| Today's summary at startup; working messages that say what is happening | `pigeon/extensions/look.ts` | Scoped (M2.4) |

Every piece of output is a pure function with a test, so the look cannot
drift without a test failing.

### 4.11 Living inside brain

**In any agent:** an agent embedded in an application needs a contract with
it: how it is started, how the application knows a session began and ended,
and how an answer gets back.

**In Pigeon:** brain already runs several agents in its panel through one
facade, `AgentController`, and a written contract
([adding-an-agent-frontend.md](adding-an-agent-frontend.md)). Pigeon becomes
one more registered frontend, then the default.

```
 brain panel ──▶ AgentController ──▶ Pigeon adapter ──▶ `pigeon …flags… -- prompt`
      ▲                                                        │
      │        session started · answer ready · progress       │
      └──────────────── bridge extension ◀─────────────────────┘
```

| Piece | What it does | Status |
| --- | --- | --- |
| Adapter | Builds Pigeon's launch command, knows where its sessions live, how to resume one, and which keys submit a prompt | Scoped (M3.2) |
| Bridge | Reports session start, the final answer, and receiver progress back to brain | Scoped (M3.3) |
| Selectors | `--pigeon`, `pigeon_cmd`, `default_agent_frontend=pigeon`, with a reversible migration | Scoped (M3.4) |
| Channels | A text message or email arrives through brain's receiver, Pigeon answers in that channel's format, and brain sends the reply | Scoped (M3.6) |
| Skill sessions | A one-shot session, such as the daily triage, runs in its own tab and ends through the completion tool | Scoped (M3.7) |
| The switch | Pigeon becomes the default frontend, with a fallback when it cannot run | Scoped (M5.4) |

### 4.12 Evals

**In any agent:** models are not deterministic, and a prompt change that
fixes one request can break another. An eval suite is the only way to know.
It is to an agent what a test suite is to ordinary code, with one difference:
it reports rates, not a single pass or fail.

**In Pigeon:** `pnpm eval` builds a throwaway workspace in a temporary home,
seeds it through `brain` commands, and runs scripted requests through the
real launcher, three times each. A script checks the outcome in the
workspace, not the agent's word for it.

| Measure | Why it is tracked |
| --- | --- |
| Correct | The workspace or the answer passes a scripted check |
| False success | The answer claimed a change the workspace does not show. The dangerous failure; the target is zero |
| Model calls per request | Speed and cost |
| First call size | The standing cost of every request |
| Skill reads on everyday requests | Should be none |
| Crashes and provider errors | Counted apart from the model's misses, so a failure of the provider is not read as the model's mistake. The first recorded result hid a provider parser problem inside the pass rate |

The run fails when correct runs fall below the model's target (100% for the
hosted reference model, 90% for any other), on any false success, crash,
provider error, or skill read on an everyday request, on more than 2.5 model
calls per request on average, or on a first model call of 8,000 tokens or
more (`findMisses` in `pigeon/evals/report/report.ts`).

| Suite | Covers | Status |
| --- | --- | --- |
| Everyday requests | Fourteen scenarios: adding, listing, completing, deferring, recall, counts, appending to a note, a temptation to hand edit | Built |
| Channels | Short replies for text messages, latency | Scoped (M3.6) |
| Workflows | Multi-turn scenarios with a scripted person answering, including a full daily triage | Scoped (M4.8) |
| Real use | A before and after on real request shapes | Scoped (M5.5) |

A change to Pigeon's prompt or tools is accepted on these numbers, never on
one good run.

## 5. Four journeys

**An everyday request** ("how many projects are open?"). Facts are injected;
the model calls `list_projects`; the tool runs `brain project list --json`
and returns a count line; the model answers. Two calls. A question the facts
already answer ("what day is it?") takes one call and no tool.

**A workflow** ("let's do triage"). The model sees triage in the skill index
and reads the short triage skill. The skill's judgement steps call triage
tools: one returns the plan `brain` computed (what is overdue, what is at
risk, what fits which day), you give exceptions in plain words, another
applies the result. The arithmetic never passes through the model.

**A text message** ("add a task to call the plumber tomorrow"). brain's
receiver accepts the message and starts Pigeon through the adapter with the
channel's reply format in the launch instructions. Pigeon handles it as an
everyday request. The bridge reports the final answer and brain sends it
back as a text.

**A one-shot skill session** (the daily triage alert). brain opens a tab
running Pigeon with one prompt. Pigeon does the work and calls the completion
tool, which tells brain the session is done and which outputs it promised.
brain closes the tab once those exist.

## 6. Where the code lives

At the end state. Entries marked with a milestone do not exist yet, and
names from M2 on are indicative.

```
pigeon/
  src/
    main.ts              the `pigeon` command                          built
    brand.ts             picture, name, colors                         built
    brain/               run `brain`, read its JSON                    built
    prompt/              identity, rules, facts                        built
    tools/               one folder per tool module: schema, logic   built
    guard/               which paths are protected                     built
    testing/             a fake pi for extension tests                 built
    utils/               small shared helpers                          built
    look/                status line and tool renderings               M2
    models/              finding and registering models                M2.3
  extensions/            thin files that plug src/ into the engine
    prompt.ts  context.ts  tasks.ts  notes.ts  projects.ts  guard.ts   built
    models.ts  look.ts                                                 M2
    bridge.ts  session.ts                                              M3
    triage.ts  agenda.ts  capture.ts  contacts.ts  sync.ts             M4
  evals/                 sandbox, scenarios, runner, saved results     built
  __tests__/             tests that span the tree                      built

src/                     brain itself (Rust)
  tasks/due_phrase.rs    the due-date grammar                          built
  project/               project scan and list                         built
  stats/                 the workspace snapshot                        built
  search/                note search                                   built
  agent/pigeon.rs        the frontend adapter                          M3
  skills/                rendering short skill variants                M4.2

skills/                  the bundled skills; short variants arrive in  M4
```

The split inside `pigeon/` is the pattern to copy: `src/` holds logic that
can be tested without an engine or a model, and `extensions/` holds a few
lines each that connect it.

## 7. The rules of the design

| Rule | The general lesson |
| --- | --- |
| Tell the model up front what code already knows | Every lookup the model performs is a full extra call |
| Narrow tools with checked arguments, not a shell and a manual | The tool's definition is the best documentation a model will ever read |
| Code does anything code can decide: dates, validation, parsing, sorting | A weak model fails at exactly these, and code never does |
| Prose is for judgement | A skill that explains syntax is a tool waiting to be written |
| Forbid in code, guide in prose | A rule in the prompt can be ignored; a refused tool call cannot |
| Stable context first, changing context last | It keeps the cache, which is most of the speed on a local model |
| Logic lives in the application, not the agent | The agent stays replaceable and every other client benefits |
| Know nothing about any one user's setup | Mechanisms are generic and behave the same when nothing is customized |
| Accept changes on measured rates | One good run proves nothing about a system that is not deterministic |

## 8. What is deliberately not here

- **No memory store of its own.** No vector database and no hidden notes.
  What is worth remembering is a note in the workspace.
- **No orchestration of several agents.** One loop and one model per request.
  Model routing in milestone 5 picks a model; it does not add agents.
- **No fork of the engine.** Everything Pigeon does goes through pi's
  extension API.
- **No knowledge of personal extensions.** No path, skill name, or service
  belonging to one workspace appears in Pigeon.
- **Not a coding agent.** It can edit a file because notes are files. It is
  not told how to write software.

## 9. Status by part

The quick view. Update it with every milestone.

| Part | Section | Status |
| --- | --- | --- |
| Engine (pi 1.8.0) | 4.2 | Built |
| Launcher and startup header | 4.3, 4.10 | Built |
| `brain project list` | 4.6 | Built |
| `brain stats` | 4.6 | Built |
| `brain search` | 4.6 | Built |
| Due-date grammar | 4.6 | Built |
| Identity, rules, injected facts | 4.4 | Built |
| Everyday tools: tasks, notes, projects | 4.5 | Built |
| Guard for generated files | 4.7 | Built |
| Everyday eval suite | 4.12 | Built |
| Brain frontend: adapter, bridge, selectors | 4.11 | Scoped (M3) |
| Automatic model setup | 4.1 | Scoped (M2.3, built with M3) |
| Receiver channels | 4.11 | Scoped (M3.6) |
| Completion tool for skill sessions | 4.5, 4.7 | Scoped (M3.7) |
| Status line, tool renderings | 4.10 | Scoped (M2) |
| Complete task commands | 4.6 | Scoped (M4.1) |
| Short skill variants in the pipeline | 4.8 | Scoped (M4.2) |
| Workflow tools: triage, agenda, projects, capture, contacts, sync | 4.5 | Scoped (M4.3 to M4.7) |
| Workflow evals | 4.12 | Scoped (M4.8) |
| Packaging, model health, model routing | 4.1, 4.3 | Scoped (M5.1 to M5.3) |
| Pigeon as the default frontend | 4.11 | Scoped (M5.4) |

## 10. Using this shape for another agent

The parts are the same whatever the application. To design a new agent, work
down this list:

1. **Borrow an engine.** Do not write the loop.
2. **List what people will really ask**, from records if you have them, and
   sort the list by how often each kind comes up.
3. **Write the most common requests as scripted checks first.** That is the
   eval suite, and it tells you when you are done.
4. **For each kind of request, ask what the model must decide.** Everything
   else is a tool, a fact in the context, or a guard.
5. **Put the logic in the application** as commands or an API with machine
   output, and keep each tool to one call.
6. **Write the identity and rules last**, and only the lines that prevent a
   mistake you saw.
7. **Order the context** stable first, changing last.
8. **Test on a model weaker than the one you plan to use.** It shows what
   still depends on the model being clever.

## Change log

| Date | Change |
| --- | --- |
| 2026-12-06 | First version, written before milestone 1. Describes the intended end state; only the launcher and header are built |
| 2026-12-07 | `brain project list` (M1a.2) built: status marked Built in the capability table, module map, and status table |
| 2026-12-07 | `brain stats` (M1a.3) built: status marked Built in the capability table, module map, and status table |
| 2026-12-07 | `brain search` (M1a.4) built: status marked Built in the capability table, module map, and status table |
| 2026-12-07 | Milestone 1 built and accepted (M1b.6): tools, prompt, facts, guard, and eval suite marked Built; measured first call about 7,200 tokens; the projects and search_notes rules tuned from the eval numbers |
| 2026-12-07 | Whole-branch review fixes: tools read brain's stderr reports (defer and complete), one workspace root for tools, guard and `append_note`, provider errors reported apart from misses, tools renamed verb first after the mini model's `inkling2` parser errors were traced to the shared `tasks_` prefix. Re-run gate met on both models: 42/42 each, 2.45 mean calls (see pigeon.md) |
| 2026-12-08 | Code-review cleanup of the TypeScript side: each `src/` and `evals/` module with a test sits in its own folder (`X/X.ts`, `X/X.test.ts`), cross-tree tests live in `pigeon/__tests__/`, tool functions take one options object, and conversions are named `make...From...`. Extensions stay flat because the launcher loads only top-level `extensions/*.ts` |
| 2026-12-08 | Reconciled against the code as built at milestone 1's close, since the first version predates the code: the preamble replaced rather than appended (4.4); verb-first names, per-item tools with partial-failure reports, and stderr reports (4.5, rules 7 to 9); the runner's workspace root, closed stdin, and timeout, and `append_note` as the one tool that writes a note itself (1, 4.6); the guard's full protected list and its limits (4.7); crashes, provider errors, and the eval run's full targets (4.12); `testing/`, `utils/`, and `__tests__/` (6); the one-request walk-through's guard and command lines (3) |
| 2026-12-25 | The guard no longer protects `.opencode/skills` and `.opencode/plugins/brain.js` (4.7): brain 0.123.0 stopped running OpenCode and removes the files it had put there |
