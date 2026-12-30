# AGENTS.md

Read this file before changing code. `CLAUDE.md` links here too.

Brain is a Rust CLI and persistent TUI for notes, tasks, sync and agent
sessions. Bare `brain` opens the shell. Commands such as `brain workspace`
and `brain env` run outside it. Ordinary commands resolve one immutable
`WorkspaceContext` and `ActorContext`. Codex can resume a workspace session
only after validating its exact on-disk rollout.

## Before editing

1. Read the [glossary](docs/glossary.md) and [docs index](docs/README.md).
   Read [the architecture](docs/architecture.md) end-to-end and scan
   [features](docs/features.md) before changing code.
2. Apply every matching row in the [documentation checklist](docs/README.md#documentation-checklist).
   Update all required docs in the same change. Docs define what Brain does
   and why. Code defines how.
3. Read the applicable rules below before editing the affected files.

- **Shortcut parity.** For any hotkey, palette command or toggleable TUI
  setting, follow [shortcuts, the palette and startup settings](docs/rules/shortcuts-and-palette.md).
- **Aesthetics.** For any command, prompt, progress message or terminal
  display, follow [terminal output and interaction](docs/rules/terminal-output.md).
- **Sync engine.** For next steps, read “Status and what is next” and the
  backlog in the [progress log](docs/superpowers/plans/2026-11-18-sync-engine-progress.md),
  then the milestone plan it names. Update the status whenever sync work
  lands or its order changes.

## Output channels

Reserve stdout for `config/env/version`, `workspace list`, the `receiver`
details listing, `receiver email` and `receiver phone` addresses, `server status` and `server release`, explicit
plain-task output, help, and non-TUI logs mirrored by `--verbose`.
Clap errors and diagnostics go to stderr. The TUI renders to `/dev/tty`.
Never use `println!` for diagnostics.

## Milestone documentation

**Reconcile the architecture docs when a milestone closes, without being
asked.** `docs/pigeon-architecture.md` (and any other architecture doc a plan
names) was written from a roadmap before the code existed, so flipping status
words is not enough. Before a milestone's code review and walkthrough, re-read
every section the milestone touched against the code as built: the parts and
their statuses, the module map, diagrams and walk-throughs, the rules, and the
interfaces between parts. Correct every claim the code contradicts, record
each correction in the doc's change log, and commit it with the milestone. A
milestone is not done until this is.

## Red/Green TDD — the iron law

**No production code lands without a failing test written first.**

1. **RED.** Write the smallest test for the next behavior. Run it. Watch
   it fail. A test you never saw fail proves nothing.
2. **GREEN.** Write the simplest code that turns *that* test green. Don't
   add behavior the red test doesn't demand; don't widen the test surface
   between red and green.
3. **REFACTOR.** Clean up with the bar green; re-run to stay green.

Then the next red. When fixing a bug: first a failing test that reproduces
it, *then* the fix. Push every decision worth testing into a **pure
function** (the picker's matching, menu `handle_key`, `is_textlike`,
config parsing, `session::build_llm_command`) and test that, rather than
mocking the terminal or the filesystem. See
[docs/testing.md](docs/testing.md) for the full strategy and layout.

## Automatic migrations

Users never run migrations themselves. Every `brain` invocation except help or
version runs all applicable machine migrations before ordinary dispatch. A
migration must clean up the superseded state, transform existing state, and
create any missing state needed by the target version. The current migration
is also reconciled on later invocations so deleted or stale managed artifacts
self-heal.

Every migration added from now on must provide both `up` and `down` operations.
Keep migrations small and modular under `src/startup_migration/`. `install.sh`
must detect an existing Brain version and invoke the new binary for an upgrade
or the existing binary for a downgrade before replacement. Help and version
must remain side-effect free.

## Build, run, test

```sh
# rebuild (when src/ changed) + run via run.sh, which execs the binary
brain

# manual rebuild
( cd path/to/brain && cargo build --release )

# headless smoke test (no TUI on these paths)
./target/release/brain workspace list
./target/release/brain config list -b brain
./target/release/brain sync status -b family
./target/release/brain receiver status -b family
./target/release/brain server status
./target/release/brain tasks today --no-tui -b brain

# the full suite, including process and installer integration tests.
# Always test with `fast-test` (release code without link-time optimization):
# after an edit it rebuilds every test binary in seconds, `--release` in minutes
( cd path/to/brain && cargo test --profile fast-test )

# one module's unit tests / one integration file
cargo test --profile fast-test picker::
cargo test --profile fast-test --test entry_collect

# lint clean (pedantic + nursery are on)
cargo clippy --release --all-targets -- -D warnings
```

The `brain` command runs `run.sh`, which builds the binary when the sources
change and `exec`s it. The user never types `cargo run`.

The live M1 and M2 matrices are the slow part of closing a milestone. Before
running them, read "The milestone gate" in [docs/testing.md](docs/testing.md):
it says when a change needs them (`scripts/gate_scope.py`), which binaries they
take, and never to rerun a whole matrix for a flaky case.

`install.sh` is the other entry point: it builds release and installs the binary
at `$BIN_DIR/brain` (default `~/.local/bin`). Keep it **idempotent** — a fixed
filename, overwritten in place, so it doubles as the updater and never leaves a
second copy — and keep it working **for anyone who clones this repo**, on a
machine that knows nothing about it. When a prerequisite is missing or the
result won't be usable, say so and print the fix (no Rust toolchain, a `BIN_DIR`
that isn't on `$PATH`). Never let a stranger's install fail silently or leave a
command they can't invoke.

## Agent dev-skills (pinned per-repo, not global)

This repo pins the agent **development** skills contributors should use (so
everyone gets the same guidance regardless of what's installed globally). They
live in `skills-lock.json` (committed); the materialized copies under
`.agents/` / `.claude/skills/` / `.windsurf/` are gitignored ("node_modules" of
the `skills` CLI). After cloning, restore them with:

```sh
npx skills experimental_install     # materializes the pinned skills locally
```

Currently pinned (all directly relevant to this Rust, TDD-first repo):

- **`rust-skills`** (leonardomso/rust-skills) — 265 idiomatic-Rust rules; invoke
  with `/rust-skills` when writing/reviewing/refactoring Rust here.
- **`test-driven-development`** (obra/superpowers) — the red/green loop this
  repo's "iron law" requires.
- **`systematic-debugging`** (obra/superpowers) — for any bug/test-failure.
- **`avandar-code-review`** and **`review-prep`** (AvandarLabs/avandar) for
  branch review and walkthroughs when finishing a plan. Restore them with
  `npx skills experimental_install`; never copy a skill into a worktree by hand.
  `npx skills add` may also link a new skill into the product `skills/`
  directory for some agents; delete that link, since `skills/` holds only the
  product skills brain ships.

Add more with `npx skills add <owner>/<repo>@<skill>` (project scope by default)
and commit the updated `skills-lock.json`. Do **not** rely on globally-installed
skills — pin what this repo needs here. (These are *developer* skills for people
working **on** brain; they are separate from the product skills brain ships to
users in `skills/`.)

## House rules (project-specific)

- **Skill code and core skill text know nothing about extensions.** A bundled
  skill (`skills/<name>/SKILL.md`) declares hooks (`<!-- brain:ext <skill>:<hook> -->`)
  that a user's extension *may* fill; the skills pipeline renders them into a
  flattened copy (markers stripped, content inlined or appended — see
  `src/skills/extension.rs`). When you touch **anything skill-related** — a
  bundled `SKILL.md`, the skills pipeline, or any code that coordinates with a
  skill (the triage completion signal, a hook-driven handoff) — you may assume
  only that *a hook might carry extension content*. Never assume an extension
  exists, never assume what it contains, and **never bake an
  extension-specific artifact into core** — no path, filename, directory, URL,
  or product name (`~/Downloads`, an "agenda", a "PDF", a private endpoint) may
  appear in core code or core skill text unless it is genuinely part of the
  generic core. Any generic mechanism core provides for extensions must have a
  correct **no-op default** when no extension contributes (an empty list, a
  skipped step), so the bundled core and any fork behave identically with no
  extensions installed. When a run must hand core data an extension produced
  (e.g. "these output files must exist before the tab closes"), pass it as
  **runtime data the run supplies**, not an author-time assumption in core. The
  daily-triage completion signal's `require` gate (`src/skill_session/signal/`,
  `docs/decisions.md`) is the reference implementation.
- **No `unsafe`.** `[lints.rust] unsafe_code = "forbid"` enforces it.
- **Keep clippy clean.** `pedantic` + `nursery` are on at `warn`; don't
  add new warnings.
- **Don't add dependencies casually.** The set is small on purpose. If you
  need one, justify it in `docs/architecture.md`.
- **Follow the pure/impure split.** New decision logic goes in a pure
  function (testable); the `/dev/tty` and `Command` shells stay thin.
- **One module per file; keep files small.** Prefer many small,
  single-responsibility modules over a few giant ones, the Rust analogue of
  the one-component-per-file convention. A `.rs` file that grows past **~400
  lines of production code** (inline `#[cfg(test)]` blocks don't count toward
  the production budget, but remain subject to modularity review) is a smell:
  split it into a directory of submodules
  (`foo.rs` → `foo/mod.rs` + `foo/<part>.rs`), the way `src/tasks/` already
  does with `task/`, `render/`, and `view/`. Split along real seams
  (matching vs. model vs. render; store vs. schema vs. discovery; one handler
  group per file), not at an arbitrary line. `mod.rs` should stay a thin
  re-export + glue layer, not a dumping ground. Apply the same standard to unit
  tests, test-only modules, integration tests, benchmarks, examples, test
  support, harnesses, and fixtures. Split large or multi-responsibility suites
  by behavior or subsystem, and build fixtures from focused, composable helpers
  instead of a catch-all fake process, server, builder, or support module.
  Don't split a file that's already cohesive just to hit a number; the
  400-line figure is a prompt to look, not a hard cap.
- **Comments only when the *why* is non-obvious.** The function name and
  the docs cover the *what*.
- **`docs/` is the durable record.** The repo is under git, but we keep no
  `.difit/` decision-log file: design rationale goes in `docs/decisions.md`,
  not a per-branch scratch file.
- **Every LLM capability must flow through `AgentController` and work with
  Claude, Codex, and pi.** When adding or changing brain-panel behavior,
  implement and test equivalent lifecycle, prompt, completion, and delivery
  behavior for every registered frontend. If one exposes a different
  integration surface
  (for example, Claude settings versus Codex workspace `.codex/hooks.json`), bridge the
  difference inside Brain. Keep every frontend behind the same controller
  facade; never route around the controller to make one call site appear
  supported.

## Commits

- **Version every committed change** in `Cargo.toml` and `Cargo.lock`.
  Use `Cargo.toml` as the single version source. Before v1, bump the minor
  version for additive user-visible features and the patch version for
  compatible fixes or internal changes. Choose the bump without asking.
  Wait for the user to declare Brain ready for `1.0.0`.
- **Sole exception.** For `/repo-product-manager` bookkeeping alone
  (only Markdown under `docs/product-manager/` and its media attachments),
  follow the [project management rules](docs/rules/project-management.md)
  to commit and push directly to `main` without asking or bumping the version.
  If any other changes are present, leave everything for normal review.
