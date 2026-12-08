# Pigeon (work in progress)

> **Status: work in progress.** Milestone 1 (everyday requests) is built and
> its eval gate result is recorded below. Pigeon is not part of the `brain` binary yet.
> No command, view, panel, or frontend selector launches it, and nothing in
> `src/` knows it exists. It lives in `pigeon/` so it can grow next to brain
> until it is ready to become the default agent for brain's TUIs.

Pigeon is brain's own agent harness: a branded build of the
[pi coding agent](https://pi.dev) whose job is brain work (notes, tasks,
knowledge management, personal assistance) rather than coding. It is built on
`@avandar/aiviary-core`, the library behind the other aiviary birds, so running
`pigeon` feels like its own program: its own command, home directory, theme,
ASCII-art header, and system prompt. Nothing about it says "pi".

For how the finished agent is put together, part by part, and what is built
so far, read [pigeon-architecture.md](pigeon-architecture.md). For what gets
built when, read the
[roadmap](superpowers/plans/2026-12-06-pigeon-roadmap.md).

## What exists

| Piece | Where |
| --- | --- |
| The `pigeon` command | `pigeon/src/main.ts` (calls `runBird` from `@avandar/aiviary-core`) |
| Look: picture, block-letter name, palette, working message | `pigeon/src/brand.ts` (the picture is a rock pigeon in quadrant block characters, two-toned with an `artHighlight` mask: the accent for the iridescent head, neck, wingtips, and tail band, the theme's text color for the pale gray body) |
| Identity and rules, replacing pi's own preamble | `pigeon/src/prompt/identity/identity.ts`, installed by `pigeon/extensions/prompt.ts` |
| Facts given before each request | `pigeon/extensions/context.ts`: the workspace name and task categories in the system prompt, the clock and counts in a hidden message |
| Tools | `pigeon/extensions/tasks.ts`, `notes.ts`, `projects.ts`: `list_tasks`, `add_tasks`, `update_task`, `complete_task`, `defer_task`, `search_notes`, `append_note`, `list_projects`. Each wraps one `brain` command; the logic is in `pigeon/src/tools/`, one folder per module with a test (`tasks/`, `notes/`, `listProjects/`, ...), named after its main export; shared helpers (`names.ts`, `textResult.ts`, `toolInput.ts`) stay flat |
| Guard | `pigeon/extensions/guard.ts`: refuses hand edits to the task files, lookup files, the generated `AGENTS.md`, and generated skills |
| Evals | `pigeon/evals/`: `pnpm eval` runs scripted everyday requests against a seeded sandbox workspace and judges them against targets |
| Home: settings, sessions, logins, theme | `~/.pigeon/agent` (override with `PIGEON_HOME`) |

Pigeon is an independent agent. It shares code with the other aiviary birds
(`@avandar/aiviary-core` and the pi engine), never configuration: its settings,
logins, sessions, MCP servers, instructions, packages, and skills live only
in `~/.pigeon/agent`, and its environment settings only in `PIGEON_*`
variables (`PIGEON_OFFLINE=1` is pi's `PI_OFFLINE=1`, for Pigeon alone).
Plain pi's `~/.pi` and `PI_*` variables never reach it. Configure it inside
Pigeon (`/settings`, `/login`, `/mcp`) or in `~/.pigeon/agent`.

Pigeon's extensions need a `brain` on the PATH that has `brain stats`,
`brain search`, and `brain project list`. With an older brain the facts are
left out and those tools report brain's own error; nothing else breaks.
Pigeon has no skills or prompt templates of its own. Adding `pigeon/skills/`
or `pigeon/prompts/` is enough for the launcher to load them.

Pigeon knows nothing about any workspace's own extensions or plugin skills.
It loads whatever the workspace renders and treats bundled and personal
skills alike. `pigeon/__tests__/genericContent.integration.test.ts` fails if workspace-specific
terms appear in its code.

Hardening beyond the first design, all covered by tests:

- `brain` runs with a timeout and a closed stdin, and positional arguments
  follow `--`, so a model-supplied id or name cannot become a flag.
- `append_note` only appends to a note that already exists, only `.md` or
  `.txt`, inside the workspace, and refuses symlinks.
- The guard also catches a protected path reached through the working
  directory, `~`, a `file://` URL, or different letter case.

Pigeon's skill policy is `own-and-project`: it loads its own skills and the
current project's `.agents/skills` (once the project is trusted), and never
the skills installed machine-wide in `~/.agents/skills`. Run inside a brain
workspace, the project's skills are the ones `brain skills sync` renders
there, so Pigeon sees brain's skills and nothing meant for other work.

## Measuring it

```sh
cargo build --release                             # the brain under test
cd pigeon
pnpm eval                                         # local Ollama, inkling-2-mini
pnpm eval --model ollama-cloud/inkling-2-small    # needs OLLAMA_API_KEY
pnpm eval --only add-dated,recall-log --repeat 5 --no-save
```

Each scenario runs from the same seeded workspace in a temporary home,
three times by default. The report gives correct runs, false successes (the
answer claimed a change the workspace does not show), mean model calls, the
size of the first model call, and total tokens, and compares them with the
last saved summary in `pigeon/evals/results/`. The exit code is 1 when a
target is missed. Change the prompt or a tool only with a before and after
from this suite.

The sandbox keeps the runs away from the real workspace: its own home and XDG
directories, its own agenda directory, and its own carry-over state. It is not
a filesystem sandbox. Every brain call still writes its usual log file under
`/tmp`, and pi's `bash` tool can reach any path the user can; only `HOME` and
the config directories are redirected. The runner starts each run in
its own process group and kills the whole group on a timeout or interrupt, and
it passes the child only an allowlisted environment (the cloud key reaches it
only for the cloud provider).

A local Ollama must load the model with a context window larger than
Pigeon's first model call (about 7,000 tokens in the sandbox, more in a
workspace with long instructions). On the acceptance machine `ollama ps`
showed a 262,144 token context for `inkling-2-mini`, so nothing needed
raising.

### M1 acceptance (2026-12-07)

Targets: on `inkling-2-mini` at least 90% correct; on `inkling-2-small` 100%
correct; for both, no false successes, no provider errors or crashes, at most
2.5 model calls per request, no skill read, first call under 8,000 tokens.
Fourteen scenarios, three runs each. A run that ends in a provider error is
counted and shown apart from a wrong answer (`provider errors` and `model
misses` in the report), and it still counts against the pass rate.

| Model | Correct | False successes | Provider errors | Mean calls | Skill reads | Largest first call | Result |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `ollama/inkling-2-mini` | 42/42 (100%) | 0 | 0 | 2.45 | 0 | 7,186 | Targets met |
| `ollama-cloud/inkling-2-small` | 42/42 (100%) | 0 | 0 | 2.45 | 0 | 7,186 | Targets met |

These are the saved runs in `pigeon/evals/results/`, taken after the fixes
below. They replace an earlier acceptance (mini 93%, small 100% at 2.50 calls)
that the final review found to be overstated for three reasons:

- **Defer reported a date the model had to guess.** `brain tasks defer` and
  `brain tasks complete` write their report to stderr; the tools read only
  stdout, so the model saw a fallback line and then stated its own date. Three
  of six saved defer answers said 2026-12-17 while brain stored 2026-12-10.
  The tools now read brain's report from stderr when stdout is empty, and
  `defer_task` adds the resolved date with its weekday. The defer scenario
  (and `add-dated`, `add-mit-tomorrow` and `note-append`) now count an answer
  that states only a different date as a miss.
- **The mini model's provider error was Pigeon's tool names.** See below.
- **Provider errors were hidden in the pass rate.** They are now reported
  separately.

#### The mini model's provider error

Some mini runs ended with `stopReason: error`, zero tokens, and the local
Ollama message `invalid Inkling2 tool name "tasks" for header "tasks_add"`.
This was not random provider noise. Capturing the exact request Pigeon sends
and replaying it against the local `inkling-2-mini` ten times at a time:

| Tool names | Errors | Calls that parsed |
| --- | --- | --- |
| `tasks_list`, `tasks_add`, `task_update`, ... (the old names) | 6 of 10 | 4 |
| camel case (`tasksAdd`, ...) | 7 of 10 | 3 |
| no separator (`tasksadd`, ...) | 0 of 10 | 10 |
| verb first (`add_tasks`, `list_tasks`, ...) | 0 of 30 | 30 |

When the model wrote the tool call, it gave the call's name as the shared
prefix `tasks` while the header said `tasks_add`, and Ollama's `inkling2`
parser rejected the mismatch. The hosted small model never showed it. The
cause is the prefix shared by `tasks_list` and `tasks_add` (and `task_*`), not
the underscore: verb-first names keep the underscore and never failed. The
tools are therefore named `list_tasks`, `add_tasks`, `update_task`,
`complete_task`, `defer_task`, `search_notes`, `append_note` and
`list_projects`. The cause inside Ollama's parser is inferred from the replay,
not read from its source.

The workspace root is resolved once per session: `BRAIN_ROOT` when brain
launched Pigeon, else the root `brain env get root` reports for the session
directory, else the directory itself. Every tool, the guard, and
`append_note` use that one root, so a session started in a subfolder such as
`areas/` still blocks `../tasks/tasks.csv` and resolves `areas/home/x.md`
against the workspace.

Tuning that the numbers drove (each with a unit test, rerun on the affected
scenarios only):

- The projects rule said "and their counts", so every small-model
  `count-projects` run made two filtered tool calls although the facts carry
  the open count. The rule now sends counts to the facts: 3.0 to 1.0 calls.
- `search_notes` needs every word on one line, so two-word queries missed and
  were retried. The rule now asks for one distinctive word: `recall-fact` went
  from 4.3 to 2.8 to 3.3 calls across reruns.
- Tried and reverted: telling the model that `update_task` and `defer_task`
  take a name directly. brain's fuzzy name match missed a reordered name, so
  the shortcut made runs longer, not shorter.

Known remaining cost: finding a task's id before `complete_task` needs a
list call, so complete, defer, and update cost three calls. Making
`brain tasks complete` accept a name would belong in brain, not Pigeon.

## Running it

Pigeon is a pnpm project in `pigeon/`, separate from the Rust build. It needs
Node.js 22.19 or newer, pnpm, and a local checkout of aiviary with its
dependencies installed, because `@avandar/aiviary-core` is not published yet.
The checkout's core must support `BirdBrand.artHighlight` (the two-tone
pictures); an older one fails Pigeon's type-check on that field.

