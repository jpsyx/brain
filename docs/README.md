# `brain` docs — index

> **For LLM agents:** Read this directory before changing code in
> `path/to/brain/`. Every command, menu item, keybinding, and
> integration with the outside world is documented here. **If you add a
> feature or change architecture, update these docs in the same change.**
> See `../AGENTS.md` for the contract.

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
   Claude/Codex/OpenCode/pi launch adapters, shared TUI-lifetime server, workspace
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
  agent/         : AgentController, frontend registry, and Claude/Codex/OpenCode/pi adapters
  users/         : portable people, normalized identities, and atomic users.json storage
  startup_migration/ : automatic machine up/down migrations and reconciliation
  migration/     : explicit journaled legacy-to-multi-workspace rollout
  config.rs      — typed knobs (triage pattern, linear, rollover)
  paths.rs       : legacy migration-only root compatibility
  settings/      — config store + `brain config` + markdown-to-pdf prereq
  entry.rs       — Bucket + Entry; walkdir collection with hidden filter
  tui/           : persistent shell (tasks, search, and logs views + agent panel)
  pty_pane.rs    — PTY-backed brain panel (portable-pty + vt100)
  session.rs     : compatibility re-exports over the frontend-neutral agent layer
  state/         : UUID-scoped SQLite sessions, durable receiver state, and metadata
  sync/          : UUID-scoped runtime, remote identity, triggers, and CSV merge
  picker/        — ratatui fuzzy picker (matching, grouping, navigation)
  render/        — pure functions → styled ratatui Lines (picker UI)
    oklab.rs     — sRGB ↔ Oklab; the tree cursor's lightness lift
  open_target.rs — "how to open this path" + new-iTerm2-tab opener
scripts/
  agent_session_start_hook.py  : frontend-neutral attributed session rotation
  agent_session_stop_hook.py   : frontend-neutral authorized completion publication
  opencode_brain_plugin.js     : thin OpenCode event-to-bridge adapter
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
