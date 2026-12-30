# `brain` docs — index

> **For LLM agents:** Read this directory before changing code in
> `path/to/brain/`. Every command, menu item, keybinding, and
> integration with the outside world is documented here. **If you add a
> feature or change architecture, update these docs in the same change.**
> Follow the [repository instructions](../AGENTS.md) and the
> [documentation checklist](#documentation-checklist).

`brain` is the user's **central terminal dispatch** for everything around
their second brain and task system: manage tasks (agenda, triage, habits),
fuzzy-pick a note across the `capture/` in-basket and the PARA buckets, or think with a live agent
brain panel. Bare `brain` opens a **persistent shell** with three main views
(tasks, brain-directory search, and logs) alongside an optional, closable
session-resuming agent brain panel (hidden to full width when zero sessions
are open or when launched with `--no-manual-sessions`). `brain workspace …`
manages the machine's workspace registry;
the other command families operate on one selected workspace.
Brain's execution surfaces are a persistent TUI and short-lived command
families.

This directory is the source-of-truth for *what* `brain` does and *why*.
The code is the source-of-truth for *how*. They must agree on *what*.

## Read order

0. **[glossary.md](glossary.md)** — plain-English term → code mapping
   (main view, sub-view, brain panel, the two switching axes). Read first.
1. **[architecture.md](architecture.md)** — module map, the merged-shell
   routing, data flow, build/run loop.
2. **[features.md](features.md):** every user-visible capability: the three
   main views, subcommands, the fuzzy picker, the tasks view.
3. **[data-model.md](data-model.md)** — `Bucket`, `Entry`, the
   `HaystackBuf` normalization, the picker's match/row model.
4. **[keybindings.md](keybindings.md)** — the app-level, tasks-view, and
   brain-search-view key tables, plus the kitty-protocol caveat.
5. **[integrations.md](integrations.md):** `run.sh`, `AgentController`, the
   Claude/Codex/pi launch adapters, shared TUI-lifetime server, workspace
   sync/migration boundaries, file handoffs, and frontend hooks / state DB.
6. **[config.md](config.md)** — the config store, the `brain config`
   command, the `markdown-to-pdf` prerequisite, and root resolution.
7. **[testing.md](testing.md)** — the red/green TDD doctrine, what we
   test (and deliberately don't), and the test layout.
8. **[adding-an-agent-frontend.md](adding-an-agent-frontend.md)** — the
   contract for teaching the brain panel a new coding agent: the facts to
   establish first, every seam a frontend touches, and the tests it must pass.
9. **[decisions.md](decisions.md)** — the "why" behind the non-obvious
   choices: `/dev/tty` rendering, kitty flags, slug normalization, the
   registry-driven agent facade, and the central-dispatch framing.

**[sync-engine.md](sync-engine.md)** describes the offline-first sync engine
in `crates/brain-sync`, a second crate in the Cargo workspace: its crate
boundary, wire format, ledger, and test commands. It is shipped, and it runs
every sync-configured workspace. Legacy `src/sync/` remains only for a
`"protocol": 1` pin and rollback.

**[pigeon.md](pigeon.md)** describes Pigeon, brain's own agent harness on pi.
It is a **work in progress** in `pigeon/` and is not part of the binary yet.
**[pigeon-architecture.md](pigeon-architecture.md)** is the living
architecture of Pigeon's intended end state: every part of the agent, what it
is for, where it lives, and whether it is built yet. Read it to learn how the
agent is put together; update it in the same change as any milestone.

**[investigations/](investigations/)** holds dated one-off investigation
records (`YYYY-MM-DD-<slug>.md`). They are point-in-time findings with their
evidence, not part of the *what*/*why* contract above: read one for the
reasoning behind a fix, but trust the numbered docs for current behavior.

## Source layout (quick map)

```
Cargo.toml       : the brain package plus the Cargo workspace (default members: both crates)
crates/
  brain-sync/    : the offline-first sync engine (see sync-engine.md)
src/
  main.rs        : entry point, workspace bootstrap, and command dispatch
  lib.rs         — public re-exports for integration tests
  cli/           : focused clap surface (global + command-family modules)
  workspace/     : WorkspaceContext, schema-v2 registry, requirements, and commands
  actor/         : immutable ActorContext for local and authenticated requests
  agent/         : AgentController, frontend registry, and Claude/Codex/pi adapters
  ownership/     : per-boot conversation record, claims, guard, recovery, release and reporting
  users/         : portable people, normalized identities, and atomic users.json storage
  startup_migration/ : automatic machine up/down migrations and reconciliation
  migration/     : explicit journaled legacy-to-multi-workspace rollout
  config.rs      — typed knobs (triage pattern, linear, rollover)
  paths.rs       : legacy migration-only root compatibility
  settings/      — config store + `brain config` + markdown-to-pdf prereq
  entry.rs       — Bucket + Entry; walkdir collection with hidden filter
  tui/           : persistent shell (tasks, search, and logs views + agent panel)
  pty_pane.rs    — PTY-backed brain panel (portable-pty + vt100)
  session/       : compatibility builders for the frontend-neutral agent layer
  state/         : UUID-scoped SQLite sessions, durable receiver state, and metadata
  sync/          : UUID-scoped runtime, remote identity, triggers, and CSV merge
  picker/        — ratatui fuzzy picker (matching, grouping, navigation)
  render/        — pure functions → styled ratatui Lines (picker UI)
    oklab.rs     — sRGB ↔ Oklab; the tree cursor's lightness lift
  open_target.rs — "how to open this path" + new-iTerm2-tab opener
scripts/
  agent_session_start_hook.py  : frontend-neutral attributed session rotation
  agent_session_stop_hook.py   : frontend-neutral authorized completion publication
  pi_brain_extension.ts        : thin pi event-to-bridge adapter
tests/
  entry_collect.rs   — entry::collect against real temp dir trees
  root_resolution.rs — config parse + tilde expansion composition
run.sh           — builds when any Cargo.toml or src/ or crates/ .rs is newer, then execs the binary
config.example.json — sample config; the real store is <brain-root>/.config/ (see config.md)
docs/            — this directory
AGENTS.md        — agent contract (root)
CLAUDE.md        — symlink → AGENTS.md
```

## When to read which doc

| Question | Doc |
| --- | --- |
| Where does X live? | architecture.md |
| What does pressing Ctrl-Enter do in the picker? | keybindings.md |
| What is "Open tasks"? | features.md → "Open tasks" |
| How does `ann-afloat` match the query `afloat`? | data-model.md → "HaystackBuf" |
| How does the brain panel launch an agent frontend? | integrations.md → "The Brain Panel" |
| How do I add another agent frontend? | adding-an-agent-frontend.md |
| Why does `brain` need no plan protocol or wrapper? | decisions.md |
| How do I create, attach, or select a workspace? | config.md and features.md |
| How do I add a test the right way? | testing.md |
| Why was a past bug what it was, with its evidence? | investigations/ |

## Documentation checklist

Before editing, identify every matching row and apply them all in the same
change. The last column uses repository-relative paths. For any CLI command
or terminal display, follow the [terminal rules](rules/terminal-output.md).

| If you change | Update these docs | What to check |
| --- | --- | --- |
| A term or its mapping to code | [glossary](glossary.md) | Include the view, sub-view or panel it describes. |
| Modules, data flow, subcommands or main-view routing | [architecture](architecture.md) | Keep the module map and diagrams current. |
| User-visible behavior | [features](features.md) | Include main views, menus, subcommands, picker and tasks. |
| The picker or task model | [data model](data-model.md) | Cover `Bucket`, `Entry`, matching, `Task` and sub-views. |
| Any keyboard shortcut | [keybindings](keybindings.md), [features](features.md) | Follow the [binding and hint rules](rules/shortcuts-and-palette.md#keep-bindings-and-hints-in-sync) and add the matching palette command. |
| Palette commands, catalog order, wording, targets or TUI settings | [keybindings](keybindings.md), [features](features.md) | Follow the [palette and startup rules](rules/shortcuts-and-palette.md). |
| Brain panel launches, frontend selectors, opening files or revealing them in Finder | [integrations](integrations.md) | Check `src/agent/`, `src/session/mod.rs`, `src/env/` and `src/open_target.rs`. |
| Start/stop bridges, frontend registry, state DB schema or `BRAIN_*` variables | [integrations](integrations.md) | Update `scripts/{agent_session_start_hook,agent_session_stop_hook}.py`, `scripts/pi_brain_extension.ts`, `src/agent/registry.rs`, `src/agent/registry/contract.rs`, `src/command/server/receiver/hooks.rs` and `src/state/`. |
| Config schema, `brain config` or the workspace config directory | [config](config.md) | Check `src/settings/` and `src/config.rs`. |
| Env schema, `brain env`, `markdown-to-pdf`, agent commands, default frontend, sync fields or root resolution | [config](config.md), [data model](data-model.md) | Check `src/env/`, `src/paths.rs`, `src/workspace/` and `src/sync/config.rs`. Keep `root` in the workspace registry in `~/.config/brain/env.json`. Never expose it as a writable env value. `~/.config/brain-root` is read-only migration input. |
| `brain sync`, push/pull, setup, repair, status, conflicts, bisync, keep-both naming, `--max-delete` or journaling | [features](features.md), [integrations](integrations.md), [architecture](architecture.md), [data model](data-model.md) | Check dispatch in `src/command/dispatch/mod.rs` and the pipeline in `src/sync/`. See [the sync engine](sync-engine.md) for protocol 2. |
| Task or habit CSV merge, bisync exclusions, baseline, reconciliation or the journal’s `csv:` note | [features](features.md), [integrations](integrations.md), [data model](data-model.md), [decisions](decisions.md) | Check `src/sync/csv_merge/`, `src/sync/csv_sync/`, `sync_once` in `src/sync/command/mod.rs` and `src/sync/args.rs`. |
| Startup pull, change-triggered push, receiver freshness, file watching, debounce or sync locks | [features](features.md), [architecture](architecture.md), [integrations](integrations.md), [decisions](decisions.md) | Check `src/sync/{freshness,lock,trigger,watch}.rs`, `debounce_ms` in `src/sync/config.rs`, `format_triggers` in `src/sync/command/reporting.rs`, `src/tui/app_sync.rs` and `src/tui/event_loop/setup/`. |
| Remote identity, empty remote initialization or legacy UUID adoption | [config](config.md), [features](features.md), [integrations](integrations.md), [data model](data-model.md), [decisions](decisions.md) | Check `src/sync/identity/`, `src/sync/setup/` and `src/sync/remote.rs`. Data operations use `VerifiedRemote`. |
| `brain workspace migrate`, readiness, compatibility, journal, backup, task activation or recovery | [config](config.md), [features](features.md), [architecture](architecture.md), [integrations](integrations.md), [data model](data-model.md), [decisions](decisions.md) | Check `src/migration/` and coordinator-owned activation in `src/tasks/schema/`. |
| Skill sessions, `skill_sessions`, daily triage, tab lifecycle, completion protocol or session-done signal | [features](features.md), [config](config.md), [data model](data-model.md), [integrations](integrations.md), [architecture](architecture.md), [glossary](glossary.md), [keybindings](keybindings.md), [decisions](decisions.md) | Check `src/skill_session/`, `src/tui/app_skill_session/`, `src/server/routes/session/`, `src/session/mod.rs` and `src/tui/palette/`. |
| Required workspace availability or optional feature health (`off`, `ready`, `incomplete`) | [config](config.md), [features](features.md), [data model](data-model.md), [testing](testing.md) | Inspectors in `src/workspace/requirements/` reload only the record pinned by workspace UUID. |
| Brain-sync skills, `cloud-sync`, `resolve-conflicts`, `brain sync conflicts --json` or `brain sync resolve` | [features](features.md), [integrations](integrations.md), [data model](data-model.md), [architecture](architecture.md), [decisions](decisions.md) | Check `src/sync/conflicts/mod.rs`, `src/sync/command/reporting.rs` and `src/sync/command/resolve.rs`. Update `skills/brain-sync/SKILL.md` and compatibility rows in `skills/second-brain/SKILL.md`. |
| Personas, user IDs, schema migration, onboarding, namespace/tag checklists, tag defaults or the config directory | [config](config.md), [data model](data-model.md) | Check the models, store, editors and onboarding in `src/personalization/`. |
| Interactive `brain config set <var>` checklists or scalar prompts | [config](config.md) | Check `config_set_interactive` in `src/command/configuration.rs` and the editors in `src/personalization/command.rs`. |
| Skill bundling, rendering, installation, `brain skills sync`, `resync_skills()` or `skills_auto_sync` | [architecture](architecture.md), [features](features.md), [decisions](decisions.md) | Check `src/skills/` and bundled skills under `skills/`. |
| HTTP server lifetime, election, cache, status, logs, habits, endpoints or web views | [architecture](architecture.md), [features](features.md), [integrations](integrations.md) | Keep routing and lifecycle in `src/server/`. Add each endpoint as an MVC module in `routes/<name>/` with one registration in `routes/mod.rs`. Embed `web/<name>/` views with `include_str!`. |
| Live ownership: the record under `~/.cache/brain/ownership/`, its note under `~/.config/brain/ownership/`, the agent guard, what counts as proof that an agent stopped, what happens when the record is lost, `brain server status`, `brain server release`, or the refused switch | [architecture](architecture.md), [data model](data-model.md), [integrations](integrations.md), [features](features.md), [decisions](decisions.md) | Check decisions, store, guard and recovery in `src/ownership/`; claims in `src/agent/controller/ownership.rs` and the hooks; TUI side in `src/tui/app_ownership/`; commands in `src/command/server/`. |
| A new agent frontend | [frontend guide](adding-an-agent-frontend.md) | Follow the full contract in the linked guide, including every additional doc and integration it names. |
| Pigeon, including prompts, injected facts, tools, guard, UI, evals and Brain integrations | [Pigeon architecture](pigeon-architecture.md), [Pigeon](pigeon.md), [Pigeon roadmap](superpowers/plans/2026-12-06-pigeon-roadmap.md) | Update the architecture status, design and change log, current behavior and the roadmap status table. |
| Testing strategy or coverage boundaries | [testing](testing.md) | Record what is tested and what is deliberately skipped. |
| A non-obvious design choice | [decisions](decisions.md) | Explain the rationale. |