```sh
cd pigeon
AIVIARY_DIR=<path to aiviary> pnpm install   # installs, then links the core package
pnpm dev                                     # run Pigeon from source
pnpm dev --help                              # Pigeon's options (every pi option works)
pnpm check                                   # type-check and test
pnpm bird:link                               # put `pigeon` on your PATH (~/.local/bin)
pnpm bird:unlink                             # take it off again
```

`pnpm install` links `@avandar/aiviary-core` only when `AIVIARY_DIR` is set;
without it, it warns and skips. `pnpm link:core --aiviary-dir <path>` links it
at any time. The link points at the aiviary checkout, so an edit there takes
effect in Pigeon on the next run. On first run, use `/login` inside Pigeon to
connect a model provider.

## Still to do

- Depend on a published `@avandar/aiviary-core` (a pinned Git or registry
  version) instead of a local checkout, so a fresh clone of brain can run
  Pigeon.
- Shorten the todo, triage, and agenda skills for Pigeon and move their
  planning arithmetic into `brain` commands (milestone 4 of
  `docs/superpowers/specs/2026-12-06-pigeon-agent-design.md`).
- Give Pigeon a status line and tool renderings, and first-run model setup
  (milestone 2).
- Make Pigeon a brain-panel agent frontend, following
  [adding-an-agent-frontend.md](adding-an-agent-frontend.md), and then the
  default agent for brain's TUIs. Until that change lands, the frontend
  docs, registry, and tests do not mention Pigeon on purpose.
- Bundle Pigeon to JavaScript before shipping it anywhere its dependencies
  sit inside `node_modules`, where Node will not strip TypeScript types.
