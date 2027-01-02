# Decisions

The "why" behind `brain`'s non-obvious choices. Architecture is in
[architecture.md](architecture.md); this file is the rationale an agent
needs before second-guessing a design.

## Why tasks and brain were merged into one CLI

They went hand-in-hand and both already embedded the *same* kind of `claude`
brain panel anchored at `~/brain`, so running two separate shells (each with
its own panel, session DB, `SessionStart` hook, and env namespace) was
duplicative and meant the two panels couldn't share a conversation. Merging
gives one shell with one app-level brain panel shared across a **tasks view**
and a **brain-directory view**.

Decisions taken during the merge (see the conversation that produced it):

- **Tasks view is the startup default**, brain panel open but unfocused so
  `j`/`k` work immediately.
- **Two switching axes, deliberately distinct.** `Ctrl+H/L` (cycle) and
  `Ctrl+T`/`Ctrl+B` (jump) switch *which main view* shows; `Alt+H/L` move
  *panel focus*. View-switch chords are intercepted only when the main panel
  has focus, so the brain panel keeps Claude's readline chords (`Ctrl+H` =
  backspace, etc.) when focused.
- **`Alt+S` (not bare `?`) opens help**, so a literal `?` still types into the
  always-filtering brain-search view. It's a Meta sequence, reliable on every
  terminal.
- **Displaced bindings.** `Ctrl+B` (was brain's "go to root") is repurposed to
  the brain-view jump and go-to-root was **dropped** (redundant now the view
  is one keystroke away in-app). `Ctrl+H` (was tasks' "open habits page") is
  repurposed to cycle-left; opening the habits page moved to the palette.
- **One session namespace.** The separate `BRAIN_*` / `TASKS_*` namespaces and
  DBs existed only to stop two shells adopting each other's sessions; with one
  panel there is one hook, one DB (`brain_sessions`), one `BRAIN_*` namespace.
- **`tasks` utilities nest under `brain tasks …`** (`complete`, `doctor`,
  `search`, `--no-tui`); the old `tasks` binary/command and its `tasks=1` plan
  handoff are gone (cold-turkey, per the user).
- **The tasks tui was the merge base**, not brain's: it was the richer,
  default surface, so the merged `App` is the ported tasks `App` extended with
  a `MainView` axis and brain's `picker` embedded as the second view. brain's
  shared `session`/`state`/`pty_pane` (near-identical ports) were kept
  as the single copy.

## Why `brain` is a "central dispatch", not a single-purpose tool

The user lives in the terminal and wants **one command** to reach everything
inside the selected workspace: manage tasks, jump to a note, search across PARA
buckets, or think with an agent session rooted there. Rather than
memorize several separate entry points, `brain` is the front door: a single
persistent shell with three main views (tasks, brain-directory search, and logs)
and a live brain panel. New top-level capabilities should be added as a
main view, a palette row, or a keybinding inside that shell, not as a separate
command (or a shell-mutating one-shot subcommand) the user has to discover.

## Why the command palette lives behind `Ctrl-p`

Every non-default action (per-bucket search, message brain, open tasks, move
the panel, create a PDF, delete) lives in the **command palette**, reachable
with `Ctrl-p` from the search view, so it is one keystroke from the search box
without cluttering the screen. `Ctrl-p` is the palette shortcut (matching the
`tasks` TUI), which is why it is no longer an up-motion alias in the picker (up
is `↑` / `Ctrl-k`).

## Why the shell owns one overlay enum

Modal state belongs to the persistent shell, not to either main view. Keeping a
separate `Option` for each task modal plus palette and confirmation fields in
`picker::App` made impossible combinations representable and forced input and
drawing to maintain matching precedence chains. The shell now owns one
`Option<Overlay>` whose data-bearing variants cover every existing modal.
Opening, replacing, routing, and closing are explicit transitions, and both the
key router and draw pass exhaustively match the same enum. Task and search
confirmations remain distinct variants because their accepted actions are
different; the single owner does not unify their behavior.

The picker therefore owns search, matching, navigation, and selection only. It
returns the contextual palette or confirmation data that the shell places in
the overlay. A captive modal still swallows the same keys, `Esc` and cancel
still return to the unchanged underlying view, and confirmed actions retain
their existing effects, but there is no hidden second modal waiting behind the
visible one.

## Why shared application actions use a closed enum

The task, log, and brain-search catalogs are contextual views over one
application. Commands such as Message brain, Toggle receiver, Open habits, and
Open agenda therefore use one `GlobalAction` identity and one
`App::execute_global_action` mediator, while `TaskAction` and `SearchAction`
retain task IDs, selected paths, and other feature-only semantics. Each feature
enum wraps `GlobalAction` explicitly, so catalogs stay statically typed without
trait objects or erased callbacks.

Direct key routes obey the same boundary as palette rows. Show tasks, Message
brain, and Open agenda all enter `App::execute_global_action`; `Ctrl+X` and the
Close picker share the typed `App::close_session_target(CloseTarget)` path
across every admitted session (Main, Additional, Skill, and Receiver) plus
waiting skills. The global Close command carries no handle because its picker
takes a fresh all-session snapshot when opened and revalidates the chosen
target on execution. A structural test inventories these shortcut routes so adding a
direct bypass cannot silently create a second executor.

Both surfaces build the same reusable `PaletteRow<A>` and
`CommandPalette<A>` state. The model centralizes numbering, filtering,
selection, cancellation, and confirmation, while a small controls value keeps
the established navigation and text-input differences between the two
surfaces. That controls value also selects the established filter policy:
case-insensitive word atoms for search, and one case-insensitive contiguous
substring for task palettes. Catalogs still decide row order, dynamic labels,
visibility, task context, and destructive-row placement.

A plugin registry would make a finite in-process command set harder to audit,
weaken exhaustive dispatch, and require erasing feature context. A closed enum
instead makes every application effect visible to the compiler and keeps
cross-feature work at the `App` boundary.

## Why the palette is a modal overlay, not its own screen

The palette is drawn as a modal **overlay inside the persistent shell**
(`menu::draw_modal` over the active view, with the shared `CommandPalette`
driven by the shell's overlay route), rather than a separate full-screen TUI
the way it started.
The reason is `Esc`: a separate screen would have to *exit* on `Esc`,
dropping the user all the way back to the shell and losing the search they
were in. As an overlay, `Esc` just closes the box and the picker is still
right there underneath — the same back-out-of-a-modal behavior the `tasks`
TUI has. This is why `menu/` has no `run()`/event loop of its own; it
exposes a contextual catalog plus `draw_modal`, and the shell owns the loop.
A confirmed row returns a `SearchAction`, which
`tui/search_view.rs` runs in place (rescope, message brain, open tasks,
PDF/delete) without leaving the shell.

## Why archive is browsable now (it wasn't before)

Archive (`~/brain/archive`) is retired PARA material, and originally `brain`
left it out of every search on purpose. In practice the user still needs to
dig things back out of the archive, so it's now a first-class bucket:
"Search archive" is its own palette row and the `Archive` bucket is part of
global search. It sorts **last** in every grouped result so live
Projects/Areas/Resources stay on top and retired material doesn't crowd the
common case. Rescoping to any single bucket (Archive included) is a palette
row in the search view, never a CLI subcommand.

## Why the palette's top rows carry direct keystrokes

The two actions the user reaches for most — message brain, open tasks — sit at
the top of the palette and also fire directly from the search view via
`Ctrl-m` / `Ctrl-t`, so the common cases don't even require opening the
palette. The keystrokes are surfaced as dim `[…]` hints on their palette rows
(the `tasks` convention, via `menu::shortcut_for`) so they're discoverable
without cluttering the layout. `Ctrl-m` shares Enter's byte (`0x0D`), so it
depends on the kitty protocol we already push to stay distinct; without the
protocol it degrades to a plain `Enter` (open the selection), the same safe
fallback as `Ctrl-Enter`.

## Why `Enter` opens and `Ctrl-Enter` reveals (the swap)

Opening the file is the action the user wants most of the time, so it gets
the unmodified `Enter`; revealing the containing directory in Finder is
the rarer case and takes the `Ctrl-Enter` chord. A directory match has no
file to open, so `Enter` on one falls back to revealing the directory
(identical to `Ctrl-Enter`), which keeps `Enter` from ever being a no-op.

## Why `brain` needs no plan or wrapper

`brain` used to have shell-mutating one-shot subcommands (`cd`, `msg`, the
per-bucket search verbs). Those effects had to happen in the **parent shell**
(a child process can't `cd` the caller or exec a zsh alias/function), so the
binary printed a small `key=value` **plan** to stdout and a `brain` zsh wrapper
executed it. That whole mechanism is **gone**. Brain now has a persistent TUI
and short-lived command families. Interactive file-open, Finder-reveal, PDF,
trash, and agent-launch actions live inside the persistent shell; focused
commands execute directly and exit. Nothing needs to mutate the parent shell,
so there is no plan protocol and no wrapper: `run.sh` just builds the binary
when the sources change and `exec`s it directly. The
agent launch that once relied on shell aliases is now driven by the
configurable `claude_cmd` / `codex_cmd` env values. See
[integrations.md](integrations.md).

## Why the TUI renders to `/dev/tty`, not stdout

The intentional stdout families are `config/env/version`, `workspace list`,
explicit plain-task output, and help. `--verbose` mirrors logs to stdout for
non-TUI commands. Clap errors and diagnostics go to stderr. The TUI renders to
`/dev/tty`, keeping full-screen escape codes and frame data out of stdout while
the interactive UI still reaches the real terminal. crossterm's
raw-mode toggles and event reader operate on the controlling terminal
regardless, so input is unaffected.

## Why terminal cleanup keeps the established safe order

`TerminalSession` is the sole owner of `/dev/tty`, the ratatui terminal, and
the terminal modes Brain changes. Acquisition records each successful or
possibly partial capability before proceeding, so a later setup failure can
run the same restoration used by orderly shutdown. Explicit restoration is
idempotent, and `Drop` retries remaining best-effort cleanup while logging any
failure without panicking.

The release plan intentionally preserves Brain's existing externally visible
order: pop keyboard enhancement when it was pushed, disable raw mode, disable
mouse capture and leave the alternate screen, then show the cursor. This is a
dependency-safe release of acquired capabilities, not a mechanical reversal
that would reorder established terminal commands during an architecture-only
refactor. If the paired alternate-screen and mouse-capture write fails partway,
both harmless inverse commands are already armed. Tests pin this order through
a headless terminal-operations seam; production still writes the same commands
to `/dev/tty` and adds no capability probe.

Keyboard enhancement remains optional in teardown as well as setup. A failed
pop is logged and stays armed for a later explicit or `Drop` retry, but it is
never returned in place of an event-loop error or a required cleanup failure.
Required cleanup continues through every armed capability, returns its first
error, clears each successful capability, and retries only failures. When both
the event loop and required cleanup fail, the required cleanup error retains
the pre-refactor precedence established by the teardown `?` sequence.

## Why one `TuiRuntime` owns the process lifetime

The persistent shell previously kept its process resources as locals in
`run_tui`, while the event loop named every recurring subsystem. That preserved
behavior but left ownership, recurring order, and teardown order implicit in one
long function. `TuiRuntime` is now the composition root for the already-existing
RAII owners. It owns the App, terminal session, workspace singleton, heartbeat
worker, watcher, periodic puller, and shell instance/session lock. It does not
wrap or duplicate their cleanup internals.

Startup uses named stages in the established order. A pure lifecycle model pins
that acquisition sequence and makes orderly shutdown idempotent. Until 0.125.16
shutdown unregistered from the server before it stopped the agents, so that no
message could arrive during a quit. That also took away the server an agent
reports its completion to, and it ended the shared server while agents still ran.
`StopIngress` separates the two. Shutdown now stops new messages first, stops the
receiver and the agents, releases session locks and ownership claims, and then
unregisters. It stops the periodic puller and watcher after that, restores the
terminal, and holds the workspace singleton until the runtime drops. A quitting
TUI does not replace a server that disappears: nothing it still has to do needs
one. `Drop` invokes the same sequence
as a best-effort fallback, so an early return cannot bypass cleanup. Controller
and session-release failures are logged while later teardown stages continue.

Partial startup needs a narrow ownership rule because registration creates live
route authority. One production boundary therefore owns the heartbeat lease
through all later fallible preparation, including terminal and application
setup, the initial panel, and startup workers. Its ordinary field destruction
unregisters that lease without another cleanup implementation. Final infallible
assembly moves the same lease owner into `TuiRuntime`; `App` owns no endpoint
lifetime.

The recurring coordinator similarly names the current order without moving
feature decisions out of their owners. Sync and triage still decide internally
whether task data needs refreshing. Logical-day advancement remains part of the
manual refresh path and only rechecks triage when the day rolled. This keeps the
terminal loop structural: tick, draw, poll/read, then one application update.

## Why TUI dependencies use explicit owner paths

The TUI once let modules import the root namespace and inherit names from
wildcard child re-exports. That made local code concise, but it hid which state
owner or integration boundary supplied a dependency. Adding one root export
could also change the usable names in many unrelated modules.

The TUI root now owns only module wiring, the eight-field `App` composition,
and the narrow command-layer entry surface. Production modules import explicit
names from their declaring owner paths. A directory-wide architecture guard
scans production files while recognizing external and inline test modules, and
its synthetic fixtures prove that production wildcard imports and root
re-exports are detected. Focused test modules may still inherit their parent
fixture vocabulary. This makes production dependency direction reviewable
without changing runtime behavior.

## Why we push the kitty protocol unconditionally (and avoid the probe)

Distinguishing `Ctrl-Enter` (reveal in Finder) from `Enter` (open file)
needs the terminal keyboard-enhancement protocol. We push
`DISAMBIGUATE_ESCAPE_CODES` on entry without checking support first:
unsupported terminals ignore the escape, and the matching pop is then a
no-op, so nothing is left in a bad state. We deliberately avoid
`supports_keyboard_enhancement()` because its `DA1 + CSI ? u` probe can
race teardown and leak bytes (`[?0u...[?...c`) into the parent shell on
slower terminals. The degradation is safe: without the protocol,
`Ctrl-Enter` just behaves like `Enter`.

## Why slug separators are stripped before fuzzy matching

Brain slugs look like `ann-afloat`, `2024_q3_review`, `rust.borrow`. With
nucleo's substring atoms, a query word like `afloat` wouldn't match
`ann-afloat` because the dash breaks the contiguous run. We normalize each
display string by dropping `-`, `_`, `.` and match against that, then map
the highlight indices back to the original bytes. Net effect: `afloat`,
`annafloat`, and `ann afloat` all find `ann-afloat`, and the highlight
still lands on the right characters. See [data-model.md](data-model.md).

## Why registry transactions use an adjacent SQLite lock database

Atomic rename prevents a torn `env.json`, but it cannot prevent two processes
from loading the same snapshot and replacing each other's successful changes.
Every registry writer therefore enters one `RegistryStore` transaction before
loading. The transaction holds `BEGIN IMMEDIATE` on a stable adjacent SQLite
database through mutation, validation, persistence, and create failure
reporting. The database has no schema or data and remains zero-length. With
`journal_mode=OFF`, `BEGIN IMMEDIATE` is an OS-backed lock that needs neither a
persistent initialization write nor an auxiliary journal file.

The stable database is deliberately never deleted. SQLite releases its OS lock
when the guard connection closes or its process exits, so a crashed writer
cannot leave a stale lock and a guard cannot unlink a replacement owner's
path. A stable PID sidecar supports typed timeout diagnostics and is likewise
never removed. This reuses Brain's existing direct `rusqlite` dependency,
preserves the minimum Rust version, and avoids a `create_new` PID-file protocol
whose stale-file reaping has unavoidable path replacement races.

## Why failed workspace creation preserves every created directory

A create invocation can record each path for which its `create_dir` call
succeeded, but a later path-based identity check cannot prove that the same
object will still be present when `remove_dir` performs its own lookup. Another
actor can replace an empty directory between those two operations. Safe Rust
1.88 standard-library APIs do not couple that verification and deletion
atomically, so automatic cleanup could delete the other actor's replacement.

Brain therefore never deletes created directories after a later provisioning
or persistence failure. It retains the original failure as a structured source
and lists only paths created by that invocation, deepest first, so the user can
inspect and remove them manually. This leaves harmless empty directories in a
failure case in exchange for never deleting an ambiguously owned path.

## Why workspace readiness is one policy-driven bootstrap

Workspace selection cannot be an optional convenience around individual
handlers: a command that reads the wrong default before later honoring `-w`
has already crossed the silo boundary. Brain therefore classifies every parsed
invocation first. Help/version and hidden internal execution receive no
workspace and cannot prompt; create/attach/remove/repair receive only the
registry capability needed to establish or fix setup; every ordinary command
must receive one ready immutable `CommandContext`. There is no implicit fallback
policy for a new route.

The portable manifest is strict and separate from the machine registry. Its
workspace UUID proves that two machines mean the same workspace even when their
canonical names or roots differ; its receiver ingress UUID is portable; its
minimum version prevents an older binary from silently misreading newer state.
Unknown fields and schemas fail instead of being ignored because silently
accepting a changed identity contract is more dangerous than an actionable
upgrade error.

Create writes the manifest before registry persistence and deliberately leaves
`local_user_id` empty. This keeps create usable as a registry-only setup command
and makes the next ordinary command the single interactive onboarding point.
That flow creates the first portable person and selects it locally. Headless
callers receive exact `brain user add` and `brain user local` commands instead
of any `/dev/tty` access. On a later persistence failure,
Brain preserves the newly written manifest rather than performing a racy
path-based deletion; the matching identity remains inspectable and repairable.

An existing workspace with no portable user file and a non-empty legacy local
ID remains ready. Brain includes a pure legacy-conversion proposal so mappings
can be reviewed and tested, but bootstrap deliberately does not call it. This
compatibility gate avoids silently assigning old allowlisted contacts to an
invented person or changing a workspace merely because a newer binary opened
it.

Selection is also a capability boundary, not a convenience lookup. Root-local
stores accept `WorkspaceContext`; machine-env writes additionally require the
exact registry store and revalidate canonical name plus UUID. The TUI and its
background threads clone the same `Arc<WorkspaceContext>`. Detached Brain
children repeat the canonical `--workspace` selector, and Brain-owned integrations
receive exactly workspace ID, canonical name, root, and actor ID. Therefore a
later default change cannot redirect an already-started operation.

## Why feature requirements do not replace workspace readiness

Readiness answers one blocking question: can this invocation safely bind a
root, portable identity, and local actor to the selected workspace? Optional
feature health answers a different operational question: is a deliberately
enabled integration usable? Folding both into one state machine would either
block unrelated commands on optional integrations or let malformed enabled
features masquerade as disabled.

Brain therefore keeps required availability distinct from optional `off`,
`ready`, and `incomplete` state. Startup reuses only the centralized required
field decision and preserves its existing repair behavior. Read-only status
surfaces inspect the already-pinned selected record and render redacted health;
they do not initialize defaults, recover transactions, create SQLite files,
render skills, or borrow setup from another workspace. Machine-local secrets
and sender addresses influence presence checks but never enter the requirement
model or formatter. The PDF row is informational here, while the existing TUI
startup PDF prerequisite remains a separate hard gate.

## Why changing the default never changes workspace policy

The machine default is routing metadata, not workspace data. It names the
canonical record selected when `--workspace/-w` is absent. Keeping that field at
the registry top level means `set_default` can change one name without
rewriting either workspace record or portable files. Consequently, changing
the default workspace never changes access mode, UUID, root, local user,
receiver switch, aliases, or env.

Access mode stays portable because it describes the workspace's intended agent
behavior, while the machine default remains routing metadata. The first
migrated or created workspace is unrestricted for compatibility; later created
or attached workspaces start workspace-only. Existing valid portable values are
preserved. Valid-v2 startup validates only the selected root and seeds a missing
value from its current default/nondefault status before readiness succeeds.
Commands for a nondefault workspace therefore never mutate the default root;
whole-registry list and explicit migration are the only all-record checks.

Access-mode persistence is strict and atomic because a malformed portable file
must never be converted into an apparently valid unrestricted configuration.
Brain parses the existing JSON object before mutation, preserves unrelated
keys, syncs a same-directory temporary, atomically replaces the live file, and
syncs the parent directory. An interruption before replacement leaves the live
bytes untouched and cleans the temporary so a retry is safe.

Workspace-only uses the strongest trusted instruction surface each supported
frontend exposes, selected-root cwd, and a minimal child environment. It is
easy to bypass and serves only to reduce accidents and naive leakage among
trusted users. Adversarial users and sensitive isolation require an external
OS, VM, machine, or container boundary.
The naive literal-path classifier is only defense in depth: paraphrasing can
bypass it, so it must never grow into a claimed prompt-injection detector.

Clearing the inherited environment is insufficient if the PTY starts an
interactive or login shell: a profile can recreate a secret that filtering
removed. Agent commands therefore run through fixed `/bin/sh -c`. This keeps
the configured command string's ordinary shell parsing while deliberately
excluding profile, alias, and shell-function startup behavior. Initial prompts
are appended only after a standalone `--`, which prevents option-looking user
or inbound text from becoming a frontend flag or configuration override.

Ordinary command bootstrap now pins one immutable local actor before task,
reindex, TUI, or local-agent work. A ready legacy workspace with no portable
user store uses its exact lower-case kebab local ID as a non-writing
compatibility actor. Readiness rejects malformed nonblank legacy IDs with a
machine-local repair command, matching the actor parser exactly.
Inbound actor precedence remains immutable request context after provider
authentication. Task `assigned_to` now defaults to that actor, while unrelated
mutations preserve the existing assignment and explicit changes validate
portable membership. This deliberately adds no owner, creator, audit, or device
semantics. The agent-controller facade and shared receiver leases are active.
Actor context is
attribution and routing, not a new authentication or access-control boundary.

The agent-controller facade keeps frontend-specific command lines, environment
policy, lifecycle hooks, session identity, and PTY control behind one semantic
surface. Claude, Codex, and pi adapters own their syntax differences;
the adapter trait, adapter operation enum, and concrete adapters are
crate-private so callers cannot bypass the facade. Public launch and input
values exist only to let an external transport consume a controller-produced
plan. Callers do not branch on frontend-specific keystrokes. pi's extension is a
thin event bridge into the existing Brain hooks so attribution, completion, and
delivery continue to use the frontend-neutral state database. The extension owns
only pi event translation and extraction of the newest completed assistant
text. It deliberately does not authorize DB
rows, rotate lineages, deduplicate completion, publish response files, or route
receiver delivery. Those security-sensitive decisions remain in Brain's
generic Python bridges and one SQLite transaction contract shared by every
frontend.

The same portable user ID may be selected on multiple computers because it
names the person, not their machine. We intentionally add no cross-machine
identity split, owner, creator, or audit-history concept.

## Why triage enable/disable is one durable grouped replacement

The setting changes both policy and portable data. Saving JSON first could
leave disabled managed history behind; deleting CSV rows first could lose the
chains while config still claims they are enabled. Brain therefore stages the
config, task/habit CSVs, counter, and exact derived-reference rewrites, then
publishes a recovery journal before replacing any live file. Ordinary failures
roll back immediately. A later startup, reindex, config change, or repair first
recovers an interrupted prepared generation.

Stable `system_key` values, not visible names, decide ownership. This preserves
same-named user habits and permits user renames without losing protection.
Garbage collection retains its ordinary seven-day behavior while enabled and
never becomes an incomplete feature-off purge.

## Why assignment defaults to the effective actor

The request actor is already immutable and portable, so it is the only default
that behaves consistently for local and authenticated inbound work. User count
changes presentation, not semantics: one-person workspaces hide redundant
assignment controls but still persist the ID; shared workspaces reveal detail,
creation/reassignment controls, and filtering. Compatibility is intentionally
asymmetric: readers accept the legacy `assignee` heading, while any writer
normalizes to `assigned_to`. When both columns are present, `assigned_to` is
the canonical mapping input; falling back to whichever header appears first
would let stale legacy values override current portable assignment.

## Why task UUID migration runs only through the coordinated rollout

Human-facing `T###` and `H###` values are useful locators but cannot safely be
the permanent merge identity once two machines can allocate the same display
ID. New rows therefore receive immutable UUIDv4 identity, and migrated rows use
a deterministic UUIDv5 input scoped by workspace, CSV kind, and legacy display
ID. Completion and ordinary edits preserve the UUID; habit recurrence creates
a new UUID while retaining assignment and `system_key`.

Older task writers can leave one UUID on multiple existing rows. The rollout
repairs this before current-schema publication instead of failing a recoverable
migration. The first row in deterministic tasks-then-habits order retains the
existing UUID; each later duplicate gets a UUIDv5 derived from workspace, CSV
kind, original UUID, display ID, and row position. The repair is deterministic
and idempotent. If a journal resumes after remote schema publication,
verification repeats the repair locally and republishes current CSVs and
baselines under the migration lock before final verification, allowing the
remote copy to converge too.

Activation is deliberately separate. The schema helper requires an explicit
last-legacy-sync state, an existing durable machine-local backup base, and a
destination beneath that base; only `brain workspace migrate` calls it. Existing
legacy CSVs keep `task_id` identity so their semantic merge remains compatible;
schema-v2 CSVs merge by UUID, but only the explicit rollout coordinator may
invoke the activation helper. The UUID column alone is not activation:
compatibility writers may add `task_uuid` for
new rows while legacy rows remain blank, and sync continues to use `task_id`
until `tasks/SCHEMA.json` declares the coordinated current schema. The helper
rejects canonical or lexical path overlap with the workspace, creates each
missing backup-directory component separately, syncs
every actual parent on both first attempt and retry, durably syncs each exact
backup before replacement, and publishes an internal prepared/committed
recovery journal. A publication error removes the journal temporary before
returning. A retry restores
the complete legacy generation after a prepared interruption or retains the
complete new generation after commit, so a mixed schema is never accepted as a
new migration input. The coordinated rollout owns the final legacy sync,
all-machines and remote identity gates, sender mapping, backup activation,
rollout journal, derived rebuild, and final cross-store verification.

The final legacy sync can pull config, portable users, and assignments that did
not exist at command start. Brain therefore reloads all three immediately after
that journaled sync and before backup or portable mutation. Freezing pre-sync
objects would allow a newly pulled sender mapping to evade preflight or a stale
triage flag to be applied during resume.

A second configured legacy machine may begin migration after the first machine
has already published task schema v2. Treating the present remote marker as
legacy would publish incompatible rows, while ordinary schema matching would
strand the second machine. The coordinator therefore owns a replayable join
bridge before local activation: it runs generic rclone work, validates the
present remote manifest and both current CSVs, merges by the still-shared
`task_id`, preserves remote UUID authority for matching rows, and writes only
the local legacy generation. The following journaled cutover assigns
deterministic UUIDs only to local-only rows and retains schema-last publication.

Only actual absence or the recognized pre-v2 task-schema marker means legacy.
The compatibility marker must contain both `tasks_csv` and `habits_csv`
sections, each keyed by `task_id` and carrying a column list. Any other
present object is an authoritative protocol claim, so malformed JSON, missing
or wrong-typed required fields, unsupported versions, and a non-UUID merge key
must fail before task CSV reads or writes.

Task-schema activation is a distributed publication boundary, not only a local
file replacement. The rollout holds the UUID sync lock across local migration,
remote task and habit CSV publication, and durable local baseline creation.
Only after those four artifacts are ready does it publish
`tasks/SCHEMA.json`. Generic rclone sync excludes the two CSVs and schema
metadata, so no ordinary lane can reorder that transition. The rollout journal
blocks ordinary sync and setup until an interrupted transition resumes; this
closes the process-crash gap after the lock owner exits.

Recovery instructions are resume-only for every active rollout journal. A
remote copy can succeed before the matching journal record is durable, so even
a nominally pre-transition journal cannot safely authorize restoring only the
local machine. Retained backups support forensic inspection or a separately
coordinated manual recovery.

Backup publication treats the destination path as hostile after initial
validation. The verified temporary is created in the machine temporary
directory, then the destination parent is opened with `O_NOFOLLOW` and the
rename is performed relative to that open descriptor. This closes the
post-validation parent-replacement race without following a newly inserted
symlink, while preserving atomic publication and parent-directory syncing.

## Why both `tasks.csv` work and brain notes route through `brain`

Task management is a big domain with its own CSVs, recurrence rules, and TUI.
Since the tasks↔brain merge it is an **in-process main view** of `brain`
(`crate::tasks`), not a separate binary: `brain` reads the CSVs directly, and
`Ctrl-T` (or `brain tasks`) switches to the tasks view instantly with the brain
panel still beside it. The tasks logic stays in its own `src/tasks/` namespace
so it keeps its shape, but there is no cross-binary handoff (and no `tasks=1`
directive) anymore.

## Why the pure/impure split (and the `lib.rs`)

Every decision worth testing is pulled into a pure function:
`parse_config_root`, `expand_tilde_with_home`, `is_textlike`,
`finder_target`, `handle_key`, the `App` matching/navigation, the render
helpers, and `session::build_llm_command`. The thin shells that touch
`/dev/tty`, `$HOME`, the exe path, or `std::process::Command` stay
untested by design. `lib.rs` re-exports the modules so integration tests and the
thin binary entry point share one module graph. This avoids compiling a second
private copy of every module and keeps `main.rs` limited to bootstrap and
dispatch.

## Why bare `brain` is a persistent shell with a live agent panel

The agent session should stay available while the user works, not launch per
question and disappear. Bare `brain` is therefore a persistent shell with
three main views beside a live frontend-neutral PTY (the "brain panel"), rooted
in the selected workspace. Finding a note and thinking with an agent are
complementary, not modal. Startup focuses the resolved main view while leaving any restored panel open
(unless `--no-manual-sessions` skips startup restore); `Alt+H` / `Alt+L` switch
focus logically (`Alt+H` always focuses the main view; `Alt+L` always focuses
the brain panel when visible) on either saved panel side.

## Why exiting or closing Main reserves it instead of auto-relaunching

Ending a conversation does not mean leaving `brain`, and keeping an empty panel
open permanently wastes half the terminal when you only want Tasks, Search, or
Logs. When Main exits normally or is closed explicitly (`Ctrl+X` or the Close
picker), Brain shuts down Main's controller and transitions Main into
`MainHistoryState::Reserved`, holding its exact native lock until TUI quit
without auto-relaunching. If Main was the last admitted tab, the panel hides
and the active main view expands to full width. Reopening Main (`Ctrl+M`,
**Message brain**, or **Reopen Main**) resumes that exact reserved conversation
or explains that it could not be reopened and starts fresh under the same
Manual identity without adopting an unrelated recent conversation. Failed
launches record metadata and a safe cause in `FailedSessionRegistry` for
**Retry failed session** instead of looping passively. Additional manual
sessions close on a normal exit, Skill sessions retain their completion
lifecycle, and `Ctrl+Q` quits the entire shell from any view or modal.

## Why opening a file spawns a new iTerm2 tab instead of replacing the shell

In the persistent shell the whole point is that the brain panel never goes
away. Running `$EDITOR` *in the current terminal* would tear down the TUI to
edit a note. Instead the running TUI spawns a **new iTerm2 tab** (`osascript`)
with `cd <dir> && $EDITOR <file>` for text files, and `open <file>` for
everything else (which launches its own app).
Either way the brain shell stays up. iTerm2 is the user's terminal, so we
drive it directly; on any other terminal the editor path falls back to
`open`.

## Why SQLite (not a JSON file) for session + layout state

The state is written by *multiple* processes that can race: several `brain`
shells, plus the generic session-start bridge (a separate Python process) firing
on every session start/resume/`/clear`. A JSON file would need hand-rolled
locking to stay consistent; SQLite in WAL mode gives concurrent readers + a
single writer with no busy-storms for free, and the `tasks` sibling already
established the pattern. The cost is `rusqlite` (`bundled`), accepted for the
concurrency guarantee.

## Why the lock + recency resume model (the multi-terminal answer)

Native conversations must not be driven by two live owners. Each manual
session claims its exact scoped native row under its durable manual ID and the
shell's PID. Dead-PID locks are reaped (`kill -0`) on startup. The workspace
singleton additionally permits only one live TUI for a workspace UUID.

The older recency model remains the first-adoption path for Main when no manual
mapping exists: choose the most recent eligible free conversation, excluding
native IDs already mapped to Additional tabs. Once a mapping exists, exact
identity takes precedence over recency, preserving each named conversation.

## Why session-start and session-stop bridges have distinct jobs

brain can choose a session id up front (`--session-id`), but if the user
types `/new` (or `/clear`) mid-run, a frontend may rotate to an id Brain never
saw. That fresh conversation is the one they would want to resume next time.
A **session-start bridge** runs for every supported frontend start event with the live
`session_id` (keyed to the shell via `BRAIN_INSTANCE_ID` / `BRAIN_PID` env),
so brain always learns the current id and returns the exact scoped row to
`active`.

The **session-stop bridge** has a separate, per-turn responsibility. It writes the
authenticated completion artifact and marks that same scoped row `completed`,
which lets queued receiver work advance. It does not end the persistent
conversation or make the PTY disposable. The next successful local or queued
submit calls `SessionStore::mark_active`, so ordinary turns after the first one
do not depend on another session-start event to reactivate the row.

Completion authorization, artifact publication, and completion mutation form one
ordered operation. The hook stages a unique synced response file, acquires
`BEGIN IMMEDIATE`, and rechecks the exact currently locked frontend, session,
workspace, actor, channel, and Brain-instance tuple. Its update uses that same
predicate and must affect exactly one row. The response artifact is atomically
published and its directory synced before the database commits `completed`.
If publication or commit fails, the transaction rolls back and the hook
removes or restores only its own published inode. This ordering forbids a
committed completion without its artifact. It also makes a concurrent
session-start rotation win or serialize before completion rechecks the old lineage,
instead of allowing a stale parsed payload to complete an unlocked row.

Rotation authorization and mutation must be one write transaction. A target
ownership `SELECT` followed by a later unconditional upsert leaves a race in
which two shells can both authorize the same free target and the last writer
can overwrite the first. The hook therefore acquires `BEGIN IMMEDIATE` before
reading the exact tuple, source lineage, or target owner. Contenders wait at
the transaction boundary, then re-read current ownership; authorization
no-ops and exceptions explicitly roll back, while the target upsert and prior
session release commit together.

Receiver answer completion follows the same continuity rule as accepted-work
observation. The immediate answer transaction proves the exact job token,
owner, live lease, remote instance, registered current session, and completed
native session; it then replaces the conversation binding before it commits
the transcript, final-answer outbox, cleanup authority, `answer-ready` state,
and claim clearing. Lifecycle completion without an answer artifact is not
terminal. This prevents completion from deleting the only durable reference to
a fresh or rotated Codex, Claude, or pi session. A failed binding or
cleanup write rolls back the whole transaction. Post-commit exact-instance
cleanup removes the response, observation snapshot, and sibling lock without
touching durable facts or files owned by another instance.

## Historical: why the completion bridge learned to read a Claude transcript

The former warm-panel receiver depended on the session-stop bridge to publish
its final response artifact. Its PTY-scrape fallback ran only after process
exit, which a persistent Claude panel normally did not reach, and a missing
hook response left only the former processing notice. That made the hook the
single completion trigger and exposed the risk of depending on one optional
field.

The surviving lifecycle bridge still resolves the final message defensively:
prefer
`last_assistant_message` when present and non-empty, else parse the last
assistant text message from the Stop payload's `transcript_path` JSONL
(`{"type":"assistant","message":{"role":"assistant","content":[{"type":"text",…}]}}`),
joining that message's text blocks. This is forward- and backward-compatible
across Claude Code versions, keeps the Rust consumer unchanged (it still reads
`{session_id, message, …}`), and leaves a genuinely empty turn as the only
no-op. A regression test exercises a realistic Stop payload with no
`last_assistant_message` but a transcript present.

## Why we verify a transcript exists before resuming a session

`claude --resume <id>` only works if a transcript `<id>.jsonl` exists in the
project dir — and Claude writes that file only once a message is exchanged.
So a brain session you open and close *without chatting* leaves a DB row
with no transcript; blindly `--resume`-ing it later produces "couldn't find
session with ID …". brain therefore checks the transcript exists on disk
before resuming and skips candidates that don't, falling back to the next
valid one (or a fresh chat). This is also why brain forces the PTY's cwd to
`<brain_root>` before the child starts: every session is scoped to the same
project dir, so the existence check and `--resume` always
look in the same place. When the fallback to a fresh chat is caused by a
missing transcript, we surface it in the status line rather than silently —
the user asked to know when their conversation didn't carry over.

## Why a transcript on disk isn't enough to resume a Claude session

A transcript proves the conversation *exists*; it says nothing about whether
anyone is still in it. `claude --resume <id>` refuses a session another live
process owns and exits immediately — *"Session … is currently running as a
background agent (bg). Use `claude agents` to find and attach to it, or add
--fork-session to branch off a copy."* Brain treated that as a launch failure,
so the panel never appeared and every later "Message brain" had no session to
talk to.

The id gets there honestly. A background agent started *from* the brain panel
inherits `BRAIN_INSTANCE_ID` and friends, so its `SessionStart` hook registers
its own session in `brain_sessions` like any other. Being the newest row, it
became the first resume candidate — and, being a long-lived daemon, it was
still holding that session hours later.

So Claude's resume evidence is now two-sided: the transcript must exist **and**
no live process may hold the id. The second half reads Claude's own
per-process registry, `~/.claude/sessions/<pid>.json`, which names the session
each running Claude owns; a claim whose PID is gone is a leftover file, not a
hold, so the liveness probe (`kill -0`, the same one the session locks use)
decides. Absent or unparseable evidence contributes no claim, so a missing
registry can never make a resumable session look held.

First Main adoption can continue through recent candidates after rejecting a
held ID. A saved Manual mapping checks only its exact native ID; missing resume
evidence starts a fresh conversation under the same manual identity and title.

## Why a background agent must never reach the panel's resume queue

The held-session rule above fixed the symptom while the daemon was alive, and
the panel broke again the moment it stopped. The cause was upstream of resume
entirely. A Claude **background agent** started *from* the brain panel inherits
`BRAIN_INSTANCE_ID`, `BRAIN_PID`, and `BRAIN_STATE_DB`, so when it forks the
panel's conversation its `SessionStart` hook looks exactly like the panel
rotating its own id (`/clear`, `/new`, compact). The hook did what it was built
to do: it moved the lineage's registration onto the fork **and freed the
panel's own row**. The user's real conversation was demoted, and a background
agent's fork became the newest candidate for every later launch.

So the bridge now ignores `source == "fork"` outright. A fork is by definition a
branch into a *new* conversation, and brain's panel never forks its own session
— it launches with `--session-id` or `--resume`. A `fork` therefore always
belongs to somebody else, and the safest thing brain can do with somebody
else's conversation is nothing at all. `sessions_by_recency` filters `fork` rows
too, because DBs written by older versions still carry them.

## Why a transcript must contain a turn, not just a name

`<id>.jsonl` existing is weaker evidence than it looks. Claude writes metadata
records — `ai-title`, `agent-name` — for a session that was named but never
spoken in, which is exactly the stub a background agent's fork leaves behind.
The file is there, so brain resumed it, and Claude answered *"No conversation
found with session ID"*. Resume eligibility now requires at least one `user` or
`assistant` record. Unreadable or unfamiliar lines contribute nothing rather
than disqualifying the transcript: Claude owns this format and may add records
we don't know about.

## Why a five-second startup guard never infers resume refusal from exit alone

A resumed manual launch arms a five-second live-observation startup guard to
distinguish startup failure from an established manual exit, while keeping a
confirmed clean Main exit closed into reservation. Under the M2 lifecycle
contract, elapsed time or an unexpected child exit alone never infers resume
refusal or triggers an exit-only fresh respawn: only pre-spawn missing history
or a definite resume refusal with proof of no submitted turn permits at most one
explained fresh replacement under the same manual identity.

Three details keep refusal handling safe. Only pre-spawn missing history or a
proved no-turn resume refusal can authorize a single explained replacement — a
fresh session or an ambiguous post-spawn failure closes cleanly with an explicit
retry banner (`Reopen Main` / `Retry failed session`) rather than respawning
behind the user's back. A refused native id goes into the per-run exclusion set
so retry never re-selects the same broken conversation, and replacement never
substitutes unrelated recency. An established Main exit closes into
`MainHistoryState::Reserved` without auto-relaunching.

## Why the brain panel launch is frontend-aware

The TUI and receiver call the `AgentController` facade's semantic launch,
input, lifecycle, completion, terminal, and shutdown operations. Claude,
Codex, and pi adapters translate those requests. An exhaustive frontend
registry owns construction, command metadata, lifecycle installation, health
checks, capability evidence, and compatibility probes, so shared callers do
not need another concrete-frontend branch.

The brain panel must control frontend-specific session arguments, so it can't
defer to a shell alias that might inject incompatible flags. Claude remains the
default and uses `claude_cmd` in brain env (default
`claude --dangerously-skip-permissions`); brain appends its own `--resume` /
`--session-id` after that configured base command. A legacy
`brain config claude_cmd` value is honored only when env has no `claude_cmd`,
so existing installs keep working while new edits are machine-local.

Codex is selected per run with `--codex` / `-cx` and uses `codex_cmd` in brain env
(default `codex`) because the right Codex wrapper/model flags can be
machine-specific. pi is selected with `--pi` / `-pi` and uses `pi_cmd`
(default `pi`). `session::build_llm_command` splices each configured base
command in verbatim, then appends the selected frontend's own session shape:
Claude gets `--resume <id>` or `--session-id <id>`; Codex gets `resume <id>`
only when a Codex id is known and no Claude-only flags for fresh launches; pi
gets `--session-id <id>` for both, because that flag opens an existing session
and creates a missing one.

The state DB keys sessions by frontend, opaque session ID, workspace, actor,
and channel. Hook upserts, claims, and dead-lock reaping use that exact
composite scope, so equal opaque IDs in different scopes never overwrite or
unlock one another. A separate stable response ID lets the generic completion
bridge signal a fresh Codex turn without pretending Brain chose
the frontend's session ID.

Main-panel launch completes fallible capability resolution and adapter response
identity lookup before claiming a resumable row. Once claimed, only request
assembly and the guarded controller launch remain; a launch failure releases
the instance claim. This keeps a malformed capability configuration or
frontend identity error from removing an otherwise free conversation from the
resume queue, and every failed path clears the response identity for the launch
slot it attempted.

Lifecycle refresh follows workspace singleton acquisition, so a rejected second TUI
cannot alter the lifecycle contract of the live process. Different-workspace
TUIs remain concurrent, and each now updates only its own workspace-local
`.codex/hooks.json`. The adjacent lock and same-directory atomic replacement
still protect two processes targeting the same workspace. The lock prevents
lost read-modify-write updates; the rename prevents readers from observing
partial JSON and preserves the old bytes on failure.

## Why Claude has a minimum compatibility version

Receiver progress must prove that an event belongs to the exact accepted root
turn. Claude Code did not expose the required `prompt_id` hook field before
2.1.196, so artifact-only health could call an older executable healthy while
every receiver prompt failed closed before acceptance. Session identity is not
an acceptable fallback because a later unrelated turn can reuse that session.

The registry therefore owns a Claude `--version` compatibility probe and the
Claude adapter invokes it through `AgentController` before any frontend
operation. Brain accepts one official version record shaped exactly as
`major.minor.patch (Claude Code)` at `2.1.345` or later, enforced identically by
`brain tasks doctor` and launch per D42 (see
[Brain accepts Claude builds it has not seen](#brain-accepts-claude-builds-it-has-not-seen-2026-12-25)).
It rejects older releases, identity-free numeric output, wrapper noise, multiple
version records, and malformed output, and reports an unavailable configured
command with exact upgrade and `claude_cmd` remediation. Every frontend
shares one bounded, process-group-aware runner with disposable HOME/XDG state,
while keeping its compatibility policy and successful-command cache
separate. That shared runner also gives every probe a null standard
input. A probe already runs in its own process group, so inheriting the
terminal would make it a background reader of the controlling TTY: under the
TUI, `claude --version` was stopped by `SIGTTIN` and the bounded deadline
reported the frontend as unavailable even though the command was fine. A probe
never has anything to read, so closing its input is both correct and the fix.

Codex remains unchanged because its exact `turn_id` hook contract
does not require this Claude capability floor.

Registry static artifacts are workspace-owned state, so following an arbitrary
workspace symlink outside the selected root would turn setup into an unrelated
file write. Installation therefore resolves the complete leaf and ancestor
chain before creating directories and rejects any final destination outside the
canonical selected workspace. In-workspace symlinks remain supported and the
atomic replacement targets their confined referent.

## Why workspace capabilities reuse shared frontend authentication

Workspace capability selection is configuration, not a second identity. Brain
therefore keeps portable logical allowlists in the root while commands, URLs,
paths, and credentials stay in that workspace's selected machine record. It
does not create separate frontend auth profiles.

Claude has a conditionally verified strict MCP boundary: a cache-local
generated JSON plus `--mcp-config --strict-mcp-config`, when Brain can safely
parse the configured command as a direct Claude invocation. Shell-indirect,
ambiguous, or conflicting commands remain supported but report advisory
enforcement because appended flags are not proof that Claude receives them.
`--bare` is intentionally excluded because it changes authentication behavior.
Claude's installed skill controls cannot
strictly select an arbitrary subset, so skill names remain advisory. Codex's
documented `-c` overrides merge with base config. Namespacing generated server
keys prevents collision with known global names, while per-server wrappers
prevent same-named stdio secrets from colliding with frontend environment.
Neither mechanism can prove that other global servers are excluded, so Codex
remains advisory. Enforcement
status is derived from concrete launch evidence and never upgraded from
advisory by logical selection alone.

Capability selection is mandatory controller context in workspace-only mode,
not optional adapter decoration. The controller accepts exactly two context
shapes: unrestricted mode without a plan, or workspace-only mode with a plan
whose mode and credential provenance match the selected workspace. Every other
mode/plan combination is rejected before frontend or transport work.
Unrestricted launch construction deliberately skips capability parsing and
clears stale capability artifacts, so malformed unused configuration cannot
break or influence ordinary frontend behavior.

That skip begins at TUI setup, before `App` construction. Startup first parses
`access_mode` and every live non-capability setting strictly. It omits only the
unused logical capability lists when the validated mode is unrestricted;
workspace-only startup retains strict list parsing. This keeps malformed dead
configuration from blocking any registered frontend without weakening the mode gate.

Selected skill copies live under the workspace UUID and actor cache. They do
not link to, prune, or rewrite the shared registry. This preserves the user's
ordinary unrestricted environment and avoids one workspace launch changing
another workspace's frontend state.
Exact configured source loading and symlink rejection keep a logical name from
redirecting rendering to a sibling or later-retargeted tree. Runtime MCP files
and wrappers are short-lived frontend artifacts: frontend switches remove the
other frontend's files, retries remove abandoned temporary files, and durable
renames sync the containing directory.

For machine skill sources, the root-owned first absolute path component is the
trust anchor. Brain canonicalizes that anchor, proves the full source remains
below it, rejects every lower ancestor symlink, then retains the canonical
source path. This narrowly permits platform-owned aliases such as `/var` while
rejecting parent links controlled within the configured tree. For generated
artifacts, the selected UUID cache directory is the trust anchor instead;
recursive removal validates it and each target ancestor without following a
symlink, then fails closed on any mismatch.

## Why we disable alternate scroll (and motion) reporting for the mouse

`EnableMouseCapture` turns on more than we want. We immediately trim it with
a raw `\x1b[?1002l\x1b[?1003l\x1b[?1007l` (see
`tui::disable_mouse_motion_reporting`):

- `1002`/`1003` (button-drag + any-event **motion**) off so ⌘-hover / ⌘-click
  still reach iTerm2's native link / Semantic-History handler; we only need
  button + wheel events.
- `1007` (xterm **alternate scroll**) off because it is the subtle reason the
  wheel appeared dead in the brain shell. On the alternate screen, iTerm2
  (default) and xterm translate the wheel into **arrow keys** instead of mouse
  events. The brain shell opens with the brain panel unfocused, so those
  arrows were forwarded straight into `claude` and *neither* panel scrolled.
  Disabling alternate scroll forces real wheel mouse events, which
  `handle_mouse` routes to whichever panel the cursor is over, independent of
  which panel has keyboard focus. (The `tasks` sibling only seemed unaffected
  because it opens focused on its list panel, where stray arrow keys move the
  selection and look like scrolling.)

Both are best-effort DECRST writes: a terminal that doesn't speak them just
ignores the escape, so there's no teardown to undo.

### Update: the wheel is unreliable in practice, so we lean on `Alt+U`/`Alt+D`

The reasoning above assumed that after trimming to **button + wheel** (plain
`1000` reporting, motion off), iTerm2 would still deliver wheel events to the
app. In practice that assumption does **not** hold on the user's iTerm2: with
motion reporting off, the scroll wheel produces *no* mouse events at all, so
neither panel scrolls with the wheel. The two mouse concerns are effectively
in tension on this terminal:

- **Wheel to the app** appears to require `1002`/`1003` (motion) reporting to
  be *on* — plain `1000` alone does not emit wheel events here.
- **`1002`/`1003` off** is what the original decision chose so ⌘-hover /
  ⌘-click keep reaching iTerm2's native Semantic-History handler.

We deliberately did **not** re-enable motion reporting to chase the wheel:

1. We can't confirm (without an interactive terminal probe) that ⌘-click
   survives motion reporting on the user's exact iTerm2 version, and silently
   breaking ⌘-click would be worse than a dead wheel.
2. Any escape-sequence answer is terminal-specific and fragile; these shells
   should not depend on a particular terminal's wheel semantics.

Instead, **`Alt+U` / `Alt+D` are the supported way to scroll** (half-page up /
down of the focused panel; see [keybindings.md](keybindings.md)). They are
handled as ordinary key events, intercepted before forwarding to the selected
agent, so they work in every terminal, in every panel, even while Claude or
Codex has focus or the search filter is being typed, with **zero** dependency
on mouse reporting. Brain also accepts the macOS Option-produced `U` and `D`
glyphs as equivalent scroll chords, because richer keyboard modes in embedded
frontends can surface those glyphs instead of Alt-modified ASCII. The `1007`
(alternate-scroll) DECRST is still worth keeping: it is cheap, harmless where
unsupported, and keeps the wheel from turning into stray arrow keys for
terminals where the wheel *does* reach the app. The `tasks` and `dif` siblings
make the same call and document it inline in their
`keybindings.md` mouse sections (neither keeps a decisions log).

## Why "Create PDF" is `Ctrl-G` and a contextual, leading palette row

The action only makes sense for a markdown file, so both its palette row and
its shortcut are **gated on a `.md` selection** — the row is absent otherwise,
and `Ctrl-G` is a no-op. It's `Ctrl-G` ("generate"), *not* `Ctrl-M`: `Ctrl-M`
is already "Message brain" (and shares Enter's byte), and shadowing it on the
common case of a highlighted note would be worse than a free letter. The row
**leads** the palette (before "Message brain") when present so opening the
palette on a markdown file lands on it by default — the fast path is
`Ctrl-p` → `Enter`. The confirmation modal fires **only** from the `Ctrl-G`
shortcut, not the palette row: picking a row is already a deliberate
confirmation, whereas a bare keystroke is easy to hit by accident.

## Why we delete any existing PDF before converting

The user's `markdown-to-pdf` never overwrites in non-interactive mode — it
writes a `-vN` variant instead (a safety default for scripted callers). But
"Create PDF" promises a PDF named exactly like the source (`plan.md` →
`plan.pdf`), and we open that exact path afterward. So `create_pdf` removes any
pre-existing same-name PDF first, guaranteeing the converter writes the exact
name and that we open the file we just produced. This is a regenerate action on
a derived artifact, so replacing the previous output is the expected behavior,
not data loss.

## Why "Delete" trashes (not `rm`), defaults to No, and trails the palette

Delete is the one destructive action `brain` performs, so every choice around
it leans safe:

- **Trash, not `rm`.** `move_to_trash` asks Finder to `delete` the item, which
  lands it in the Trash exactly like a user dragging it there — recoverable via
  `Put Back`. A raw `rm` would make a fat-finger unrecoverable, which is the
  wrong default for a note system. We reuse the OS Trash rather than inventing
  our own "deleted" area (mirrors how "Create PDF" reuses the user's converter).
- **Red modal, default No.** Both the `Ctrl-D` shortcut *and* the palette row
  route through the confirmation modal (unlike "Create PDF", whose palette row
  skips it) — there is no non-confirmed path to a delete. The modal is red and
  defaults to **No**, so a stray `Enter` cancels; deleting takes a deliberate
  `y` or a toggle to Yes. (Contrast PDF, a constructive action, which is green
  and defaults to Yes.)
- **Trails the palette.** The "Delete '…'" row is appended **last**, never the
  default-selected top row, so `Ctrl-p` → `Enter` can't delete by reflex. The
  "Create PDF" row, being safe and the likely intent on a note, leads instead.
- **`Ctrl-D`, search-panel only.** Bound in the search panel's key handler, not
  intercepted globally, so it never sends EOF (`Ctrl-D`) to `claude` when the
  brain panel is focused. `Ctrl-R` (refresh) is scoped the same way to avoid
  claude's reverse-search.

## Why the search list auto-refreshes (and `Ctrl-R` exists)

The picker walks the tree once at open. Actions that change the tree from
inside `brain` — creating a PDF, deleting an entry — would otherwise leave a
stale list until the next scope switch. So those actions call `App::refresh`
(re-walk the current `scope`, keep the query via `reload_entries`), and
`Ctrl-R` exposes the same refresh manually for changes made outside `brain`
(a file added in another terminal, an editor save). Refresh keeps the query
where a scope switch (`set_entries`) clears it, because a refresh is "same
view, newer data" rather than "new view".

## Why `markdown-to-pdf` is a discovered, configurable command

`markdown-to-pdf` is often installed as a shell **function** (an autoloaded
wrapper), which a child process can't invoke, so the binary needs a concrete
executable to spawn. Rather than shell out to an interactive `zsh -ic` on every
conversion (slow, sources the whole rc, risks leaking output onto our
`/dev/tty`), `brain` stores the tool's path as an env variable
(`markdown_to_pdf_path`, in brain env — see "Why brain env split off from
brain config" below) and spawns it directly with `<file.md> --out`.

The path is not hardcoded (the repo is public). On first run it is
**auto-discovered** (PATH, then conventional bin dirs, then a one-shot login
shell that resolves an autoloaded function to the script it wraps) and
persisted. A missing or invalid path is a hard, fail-fast error pointing at
`brain env set markdown_to_pdf_path=…`. See `settings/markdown_pdf.rs`.

## Why `linear_workspace` is a slug, not a full URL

The Linear link config is the **workspace slug** (e.g. `acme`), not the whole
`https://linear.app/<slug>/issue/` prefix. The slug is the only part that
varies per user; brain owns the URL shape, so a user configures the minimum and
can't get the surrounding format wrong. `Config::linear_base_url` interpolates
it, and an empty slug simply omits Linear links.

## Why portable config lives inside the brain root (`<brain-root>/.config/`)

Everything Brain persists as portable config, including `config.json`,
`personalization.json`, skill `extensions/`, and `plugins/`, lives in
`<brain-root>/.config/`. The design went
through three positions and this is the resting one:

1. **A/original:** machine-local `config.json` at `~/.config/brain`, but
   personalization *inside* the brain root so it synced with the brain.
2. **Mid-project:** unify *everything* under `~/.config/brain` and sync that dir
   externally (via a dotfiles manager's tracked home tree).
3. **Final (here):** unify everything *inside the brain root*.

Position 2 died on a concrete footgun. A common dotfiles-manager design syncs
`$HOME` paths by symlinking them at a **regenerated mirror** (a build directory
wiped and rebuilt on every sync). A tool that *writes its config at runtime*
(brain does: `config set`, `personalize set`, onboarding, `resync_skills`)
writing through such a symlink lands its bytes in the gitignored mirror, which
is then wiped on the next build — the write is lost and never committed. A
dotfiles-manager-native tool can dodge this by writing the repo *source*
directly, but brain can't: it must stay generic and **never know about any
particular dotfiles repo**.

So instead of routing brain's runtime writes through any dotfiles mirror, we put
its config *inside the brain*. The brain root is already the user's synced,
portable content; brain's own state rides along with it for free (whatever syncs
the brain — sub-project C, Backblaze, etc. — syncs the config), and **the
dotfiles manager has nothing to do with brain config at all**. The repo stays
generic (no tracked `config.json`), and brain still writes only under `$HOME`.

### Historical exception: the legacy root pointer (superseded)

Before schema v2, the brain-root location could not live inside that root, so
Brain read one path from `~/.config/brain-root` and otherwise used `~/brain`.
That pointer was the only machine-local state and was safe for a dotfiles tool
to mirror because Brain never wrote it.

Schema v2 supersedes that historical decision. The sole machine registry
at `$XDG_CONFIG_HOME/brain/env.json` (fallback
`~/.config/brain/env.json`) now owns one structural root per workspace. The old
pointer and `~/brain` remain read-only one-time migration inputs only. New
roots use `brain workspace create` or `brain workspace attach`; free-form
`brain env set` cannot write `root`.

### `markdown_to_pdf_path` and syncing a machine-specific value (historical; superseded)

At the time of this decision, `config.json` synced across machines and
`markdown_to_pdf_path` rode along inside it despite being machine-specific (the
binary sits at a different path per host); the startup gate compensated with a
self-heal (a stored path missing/not-executable on *this* machine triggers
re-discovery and re-persist before failing). **C1 (see "Why brain env split off
from brain config" below) removes the need for that compromise**:
`markdown_to_pdf_path` now lives in brain env, which never syncs, so there is
no synced-but-stale value to heal from in the first place. The startup gate
still re-discovers on an invalid path (a fresh machine that has never run
`brain` there yet has nothing to heal from), but the sync-races-a-machine-local-value
tension this subsection originally described no longer exists.

## Why brain env split off from brain config (C1) — and why it partially reverses "config lives inside the brain root"

Sub-project C (cross-machine sync of `~/brain` via Backblaze B2) makes the
brain directory itself sync across machines. That flips the risk the previous
decision was optimizing for: once the brain dir is what syncs, anything
machine-specific sitting inside `<brain-root>/.config/` — a discovered
`markdown_to_pdf_path`, and especially B2 credentials — would sync too, leaking
secrets and wrong-on-another-host paths onto every machine. So C1 splits
config into two stores by **lifecycle**, not just location:

- **brain env** (`~/.config/brain/env.json`, machine-local, `brain env` CLI) —
  anything that would be *wrong* if copied to another machine: `root`,
  `markdown_to_pdf_path`, `claude_cmd`, `codex_cmd`, and the Backblaze `sync`
  block (bucket, credentials, trigger flags). Lives at a fixed XDG-style path
  **outside** the brain root, so it is structurally exempt from whatever syncs
  the brain directory.
- **brain config** (`<brain-root>/.config/config.json`, `brain config` CLI) —
  everything that's *right* on every machine: `linear_workspace`,
  `daily_triage_name_pattern`, `day_rollover_hour`, `agenda_dir`,
  `calendar_id`, `skills_auto_sync`. It keeps riding the brain-dir sync.

**The rule of thumb:** *wrong-if-synced ⇒ brain env; right-on-every-machine ⇒
brain config.* Personalization (`personalization.json`, `extensions/`,
`plugins/`) is unaffected — it's content *about you*, correct everywhere, so it
stays a third store inside the brain root alongside `config.json`.

This is a **partial reversal** of "Why config lives inside the brain root"
(above), which deliberately unified *everything* — including the
then-machine-specific `markdown_to_pdf_path` — inside the brain root to dodge
the dotfiles-mirror write footgun. That reversal is now correct because C makes
the *opposite* failure mode dominant: a synced brain dir means anything
machine-local placed inside it leaks across every machine on the next sync,
whereas the dotfiles-mirror write footgun the original decision was avoiding is
merely inconvenient (a lost local edit) rather than a wrong path or a leaked
secret landing somewhere it shouldn't.

Splitting off brain env also gives the machine registry a non-circular home for
workspace roots. In schema v2, `root` is structural `WorkspaceRecord` data,
not writable free-form env. The legacy `~/.config/brain-root` pointer remains
a back-compat read and is folded into the first record during migration.

**The residual dotfiles-mirror write footgun, now on `env.json`.** `env.json` is
runtime-mutable (`brain env set`, and the `markdown_to_pdf_path` self-heal), so
the same footgun the original decision dodged for `config.json` now applies to
it: if a dotfiles manager mirror-*symlinks* `env.json` at a regenerated mirror,
a runtime write lands in the mirror and is lost on the next rebuild. Brain does
not solve this — it stays generic and has no dotfiles-manager awareness by
design. The fix, if a user wants `env.json` to persist across machines via a
private dotfiles repo, is **dotfiles-manager-side**: seed/copy the file into
place rather than symlinking it (or re-commit after changes), the way a
dotfiles manager can safely symlink the read-only `~/.config/brain-root`
pointer (safe because brain only ever reads it — `env.json` is not read-only,
so the same trick doesn't apply). See the brain-sync design spec §12 for the
full record.

## C2/§19 — `brain sync`'s rclone transport: env-var creds, `--max-delete` + `--check-access`, bisync over a custom merge

> **Superseded** under protocol 2 by [One rclone daemon per workspace runner](#one-rclone-daemon-per-workspace-runner).

C1 shipped only a parse-only `SyncConfig`; C2 is the first phase that actually
moves bytes. The choices below are the ones a future phase (a triggers/watch
phase, or a conflict-resolve UI) needs to keep, not accidentally "simplify."

**Why rclone remains external instead of bundled.** Rclone is an independently
released cross-platform transport binary, while brain owns the user-facing
workflow and safety/bookkeeping around it. Bundling it would couple brain's
release, signing, and architecture updates to rclone's. The sync command now
checks for rclone before remote work and prints both the Homebrew and official
installer commands when it is absent, making the dependency explicit without
duplicating its distribution pipeline.

**Why credentials are `RCLONE_CONFIG_*` env vars, never a persisted
`rclone.conf`, and never on argv.** The brain-env `sync` block already holds
the B2 key id/app key as plaintext (machine-local, never synced — see the C1
decision above), so `brain sync` doesn't need a *second* secret store; it just
needs to hand rclone the same secret at invocation time. `src/sync/remote.rs`
builds an rclone remote (named `BRAIN`) entirely as env vars
(`RCLONE_CONFIG_BRAIN_TYPE`/`_ACCOUNT`/`_KEY`) passed to the child process,
with the argv carrying only `BRAIN:<bucket>/<path>` — no secret in it. Two
things this avoids: (1) a persisted `~/.config/rclone/rclone.conf` that would
be a second, harder-to-audit copy of the same credential, sitting outside
brain's own config lifecycle; (2) secrets on the process argv, which any other
user on the machine can read via `ps`. Rebuilding the remote from brain env on
every invocation costs nothing (it's a handful of string ops) and keeps the
credential's *only* copy where `brain env`/`brain sync setup` already manage
it.

**Why `rclone crypt` is an optional env-defined layer, not a new sync
surface.** C2 chose private-bucket server-side encryption first because it has
no extra passphrase to escrow or lose. The §19 crypt slice adds the zero-knowledge
option without changing `brain sync`: if `sync.crypt_password` is empty,
`build_remote` returns the existing `BRAIN:<bucket>/<path>` target; if it is
set, the same function defines `BRAINCRYPT` in env vars and returns
`BRAINCRYPT:`. That keeps the transfer, CSV merge, check-access marker, journal,
and trigger code oblivious to the encryption layer. The tradeoff remains
explicitly on the user: brain can store rclone-obscured values in machine-local
env, but it cannot recover encrypted remote data after the original passphrases
are lost.

**Why the portable manifest is a mandatory remote ownership gate.** A bucket
and path are location, not identity. Two selected workspace records can be
misconfigured to point at the same location, and the `RCLONE_TEST` marker only
proves path symmetry. Before any check-marker, bisync, CSV, counter, or portable
mutation, brain therefore compares the selected UUID with the strict remote
`.config/workspace.json` and exposes the remote to mutation code only through a
verified capability. Mismatch and invalid manifests fail closed. A missing
manifest is safe to initialize only when setup proves the remote has no files;
setup first publishes exact manifest bytes under an append-only UUID-named
claim and reads the claim back. A newly staged claim ends that attempt without
touching the canonical path. On retry, setup enumerates and validates all
durable claimants and elects the lowest UUID. Only the winner may publish the canonical manifest, and it
re-probes that path immediately before using immutable-copy defense. This claim
protocol is necessary because the rclone/B2 surface does not expose a portable
compare-and-swap for `.config/workspace.json`; distinct claim names avoid the
original shared last-writer-wins object race. Claims are excluded from ordinary
transfer and remain available for safe setup retry. The canonical bytes are
read back before persisting credentials or writing data. Existing local manifests are never
rewritten, and ordinary transfer excludes the manifest so it cannot replace a
remote owner's identity. A nonempty manifestless remote can be legacy data for
the selected workspace, but absence alone cannot prove ownership. Setup
therefore displays the local canonical name and UUID, configured target, and
observed remote status before requiring a positive interactive confirmation.
Automation must instead repeat the exact selected UUID through
`--adopt-workspace-id`; a generic `--yes` is intentionally insufficient. This
authority applies only to setup. Mismatched, untrusted, or present-but-unreadable
manifests and every ordinary or internal sync path remain hard refusals.
Authorized adoption still publishes and reads back the exact existing local
manifest before credentials, markers, CSVs, counters, or bisync data can be
written.

**Why `--max-delete` shipped first, and why `--check-access` is now enabled.** rclone offers `--check-access`
as a symmetry guard (both sides must show matching `RCLONE_TEST` marker files,
or the run aborts) and `--max-delete` as a blast-radius guard (abort if a run
would delete more than a configured percent of files). C2 shipped only
`--max-delete` because `--check-access` requires brain to create and manage
marker files on both sides; enabling it before that lifecycle existed would
make every run abort. The §19 hardening slice adds that lifecycle in
`src/sync/check_access.rs`: setup/repair write a generic local `RCLONE_TEST`
marker, copy it to the remote root with rclone `copyto`, and then run the
baseline resync. Normal syncs now pass `--check-access --check-filename
RCLONE_TEST`. A missing marker triggers the narrow automatic repair path on a
normal sync: brain recreates the local and remote marker and runs one resync.
An explicit `brain sync repair` remains available for deliberate recovery.

**Why `rclone bisync` and not a from-scratch merge.** The brain root isn't
just markdown notes — it also holds `tasks.csv`/`habits.csv`, which don't
merge line-by-line the way prose does. Rather than write and maintain a
CSV-aware three-way merge, C2 leans on `rclone bisync`, which already
implements correct bidirectional sync semantics: it tracks each side's prior
listing so it can distinguish "changed here" from "deleted there" (the
half of bidirectional sync that's easy to get wrong — naively diffing two
current snapshots can't tell an edit from a delete-then-recreate), and it
ships conflict handling and delete-propagation guards brain would otherwise
have to reinvent. A CSV-specific merge strategy, if ever needed, is a
narrower problem to solve later on top of this transport, not a reason to
avoid it now.

**Why a same-file conflict is "keep both," not "pick a winner and discard."**
`--conflict-resolve` (`newer` for a bare `brain sync`, `path1`/`path2` for
`--push`/`--pull`) decides which copy rclone treats as the winner for *this
run*, but `--conflict-loser pathname` (not the default `num`) tells it to keep
the loser too, under a suffix, rather than delete it. Silently discarding a
same-file edit on a personal knowledge base is worse than a little clutter —
the loser might be the copy the user actually wanted. brain's post-pass then
renames the marker to a human-readable `name (conflict <host> <date>).ext`
(see [data-model.md](data-model.md)) so resolving it later is a normal
file-manager task, not spelunking for `__brainconflict__` files.

**Why `brain sync resolve` deletes on the remote too, even though it runs no
sync.** Keep-both writes the loser on *both* sides, and both conflict-name
patterns are bisync excludes — the excludes are what stop a resolved conflict
from being resurrected on the next run, but they also mean a normal sync can
neither delete the remote object nor bring it down for the user to see. A
local-only resolve therefore looked clean while leaking one orphan object into
the bucket per conflict, forever, visible to no brain command. So resolve owns
both halves: it is still *deletion only* (no bisync, no journal entry, no
`--resync`), just deletion in both places. The two halves are deliberately
independent — a resolve whose local copy is already gone still collects the
remote orphan — because that is the state every conflict resolved before this
lane existed is already in, and the state a second machine leaves behind. The
lane matches losers by *both* naming forms (the remote keeps rclone's raw
marker, since only the local root is ever renamed), lists only the original's
own directory rather than the whole bucket, and uses `deletefile` rather than
`delete` so a bug can never recurse over a directory. A remote that cannot be
listed reports "could not check the remote" instead of the reassuring silence a
clean remote would produce: with a destructive lane, the failure mode that
matters is a false claim of success.

**Why there is no silent auto-resync (partially superseded — see C3 below).**
When bisync aborts (the `--max-delete` guard, or rclone's own "prior listings
missing" guard), C2 deliberately does not retry with `--resync` on its own —
`--resync` makes one side unconditionally overwrite the other's listing, and
blindly doing that after an abort could paper over exactly the kind of change
(a wiped directory, a botched previous run) the guard exists to catch.
Instead the abort is surfaced (`Outcome::Aborted`, with a message pointing at
`brain sync repair`) and the human decides, except for the narrow
`PriorListingMissing` resync and missing check-access-marker repair paths
described below. This mirrors the project's broader pattern of surfacing
rather than auto-healing anything that touches data loss
(contrast the auto-healed
`markdown_to_pdf_path`, which only ever *rediscovers a tool path* — never
anyone's data). **This still holds for `--max-delete`** — a tripped delete
guard always surfaces for a human decision, never auto-retried. C3 narrows
the "no auto-resync" rule to that one case; see below for why
`PriorListingMissing` specifically is safe to auto-retry.

## Brain sync progress, resume, and selective sync (built on C2, pre-C3)

> **Superseded** under protocol 2 by [Nothing in Brain waits for a sync](#nothing-in-brain-waits-for-a-sync).

Built on top of C2 after a real first sync on a 144 GB brain surfaced three
gaps: a long baseline looked like a silent hang, an interrupted sync had no
easy resume path, and there was no way to keep giant non-note files out of
the bucket. (This is the interstitial progress/resume work, not phase C3 —
C3 is the id-keyed CSV semantic merge below.) See the design spec
(`docs/superpowers/specs/2026-07-25-brain-sync-progress-resume.md`) for the
full write-up; the durable decisions are below.

**Why stream rclone's output instead of capturing it.** `Command::output()`
(C2's original approach) buffers everything and blocks until exit — on a
multi-hour first baseline the user sees nothing until it's done, which is
indistinguishable from a hang. `src/sync/run.rs` now inherits stdout for the
child and pipes only stderr (rclone's log/stats stream), reading it
line-by-line on the same thread that spawned the process: each line is
echoed live *and* appended to a capture buffer used for the post-exit parse.
One pipe, drained continuously — no second thread, no deadlock. Paired with
`--stats 10s --stats-one-line` in the bisync argv, this turns a silent block
into a periodic one-line progress readout (files/bytes/%/rate/ETA).

**Why `PriorListingMissing` gets an automatic one-shot resync but
`MaxDelete` still does not.** These are rclone's two abort kinds, and they
carry very different risk profiles. `MaxDelete` means bisync is *about* to
delete more files than the configured guard allows — auto-retrying that
could propagate a real, intentional-looking mass delete without a human ever
seeing it, which is exactly the harm the C2 decision above was written to
prevent. `PriorListingMissing` means the opposite: bisync's own baseline
bookkeeping is incomplete, almost always because a previous `--resync` was
killed mid-run (Ctrl-C, a crash, a dropped connection) before it could
finish writing both sides' listings. Resuming that with another `--resync`
doesn't discard or override anyone's data — it re-establishes the baseline
using whatever state already exists on both sides and uploads only what's
missing, which is the intended recovery path in any case (the *manual* fix
was already "run `brain sync repair`" under C2). Automating just this one,
narrow, low-risk case is what `command::should_auto_resync` encodes (pure:
`dir != Resync && abort == PriorListingMissing`, so it fires once and never
loops on a resync's own abort), paired with `--resilient --recover` in the
bisync argv so rclone itself tolerates a transient interruption without even
reaching the abort path.

**Why brain never journals `clean` for an interrupted or errored run
(the never-miss guarantee).** Auto-resume is only safe if brain never lies
about a run's completeness first. `verify::classify` already only returned
`Clean` on a zero-error, fully-successful rclone exit; C3 leans on that same
invariant as the backbone of the "no file left un-synced" guarantee — an
interrupted run is always `NeedsAttention`/`Aborted`, so either the
auto-resume above or the next plain `brain sync` picks the job back up,
rather than a user trusting a false "done" and never running sync again.

**Why deletions propagating bidirectionally is called out explicitly (not
new behavior, but a promoted guarantee).** `rclone bisync` has mirrored
deletes since C2 — this was never new — but it was only implicit in "bisync
gives us correct bidirectional semantics." Given how consequential a
surprise delete would be for a personal knowledge base, C3 makes it an
explicit, tested guarantee (`create_and_delete_propagate_bidirectionally`)
and documents it as user-facing behavior rather than an incidental property
of the transport, guarded the same way as any other change: `--max-delete`.

**Why selective sync (`exclude`/`max_size`) defaults to off.** The user who
prompted this work had opted, deliberately, to sync everything in `~/brain`
including large media; the fix for *that* case was excluding those specific
paths on that one machine, not changing brain's default behavior for
everyone. `SyncConfig::exclude`/`max_size` default to empty, so an
unconfigured brain keeps syncing everything exactly as C2 shipped it — this
is an available knob, not a behavior change.

## C3 — id-keyed CSV semantic merge for tasks/habits (over keep-both)

> **Superseded** under protocol 2 by [Revisions with a causal order, and the newest edit wins](#revisions-with-a-causal-order-and-the-newest-edit-wins); field registers replace the three-way merge.

**Why id-keyed 3-way merge instead of keep-both, for these two files only.**
Keep-both (the C2 default for every other file) is the right call for prose:
losing an edit on a personal note is worse than a little clutter. But
`tasks.csv`/`habits.csv` are edited constantly and are *structured, row-id-
keyed* data, not prose — the worst fit for whole-file keep-both, which would
turn "I completed a task on my phone while you added one on your laptop" into
a `(conflict …)` copy the user has to manually reconcile by hand, every
time. An id-keyed 3-way merge lets that case (and delete-vs-edit, and
different-field edits) converge automatically instead, so the two CSVs never
produce a conflict copy at all — see the design spec
(`docs/superpowers/specs/2026-07-25-brain-sync-c3-csv-merge.md`) for the full
write-up.

**Why the merge uses each row's `last_touched` column.** Same-field
last-writer-wins needs a per-row modified timestamp, and `tasks.csv` already
had `last_touched` for chronic-ignore detection. C3.3 extended that same
column to `habits.csv` and audited the bundled writers so every task/habit
row mutation stamps the changed row before writing. That gives both CSVs the
same recency semantics without adding a sync-only metadata file.

**Why the lexicographic tiebreak still exists.** A first sync may encounter a
legacy or hand-authored CSV without a usable `last_touched` value. Rather
than abort or let side ordering decide the winner, the merge picks the
lexicographically-greater cell value deterministically and journals it as a
soft conflict. That fallback is for damaged or pre-C3.3 rows; normal task and
habit rows resolve by timestamp.

**Why convergence and idempotency are load-bearing properties, not nice-to-
haves.** Two machines must reach the *same* merged file regardless of which
one is "ours" and which is "theirs" in a given run (convergence) — otherwise
each sync could re-diverge the two sides instead of settling them. And
merging an already-merged table with itself must be a no-op (idempotency) —
otherwise a sync with nothing new to reconcile could still perturb the file,
churning it forever. Both are asserted directly as unit tests in
`csv_merge` (`convergence_swapping_ours_and_theirs_is_byte_identical`,
`idempotency_merging_a_merged_table_with_itself_is_a_no_op`), because the
whole scheme's safety — no silent divergence, no human ever needing to
adjudicate a task-CSV conflict — depends on the merge being a genuine
mathematical convergence, not just "usually agrees."

**Why immutable UUID wins over mutable display ID.** Two machines can allocate
the same `T###` or `H###` independently, so display identity cannot safely be
the permanent row key after schema migration. UUID-distinct rows both survive.
For a contested label, the lexicographically smaller UUID retains it; loser
UUIDs are sorted and assigned above the maximum number visible in base, local,
or remote. This side-independent rule makes mirror-order merges byte-identical.

**Why habit occurrences dedup by `(task_name, due_date)` instead of staying
UUID-distinct.** The rule directly above — UUID-distinct rows both survive —
is correct for genuinely independent rows, but a recurring habit's next
occurrence breaks that assumption: it's a *new* row (a fresh `task_uuid`,
minted by `spawn_next_occurrence`/`reconcile_enabled`) representing something
that isn't actually new — the next date of the same recurring commitment. If
that occurrence gets spawned on two machines before they sync (complete the
same habit on your phone and your laptop before either syncs, say), the two
spawns are UUID-distinct by construction, so the id-keyed merge has no way to
recognize them as the same occurrence and both survive as ordinary "added"
rows. That produced real duplicate habit rows in practice. Two options were
considered: (a) prevent the race at spawn time (e.g. a deterministic UUID
derived from `task_name` + `due_date`, so both machines would mint the *same*
UUID and the id-keyed merge would collapse them for free), or (b) detect and
collapse the duplicate after the fact. (a) was rejected: it would change the
UUID scheme's meaning everywhere else (every other row's UUID is opaque
identity, never derived from mutable content) for a benefit narrow to one
race window, and a content-derived UUID stops being stable the moment
`task_name` is edited. (b) — a dedup pass keyed on `(task_name, due_date)`,
scoped to habit-shaped tables only, running after the row union and before
display-ID reconciliation — fixes the actual failure mode without touching
UUID semantics anywhere else. Folding duplicates through the existing
`field_merge` rules (completion wins first, then last-touched) rather than
picking one wholesale means a `done` duplicate is never silently discarded in
favor of a `not_started` one, whichever side produced which. The survivor's
UUID is the lexicographically smallest in the group — the same
side-independent tiebreak used for display-ID collisions above — so this
stays convergent and idempotent by construction: a table with no duplicate
occurrences, or an already-deduped one, is unaffected.

**Why relationships resolve before display reconciliation.** A remote child's
`blocked_by=T10` means the remote `T10`, not whichever UUID later wins that
label globally. Each side therefore resolves `blocked_by` labels and bounded
task IDs in free-text `see_also` to UUIDs before row merge, then emits final
display IDs afterward. The `see_also` scanner skips `http(s)` URL spans and
preserves every separator and non-reference character, including longer IDs
that only contain the changed label. A missing target emits its original display label, never an
internal UUID marker. Project metadata reverse
links are regenerated from the authoritative CSV `project` column for the same
reason. All metadata rewrites are parsed and staged before local publication,
so one malformed project cannot partially rewrite unrelated projects.

**Why schema-v2 validation is one whole-operation preflight.** Validating or
publishing one CSV at a time could update tasks before discovering that habits
is incompatible. Brain validates the manifest and all six base/local/remote
tables first, then stages all project metadata. Any failure therefore leaves
both CSVs, both baselines, metadata, remotes, and counters unchanged. Current
identity requires `task_uuid`, `task_id`, `assigned_to`, and `system_key`;
`last_touched` improves conflict resolution but is not identity.

**Why canonical publication retains task-store ownership.** A project edit
rewrites the complete metadata document, including its task array. File bisync
also reads and writes those documents before the CSV lane starts. Locking only
CSV merge would therefore allow either writer to observe or reintroduce a
half-installed removal. Native writers recover under ownership before reading;
sync takes its sync lock first and keeps task ownership through both lanes and
the final upload. Owned internal entry points avoid reacquiring the same lock.
This changes coordination, not reconciliation: a local deletion beats an
unchanged remote row, while an edited remote row survives with a soft conflict.
Project task arrays follow the surviving merged rows in both cases.

**Why schema-v2 unknown columns are opt-in.** Silently accepting a column Brain
does not understand can preserve bytes while breaking relationship or identity
semantics. Current tables require the known identity columns. A manifest may
explicitly set `forward_compatible_columns: true` when byte preservation is
safe; otherwise unknown columns refuse before any CSV or baseline write.

**Why `brain check` reports CSV row deltas instead of simulating the full
merge.** `check` is a read-only "what would move?" report, and its value is
fast, low-risk visibility before running `brain sync`. For the task CSV lane,
that means comparing each side to the cached baseline and reporting added,
changed, and deleted rows. Running the full merge in check output would expose
merge adjudication details without committing the merged state anywhere, which
could confuse the contract: `brain sync` is still the only command that applies
last-writer-wins, writes both sides, and refreshes the baseline. Row deltas are
enough to prevent the old blind spot where task/habit edits were invisible to
`brain check`.

**Why `brain check` treats CSV pull rows as baseline diffs, not provenance.**
The CSV lane has no per-machine author field; its source of truth for "what
changed" is this machine's cached last-synced baseline. That means a pull row
in `brain check` literally means "the remote CSV differs from this machine's
baseline", not "another machine definitely made this change." To keep first-run
and repaired-baseline cases from looking absurd, `check` has a small read-only
heuristic when the baseline is missing: if local and remote CSVs are identical,
it reports no CSV movement; if both are non-empty and differ, it treats the
remote CSV as a provisional snapshot for local deltas. The real sync still does
the full id-keyed 3-way merge and refreshes the baseline; this heuristic only
makes the preview less misleading.

## C4: live-shell auto-sync (`notify`, periodic pulls, freshness gates, and the sync lock)

> **Superseded** under protocol 2 by [Nothing in Brain waits for a sync](#nothing-in-brain-waits-for-a-sync); the triggers are requests to the runner.

C4 makes sync automatic. The durable choices below are the ones a later phase
(such as a standalone daemon) should keep rather than "simplify."

**Why the watcher is an in-process shell thread, not a daemon.** The parent sync
spec frames C4 as "TUI lifecycle hooks + debounce": the watcher's lifetime is the
shell's lifetime. A standalone always-on daemon would mean a whole second
lifecycle to build and own (spawn, a PID/port record, `status`/`kill`,
stale-record reaping), i.e. the `src/server/` machinery duplicated for sync,
which isn't worth it when the persistent shell is the default `brain` invocation
and is almost always open. Folding the watcher into the brain HTTP server instead was
also rejected: it would couple sync to the `/habits` server being up (it can be
killed independently) and mix two unrelated concerns in one daemon. The accepted
tradeoff is no live sync while *no* shell is open. The next startup pull and
manual `brain sync` cover that gap.

**Why there is a fixed five-minute pull but no exit sync.** Field use showed
that startup and receiver freshness alone leave a long-running main TUI stale
after another machine publishes a change. Each configured live shell therefore
starts a fixed five-minute pull timer. It is intentionally not another config
knob: the invariant is that an open Brain converges promptly. The detached
runner and UUID lock make duplicate timers cheap to coalesce. Exit sync remains
redundant once local writes and receiver completions push, and it complicates
shutdown. The receiver's two-hour value remains a message-time freshness
threshold, not its polling interval.

**Why receiver completion pushes explicitly.** The filesystem watcher is the
general local-write safety net, but receiver work has a precise durable
completion boundary. Launching a push there prevents an agent-created task from
waiting for watcher delivery and still uses the same detached runner and lock.
The common receiver prompt also disambiguates task-capture wording from a
request to perform the task immediately.

**Why the receiver prompt forbids link shorteners.** A receiver reply is
composed freely by the agent and handed to the provider verbatim as the message
body; brain neither rewrites nor inspects its links on the way out. SMS carriers
block public URL shorteners outright, and an A2P campaign that declares embedded
links is audited against what it actually sends, so one shortened link copied
out of a web result can suspend a whole campaign. Stating the rule once in the
shared launch prompt puts the constraint where the text is written, costs a
single line of the prompt budget, and needs no outbound filter that would have
to guess which hosts are shorteners. It applies to both channels because a
shortened link is just as opaque to an email recipient.

**Why read-only check compares size and checksum.** Filesystem and remote mtimes
can drift even when bytes are identical, which made `brain check` report
phantom changes such as task metadata. Its dry run adds
`--compare size,checksum`, which ignores timestamp-only drift while still
detecting same-size content changes. Real sync retains rclone's default
mtime-aware comparison because its newer-side conflict resolution needs that
ordering signal.

**Why `notify`, with a macOS polling fallback.** `notify` provides one watcher
boundary across platforms. Linux uses its recommended native backend. In the
real-filesystem integration test, macOS FSEvents silently delivered no event
for valid changes, so macOS uses notify's one-second `PollWatcher` instead of
pretending an unreliable native watcher is active. We still keep the
three-second burst debounce in our own tested pure `Debouncer`, and depend on
neither `notify-debouncer-full` nor `notify-debouncer-mini`. A standalone
Watchman service would add installation and lifecycle management without
improving the behavior Brain needs while its persistent shell is open.

**Why watcher pushes are one-way and non-deleting.** A watcher-triggered
`bisync` can download unrelated remote changes and write merged CSVs locally,
which violates the downstream trigger policy and re-arms the watcher. Automatic
push therefore uses `rclone copy --update`: it uploads additions and edits,
never downloads, and never deletes remote-only paths. Task CSV and counter
passes may read remote state to preserve remote rows/maximum counters in the
upload, but do not write it locally or advance the downstream baseline.
Deletions reconcile at the next explicit bidirectional or pull-biased sync.

**Why triggers skip rather than queue (coalescing).** Triggers are frequent and
idempotent, so when a sync is already running the in-flight run (or the next
debounce fire) will pick up whatever changed; queuing would just stack redundant
rclone runs. So `try_acquire` is non-blocking and a caller that can't take the
lock simply skips. The watcher's `Debouncer` re-arms after a skip, so pending
changes aren't stranded. One-way watcher pushes write no local files, so they
cannot create a feedback loop.

**Why the advisory sync lock is keyed by workspace UUID.** Concurrent triggers
are the norm: shell start + the watcher + a second shell + a manual sync can all
target the same workspace, and two `rclone bisync` runs for that workspace must
not overlap. A generation-tagged owner file at
`<workspace-cache>/sync/sync.lock` is prepared and synced before an atomic
same-directory hard-link publishes it, then reaped when stale (owner PID no longer alive
via `kill -0` or heartbeat mtime older than the stale cap), gives "one sync at a
time per workspace" cheaply, while allowing two different workspace UUIDs to
sync concurrently. The heartbeat is the minimal
extra mechanism needed to avoid the SIGKILL + PID-recycle wedge: a real long
sync keeps refreshing the lockfile mtime, but a stale lock left behind by a dead
process stops refreshing and becomes reapable even if the old PID number later
belongs to an unrelated live process. Stale takeover first advisory-locks the
observed inode and rechecks its generation, so competing reapers cannot unlink
a successor. Crucially the lock wraps **all** sync entry
points, including the manual command path in `src/command/sync.rs`, setup's
identity/credential/baseline stages, and the migration schema transition. This closes a latent
C2/C3 race that existed before C4: two concurrent manual `brain sync`
invocations could previously collide, and now the second cleanly skips. Manual
sync deliberately skips-with-a-message rather than blocking; a short
blocking-wait for the human path is a noted possible refinement, not shipped.

The UUID boundary applies to the complete sync runtime, not only the advisory
lock. Journal and current-state reads, the follower log, rclone's workdir, and
semantic CSV baselines all derive from the same selected `WorkspacePaths`.
Keeping one path authority prevents a default-workspace change or convenience
HOME lookup from redirecting observation or transport state across workspaces.

## C5 — structured conflict list + brain-side deleter for agent-driven resolution

> **Superseded** under protocol 2 by [Sync conflicts: newest wins, the loser is restorable, no conflict files](#sync-conflicts-newest-wins-the-loser-is-restorable-no-conflict-files).

C4 made syncing itself automatic; C5 closes the remaining manual step —
resolving a keep-both conflict — for an agent rather than only a human at the
terminal.

**Why a distinct `/second-brain cloud-sync`, not overloading `/second-brain
sync`.** *(Superseded by the "sync" ↔ "reindex" rename below — kept for the
historical reasoning.)* At the time, `/second-brain sync` already meant
something: rebuild the derived lookup CSVs
(`projects-lookup.csv`/`zotero-lookup.csv`) from `.METADATA.json`. Routing
"sync my brain across machines" through that same name would silently
repurpose an existing, muscle-memory trigger phrase and make either request
ambiguous. A new, more specific name (`/second-brain cloud-sync`) kept both
intact and let the skill ask a clarifying question on genuinely ambiguous
phrasing instead of guessing which one the user meant.

**Why a structured list (`conflicts --json`) plus a brain-side deleter
(`resolve`), not pure prose.** An agent resolving conflicts needs to know,
unambiguously, which files are copies of which original, and needs a safe way
to remove them once merged — parsing the themed human list or hand-rolling
`rm` on the wrong file would risk deleting a canonical file or leaving a
half-merged group. `brain sync conflicts --json` gives an agent a stable,
tested schema (`ConflictGroup`/`ParsedCopy`, rendered by the pure
`conflicts_json`); `brain sync resolve <original>` gives it a single
brain-owned operation that only ever deletes files it can prove are conflict
copies of that original (via `copies_for_original`), never the original
itself.

**Why `resolve` refuses when the canonical is missing.** A mistyped or
already-deleted original with copies still on disk is exactly the case where
blindly deleting "the copies" is most dangerous — if the canonical is gone,
one of those copies may be the only surviving version. `resolve_decision`
special-cases this as `CanonicalMissing` and refuses outright (in preference
over silently treating it as `NoCopies`), forcing a merge into the canonical
first.

**Why `resolve` is a pure local delete with no sync of its own.** Folding a
push into `resolve` would mean every one of N originals in a batch triggers
its own `rclone bisync`, and would make the command's success depend on
network/lock state that has nothing to do with "did the delete happen."
Keeping `resolve` fs-only (no rclone, no journal entry) makes it fast,
deterministic, and easy to test hermetically; the `/second-brain
resolve-conflicts` skill runs exactly one ordinary `brain sync` after
resolving every group, so the deletions still propagate.

**Why C5 only resolves prose keep-both copies, not CSV soft-conflicts.** The
two shapes aren't the same problem: `tasks.csv`/`habits.csv` already merge
automatically (C3's id-keyed 3-way merge), and a leftover disagreement there
is a same-field tiebreak, not a file an agent could "merge and delete" —
it's already resolved, just noted. Scoping `conflicts --json` and `resolve`
to the friendly `(conflict …)` file copies keeps both surfaces simple; a CSV
soft-conflict stays visible only in the sync journal's `csv:` note (see C3
above), which is the right audience for it.

## Why `Ctrl-N` sends `/new` instead of being forwarded to the agent

Starting a fresh conversation is a frequent gesture, and typing `/new` by hand
each time is friction. `Ctrl-N` is intercepted before the brain-panel key
forwarding (like `Alt+U`/`Alt+D`) and calls the selected controller's
`start_new_session`, so it works
from either panel without first focusing the brain panel. We only intercept it
**while the panel is open** — there's nothing to send to otherwise — which
conveniently leaves `Ctrl-N`'s search meaning (move-down) intact when the panel
is closed and search is full-width. A brand-new `--session-id` isn't used
because `/new` is what makes Claude rotate its own id, which the authorized
SessionStart lineage then records as the session to resume next time (the same
path `/new`-typed-by-hand already takes). The frontend adapter owns the complete
new-session input sequence, so App contains no agent-kind key switch.

Injected work for an already active turn still needs a small timing gap between
text and the final queue action: frontends can coalesce a byte burst ending in
a submit key into one paste. `AgentController::queue_after_active_turn` encodes
a paced `InputSequence` (bracketed paste followed after `PASTE_SETTLE` by the
frontend's semantic queue key: `Enter` on Claude, `Tab` on Codex,
`Alt+Enter` on pi), and `PtyPane`'s dedicated writer thread owns the settle
delay so the TUI event loop never blocks on it. Shutdown cancels pending
controller input, so a closed panel cannot receive a late submit.

## Why queued Main follow-ups wait on `lifecycle/ready` (with a first-turn-ready exemption)

When a user triggers a Main prompt while Main is still `Starting` or right
after a prompted cold launch attaches, writing straight into the newly spawned
PTY races frontend raw-mode TUI initialization and drops keystrokes before the
composer is listening. `App::drain_main_requests()` therefore gates queued
`MainRequestQueue` payloads on explicit per-generation `MainReadiness` backed
by `lifecycle/ready`:

- **Pre-turn-ready launches (Claude and pi):** these publish
  `lifecycle/ready` during startup without needing a first prompt, so every
  queued payload waits until `poll_pending_launches()` verifies the `0600`
  `lifecycle/ready` marker and drains the queue immediately in FIFO order.
- **First-turn-ready launches (Codex `0.178.0`):** these emit their first
  `SessionStart` (`lifecycle/ready`) only once their first thread/turn begins. On a promptless launch, gating request #1 on
  `lifecycle/ready` would deadlock forever, and arming the 90 s timeout at
  spawn would falsely fail an idle promptless tab. Brain therefore defers the
  90 s timeout until the first turn begins (`ReadinessTracker::new_deferred`),
  allows only request #1 before `lifecycle/ready`, and re-checks
  `should_wait_for_main_readiness()` at the top of every iteration of the drain
  loop so follow-ups #2+ wait for verified `lifecycle/ready`.
- **Fail-closed on readiness loss or uncertainty:** on `ReadinessState::TimedOut`
  or `ReadinessState::ExitedBeforeReady`, Brain records `MainReadiness::Failed`
  for that exact generation, discards all unsent queued requests with a visible
  count flash, surfaces the typed `AbsentEvent` remedy (or settles once with
  `close_exited_brain_panel()` on a concrete early exit), and refuses later
  ticks from draining into the unready generation. Each request is popped from
  the queue before crossing `queue_after_active_turn`; any transport error
  marks `Submission::Uncertain`, discards remaining queued requests, emits
  `DELIVERY_UNCERTAIN`, and never logs prompt content.

Codex's `Tab` was verified against its own source at the installed version
(`rust-v0.154.0`, `codex-rs/tui/src/bottom_pane/chat_composer.rs`) rather than
taken from its key hints. The composer declares the two roles separately,
`submit_keys: Enter` and `queue_keys: Tab`, and its handler resolves the queue
key to `handle_submission(is_task_running || queue_submissions)`: Tab submits
immediately when Codex is idle and queues when a task is running. That is the
behavior Brain wants from one key, because an injected prompt usually arrives at
an idle panel. The one gap is a composer holding a `!` bang shell command while
idle, where the queue key is not accepted; Brain's generated prompts are never
shell commands. Codex also suppresses a submit that lands within 120ms of a
paste burst (`PASTE_ENTER_SUPPRESS_WINDOW`), which Brain's 400ms paced write
clears with room to spare.

## Why personalization is just another brain config (in the brain root)

Personalization (name, role, who you work for, tag styles, namespaces) is
content *about you* that should be identical on every machine. It is stored beside
`config.json` in the brain config dir (`<brain-root>/.config/personalization.json`,
`settings::config_dir()`) — just another brain config, riding along when the
brain dir syncs. See the config-location decision above for why everything brain
persists lives inside the brain root (and the `root`-pointer exception).

## Why tag styles (and identity) are personalization, not hardcoded

The public repo must carry no personal taxonomy. The task renderer's tag →
emoji+label map used to be a hardcoded `match` full of one user's tags
(`ceo`, `aa`, `mit`, …). Now the binary ships only a tiny universal default set
(`mit`, `personal`, `work`) with a raw-name fallback, and every other tag is a
user override in `tag_styles`. Same for identity: a skill's generic *rule*
("act as a personal assistant") stays in the skill; the personalized *who* it
serves ("a CEO at Avandar") is personalization the skill looks up. This is the
hybrid model — identity is a runtime lookup (`brain personalize show`), so it
changes instantly without a rebuild, while structural per-user variation is left
to the skill render pipeline.

## Why mutations call `resync_skills()` (historical seam, now active)

Any `config set` / `personalize set` / onboarding change should keep the
installed skills consistent with the user's values, so every mutation path
calls one `skills::resync_skills()` hook. That hook began as the rollout seam;
it now runs the deterministic render/install pipeline. It remains best effort:
a `config set` succeeds even if rendering fails, while the unchanged version
stamp lets a later invocation retry.

## Why the renderer resolves tags via a process cache, not threaded state

`type_label` is on a hot render path with two call sites whose callers fan out
widely. Rather than thread `&TagStyles` through every render signature, the
user's styles load once into a process cell (`personalization::runtime`) at
startup. The *decision* logic (`TagStyles::label`) stays a pure, unit-tested
function; the cell is only the data supply. Until it is initialized (i.e. in
unit tests) it falls back to the generic defaults, so tests never see the dev
machine's personalization and stay hermetic. The running TUI reads styles at
startup; changing personalization takes effect on the next launch.

## Why bundled skills are embedded in the binary (`include_dir`)

brain is meant to be cloned and used by anyone, and its skills must be available
to every supported agent frontend opened in the selected brain root. Embedding
the `skills/` dir into the
binary with `include_dir` makes it self-contained: `brain skills sync` writes the
skills out wherever they're needed, so a user who `cargo install`s brain (or
moves the binary) still gets them. `include_str!` can't carry a skill's multiple
files (SKILL.md + scripts), which is why the one dependency is justified.

## Why bundled skills are project-scoped

`brain skills sync` writes rendered skills directly to
`<brain-root>/.agents/skills/<name>`, then links each project frontend's
`.claude/skills` and `.codex/skills` entry to that copy.
Brain no longer writes `~/.agents/skills`, `~/.claude/skills`, `~/.codex/skills`,
or any other machine-global frontend registry. This keeps skills aligned with
the selected workspace and prevents one brain workspace from changing another
project's agent behavior. The link targets are a pure function
(`layout::link_ops`), unit-tested; the filesystem shell (`install`) stays thin.
The sync also discovers valid user-authored skill directories already under
`.agents/skills` and links them without rewriting their contents. A new-version
migration pass renders the embedded core set into every registered workspace,
detecting legacy global locations for observability while leaving those old
files untouched. Mandatory machine migration now owns the all-workspace pass;
selected bootstrap and TUI do not repeat it.

## Why skill auto-sync had a rollout gate (historical; default now on)

During sub-projects B1 through B3, `resync_skills()` was gated off because the
live registry still had another owner and the render/install pipeline was not
ready. The B4 cutover completed that ownership transition and activated the
same seam.

`skills_auto_sync` defaults to `true` for config/persona mutation refreshes.
Mandatory bundled compatibility repair remains enabled when it is `false`.

## Why managed-skill compatibility uses per-workspace receipts

A version string alone cannot detect deleted generated files, altered links, or
a failed final success stamp. Each UUID-scoped state DB therefore stores the
binary version, mandatory compatibility revision and committed manifest digest
as one receipt. The installer owns publication, recovery and fallible stamping
under one lock; the coordinator reuses that boundary and its ownership planner.
Explicit sync also checks source changes at equal versions. Routine mutations
remain optional, and the configured preference is never silently rewritten.
Compatibility refresh is mandatory before every non-help/version dispatch,
including saved-operation status. It is deferred, not failed, when an active
sync or skill update holds the workspace past the bounded wait: the
change-triggered sync watcher makes that contention routine, the active sync
reconciles what it receives, and failing every command started mid-sync with an
ownership hint misdirected users toward a problem that did not exist. User-owned extension/plugin sources feed the
renderer; generated managed trees are outputs. Repair changes those outputs
through the ownership transaction, never the customization sources. A supported
installer downgrade must render with the actual target binary because newer
instructions can name commands that the older executable cannot parse.

All-workspace repair reads canonical registry entries once, validates portable
identity, and attempts every available root. Missing roots remain pending without
creation. There is no machine-wide done marker that could hide a remounted root.
Supported legacy registry schemas are normalized only in memory. Global skill
registries and customization sources remain outside the write boundary.

Explicit all-workspace repair has a narrow startup exception: it retains an
earlier mandatory migration error and completes the independent requested skill
report. It still runs mandatory startup once, keeps the failed machine stamp
unchanged, and exits nonzero. Ordinary commands and installer migrations retain
fail-fast behavior. One invocation-owned attempt slot stores successful and
failed results before they can propagate, so the managed-skills migration callback shares the exact explicit-source request without a duplicate repair. A startup
hook error is reported separately from successful skill installation; JSON is
one aggregate even with verbose logging or logger initialization failure.

Strict managed-skill identity validation also needs an ordering boundary for
explicit setup. Repair/Create/Attach use their existing prepared registry
transactions, and explicit workspace migration uses its complete existing
coordinator. One invocation-owned callback consumes that work immediately
before managed compatibility, or completes the omitted-entry path before
stamping. This avoids a repair deadlock without relaxing identity or retrying
failed startup. Earlier errors prevent preparation; later errors report local
completion separately from failed overall startup. The independent aggregate
semantics of explicit all-workspace skills repair remain unchanged.

## Why extensions inject at named hooks (not append-only, not runtime lookup)

A user must be able to personalize a bundled skill without forking it — and
sometimes that means running something *at the start* of the skill (Pablo's
`triage` calls email-triage first), which a trailing "append" can't express and a
pure runtime lookup can't order reliably. So base skills declare named markers
(`<!-- brain:ext hook -->`) and the extension file supplies content per hook,
substituted in place. Content with no matching marker still lands in a trailing
"Personal extensions" section, so nothing the user wrote is silently dropped. A
skill with no extension renders unchanged (markers are stripped).

## Why optional agenda content is caller-supplied at a generic hook

The bundled todo workflow must remain useful with no personal extension and
must not encode a particular inbox, service, or staging layout. It therefore
declares `todo:agenda-after-build` as a no-op-by-default hook. An installed
extension may invoke the generic optional-content helper, but the caller must
provide the agenda and content paths explicitly. Core performs no source
discovery and attaches no provider-specific meaning to that content.

## Why extensions render a new built copy, never the repo/plugin source

The repo must stay 100% generic and a plugin is the user's own artifact; neither
should be mutated by personalization. So injection happens only when writing the
*built* copy that registered frontends read (`render` → `install`), leaving the source
pristine. This is the structural half of the A hybrid model (identity stays a
runtime lookup; behavior changes are rendered), and it keeps `git status` on the
repo clean no matter how heavily a user personalizes.

## Why the bundled `triage` skill drops email/Linear/Notion into extension hooks

Migrating `triage` (B3) forced a line between generic triage logic and one
person's tool stack. The rule we settled on: a *generic workflow* stays in the
core skill (past-due grouping, at-risk scan, chronic-ignore sweep, the
scratch-inbox sweep, the monthly backlog review, the AskUserQuestion protocol);
an *identity fact* becomes a runtime `brain personalize show` lookup ("busy CEO"
→ role/works_for); and a *specific external tool or private URL* moves to the
user's extension. So the whole email-triage-first pass, the Superhuman
reply-reconcile, the Linear reconcile/mirror-in/grooming pass (it hardcodes an
owner email — which personalization has no field for — plus an `AVA-###` prefix
and a dependency on a personal Linear skill), and the private Notion In-Basket
URL all live in Pablo's `triage` extension, not the repo. The core declares seven hooks
(`triage:daily-open`, `triage:daily-subagents`, `triage:daily-linear`,
`triage:daily-merge`, `triage:daily-required-outputs`, `triage:weekly-inboxes`,
`triage:weekly-linear`) at the exact points those passes ran, so the rendered
copy reproduces the original flow byte-for-behavior while the repo stays generic.
The `daily-subagents` / `daily-merge` pair is the generic seam for running an
extension's work (e.g. the email pass) **in parallel** with daily triage instead
of serially before it: the core launches registered sub-agents at the start, and
requires all of them to finish and merge their output into the run's output
before Step 9.

**Gating the tab-close on the run's declared outputs (extension-agnostic).**
The daily-triage tab used to close the instant the run POSTed its
one-time token, and in practice the model fired that POST as soon as the *task*
passes finished — before an extension's printable/PDF was baked — so the tab
died mid-bake and the output never landed. The tempting fix (have the code wait
for the PDF) is exactly wrong here: the agenda, the markdown, and `~/Downloads`
are all a *user extension's* concern (`triage:daily-merge`), and the core skill +
`skill_session/signal/` must assume **nothing** about whether any such extension
exists or what files it writes. So the fix is a generic contract: the completion
POST carries a `require` list of output paths *the run itself declared* (an
extension supplies them at `triage:daily-required-outputs`; core supplies none),
and `App::tick_skill_sessions` holds the signal and refuses to close until every
listed path exists (`skill_session::signal::ready_to_close`, pure). An empty list —
the no-extension / fork case — closes immediately, identical to the old
behavior. This is the reference case for the extension-agnostic rule now written
into [AGENTS.md](../AGENTS.md): skill-related code and core skill text may assume
a hook *might* carry extension content, never what it contains, and every
generic mechanism must no-op when no extension contributes.
Keeping personal tokens out of a bundled skill is a **review step, not an
automated test** — see "Why there is no automated personal-data guard test"
below.

Cross-skill script calls (todo's `find_chronic_ignored.py`, …) use the selected
workspace path `$BRAIN_ROOT/.agents/skills/todo/scripts/<name>.py`. This keeps
the bundled skills frontend-agnostic while ensuring each brain root carries its
own complete skill set.

## Why second-brain split into a lean core + a `/contacts` skill + a `zotero-sync` plugin

The original `second-brain` skill was 1200+ lines that fused three concerns:
generic PARA knowledge management, a full Zotero reference-manager integration,
and a local contacts book. Migrating it (B3) separated them along ownership
lines:

- **Core `second-brain`** keeps only generic PARA (buckets, decision flow,
  naming, IPs, project lifecycle, add-resource, extract-IP, sync, CSV tooling).
  The "how to summarize" step delegates to `/article-summarizer`; Zotero-specific
  commands are gone.
- **`/contacts`** is now its **own bundled skill** (generic CSV book +
  `contacts.py`), so it loads only when the user actually asks about a person —
  second-brain just points at it. Its Notion "Our People" fallback is a personal
  extension (`contacts:fallback`).
- **`zotero-sync`** is a personal *plugin* (not bundled): every Zotero command,
  the richer additions table, reading-state retrieval, and the `zotero-*.md`
  references. It builds on core second-brain + `/article-summarizer`.

**Namespaces became runtime config, not an extension hook.** An earlier plan put
the user's project namespaces (`work`/`personal`/…) behind a `second-brain`
extension hook, but namespaces (and the task-tag set) are better modeled as
first-class personalization surfaced in onboarding and editable via
`brain config set namespaces|tags`. So core second-brain reads the configured set
at runtime (`brain personalize show`) with generic example namespaces in the
prose, and declares no namespaces hook — only `company-context` (load a company
profile note) and `reference-manager` (hand off to a reference-manager plugin).

## Why the `todo` migration split off Linear + a whole personal scheduling layer

`todo` was the largest, most-entangled skill (1880 lines) and carried *two*
deeply-woven personal subsystems on top of the generic task core. The split:

- **Generic core** keeps the task system (schema, commands, agenda ordering,
  habits, chunked tasks, backlog, sync), including the `linear_issue` column as
  **inert external-issue-link plumbing** (kept named `linear_issue` so the live
  tasks.csv + `set_linear_issue.py`/`list_linked_tasks.py` scripts don't churn)
  — but nothing in core contacts an external service.
- **Linear → a `linear-sync` plugin** (not a single-file extension, because its
  `linear-link.md` playbook is a reference file — same reasoning as
  `zotero-sync`). Core exposes a `todo:linear` hook + a `todo:linear-backlog`
  hook; the personal `todo` extension fills them by pointing at `/linear-sync`.
  The `triage` extension's `linear-link.md` refs were repointed to the plugin.
- **The agenda's personal scheduling layer** — Google-Calendar busy-block pull,
  the work-hours cutoff + late-work streak, and Pablo's specific daily anchors
  (plus his work-vs-personal `task_type` taxonomy) — moved to `todo:calendar`,
  `todo:cutoff`, and `todo:anchors` hooks. Core agenda is calendar-optional and
  anchor-agnostic: it orders tasks/habits and writes the PDF, pulling busy
  blocks only if `calendar_id` is set and applying a partition/cutoff only if an
  extension defines one.
- Two config vars back this: `agenda_dir` (default `~/Downloads`, so the PDF
  destination isn't hardcoded) and `calendar_id` (empty = no calendar
  integration). Scripts read `BRAIN_AGENDA_DIR`/`MARKDOWN_TO_PDF` from the env
  with sane fallbacks instead of a hardcoded path into a personal tool install.

## Why there is no automated personal-data guard test

An earlier `bundled_skills_carry_no_personal_data` unit test asserted that no
bundled skill contained any of a hardcoded list of personal tokens — the
maintainer's email addresses, employer name, a private Notion block id, personal
handles, home-dir paths. It was **deleted**, because the test defeated its own
purpose: to check that personal data never lands in this public repo, it
committed that exact personal data into this public repo, in a file every
cloner reads. A grep for the very strings it was protecting would have found
them in the guard itself.

It was also structurally weak. A fixed substring list only ever catches the
tokens someone already thought to add, and it can't catch personal-but-not-
identifying content at all (it would never have flagged "Walk Luna"), so it
bought a false sense of coverage on top of the leak.

**The rule stands; only the enforcement moved.** Keeping personal identity,
private paths, and private URLs out of `skills/` is a review obligation on
whoever (human or agent) touches a bundled skill — read the diff and check it,
the way you check anything else that can't be mechanically verified. If we ever
want automation here, it must live outside the repo (a local pre-commit hook or
a private CI secret list), never as committed test data.

## Why no comments-by-default and no decision log in code

Per the user's house style, new code gets a comment only when the *why* is
non-obvious; the function name + these docs carry the *what*. This repo is
not under git, so there's no PR review, no `.difit/` log, and no changelog
file — `docs/` is the durable record.

## B4 — historical shared-registry cutover (superseded)

The B1–B3 pipeline was proven only in a sandbox; B4 was the phase that was
allowed to touch the live agent registry. The cutover flipped the six migrated skills
(`article-summarizer`, `brain-knowledge-capture`, `contacts`, `second-brain`,
`todo`, `triage`) plus two plugins (`zotero-sync`, `linear-sync`) from
dotfiles-manager-owned to brain-owned, and makes the dotfiles manager delegate to
`brain skills sync` without ever pruning what brain owns.

This section describes the historical shape of the cutover for anyone whose skills
are currently owned by a symlink-based dotfiles manager. Brain itself knows
nothing about any such tool; all the coordination is on the dotfiles-manager
side.

**Historical ownership boundary.** A registry
or frontend skill link is *brain-owned* iff it (transitively) resolves under
brain's built dir (`$XDG_DATA_HOME/brain/skills` or `~/.local/share/brain/skills`).
Dotfiles-manager-owned links resolve into its own sources (typically a
`~/global-skills`-style dir or `~/.agents/skills`). This falls out of the two
systems' existing designs and needs no new file:

- A well-behaved dotfiles-manager fan-out only ever creates/repoints/prunes links
  whose target points into its *own* sources. A brain-owned registry entry
  (`~/.agents/skills/todo → ~/.local/share/brain/…`) points into neither, so a
  prune-into-own-sources step leaves it alone and aggregation records it as a
  harmless "conflict" (foreign symlink) rather than clobbering it. A prune/sweep
  of dangling links into the manager's regenerated *mirror* never matches a brain
  link either. So such a prune path already spares brain-owned links *by
  construction*.
- brain's `install::sync` `remove_existing` cleanly replaces the old
  dotfiles-manager-owned symlink at each name, so the cutover is a plain re-link,
  not a conflict.

B4 makes this boundary **explicit and defended** rather than merely emergent: the
dotfiles manager gains a `brain` step that (1) invokes `brain skills sync` before
its fan-out so the registry is brain-populated first, and (2) teaches the fan-out
to recognize brain's built dir as a protected foreign source (a brain-owned name
is never aggregated-over or pruned), backed by a regression test that runs a full
dotfiles sync and asserts brain-owned links survive.

**Cutover steps:**
1. Flip `skills_auto_sync`'s default to `true` (rollout is over; mutations should
   re-render live, per program invariant #5).
2. Snapshot the live `~/.agents/skills` + every frontend skills dir to the
   scratchpad; write a deterministic rollback script *before* mutating anything.
3. Run `brain skills sync` for real: installs the 6 skills + 2 plugins into the
   registry (replacing the dotfiles-manager-owned links) and fans them out to the
   frontends.
4. In the dotfiles manager: add the `brain skills sync` delegation +
   brain-ownership prune guard; remove the migrated skills (`todo`,
   `second-brain`, `triage`, `brain-knowledge-capture`) from its own skills source
   so it stops owning them. Skills that were never migrated stay
   dotfiles-manager-owned; leave any skill a brain plugin is meant to supersede in
   place until the plugin is confirmed to fully replace it.
5. Persist brain's config across machines. **Resolved not by the dotfiles manager
   but by moving the config into the brain root** (`<brain-root>/.config/`), so it
   syncs with the brain and the dotfiles manager never touches it — see "Why
   config lives inside the brain root" above. This sidesteps the mirror-clobber
   footgun entirely (the manager would otherwise have symlinked `~/.config/brain`
   at its regenerated mirror and lost brain's runtime writes on the next sync).
   The one machine-local remnant, the `root` pointer (`~/.config/brain-root`), is
   safe to track in a dotfiles repo, because brain only reads it.

**Rollback:** `scratchpad/b4-snapshot/ROLLBACK.sh` removes brain's built dir and
brain-owned links, then re-runs the dotfiles manager's sync to restore its own
registry (the migrated skills must still exist in that repo's skills source, or be
restored from git first).

## Why the `/habits` route inlines its assets and reuses native completion

The `/habits` page (`src/server/routes/habits/`) is a straight MVC port of the
old Python `habits/server.py`, with three deliberate choices:

- **Assets are inlined, not served.** The frontend lives at the repo root under
  `web/habits/` (`index.html` shell + `style.css` + `app.js`), but the brain
  server has no static-file route, only ingress-scoped habits page and
  completion routes. So
  `view.rs` embeds all three with `include_str!` and fills `{{CSS}}`/`{{JS}}`/
  `{{BODY}}`/… into the shell at render time, emitting one self-contained
  document (exactly what the Python single-file template produced). Keeping the
  three source files separate keeps the CSS/JS editable and diffable; the JS's
  only functional change from the Python original is replacing
  `fetch('/api/done')` with the rendered
  `/local/<exact-live-lease>/w/<selected-ingress>/habits/done` URL.
- **Mark-done reuses brain's own completion, not a reimplementation.** `done`
  delegates to `crate::tasks::complete`, so the web "done" is the same native
  mutation (status, completed_date, `last_touched`, habit recurrence spawn, and
  chunked-task MIT migration) as `brain tasks complete`. The server calls the
  Rust API directly rather than shelling out, so no helper script or Rust toolchain
  is required at runtime.
- **A dedicated `Habit` struct, not the shared `Task`.** `tasks::task::Task`
  deliberately drops `ideal_time` (it is `#[allow(dead_code)]` in the habit
  loader), but the habits view sorts and groups by time-of-day, so it needs it.
  Rather than widen the heavy shared `Task` for one view, `model.rs` defines a
  small, purpose-built `Habit` deserialized straight from the CSV, and confines
  all filter/sort decisions to the pure `classify` (unit-tested against
  hand-built rows).

## Versioning

`brain` uses the Cargo crate version as the single version source. The CLI
prints that value through `brain --version`, `brain -v`, and `brain version`.
Every committed code change should include the appropriate SemVer bump in
`Cargo.toml` and `Cargo.lock`: before v1, additive user-visible features bump
the minor version, while compatible fixes and internal changes bump the patch
version. The project stays in the `0.y.z` line until the user explicitly says it
is ready for `1.0.0`.

## Why verbose logging is opt-in and stdout is suppressed in the TUI

`brain` keeps default runs quiet because most command output is meant for a
human or an agent to read directly. `--verbose` creates a timestamped log file
under `~/.cache/brain/logs/` and mirrors those log lines to stdout for
short-lived, non-TUI commands so a caller can capture one stream. The
persistent shell is different:
stdout is reserved away from full-screen terminal drawing, so verbose TUI runs
write only to the log file. The tasks command palette carries the discoverable
escape hatch: **Show brain logs** switches the main panel to a scrollable
diagnostic view of the run log, **Copy current log path** hands over this
session's exact log path, **Search brain logs** finds any retained log, and
**Open brain logs as text file** opens the log file itself in the system text
editor. See the run-log location, retention, clipboard, and `brain-sync`
logging decisions below.

## Why sync setup/repair are explicit separate states

> **Superseded** under protocol 2 by [Sync is a background service, not a mode](#sync-is-a-background-service-not-a-mode); setup binds the store and repair is a runner request.

`brain sync setup` is the only command that enables cloud sync on a machine: it
collects Backblaze credentials, creates the `RCLONE_TEST` guard marker, and
establishes the first baseline. One UUID sync-lock guard spans remote ownership
election through that baseline. The candidate machine-local `sync` block is
written only after the baseline returns `Clean`; attention, abort, and transport
errors leave credentials unsaved, so a manual sync cannot observe partial setup state.
`brain sync repair` deliberately does less: it repairs/re-establishes an existing setup by
recreating the marker and running a resync. Keeping the commands separate avoids
silently enabling cloud sync from a recovery command. The UX rule is that any
sync command run before setup explains which prerequisite is missing and ends
with the exact next command: `brain sync setup`.

**Under the v2 engine (sync engine M5.9).** Setup still enables sync and
keeps the identity stages (local manifest, remote manifest, claims,
adoption), but it binds the workspace to protocol 2 and replaces the
`RCLONE_TEST` marker and bisync baseline with one `Sync` request to a fresh
runner, which creates the store or joins it. The runner reads the `sync`
block from the registry, so the block is written before that request rather
than after a clean baseline; a failed sync writes the previous block back
and stops the runner it started, which keeps the old guarantee that a failed
setup leaves the machine as it was. The one thing it keeps is the store's
exclude (C21): the runner may have written store objects under the legacy
root before the sync failed, so the block put back excludes `/<v2_path>/**`,
and with no previous block the key is removed rather than written as `{}`. Setup merges into the existing block
(clarification C10) instead of rewriting it, so `protocol`, `v2_path`, the
tuning keys and keys a newer version added survive a re-run. A workspace
already on protocol 2 takes no sync lock: setup stops its runner instead
(design 4.12). Repair stays separate for the same reason as before: it never
enables sync.

## Why syncs run in a detached process (never on a TUI thread), and how a running sync stays observable

> **Superseded** for the legacy lock by [Sync is a background service, not a mode](#sync-is-a-background-service-not-a-mode); the runner is a detached process too.

The original auto-sync layer ran the `on_start` and watcher syncs on **threads
inside the TUI process**. Two failures fell out of that, both reported from the
field:

1. **Output bled over the TUI.** A sync writes rclone's progress to its
   process's stderr, which still points at the real terminal while ratatui owns
   the alternate screen on `/dev/tty`. The progress lines drew on top of the
   frame and the rows "went out of sync." It looked broken.
2. **Quitting corrupted the sync.** When the shell exited, the sync thread died
   but its `rclone` child was orphaned and kept running, while the `on_exit`
   trigger simultaneously spawned a *second* detached `rclone`. Two concurrent
   `bisync` runs over the same paths left the working state inconsistent, and
   the next `brain sync` aborted with a dead-end `rclone exited with an error`.
   The machine lock didn't help: it keys staleness on the lock holder's PID
   liveness, and the holder was the now-dead TUI process, so the lock was
   immediately reap-able even though the orphaned `rclone` was still writing.

The fix makes execution independent of the shell: every automatic trigger
(startup, periodic pull, watcher, receiver freshness, receiver completion)
spawns a detached
`brain --workspace <canonical-name> sync --if-idle` child (`process_group(0)` +
null stdio) with the selected UUID in `BRAIN_WORKSPACE_ID`. The canonical name
keeps the selector stable across alias/default changes, while bootstrap's UUID
comparison fails closed if that name is ever rebound to a different registry
record before the child starts. A separate process can't touch the
TUI, and a child in its own process group outlives the shell and a terminal
close. There is no in-process sync path anymore. While the TUI remains alive,
it keeps each child handle in a waiter thread and calls `wait()` so completed
children are reaped instead of accumulating as `<defunct>` processes.

Detaching hid the progress, so a running sync now records selected-workspace
state under `<workspace-cache>/sync/`: a `Reporter` appends every line to `current.log` (and
echoes to its own stderr, which is the terminal for a foreground run and
`/dev/null` for a detached one) and writes a `current.json` marker while it
runs. `brain sync status` surfaces `syncing now …` from that marker; a user-run
`brain sync` that finds the lock held **attaches and follows** `current.log` to
completion (`follow.rs`) instead of the old "another sync is already running;
try again" error. Background triggers pass `--if-idle` so a redundant one
coalesces (exits silently) rather than following.

The remaining lifecycle decisions stay workspace-local. Each TUI owns an
immutable workspace context and exactly its own watcher handle; dropping that
handle sends an explicit stop and joins only its worker. Receiver freshness
remains at the live TUI's queued-job consumption boundary, where it can delay
only that workspace's message. The shared server therefore never becomes a
sync owner. Its status and retry decisions use an injected runtime in tests,
with production bounds of a 250ms poll, five-second launch grace, and three
launch attempts.

## Why brain owns the rclone bisync workdir, and reaps its lock

> **Superseded** under protocol 2 by [One rclone daemon per workspace runner](#one-rclone-daemon-per-workspace-runner); there is no bisync workdir.

An interrupted `bisync` (a quit shell, a powered-off machine) can leave rclone's
workdir with a stale lock file or half-written listings that wedge the next run.
brain now pins that workdir with `--workdir <workspace-cache>/sync/bisync`
instead of leaving it at rclone's HOME-dependent default. Two payoffs:

- **Deterministic, reapable state.** Because brain's own workspace lock
  already serializes all syncs, any `.lck` present in that workdir is
  necessarily from a dead, interrupted run — so brain removes it before each run
  (`run::reap_stale_bisync_locks`), preserving the `.lst` baselines.
- **Self-healing after an interruption.** If the baseline is unusable, rclone's
  "cannot find prior … / must run --resync" family classifies to
  `AbortKind::PriorListingMissing`, and the existing one-time auto-resync in
  `sync_once` rebuilds it — so the user never has to know a sync was interrupted
  or run `brain sync repair` by hand. (Pinning the workdir also means the first
  post-upgrade run on each machine starts from a fresh workdir and auto-resyncs
  once, which is exactly what heals a machine already wedged by the old
  concurrent-run bug.)

## Why the id counters are max-merged and floored by emitted IDs

> **Superseded** under protocol 2 by [Revisions with a causal order, and the newest edit wins](#revisions-with-a-causal-order-and-the-newest-edit-wins); the counters are not synced.

`tasks/.tasks_next_id` and `tasks/.habits_next_id` hold the next integer id to
hand out for a new task / habit. They used to ride the normal bisync lane, which
resolves a divergence by **newer mtime**. That is wrong for a monotonic counter:
if the machine holding the *lower* value wrote more recently, bisync would pick
the lower value, and that machine would then re-hand-out ids the other machine
had already assigned — colliding in the id-keyed CSV merge (two different rows
sharing one `task_id`). So the counters are now excluded from bisync and
reconciled out-of-band by the maximum local and remote value.

Max is the whole counter rule, deliberately. It is stateless (needs no 3-way baseline
like the CSVs), convergent, idempotent, and monotonic, so it can never regress a
counter and never lets an id be reused. UUID collision reconciliation adds one
necessary floor: the successful CSV operation returns one beyond the maximum
emitted display number from its reconciled task and habit tables. Counter sync
consumes those floors without fetching either remote CSV again. Push-only sync
also writes the floor locally before the next allocation. This
keeps the next ordinary writer from reissuing a label that reconciliation just
created. A missing or garbage counter is treated as absent; absent counters
still derive their first safe value from the CSV floor.

The configured legacy-machine join is a special local-only use of the same
rule. Its generic rclone pass cannot carry counters because they are excluded,
and its ordinary task-state lane is intentionally deferred while the local and
remote schemas differ. The migration bridge therefore computes floors from
the exact joined tables, fetches any usable remote counters, and atomically
writes `max(local, remote, joined_max + 1)` only to the local counter files
before the journaled legacy semantic step can complete. It never pushes a
legacy CSV or counter generation. A crash before both writes leaves the step
unrecorded, and replay converges to the same values.

## Why the daily-triage nudge waits for the startup sync

> **Superseded** under protocol 2 by [Nothing in Brain waits for a sync](#nothing-in-brain-waits-for-a-sync); the nudge waits at most 5 seconds.

The triage nudge asks "today's triage isn't done — run it now?" based on whether
today's `Morning Triage` habit is completed in `habits.csv`. But that file is
reconciled by the startup sync, and another machine may already have done or
skipped today's triage. If the modal is shown at open — before the sync lands —
it is based on stale local data: the user sees a triage prompt that the incoming
sync is about to render moot.

We considered showing the modal immediately in a disabled "syncing…" state and
then resolving it, but the simpler and better behavior is to **not show it at
all until we know the truth**. On a sync-configured machine, `run_tui`
defers the check: the shell is fully usable at once (no modal to dismiss), and
`tick_triage_gate` runs the real `check_daily_triage` only after the startup
sync completes successfully (detected by a newer clean downstream sync-journal
row). Before evaluating the modal, Brain reloads portable config, applies the
incoming managed-triage policy under the task-store owner, and reloads both
task tables. The modal then appears only if triage is genuinely still due; if
another machine handled it, it never appears. The gate keys on the journal's
row id rather than the `current.json` in-flight marker specifically to avoid the
"sync hasn't written its marker yet" start-gap: a new journal row is an
unambiguous successful-downstream signal. Push-only and non-clean rows do not
open the gate. If the sync is offline or fails,
the gate remains closed for that shell rather than evaluating stale local data.

The CLI suppression flag and palette toggle share one live process-scoped
field. The refresh gate deliberately stores no alert-state snapshot. Enabling
the alert from the palette while startup sync is pending defers the check;
after a successful refresh, Brain consults the live field against refreshed
config and task state. Disabling it again before completion therefore remains
suppressed, while enabling it cannot create a modal from stale pre-sync data.
Refresh failures still surface as errors and never evaluate the alert.

Under protocol 2 (plan unit M5.4) the gate is bounded. The runner keeps local
state seconds fresh and there is no journal row to wait for, so the gate opens
when a remote check that finished after the shell opened has nothing left to
apply (no install running, no download in flight), or after five seconds,
whichever comes first. An offline or failing remote therefore delays the nudge
by five seconds at most instead of hiding it for the session; the refresh and
reconciliation that follow are the same.
If another captive overlay owns the shell's exclusive modal slot when refresh
finishes, the gate keeps the refreshed alert decision pending. It does not
repeat the sync refresh; after the user dismisses that overlay, the next event
loop tick displays the triage nudge. An already-visible triage confirmation is
still reconciled immediately and withdrawn when the refreshed habits prove it
stale.

## Why all task writers share one workspace-scoped owner

Managed-triage reconciliation changes portable config, task and habit tables,
counters, and derived references as one logical generation. A process-local
mutex would not protect the Rust CLI, TUI, server, sync worker, and bundled
Python scripts from one another. Brain therefore uses a SQLite immediate
transaction at the workspace UUID cache path as a stable interprocess owner.
Rust mutation entry points hold it across read, decision, and publication;
portable config read-modify-write and web habit completion do the same. Python
CSV and project-metadata JSON writers hold the same owner, compare current
bytes with their read snapshot, and publish with a file-synced atomic
same-directory replace followed by a parent-directory sync. A stale writer
fails explicitly instead of silently overwriting reconciliation. The native
sync metadata publisher already runs beneath the sync command's owner, and the
managed-triage metadata purge runs inside its authenticated grouped
transaction, so every production project-metadata writer shares this boundary.
## Why shared-server routing starts with a pure lease table

The shared receiver must make a routing decision before it reads a selected
workspace's root, environment, user record, credentials, prompts, or logs. A
pure `LeaseTable` is the narrowest boundary that can enforce that
ordering. It records verified, live TUI registrations by typed workspace,
lease, and ingress UUIDs, with receiver intent needed by the later forwarding
layer.

The table keeps ingress catalog entries after a lease is removed or expires.
That preserves the meaningful distinction between an unknown public route and
a known workspace whose TUI is no longer live, while pruning the actual lease
before any route can receive stale PID data. A receiver-disabled live
lease is a third, separate state. The HTTP layer can map all unavailable states
to the required behavior without confusing them internally.

The table accepts an injected monotonic instant and heartbeat schedule. This
makes a one-second production heartbeat and five-second TTL deterministic in
tests, allows final-lease shutdown to be a pure decision, and avoids timing
sleeps or an always-on availability responder. Process election, socket IO,
and the watchdog remain separate thin layers built on this state machine.
Ordinary mutating and routing transitions prune expired leases opportunistically
before acting, while immutable status projections only filter them from the
reported view. The watchdog owns the periodic guarantee: it expires a crashed
final lease and shuts the process down even when no request arrives.

## Why every HTTP route resolves an exact workspace before workspace state

Names, roots, defaults, and query parameters are mutable selectors and cannot
safely identify a workspace at a machine-wide listener. Provider endpoints are
the two machine-wide paths `/sms` and `/email` and resolve their workspace from
the destination the provider signed (see the next decision). Local habits and
triage actions use `/local/<exact-live-lease>/w/<opaque-ingress>/...`, so a
whole-port provider tunnel cannot publish local reads or mutations. The pure
router parses these capabilities before any handler runs.
Global, malformed, missing, extra-component, or unknown routes are rejected;
there is no fallback to the machine default.

The shared route boundary next asks the `LeaseTable` for a live lease and
captures its exact authority in a generation-bound ticket. Only after that
decision does it release the control mutex, reload the lease's canonical
registry record, check the workspace UUID and root, reopen the portable
manifest, and check both workspace and ingress UUIDs. It then reacquires the
mutex and rejects the result unless the same lease authority is still
accepting. The ticket includes a monotonic per-workspace authority revision:
heartbeat renewal preserves it, while registration or an enablement change
advances it. Removal or expiry leaves no accepting authority, and a later
registration advances the remembered revision. Thus an identical
disable/re-enable or unregister/re-register sequence cannot revive authority
captured before revocation. Revision advancement is checked before any lease
field changes, so overflow leaves enablement, expiry, registration state, and
the current revision unchanged. Handlers receive the resulting
`WorkspaceContext` explicitly. They
never reopen a global root or choose a workspace independently. This ordering
prevents slow filesystem IO from blocking heartbeat or shutdown and prevents
one route from selecting another workspace's tasks, triage signal,
credentials, users, prompts, or logs. Disabled and no-live-TUI
routes return 503 before handler behavior; receiver dispatch never accepts
unavailable work.

Routing precedes body IO as well as workspace-specific state. Local action
bodies are capped at 16 KiB. `tiny_http` 0.12 internally owns an accept thread,
a task pool that may spawn when no task is waiting, and a request queue whose
capacity constructor is only an allocation hint; its public listener API does
not expose limits for those mechanisms. The shared process therefore uses a
small connection-closing `std` HTTP transport with four fixed accept workers,
no application request queue, a 16 KiB request-head limit, and a two-second
absolute parse deadline. Local routes keep that deadline through response
flush. Receiver bodies plus local signature/event parsing stay inside it, then
successful local verification starts one fixed 30-second phase for bounded
provider retrieval, job acknowledgment, and response. Before enqueue Brain
requires five seconds to remain. Successful progress never renews either
phase, so drip progress cannot retain a worker indefinitely. The parser
accepts either one `Content-Length` or exactly one supported `chunked` transfer
coding, rejects ambiguous framing and invalid field names, and bounds and
validates chunks and trailers. Header values trim only HTTP optional whitespace
(`SP` and `HTAB`) and reject forbidden controls or Unicode whitespace before
framing interpretation. Chunk extensions are rejected as a deliberate,
extension-free safe subset. A start gate lets workers accept only after all
spawns succeed, so partial startup rollback cannot consume a request body. A
stalled client can occupy one bounded worker only until the absolute deadline
and apply backpressure, but cannot occupy the lifecycle loop, grow an unbounded
thread set, or make the control socket
unresponsive. Final process exit signals the workers but never waits to join a
worker held by a client, preserving immediate final-TUI shutdown.

Local URL generation also treats the accepted lease as authoritative. The TUI
retains its verified registration ingress and exact lease capability, and
short-lived commands use a generation-bound control lookup by exact workspace
UUID to obtain both values. Reopening only the
portable manifest could otherwise return a changed ingress, including one
belonging to another concurrently live workspace, after registration had
already accepted a different identity.

## Why the shared server is elected and generation-owned

Several workspace TUIs can start concurrently, but one machine must expose only
one loopback server and one control socket. Startup therefore uses an atomic
`election.lock`: a live process and reachable socket are reused, one lock owner
may remove stale infrastructure and spawn, and losing contenders poll for that
winner within a fixed deadline. A loser returns to election when the observed
token disappears, while an elected parent watches for child failure before
publication and releases its exact token before retrying. A process-scoped
advisory lock on the shared
server directory serializes every exact observed-owner compare/remove/transfer,
so a replacement winner cannot be reaped between validation and mutation. The
starter explicitly hands its generation token to the child before releasing
that mutex, but retains an exact-owner cleanup capability until bounded
publication observation finishes. Child adoption changes the owner identity
and makes cleanup a no-op by comparison; child loss before adoption leaves the
parent token unchanged and removable. Explicit cleanup retries transient
advisory-mutex contention at a fixed interval within a bounded two-second
window, then reports acquisition, removal, or timeout failure to its caller.
This prevents a brief contender from stranding the parent token while leaving
an adopted or replacement token untouched. Cleanup uses fallible inspection
before acquisition and during exact conditional removal: only `NotFound` means
no token, while filesystem and JSON errors propagate. The operation borrows
rather than consumes its handoff value, preserving the capability for a repair
and retry after failure. The hidden `server run` command requires the elected
generation token, so it is not a manual availability surface. Public server
commands are read-only `status` and `logs`; short-lived habits and triage paths
attach to an existing process and never elect one.

The process publishes only PID, port, generation UUID, and start time. Its
owner holds the election lock while generation-checked cleanup removes the
record and socket. This prevents an exiting or signalled stale process from
deleting a newer winner's artifacts. An orderly final unregister exits
immediately; the watchdog applies injected-clock lease expiry and exits after
the final crashed lease reaches TTL. Final-expiry shutdown is latched across
failed late control transitions, and a child without its first registration
exits after a two-second bootstrap deadline. Signal flags and the cleanup owner
exist before state publication, closing the startup signal window. Accepted
receiver work lives in each workspace DB, never in machine-shared process
state. The design deliberately has no process-owned replay worker, headless
agent, manual restart, or always-on responder.

## Why status probes bypass ordinary bootstrap and logging

The shared lifecycle acceptance gate treats status as observation, not as an
opportunity to make the selected workspace ready. Ordinary ready-workspace
bootstrap may migrate the registry, initialize access config, recover portable
user transactions, refresh installed skills after a version change, and write
the render stamp. The ordinary run logger also creates a private file under `~/.cache/brain/logs/`.
Those are correct for commands that will work with the workspace, but they
make a status probe mutate the thing it is measuring.

`brain server status` and `brain receiver status -w <workspace>` therefore pass
through a pure command classifier before logger initialization. Receiver status
uses a read-only selected-workspace bootstrap that validates existing registry,
manifest, and users bytes through non-recovering readers. It returns the same
status facts, including `Owner` and `Activity`, without migration, repair, lock creation, skill rendering,
stamp writes, process election, or live refresh. When a process record names a
live PID, receiver status sends a generation-bound workspace-status request;
that response supplies both process lease count and exact-workspace state. A
second request lists registered TUIs in that generation, so the owner activity
matches the exact TUI and workspace rather than a background workspace lease.
An incomplete list leaves registration unknown. Workspace-status transport,
protocol, and generation errors remain errors; a failed TUI list is unknown. The server computes
status through immutable lease-table projections, so the answer itself cannot
advance revisions or change a live lease. Like every control request it first
removes expired leases, which the next watchdog tick would do anyway. An incomplete workspace must be repaired
explicitly. This keeps process state and persistent receiver intent observable
without hidden state churn.

## Why control registration reopens authoritative workspace identity

The TUI knows its selected workspace, but the machine-wide server must not
use a client-supplied root or enablement value to select state. Control
registration carries the TUI-resolved root only for a transient normalized
comparison, plus stable identity. The server reloads the machine registry by exact canonical name,
checks the workspace UUID and root, reopens that record's manifest, checks
workspace and ingress UUIDs, and takes receiver enablement from the registry.
It proves the matching singleton PID is live within the control request's
deadline. The root is never retained. This keeps roots and
credentials out of process state while
preventing a local client from redirecting a lease across silos.

Control frames are newline-delimited JSON with a fixed size cap and one absolute
deadline checked before every connect, write, flush, and EOF-terminated read
attempt, including successful progress. Stable `std` cannot initiate a
cancellable nonblocking Unix-domain connect, so the control plane uses the safe
`nix` socket and poll wrappers. A timed-out attempt drops its owned descriptor;
no detached connector thread can accumulate. Registration and enablement
refresh copy immutable capabilities under the state mutex, perform registry,
manifest, and singleton IO outside it, then reacquire only to check the
generation and original absolute deadline before mutation. Independent bounded
control workers keep status, heartbeat, and unregister responsive. Every mutation names
the process generation, so a heartbeat or shutdown from a dead generation
cannot alter a replacement winner. Startup carries one deadline through
connect, election, and registration, retrying missing or stale generations but
returning authoritative registration rejection immediately. A missed heartbeat
uses the same handshake; an injected scheduler and recovery boundary make
concurrent recovery deterministic in tests. The election lock, rather than
timing, chooses the single replacement.

Registration may commit before its response reaches the TUI. Retrying the exact
same generation, lease, workspace identity, ingress, root, and PID is
therefore idempotently accepted and refreshes the deadline. Treating only this
identity-exact replay as success preserves the duplicate-workspace and
duplicate-lease exclusions for real contenders.

The endpoint removal changes the control registration shape, so snapshots carry
an exact protocol version. Treating an older live generation as temporarily
unavailable would risk either a legacy fallback or lease mutation across two
shapes. The client instead remembers the mismatch for that live generation
inside the existing bounded startup budget and suppresses election even if the
final probe reaches its deadline. If older TUIs close, their final lease shuts
down that process and normal election continues; otherwise Brain returns one
content-free, themed restart instruction. No compatibility endpoint is
recreated.

The cutover migration is intentionally narrower than ordinary stale-file
cleanup. It targets only the exact UUID-cache leaf, uses non-following metadata,
requires matching owner and owner-only socket permissions, and never connects
to the legacy socket pathname. The cache hierarchy is opened
descriptor-relative with no-follow, and the validated socket-parent descriptor
is retained across quarantine recovery, liveness inspection, and removal.
Replacing the parent pathname therefore cannot redirect any cutover operation.
The sibling singleton is opened relative to the held parent with no-follow and
nonblocking flags; only an owner-controlled
regular file of at most 32 bytes is parsed. A live PID preserves the endpoint,
while a symlink, FIFO, device, oversized file, malformed value, or read error is
untrusted and therefore also preserves it.

When no older singleton is live, descriptor-relative quarantine closes the
check-to-unlink race. The migration verifies device, inode, owner, type, and
mode before the rename and again through the quarantine descriptor before
unlinking. If the rename moved a raced replacement, an atomic no-overwrite hard
link restores that socket at the exact legacy pathname. Brain retains the
quarantine link after restoration because a check followed by unlink cannot
prove safety against an uncooperative writer. The retained owner-only link is
durable recovery authority: later invocations recognize the same exact inode,
restore it only into an absent name, or preserve both it and a later leaf.
Automatic migration never removes that authority. Discovery visits at most 256
total parent entries and accepts at most eight matching quarantines. Reaching
either fence fails closed without mutation; recovery resumes when directory
pressure or the later leaf clears. Anything ambiguous is preserved. Downgrade
is a no-op because the older binary owns creation of its endpoint, which keeps
the migration idempotent in both directions without manufacturing old runtime
state.

## Shared receiver admission with TUI-only execution

Authenticated provider ingress commits immutable jobs to the addressed
workspace SQLite database before returning success. Acceptance, provider
deduplication, and the 64-row `queued` capacity check share one immediate
transaction. The machine-wide server authenticates and admits work but owns no
execution cursor, replay worker, or agent.

One recurring TUI tick is the sole receiver execution consumer. It claims FIFO
durable work only when no live workspace claim exists, launches one isolated
`AgentController` in a background receiver tab, and leaves later arrivals
durable and unclaimed. The tab collection also rejects and shuts down a second
simultaneous receiver controller without changing the user selected view, tab,
panel visibility, or focus.

## Why receiver token reconciliation uses a row-scaled retry budget

Schema v9 reconciliation parses every retained token as a UUID and treats UUID
identity, not TEXT spelling, as uniqueness. It prefers an already canonical row
within each semantic group, rewrites a sole noncanonical spelling, and replaces
invalid or colliding rows before canonicalizing their keeper so SQLite's
textual unique constraint never creates a transient collision. It may need to
replace missing or duplicate opaque job tokens while preserving every unique
persisted identity. An unbounded generator
retry can hold automatic pre-dispatch migration forever, while one fixed budget
for the whole table would reject valid state stores merely because they contain
many rows. Brain therefore gives each replacement one attempt per currently
reserved unique token plus one slot for a fresh candidate. This covers every
real collision once and still terminates a repeating or degraded generator.

Allocation and table reconstruction remain inside one schema transaction. If
the row-scaled budget is exhausted, reconciliation returns a stable diagnostic
and rolls back provisional token assignments, schema changes, and the version
stamp together. A second reconciliation of canonical unique rows allocates
nothing.

## Why receiver schema v9 downgrades active ambiguity to failed

The v8 coordinator can automatically reclaim expired pre-spawn and retry rows,
but it cannot represent v9's proved successful-spawn boundary. Mapping a v9
`launched` row back to `launching`, or leaving another post-spawn lifecycle
claimable, would let an automatic downgrade replay the original prompt. The v9
down migration therefore maps `launching`, `launched`, `accepted`, `processing`,
`answer-ready`, `delivering`, and `retrying` to conservative `failed` rows and
clears lease and retry authority. Preserving automatic downgrade compatibility
is useful, but preserving the no-replay guarantee is mandatory.

## Why receiver lifecycle deadlines are separate from writer claims

The renewable 30-second receiver claim answers only who may write. Using it as
the liveness policy would let a healthy coordinator renew ambiguous work forever
and would make a coordinator crash accidentally decide whether a native run is
safe to replay. Schema v10 therefore stores independent launch, acceptance,
progress, recovery, and absolute-work deadlines. The initial policy is two
minutes for pre-spawn launch work, 90 seconds after exact launch for acceptance,
five minutes without exact progress, and an immutable 30-minute limit after
exact acceptance. Equality is expired. Deadlines are derived from trusted local
authorization time with saturating arithmetic; producer timestamps remain
evidence and cannot grant more runtime.

The policy itself is a pure `ReceiverRecoverySnapshot` to
`ReceiverRecoveryDecision` function. It distinguishes waiting, safe
pre-acceptance requeue, one accepted same-session recovery, terminal failure,
and an incomplete legacy completion state. The existing three launch attempts
and the one accepted recovery are separate counters, so failure before exact
acceptance never spends recovery authority.

Recovery also needs a new observation stream without erasing history. The
original accepted and progressing columns keep the first lifetime facts, while
current-attempt accepted/progressing fields plus revision form the polling
cursor. A recovery process can therefore begin at revision zero under the same
job token, conversation, and immutable inbound identity. Terminal completion
merges against the current attempt and preserves the lifetime facts atomically.
Recovery materialization and claiming are deliberately separate durable
boundaries. The reconciler first reloads the oldest blocking row and evaluates
the current snapshot under one immediate write lock. Its compare-and-swap guard
covers the token, owner, retry facts, remote/native identity, attempt kind,
deadlines, recovery count, and observation cursor. A first accepted stall spends
the one recovery count while persisting an ownerless due recovery, resets the
current-attempt cursor, preserves lifetime facts and the exact native binding,
caps recovery expiry by the original absolute limit, and persists the exact
superseded instance/session as cleanup-pending. The App stops that native run
and removes its exact local artifacts before acknowledging the same token,
tuple, registration, and full recovery
snapshot. The acknowledgement transaction also rechecks that the registration
and session still match the durable conversation's frontend, user, channel,
and native binding plus the exact job. It then releases the retained
registration and clears the fence atomically. Only afterward may the claim seam attach a
writer and establish the launch deadline. The claim cannot rediscover accepted
work or increment the budget, so a crash between these boundaries remains
restart-safe. The ownerless recovery remains eligible for reconciliation and
terminalizes at equality with either its recovery or absolute deadline.
Ordinary and recovery claims call the same workspace-wide live-claim predicate
after acquiring their immediate transaction. Recovery selection additionally
requires its target to be the globally oldest claimable or blocking row, so it
cannot pass an older expired-owner lifecycle or due ordinary retry. The
transaction's writer lock keeps those checks and the later claim update
indivisible.

An `answer-ready` or `delivering` job with an exact job/token final-answer
outbox row has already left agent execution. Recovery discovery therefore
excludes it from the agent FIFO blocker scan, matching reconciliation, while an
incomplete final-answer state without that exact proof remains a blocker and
fails closed. This keeps independent provider delivery from starving a later
due same-session recovery without weakening ordering or fencing between agent
runs.

Terminal reconciliation persists a stable content-free reason and one pending
unavailable-notice bit in the same transaction that releases ownership. Any
live ordinary or recovery attempt with an exact instance/session pair retains
that tuple, registration, and native-session lock until local cleanup succeeds.
Otherwise terminalization at a deadline would expose a native session while its
controller can still run. Recurring reconciliation
therefore redrives the same terminal cleanup identifiers across restart. The
exact acknowledgement accepts either the due recovery or a cleanup-fenced
terminal failed state and releases both lock surfaces atomically. It is
independent from terminal notice acknowledgement. The App keeps a distinct
cleanup-pending state and records successful shutdown and artifact removal so a
later tick runs only the remaining step. The ordinary launch-retry
seam requires an ordinary attempt. Planning, registration, spawn, or shutdown
failure for an exact live recovery owner instead uses a dedicated terminal
transition, preserving the single-launch recovery budget and setting notice
intent. Semantic effects carry only opaque job, token, cleanup instance, and
cleanup session identifiers. Frontend validation, process cleanup, recovery
launch, and provider notice delivery remain outside the state layer.

## Why a prior-binding Fresh conflict keeps continuity separate from cleanup

An ordinary Fresh fallback can start while the durable conversation still
binds a real prior native session. Its three identifiers have different roles:
the prior session is conversation continuity, the Brain-supplied placeholder is
launch registration identity, and the lifecycle-reported session is the running
controller that must be cleaned up. Treating the observed session as ordinary
binding authority would overwrite valid continuity. Persisting it as cleanup
authority without a releasable registration proof would instead leave FIFO
behind a fence that no acknowledgement can satisfy.

Reconciliation therefore uses a distinct Fresh-conflict attribution. It
requires the exact ordinary job and token, observed instance and lifecycle
session, locked Fresh session row, differing launch placeholder, matching
frontend/actor/channel/conversation, a prior binding distinct from both Fresh
IDs, and a registration actual ID that is either null or exactly that prior
binding. The unsafe same-session recovery terminalizes, but the prior binding
and registration actual value remain unchanged. The terminal cleanup tuple
names the observed run. Acknowledgement and restart recovery repeat the proof,
release only the observed session lock and exact placeholder registration, and
compare the stored actual ID while deleting. The prior session and unrelated
registrations remain untouched.

Any absent, ambiguous, or changed attribution releases nothing. It also cannot
create a cleanup tuple from the observation alone. This keeps recovery
fail-closed while allowing the terminal job to stop blocking later FIFO work;
only a previously durable complete cleanup tuple remains eligible for redrive.

## Why accepted recovery is exact native resume, never transcript replay

Exact acceptance proves a native conversation already crossed the point where
replaying the inbound instruction could repeat side effects. Recovery therefore
does not reuse the ordinary launch planner. The App constructs
`AgentController` for the frontend stored in the durable conversation and
resolves that frontend's current configured command, regardless of the current
TUI default. The adapter must validate the exact native history and the session
store must claim that same native ID for a fresh receiver instance. Missing,
corrupt, unavailable, locked, or mismatched evidence terminalizes the recovery;
none of it selects Fresh or the Brain-owned transcript.

The recovery planner accepts only opaque job identity, token, and the validated
native session. Its bounded resume-only instruction asks the existing
conversation to inspect prior work, avoid duplicate effects, and finish the
pending response. The immutable inbound body, attachments, transcript, routing,
provider data, and prior answer are absent by construction. Observation and
completion still use the ordinary exact transactions, so recovery adds no
second lifecycle or response authority.

Claimed recovery also remains a distinct local state before launch. A transient
owner-store failure after exact native registration returns only to the
persisted frontend/native-session recovery path. Ordinary prepare and launch
commit compare-and-swap operations require `attempt_kind = 'ordinary'`, while
recovery operations require `attempt_kind = 'recovery'`. This prevents control
parsing, attachment staging, Fresh planning, and original prompt construction
from becoming a fallback for accepted work.

## Why spawned recovery cleanup has one typed exact protocol

A successful recovery spawn can outlive its 30-second writer lease, and a
durable launch write can succeed even when its caller receives an error. Local
launch-commit memory therefore cannot authorize registration release. Elapsed
time and a missing launch observation cannot authorize it either, because the
controller may still be running.

After shutdown succeeds, Brain uses one immediate transaction for every
spawned cleanup path. Exact job, token, recovery attempt, original owner,
conversation, actor, channel, frontend, instance, registered/native session,
present lifecycle source, registration actual value, and locked PID produce or
redrive one terminal cleanup effect. A changed durable world produces a typed
`Changed` result, while store failure remains an error; neither releases or
drops local authority. The sole exact acknowledgement clears the tuple,
registration, and native lock atomically. Child exit uses the same transition.
Orderly App shutdown creates the tuple but waits for restart to prove the
recorded PID dead before acknowledgement.

Deadline reconciliation uses the same narrow Resume evidence before launch
observation exists. Exact evidence creates the tuple without unlocking it.
Incomplete evidence fails closed and retains the registration. If that effect
meets a local pre-spawn or spawned capability, the capability attaches it and
acknowledges only after shutdown. This makes reconciliation-first and
local-cleanup-first races converge on the same tuple and removes the previous
`Some`/`None`, boolean, and store-error ambiguity.

The protocol also covers a recovery that already reached the generic active
run state. Reconciliation and renewal or observation persistence are separate
transactions, so another process can terminalize between them. The loser must
not use generic tab removal because a shutdown failure would discard the only
retryable controller while the live PID still fences restart cleanup. Brain
therefore establishes or redrives the exact typed outcome first, converts the
active run to cleanup-pending authority, and retains it through every fallible
cleanup boundary. Exact acknowledgement remains the sole release. This makes
renewal-loss and observation-CAS-loss races equivalent to every other spawned
recovery cleanup cut.

## Why terminal notice handoff had its own finite lease

The terminal notice is independent from cleanup and FIFO eligibility. Reusing
the job claim would make a failed notification block later work; reusing the
cleanup tuple would let delivery acknowledgement accidentally release a native
session. Schema v11 therefore stores a content-free notice writer owner and
expiry. One claimant loads the immutable accepted routing frame in memory and
clears the intent only after Brain's bounded local delivery worker accepts the
fixed unavailable message. Queue failure or a claimant crash leaves the intent
retryable after expiry, while the terminal row remains nonblocking.

This BR-16 design was deliberately a local handoff guarantee, not exactly-once provider
delivery. A crash can occur after queue acceptance but before the exact durable
acknowledgement, and the provider can fail after the intent is cleared. Removing
those ambiguities requires BR-17's durable delivery ledger and provider
acknowledgement; BR-16 does not pretend the local CAS proves more than it does.

BR-17 supersedes this runtime design. Schema v12 automatically converts the
pending bit to one semantic `unavailable-notice` outbox row after exact cleanup
authority clears, and all future delivery uses the generic provider-result seam.

Automatic v9 upgrade derives finite accepted-work deadlines from the earliest
available evidence and update time. Claimed and launching update times can come
from writer-fence renewal, and launched evidence is producer time, so those
mixed-provenance pre-acceptance rows always get an immediate deadline. Repair of
a partial v10 table also fails missing active deadlines closed. A v10 downgrade
keeps representable ordinary v9 work but terminalizes a nonterminal recovery
attempt before removing the new columns, because v9 cannot distinguish that
attempt from replayable ordinary work.

The cleanup fence was introduced after the original schema-v10 migration, so it
has a separate automatic boundary at 0.84.8 even though the SQLite schema
number remains 10. Upgrade and later reconciliation rebuild a one-sided fence
only when exactly one receiver registration and native-session row match the
durable conversation's frontend, user, channel, and native binding plus the
job's workspace, conversation, channel, and known cleanup half. Exact
acknowledgement repeats the job/token and conversation attribution predicates
before it releases a complete tuple. This defense in depth prevents later
registration corruption from authorizing release. Ambiguous or mismatched evidence terminalizes and clears the
invalid fence but retains every unproved registration and lock, because
releasing an unrelated native session would be worse than requiring later
manual repair. Downgrade to 0.84.7 terminalizes cleanup-pending recovery before
old code runs, but retains a complete cleanup tuple and its locks. This favors
no replay and eventual exact cleanup over pretending an older binary can safely
resume the fenced work.

Recovery-schema downgrades reserve an immediate SQLite writer before reading
mutable column shape or schema-version authority. Ordinary startup
reconciliation and installer-driven downgrade can overlap on one workspace DB,
so a pre-transaction eligibility read would be stale by the time DDL begins.
Each boundary now evaluates eligibility and transforms data inside the same
writer transaction; a post-lock ineligible shape returns without mutation.

Before BR-13, provider ingress crossed a UUID-local Unix socket into an
`InboundQueue`. BR-14 Task 5 removed that socket consumer, memory queue, staged
admission protocol, and their execution policy. BR-18 removes the remaining
endpoint representation. The elected shared-server lease is now the sole
live-TUI route authority.

## Why receiver conversations keep both native history and a Brain transcript

The durable conversation is not a rule to start a new agent session for every
message. One logical receiver conversation owns its current frontend and
native session ID, so normal continuity is a same-frontend native resume. The
identity is specific to workspace, portable user, channel, and channel lineage;
there is no machine-global Email session or SMS session. SMS has one stable
lineage for that tuple. Email reuses only a verified provider thread and never
guesses from its subject.

Resend's authenticated payload currently exposes a per-message ID rather than
a verified stable thread key. Each new Email delivery therefore uses
`EmailLineage::Uncertain`, even when subject or message fields match. A retry of
the same provider delivery resolves to the original durable job and
conversation before the fresh identity can create another conversation.

Native history alone is insufficient durable authority. Its storage and resume
rules belong to Claude, Codex, or pi, it may be deleted independently of
Brain, and another frontend cannot safely resume it. Email reply quotes are not
a substitute either: a sender may delete them, providers can truncate them,
and they mix presentation with conversation state. Brain therefore maintains a
portable markdown transcript alongside the native binding. If the requested
frontend changes or its native evidence is unavailable, the next session starts
fresh from that transcript. The transcript is recovery input, not a reason to
discard a healthy same-frontend session.

A fresh run's native binding and terminal job state are one durability unit.
The exact registration, locked completed lifecycle-native ID, conversation
binding, normalized evidence/cursor, and live-owner `launched`, `accepted`, or
`processing` to `done` compare-and-swap therefore commit in one
immediate transaction. Treating binding failure as best-effort after `done`
would delete the registration and artifact needed to repair a transient error
or valid mismatch. Instead, any mismatch or database error rolls back the
whole attempt and the event loop retains the active run for another tick.
Replies, session release, and tab cleanup begin only after that transaction
commits. This does not add BR-15 phase proof or BR-16/BR-17 recovery policy.
Artifact and lifecycle validation can itself outlive the lease. The coordinator
therefore samples the clock again only after that validation and passes the new
observation directly to the transaction. The old owner cannot bind, finish, or
deliver after expiry or replacement.

The registered ID has two meanings that the durable conversation distinguishes.
A fresh run registers Brain's internal placeholder. Its launch plan supplies
a separate UUID, because Claude rejects the placeholder as an invalid native
session ID before any lifecycle hook can run. Every fresh receiver run waits
for the frontend's SessionStart identity before recording acceptance. A resumed
run registers the same native ID that the exact conversation already binds, so equality confirms
resume for every frontend. Terminal completion also carries the session ID
validated against the artifact into the immediate transaction. That transaction
requires the same lifecycle row to remain locked and `completed`; a concurrent
SessionStart rotation cannot bind its new active session to the old artifact.

The same durability principle applies to jobs. A claim records expiring owner
authority on the row instead of popping it. On crash, queued work becomes
claimed. Due-retry work keeps `retrying` while its consumed schedule clears, so
the new live owner can resume eligible planning or delivery. A synchronous
spawn failure is positively known to be pre-spawn and may record a bounded
Spawn retry. Once spawn succeeds, any remaining `launching` row is ambiguous;
it and `launched`, `accepted`, and `processing` remain fenced with exact
correlation unchanged. Erasing or reclaiming those states would prevent BR-16
from deciding whether same-session recovery is safe. Failed and done remain
terminal.

An ordinary child exit keeps its exact stopped controller tab reachable until
deadline reconciliation authorizes cleanup. Discarding it immediately loses
local shutdown proof: the restart cleanup path correctly rejects the still-live
TUI PID, leaving the unavailable notice permanently cleanup-gated. Retaining
that local capability preserves the strict restart proof and lets the existing
exact cleanup acknowledgement release the notice. Exit alone still does not
change durable acceptance, retry counts, or conversation binding.

Orderly shutdown uses the same authority rule. The receiver-specific stage runs
before generic controller shutdown and cancels claimed staging. Proved pre-spawn
work may record a Planning retry after cleanup. A successful-spawn run removes
only exact local resources and explicitly drops the owning attachment batch;
it preserves registration and durable correlation without a Spawn retry.
Provider kill/reap/join and that final Drop precede any allowed retry clock.
Repetition is a no-op; lost ownership permits local cleanup only.

Attachment cancellation owns the provider process, not just a Boolean request.
One shared token follows Resend refresh and every sequential media download,
publishes one process group at a time, and closes cancellation races by refusing
or killing before publication completes. Shutdown kills and reaps the group,
then joins the unblocked staging thread. Downloads remain `.part` files until
atomic rename succeeds. One directory guard transfers from worker result to
prepared run, so unread results and every rollback remove private files.

BR-12 intentionally stopped at this model boundary, and BR-13 adopted it for
provider ingress, including durable deduplication and queued capacity. BR-14 now
owns the sole live-TUI durable consumer and its isolated agent execution. BR-15
added phase proof. BR-16 through BR-18 retain recovery, delivery, and final
representation or schema work.

## Why receiver Debug formatting is a privacy boundary

Receiver values routinely cross assertion, error, and diagnostic boundaries
where Rust may format an entire value after an unrelated failure. Automatic
`Debug` on a durable job or claim recursively included the inbound prompt,
sender and recipient routing, attachments, provider lineage, transcript,
native session, owner, observation identity, and stored error. Keeping logs
clean was therefore insufficient because a failing test could reproduce the
same private data.

Every content-bearing receiver type, plus the agent session, session scope,
session plan, launch request, observation result, and reply envelope directly
reached from receiver execution, now owns a manual, content-free `Debug`
implementation. Stable enum categories remain visible when they help diagnose
control flow, such as Fresh versus Resume and native resume versus
fresh-from-transcript planning, but their payloads render as `<redacted>`.
Opaque IDs appear only where their existing contract already classifies them as
content-free. Runtime canaries format the complete nested model graph and its
adjacent agent and reply wrappers. Structural mutation tests reject multiline
automatic derives and manual implementations that delegate to nested fields.

Privacy tests are part of this boundary because a regression assertion can leak
the exact value it is trying to protect. The diagnostic policy scans every
privacy-test module plus the adjacent launch-redaction test. A focused Task 3
pass also recursively discovers provider delivery tests and the receiver
completion, delivery, schema, and composed App suites. It rejects raw
whole-value equality, captured output formatting, and private-value
interpolation. Content-free absence checks run before fixed-shape predicates,
and failures report only stable categories, code or signal presence, byte
lengths, and indexed cases without echoing captured bytes or expected private
values.

## Why receiver observation polling rebuilds from durable facts

The lifecycle snapshot is evidence, not the coordinator's source of truth. An
in-memory poll cursor would forget accepted or progressing facts when the TUI
restarts and could re-emit an earlier boundary. Brain instead reconstructs the
opaque `AgentObservationCursor` from the job's durable revision and three
evidence timestamps on every active tick. This also lets a frontend rotate from
the launch placeholder to its lifecycle-owned native session without exposing
provider grammar to the TUI.

One snapshot may contain several phases that Brain missed between ticks. Writing
each phase separately would expose a half-applied lifecycle and advance the
revision before every fact was durable. The state store therefore validates and
applies all newly represented timestamps in one exact-owner transaction, then
advances the revision once. A fresh coordinator time authorizes the mutation;
producer timestamps remain evidence only. Completion can be the first observed
phase, so an exact answer artifact may move `launched` or `accepted` directly
to `answer-ready` while leaving absent intermediate timestamps null. Lifecycle
completion without that artifact is nonterminal and cannot manufacture an
answer or a delivered `done` state.

SQLite stores the durable observation revision as a signed integer. Producers
therefore stop at that same maximum and preserve the last valid snapshot at
saturation. Writing a larger JSON integer would create evidence the durable
transaction cannot represent and would turn an otherwise valid observation
file into a permanent poll failure.

Saturation does not make a trusted exact Stop invalid. The producer protocol
distinguishes a snapshot write, an exact terminal settlement without mutation,
and rejection. An exact Stop over saturated accepted or progressing evidence
uses the no-mutation outcome, so the stop hook can commit the separate
completed-session and artifact surfaces while the terminal store retains the
maximum revision. Wrong scope, malformed evidence, nonterminal events, and
failed writes remain rejected.

Artifact validation remains independent because lifecycle evidence deliberately
contains no response text. When both terminal forms arrive together, the exact
artifact path wins and delivers once, while the completed boundary's validated
producer timestamp remains the durable terminal evidence time. Poll time is the
fallback only when an exact artifact has no lifecycle completion alongside it.
Evidence time and authority time are separate: after renewal plus artifact and
lifecycle validation, the coordinator samples a fresh App clock for the lease
comparison and passes both values to the transaction. A valid future producer
timestamp therefore remains evidence without delaying or authorizing the
commit.

## Why receiver activity is a progress pulse, not another phase

Accepted, progressing, and completed are one-time lifecycle boundaries, but a
healthy long-running turn may produce several exact tool events. Rewriting the
progressing boundary would destroy the first proof; inventing more phases would
leak frontend event grammar into the coordinator. Schema-v1 snapshots therefore
retain the first progressing timestamp and advance a separate monotonic
`latest_progress_at_unix_ms` on each distinct later tool event. The opaque
controller result exposes that value as an optional neutral pulse, so a bounded
read can report activity even when its boundary list is empty.

The producer rejects the same event identity and any timestamp that does not
advance the prior pulse. The store then applies a pulse through the same live
owner, token, instance, native-session, registration, and monotonic-revision
transaction as boundary evidence. Producer time is stored only as evidence.
Fresh authorization time renews the five-minute progress lease through the pure
deadline policy, and the original absolute accepted-work deadline remains an
immutable clamp. Claim renewal stays independent writer fencing. At revision
saturation no pulse can advance, but an exact Stop can still settle through the
existing terminal no-mutation path.

Session identity alone is insufficient progress authority because native
sessions can contain unrelated user turns and tool callbacks can arrive late.
The owner-only producer lock therefore retains the accepted content-free turn
identity. Claude and Codex require every tool event to name that same turn, and
a non-marker prompt clears it. pi's extension mints one turn identity per
accepted prompt and repeats it for that turn's tools. This rejects both forward-order unrelated work and
delayed callbacks from older turns without reading transcripts or storing
content.

Artifact delivery precedence is only a body decision. The terminal store still
merges all accepted, progressing, and completed boundaries, the revision and
session cursor, and exact completed-session binding in one immediate owner
transaction. It validates the stored timeline before merging and clamps a local
artifact-only completion at least to the latest durable boundary. Artifact-only
evidence also raises a revision-zero cursor to one and records the exact
completed session, keeping the terminal row representable without fabricating
intermediate boundaries.
Lifecycle-only completion may persist accepted or progressing facts but cannot
close the job without inventing a body. Missing, malformed, unrelated, or
ambiguous evidence does not replay work. BR-16 owns policy for a proved stalled
run, and BR-17 owns durable answer and delivery-only recovery.

The producer treats an existing snapshot as untrusted input even though Brain
created its path. Before deriving a later phase it performs a descriptor-bound,
single-read validation equivalent to the consumer's file, schema, lifecycle,
and exact-lineage checks. Failing open would let a later progress hook replace a
symlink, permissive file, malformed body, or forged accepted frame with a valid
owner-only snapshot, effectively turning tool activity into acceptance. The
fail-closed writer preserves the bad entry so the coordinator can report its
stable content-free category without changing durable state.

The producer also confines publication itself. It opens every absolute ancestor
without following links, enforces owner-only workspace-cache and observation
directories through those handles, rejects a symlink lock leaf, and performs
lock, temporary, replacement, cleanup, and directory sync relative to the
confined descriptor. New timestamps are clamped to the latest retained boundary
and the constructed snapshot is validated before replacement, so wall-clock
rollback cannot poison later progress.

Stop publication is ordered around the session transaction. The stop hook
settles the content-free completed observation while the exact session is still
`active`, then publishes the private artifact and commits `completed`. The TUI's
terminal transaction requires that exact completed row. This makes the early
observation unconsumable until the stop commit and prevents the completed row or
artifact from becoming acceptable before observation settlement. At a saturated
cursor, an exact terminal no-mutation outcome counts as settlement because the
snapshot cannot advance and the store already represents artifact-only
completion at that retained revision.

Process restart does not by itself prove a stalled native run. Claim selection
therefore leaves expired `launched`, `accepted`, and `processing` rows exactly
unchanged and stops FIFO at that row. Replacing their owner or relaunching from
the prompt would risk duplicate work; BR-16 must establish a positive recovery
policy before either action is allowed.

## Historical: the pre-durable receiver tick used ordered decisions and effects

The former warm-panel executor decomposed one tick into ordered pure decisions
and typed effects. That design made its queue, activity, timeout, and panel
coordination testable while it existed, but BR-14 replaced the executor rather
than extending it. Task 5 removed `receiver::decision`, `receiver::effect`,
`receiver::policy`, the socket queue, activity sampling, interactive completion
coordination, and the related App call sites.

The current rule is smaller: one recurring App tick owns durable FIFO claim,
claim renewal, isolated all-frontend launch, exact completion correlation, and
post-answer cleanup. It never reads a receiver socket, maintains an in-memory
execution cursor, or coordinates with the interactive panel. BR-15 owns
accepted and processing proof, BR-16 owns progressed-run recovery, BR-17 now
separates atomic answer-ready persistence from delivery-only recovery, and
BR-18 removed the final retained endpoint representation while leaving schema
v13 unchanged.

The rule is enforced structurally, not as a compatibility scan. The
syntax-aware production graph rejects receiver-owned endpoint or inbound-job
consumer representations, warm-panel leases, main- or selected-panel access,
screen/activity waits, and interactive controller input or queued prompts.
Mutation controls preserve ordinary interactive input, provider-result and
cleanup queues, and server watchdogs. Every frontend's fresh and native-resume
receiver prompt remains initial launch data for a new isolated controller.

## Commit the portable answer before provider delivery

Receiver lifecycle completion proves that an exact native session stopped, but
it does not itself contain the user-visible answer. Brain therefore requires
both the exact completed session and its bounded owner-only answer artifact.
One immediate transaction appends the portable transcript, freezes the final
delivery envelope, replaces the native binding, moves the job to
`answer-ready`, and releases agent ownership. This boundary is idempotent for
an exact duplicate and fails closed for any identity or content conflict. The
delivery stores immutable private completion evidence for the original job,
sessions, answer, envelope, rendered turn, and lifecycle cursor. Duplicate
validation uses that evidence rather than the mutable conversation transcript
tail or current binding, because later jobs may legitimately advance both.
Provider IO begins only from the committed outbox, so a process crash, cleanup
failure, or sync failure cannot lose the answer or relaunch agent work.

The answer transaction also inserts a content-free, machine-local cleanup row.
Agent ownership ends at `answer-ready`, so post-commit cleanup must not retain or
recreate a claim that would block the next job. Instead, the row preserves the
exact session registration and private artifact identity. It is initially
fenced: no App may release the session or remove artifacts until the originating
exact Brain instance waits for and durably acknowledges confirmed exit of its
exact child. A kill request alone is not proof. Restart takeover requires
authoritative dead-lock reaping to persist the same acknowledgement atomically
before it unlocks that exact session. Reaping compares the complete sampled
session tuple and locked PID inside the same immediate transaction; a replacement
owner makes both acknowledgement and unlock lose together. PID equality,
inequality, and reuse are never handoff proof; a remaining lock makes cleanup
wait.

Confirmed shutdown retry is process-local because only the owning
`AgentController` can prove the exact child exited. Brain therefore moves a
completed controller out of the single receiver tab into a cleanup-only FIFO
with a fixed capacity of eight. One entry receives one attempt per cleanup pass and a
failure rotates behind its peers. This preserves ordinary FIFO progress and
supports multiple shutdown failures without an unbounded controller or private
prompt registry. At capacity, Brain keeps the next completed controller in its
exact tab and does not release its session or artifacts.

Session release and artifact removal have independent success flags. Brain
attempts both after the controller fence opens, and artifact removal may finish
while session release is still pending. Task reload and configured sync wait
for both flags. The row is removed only after those remaining effects succeed.
A later tick or fresh App can finish them without re-entering agent execution.
Sync launch is intentionally at-least-once across a crash after launch but
before row deletion; duplicate sync is safer than discarding cleanup authority.
Cleanup authority is keyed by exact job, not Brain instance. Multiple pending
rows for one instance are therefore independent, and an earlier artifact retry
cannot make a later answer transaction fail or re-block FIFO. For ordinary
launches that fail or lose ownership after crossing spawn, Brain similarly
moves the controller into `LaunchCleanupPending` and durably fences the job via
`Db::fence_uncertain_ordinary_launch` (or atomically releases and terminalizes
once confirmed stopped via `Db::terminalize_uncertain_receiver_launch`) rather
than leaving the job in `Claimed`/`Launching`/`Launched` where a 120 s deadline
or restart could trigger duplicate `RequeuePreAcceptance` agent work. Shutting
down the controller (revoking its launch grant) before retrying fencing closes
the post-fence rotation window; if a post-fence `P -> N` rotation did happen
before process crash, `cleanup/rotated_stale.rs` proves every non-fork rotated
`locked_pid` for the exact scope tuple is dead before releasing both `P` and
`N`, while Branch 2 keeps `'fork'` and `fresh_conflict`
(`recovery-native-session-unavailable`) rows isolated so prior conversation
bindings are never freed by mistake. Fresh-App
discovery orders eligible rows by last attempt, creation time, and job ID. An
incomplete row is durably moved behind the current eligible set before the next
pass. This rotates persistent session, artifact, reload, and sync failures
without weakening exact handoff authority or discarding cleanup progress. A
saturated `i64::MAX` ordering timestamp cannot move forward, so Brain atomically
shifts same-workspace peer timestamps down and retains the failed row at the
maximum. The secondary creation-time and job-ID order remains stable.

The schema-v12 down migration must discharge this authority rather than erase
it. It refuses unacknowledged rows, validates exact unreleased sessions, removes
only each instance's three private artifacts, and then exact-unlocks and removes
registrations before dropping the v12 tables. A filesystem failure leaves v12
and its database authority intact; retry treats already removed exact files as
success. Once authority is discharged, the database transaction removes the
outbox, cleanup table, and `receiver_jobs.response_sender` column, preserves the
remaining schema-v11 job rows, rebuilds the table from the canonical v11 DDL,
and recreates every v11 check, uniqueness rule, foreign key, and managed index.
Source rows that violate that contract roll the database transaction back. The
migration changes `user_version` only after the full downgrade succeeds.

Same-version repair uses only already durable evidence. A legacy cleanup whose
`session_released` flag is one has already discharged the authority protected by
the newer shutdown fence, so repair sets its acknowledgement and permits finish
or downgrade. A legacy row with `session_released` zero remains fenced.

Cleanup path authorization is not a path-string check. Runtime and downgrade
open the raw authorized absolute cache-parent path from the filesystem root,
then walk the cache root and every descendant through no-follow directory
descriptors. They open the target without following it, compare the held target
with the parent-relative no-follow identity, and require a regular file. The
leaf is atomically moved into a private quarantine below the held parent. The
name carries a UUIDv5 tag of the raw leaf bytes and a UUIDv4 nonce, which is
collision-resistant without disclosing the leaf and is rediscoverable after a
crash. The moved entry is opened and verified again, and Brain sets its
directory to owner-private mode `0700`. Because the process umask can reduce
the initial `mkdirat(0700)` mode as far as `000`, creation and retry first
inspect the random bound entry without following links and validate its type
and owner. When permissions prevent the no-follow open, Brain uses portable
flags-zero `fchmodat` relative to the held parent, opens no-follow, and
revalidates device, inode, type, and owner before descriptor mode correction or
use. Recovery therefore does not require `fchmodat(AT_SYMLINK_NOFOLLOW)`.
Each current quarantine name carries a `pending` or `active` phase after its
random nonce. It begins pending. After moving the artifact, Brain verifies the
held directory against its parent-relative name, atomically renames that same
directory to active through the held parent, and revalidates its inode before
any artifact unlink. Recovery promotes a pending directory that contains an
artifact before unlinking it. A pending empty directory proves interruption
before the move and can be removed before normal cleanup continues. An active
or legacy empty directory with a reappeared original name blocks instead of
deleting the replacement. Recovery visits at most 256 total directory entries
and handles up to eight sorted matching quarantines before returning success.
Malformed matching names, a ninth match, the total-entry fence, a nonempty
recovery rescan, original-name reappearance observed
before the final success fence (including after `renameat` reports `ENOENT`),
or either identity differing installs a per-leaf blocked marker and fails
closed. This keeps substitution at any
ancestor or the exact leaf from deleting an outside or replacement response or
observation artifact. Failure preserves runtime cleanup authority, or aborts
downgrade while schema v12 remains intact. Exact-name absence is the only
idempotent `ENOENT` case. After artifact unlink, direct cleanup and recovery
make one final no-follow lookup through the held parent. Success linearizes at
that observation of original-leaf absence and requires that no matching
quarantine remains. If the leaf reappears or the lookup fails before that
point, Brain installs the blocker, preserves the active empty quarantine and
database authority, and fails closed.

Mode `0700` after opening, the atomic rename, and the collision-resistant random
quarantine name isolate private data from other users and from accidental or
ordinary path replacement. The flags-zero chmod used only to recover an
owner-created mode-`000` directory follows the validated name before the
no-follow open and identity recheck. Unix cannot defend this interval from a
malicious process with the same UID: that process owns the parent and can chmod
or modify it, so Brain does not claim absolute same-UID race immunity. Brain
does perform descriptor and parent-relative identity checks after opening and
immediately before removal, and fails closed on every substitution observable
at those boundaries; the durable cleanup row remains the authority for a later
safe retry. Within that threat boundary, this is an observable-boundary
guarantee, not immunity to a new leaf created after the final successful
absence observation or after return.

## Freeze provider payloads before IO and classify ambiguity by provider

Schema v12 establishes one durable delivery row per job and semantic response
kind before provider IO. Authenticated ingress freezes the verified receiving
number or email address in the job before acknowledging the provider. The
serialized answer envelope is derived only from that immutable accepted job,
so later config deletion or changes, user edits, formatter changes, or thread changes cannot alter the
sender, recipients, reply lineage, or body bytes during a retry. Sender identity
is non-secret routing data. Provider account, token, and API-key credentials
stay live and machine-local; the row never stores them. The row stores provider
attempt and acknowledgement metadata but never credentials.
Authenticated ingress is the only normalization boundary. Defensive consumers
use one pure outbound mailbox validator that accepts only Brain's canonical
bare lowercase ASCII address subset. It rejects residual display delimiters,
whitespace and controls, multiple at signs, invalid local-part dots, and empty,
oversized, dotted, or hyphen-misplaced domain labels. Rendering, persisted
envelope decoding, completion preparation, and same-version repair therefore
reject case and display variants as well as malformed values that normalization
would otherwise leave unchanged.
This content-bearing outbox is deliberately separate from content-free public
status and diagnostics.

The schema version is not sufficient proof that this outbox is structurally
current. Same-version startup fingerprints the normalized complete canonical
SQL for both v12 tables and transactionally rebuilds either table for any
contract drift. A raw-value repair runs before typed claim and reconciliation
decoders. Recoverable malformed identities, states, and unsigned times become a
deterministic terminal `invalid-request` outcome; unrecoverable orphan identity
rows are removed. This follows the existing fail-closed corruption policy and
prevents an oldest corrupt row from starving a later valid response while
leaving read-only status mutation-free.
Malformed delivery IDs use at most eight stable UUIDv5 candidates inside the
immediate repair transaction. Candidate zero preserves the original stable
mapping and later candidates add a bounded ordinal. If every identity is owned,
repair removes the corrupt delivery row and the missing-semantic rule
terminalizes its job. Random allocation would make reopen outcomes depend on
timing, while an unbounded probe would let corrupt state delay startup.

Accepted recipient and provider lineage are immutable input, not an internal
store failure. If completion finds a malformed accepted SMS recipient, email
recipient, provider email ID, or optional message ID, the answer transaction
persists a terminal `invalid-request` delivery, failed job, transcript turn,
completion proof, and cleanup authority together. Exact replay returns that
same outcome, which releases FIFO without rerunning completed agent work.
Serialization and database failures still roll the transaction back for retry.

Retry safety depends on provider capability, not a generic transport error.
Resend can repeat the same delivery ID as its idempotency key through the exact
24-hour boundary. Its HTTP 5xx and
`concurrent_idempotent_requests` conflict therefore enter the ambiguous replay
policy, while `invalid_idempotent_request` proves a changed payload and is a
terminal rejection. Twilio create exposes no equivalent key; even a documented
20500 HTTP 5xx can follow provider acceptance, so every Twilio 5xx becomes
terminal ambiguity instead of risking a duplicate SMS.
Only transport failures proved not accepted use the bounded one, five, and 30
minute delays. Curl exits 5, 6, and 7 prove proxy resolution, host resolution,
or TCP connection failed before provider acceptance and are the only nonzero
exit codes promoted to this safe branch. Neighboring initialization, protocol,
server-reply, timeout, and post-request failures remain conservative. Permanent categories remain terminal even when presented on the
definitely-not-accepted branch. Resend ambiguity schedules a retry only when
that retry deadline, not merely the current clock, remains inside the 24-hour
window. Any malformed frozen recipient rejects the whole response intent, and
persisted envelopes validate normalized destinations and static lineage without
echoing their content. The semantic-response lane now claims the oldest due outbox
row independently, reserves bounded executor capacity before committing the
durable IO-start fact, and applies typed results through an exact live-lease
CAS. Start publication is a bounded nonblocking handoff from the event loop. If
that handoff reports a disconnected worker, the operation provably never ran,
so an exact rollback restores the prior attempt state instead of inventing a
lost-result ambiguity. A proved pre-spawn interruption safely requeues without
consuming an attempt. A crash after IO uses the same Resend replay or Twilio ambiguity
decision as an in-process lost result. Notices, controls, and fallback notices
use this same lane and exact provider-result boundary.
Provider-worker construction failure is treated as a bounded delivery result,
not as a pre-attempt release. The unavailable executor retains one exact claim
and publishes a typed definitely-not-accepted transport result on its next
poll. That attempt is explicitly no-IO: it never sets `provider_io_started`, and
its separate exact CAS records the bounded attempt and retry deadline. A delayed
poll, lease expiry, or failed result commit therefore cannot turn local worker
construction into Twilio ambiguity. By contrast, a real provider
acknowledgement followed by a failed durable result commit retains the IO marker;
expiry and reopen then use the provider-specific Resend replay or Twilio
ambiguity decision. Neither recovery path re-enters agent work.

Webhook verification and provider deduplication remain independent ingress
concerns. HMAC comparisons are constant-time, Resend timestamps have a
five-minute tolerance, and provider delivery IDs remain durable keys scoped by
workspace and channel.

## "sync" means cloud sync; the local lookup rebuild is "reindex"

The C5 decision above kept two verbs alive — `/second-brain sync` (rebuild the
derived lookup CSVs) and `/second-brain cloud-sync` (push/pull files across
machines) — and leaned on a clarifying question when a request was ambiguous.
In practice a plain "do a sync please" hit that clarifier every time, which is
exactly the friction the skill is supposed to remove: to a user, "sync" means
one thing — move my files between machines.

So the bundled `second-brain` skill now reserves **"sync" for cloud sync** and
renames the local lookup/metadata rebuild to **`/second-brain reindex`** (script
`reindex.py`, formerly `sync.py`). The lookup CSVs are derived indexes over the
canonical `.METADATA.json` sources, so "reindex" names the operation exactly and
carries no overlap with the file-moving sense of "sync". A bare "sync" / "do a
sync" now routes straight to `brain sync` with no clarifying question; reindex is
reached only by explicitly naming it ("reindex", "rebuild the lookups", "refresh
the derived CSVs"). The `bundles_the_generic_second_brain_skill` guard test in
`src/skills/embed.rs` pins the new nomenclature (reindex present, `sync.py` and
`/second-brain sync` gone, "do a sync" routes to cloud).

## `brain reindex` is a native Rust command, not a bundled script

The skill had long documented `python3 ~/.agents/skills/second-brain/sync.py`
(then `reindex.py`) for the projects/resources lookup rebuild — but that script
**never existed**. The lookup CSVs were hand-maintained by whatever agent touched
them, which drifted: e.g. `has_other_notes` read `yes` for items whose `notes.md`
said "No standalone user notes attached." Only the task/habit half (the `/todo`
Python scripts) was ever real.

We closed the gap with a native `brain reindex` subcommand (`src/reindex/`)
rather than finally writing the Python script. Rationale: it fits brain's
CLI-for-every-action + Rust-TDD ethos; the pure cores (notes.md scanning,
metadata→row mapping, CSV rendering, selection) are unit-tested and the IO walk
is a thin shell; and it gives themed, narrated output. The `--tasks` half still
shells out to the shared `/todo` rule scripts (the canonical, shared
implementation) rather than re-deriving those rules in Rust.

Field notes that shaped the implementation, all found by running it against the
real brain: resource metadata is **heterogeneous** (`year` may be a JSON number
*or* string; the type is keyed `item_type` *or* `type`; fields may be `null`),
so parsing coerces through `serde_json::Value` instead of a strict struct — a
strict struct silently dropped ~15% of records. `notes.md` placeholders come in
several forms (`*No … attached.*` and `(none)`); the italic wrapper is what
distinguishes a sentinel from a real note that merely starts with "No ".
Directory columns are derived from the filesystem path (authoritative over stale
JSON), rows are sorted deterministically (projects by name, resources by
directory), and output is LF-terminated to match `tasks.csv`/`habits.csv` and the
`csv_merge` writer (the pre-existing lookup files were stray CRLF).

## Skill sessions: N ephemeral single-prompt tabs + a per-token flag-file bridge

Daily triage can be long and interactive, so running it inline in the main brain
session blocked everything else until it finished. We moved it into its own
brain-panel **tab** so the pass runs as a background task — and then generalized
that one tab into **skill sessions**, because daily triage is not the only long
prompt a user wants out of their main session (a personal `/email-triage` pass is
the motivating second case).

**Why a general list now, when a dedicated `triage_brain` slot was the earlier
decision.** The original constraint was that a user must not be able to spawn
*arbitrary* sessions, which a dedicated `Option<AgentController>` plus a
two-variant `BrainTab` modelled exactly. What changed is not that constraint but
where it is enforced: sessions are still not arbitrary — each one must be a
**declared definition**, either the builtin daily triage or an entry in the
workspace's `skill_sessions` env array, and a definition already running offers no
way to start again. So the set of possible sessions stays finite, named, and
inspectable, while `BrainPanelState` allows the several *different* long runs a
user really does want in parallel. Receiver and session state stay centered on
the same aggregate's dedicated main controller exactly as before.

**Why definitions are env, not portable config.** A skill session names a prompt
whose skill must actually be installed on *this* machine (`/email-triage` is a
personal global skill, not a brain-bundled one). A definition that travelled to a
machine where the skill is absent would offer a palette row that fails, so the
list is machine-local brain env, alongside the other "what can this machine
actually run" values.

**Why a tab identity rather than a list index or a definition key.** A tab is
addressed by a monotonic `SessionTabId`. An index would let closing one tab
silently repoint the active tab at another; a `SkillSessionKey` would break if the
user edited `skill_sessions` while a session was running. Receiver runs also
need stable identity without pretending their durable job is a configured
skill. Additional Manual tabs use that same counter with their own durable
identity metadata. One checked counter therefore spans all three variants and
never reuses an ID. The rendered strip, `Alt+<digit>` slots, and the `Alt+[` /
`Alt+]` cycle all consume that same insertion order.

**Why final Skill spawn retains its admission and signal.** Preparation alone
does not remove the final ownership waits from the event loop. The shared
controller worker performs those waits, while a role-owned handoff guards the
possible child and its exact cleanup identity. A result may be adopted only by
its original authorized Starting handle and token. This prevents late results
from allocating a replacement tab or retiring a newer run. Completion published
before adoption remains valid. Cancellation retires only that run's slot
before waiting for a worker. Keeping the token available for comparison until
confirmed stop protects a replacement even when shutdown needs several tries.

**Why one collection with distinct metadata.** Controller ownership,
allocation failure cleanup, title ordering, active-controller lookup, and shell
shutdown are shared by Additional Manual, Skill, and Receiver tabs. Duplicating those mechanics
would create two orders and two cleanup paths. Their lifecycle facts are not
identical, so the collection stores a kind enum: Manual metadata owns its
durable mapping ID and startup state, Skill metadata owns its definition key
and completion token, and Receiver metadata owns its durable job and remote
instance identities. Receiver insertion only mutates this collection. It never
invokes the shell selection path. The durable receiver coordinator uses that
narrow insertion and removal surface, so background work cannot select a tab or
change the main view, panel visibility, or keyboard focus.

**Why the session is untracked.** A skill-session tab is ephemeral by
construction. `App::open_skill_session` builds an `AgentController` from a
`LaunchRequest` whose hook metadata carries only `BRAIN_SESSION_DONE_URL` and
`BRAIN_SESSION_TOKEN`. The adapter adds the common workspace identity and agent
kind, but the request has no instance ID, state DB, or response ID. The
session-start bridge therefore never records it, and it is never a resume
candidate. If the shell closes mid-run the session is lost and the user simply
starts it again (and the startup nudge fires again next launch for daily triage),
which is the desired behavior — resuming a half-finished single-prompt run is not
something a user can reason about.

**Why the completion protocol is appended to the prompt.** Daily triage could
carry its POST instruction inside the bundled `/triage` skill because brain owns
that text. brain owns none of a user's own skills, so the protocol travels with
the prompt instead: `skill_session::prompt::launch_prompt` appends the POST
instruction, the env var names, and the `require` convention to whatever prompt was
configured. Any skill therefore participates unmodified, and there is exactly one
protocol rather than one per skill.

**Why a completion signal instead of idle-detection, and why via the brain
server.** "The agent went idle" is unreliable because these passes ask the user
questions. The run therefore POSTs an explicit completion signal (with a one-time
token) once it truly ends. It targets the shared process already attached to the
live TUI; opening a tab never elects or starts a server independently. A localhost
`POST /local/<exact-live-lease>/w/<selected-ingress>/session/done` carries the
exact live TUI's capability and matches the local habits-completion precedent.
Because the server is a *separate process* from the TUI, the signal crosses on
disk and the matching TUI polls it in its existing per-tick loop, the same
poll-of-disk pattern the triage nudge and receiver responses already use.

**Why one signal file per token.** With several sessions open, a single
`triage-done.json` would let whichever run finished first close whatever tab was
listening. Signals are therefore `<workspace-cache>/skill-sessions/<token>.json`
and each tab reads only its own. Since the token names a file and arrives in an
HTTP body, `signal::parse_signal` rejects anything that isn't a safe file name
before it can reach the file system, and the shell clears the whole directory at
startup so a signal orphaned by a crashed run can't close a later tab.

## Palette commands carry a per-command `is_visible` predicate

Command-palette visibility used to be a single growing `match` in
the task-palette catalog builder that special-cased each conditional command inline
when notes/links rows needed selection-specific data. Adding more conditional rows
would have meant extending that match yet again.

Instead each `PaletteCommand` now carries an `is_visible: fn(&TaskPalette) ->
bool` predicate (default `always`). The catalog builder applies the *structural*
gate (`command_in_scope`: task-vs-global, the habit filter, the logs-view whitelist,
the task-actions-modal restriction) and then the command's own predicate. The
conditional logic lives next to the command it governs, new conditional commands
are a one-line predicate, and `TaskPalette` is the single snapshot of TUI state
the predicates read, seeded at open time from the relevant `App` fields.

Dynamic session rows instead come from one shared builder in both catalogs.
`BrainPanelState::all_open_session_rows()` projects every open non-Main tab
(Additional Manual, Skill, and Receiver) with its stable `SessionTabId` and
1-based projected slot hint into `Show <title> session` rows, while Main is
represented by the static contextual **Focus Main** / **Reopen Main** row
(`GlobalAction::ShowMainBrainSession`), so closing one tab cannot redirect a
pending action to a neighbor or a later skill run.
Start uses an immediate workspace-based random title so creating a tab has no
naming step. Rename takes a fresh all-session snapshot, enables only Additional
Manual IDs, and sorts enabled rows before disabled Main, Skill, and Receiver
rows. Close takes a fresh snapshot (`close_session_rows()`) listing every
admitted tab (Main, Additional Manual, Skill, and Receiver) in projected order
plus any waiting skill requests without slot numbers; every Close row is
closeable with zero disabled entries, and Receiver rows show the sender
cancellation warning. Rename validation covers manual titles, including the
reserved Main title `Brain`; skill titles remain their configured display text.

**Why the tab-switch commands exist at all.** `Alt+1` / `Alt+<n>` are the intended
tab switches, but terminal `Alt+digit` handling is unreliable — many terminals
can't distinguish `Alt+1` from a bare `1`, and the encoding varies by terminal
and keyboard layout. In a TUI where a focused brain panel forwards every key to
the child agent, the *reliable* app-level surface is the command palette
(`Ctrl+P` → filter → Enter), so contextual **Focus Main** / **Reopen Main** and
the per-tab **Show \<title\> session** rows (including open Receiver tabs) are
the works-anywhere path; the Alt chords remain as a bonus where the terminal
supports them.

**Why palette rows became owned values.** The row list used to be
`Vec<&'static PaletteCommand>` straight off the const table. A workspace's skill
sessions contribute rows whose labels come from its own env, which cannot be
`&'static`, so `TaskPalette` now builds owned shared `PaletteRow<TaskAction>`
values (number, label, action, shortcut) and splices the skill-session rows into
the brain-tab group. The const table still fixes the order of everything brain declares itself,
and the start rows are omitted for sessions already running — the same pure
`skill_session::runnable` decision that the tab list is derived from, so a row can
never disagree with the tabs that exist.

## Portable-user removal uses a recovery journal, not absent live files

Removing a portable person can update two assignment CSVs and `users.json`, but
the filesystem has no cross-file rename primitive. Moving live files aside
before replacement left a crash window where ordinary readers found files
missing, and best-effort rollback could silently leave a mixed generation.

The grouped transaction now copies mode-preserving backups, stages and syncs
all replacements, and publishes a strict portable journal before touching live
paths. Each installation is an atomic same-directory rename over an existing
live file; assignment files install first and `users.json` last. An ordinary
error rolls the whole group back and reports rollback failures. If the process
stops after journal publication, the next portable-user load restores the old
generation before parsing it. Journal removal is the durable commit point, so
cleanup after that point cannot change the committed result.

The journal travels inside workspace config because another machine may
encounter the interrupted portable state. Its SQLite serialization lock does
not travel: it is derived from the immutable workspace UUID under the
machine-local runtime cache. This boundary avoids syncing lock state while
still preventing concurrent Brain processes on one machine from publishing the
same grouped mutation.

## A single-user workspace adopts its sole person instead of asking

Readiness once treated an empty machine-local `local_user_id` as a setup gap for
every workspace: interactively it prompted for a user ID, and headlessly it
failed with `brain user local <USER_ID> -w <name>`. That is right when the
choice is real, but it produced a bad experience in the common single-user case.
A workspace that reached the users-present / `local_user_id`-empty state (for
example the first portable person was written but the machine-local link was
not) turned *every* later command into a dead end: running `brain skills sync`
printed `workspace <name> needs setup` and told the user to go run a different
command first. The user had already answered every question brain could
meaningfully ask.

When the manifest is present, exactly one portable person exists, and
`local_user_id` was never set, `readiness_action_with_users` now returns
`ReadinessAction::AdoptLocalUser(id)` in every interaction mode. Bootstrap links
that sole person as the machine-local actor under the registry transaction,
notes it on stderr, and continues the original command. There is nothing to ask
when there is only one possible answer, and a read-shaped command such as
`config list` self-heals the registry the first time it runs. This honors the
house rule that a human should never be sent to `--help` or a follow-up command
to do the obvious thing.

The adoption is deliberately narrow so it never guesses over a real decision. A
*nonblank* but unknown `local_user_id` is left as `InvalidLocalUser` (someone
set it wrong; do not silently overwrite), and two or more people with no local
selection still prompt interactively or fail headlessly with the exact repair
commands. Only the unambiguous case, blank id plus exactly one member, is
auto-resolved.

## Skipping the daily-triage nudge is deterministic, not agent-driven

The daily-triage nudge offers three buttons. **Yes** and the sibling "generate
agenda" flow hand off to the brain panel because they involve judgement (which
past-due tasks to defer/drop, which MITs to pick, back-and-forth with the user).
**Skip** does not: "skip triage today" is pure bookkeeping — mark today's
protected Morning Triage occurrence done and spawn tomorrow's, keyed on the
stable `system_key`. There is nothing to decide.

So Skip no longer injects a natural-language prompt (`SKIP_TRIAGE_PROMPT`, now
deleted) into the main session and rely on the agent to run the `/triage` skill's
skip rule. `App::skip_triage` calls
`tasks::triage_habits::complete_managed_triage(Daily)` in-process and reloads the
tables — no panel, no prompt, no agent, no completion signal (nothing is watching
a tab, because no tab opens). The same entry point is exposed as
`brain habits complete-managed-triage <daily|weekly>`, so the button and the CLI
share one Rust path and an agent can perform the skip non-interactively. Using an
LLM to run a fixed CSV mutation was cost and latency with no upside, and it could
fail or drift; a direct call cannot.

Two invariants keep this honest. It **respects `enable_triage_habits`**: with the
feature off the call is a `Disabled` no-op that reads and writes nothing (so a
fork with the feature disabled behaves identically, and the nudge — which itself
only fires when the feature is on — is still dismissed). And it selects the row
by stable `system_key` rather than by id, mirroring the bundled
`apply_sync_rules.py --complete-managed-triage`, so no caller has to know which
occurrence id the current cycle happens to carry.

## Why "managed" protects deletion but not completion

`ManagedTaskError` originally had a `ManagedTaskCannotComplete` arm, so the
ordinary complete paths (`brain tasks complete`, the TUI's mark-complete, the
habits page's done button) refused a managed triage row and pointed at
`complete_managed` instead. That was the wrong line to draw. What Brain owns
about a managed chain is its **existence and cadence**: reconciliation
guarantees exactly one open occurrence per enabled chain, which is why removing,
reviving, and skipping one are still refused (each leaves reconciliation with
nothing coherent to maintain, or silently manufactures a second pending row).
Completion threatens none of that — `complete_habit` marks the occurrence done
and spawns the next from a clone that keeps the `system_key`, which is precisely
what `complete_managed` does. The user doing their own triage and ticking it off
in the browser was being told "managed triage habits cannot be completed
outside triage", which is both wrong and unfixable from where they stood.

So completion is now unguarded everywhere and `complete_managed` is no longer an
exception to a protection — it is just the id-free, `system_key`-keyed entry
point that the nudge's Skip button and the CLI share. The daily-triage nudge
already asks "does any occurrence of the named habit carry today's
`completed_date`?", so a manual completion suppresses the modal with no extra
wiring.

## Why a superseding lease inherits the capability it replaced

`brain habits` elects a background process, attaches a browser-only lease
(`tui_pid == 0`), and hands the browser a URL containing that lease's ID as its
local capability. Starting a TUI for the same workspace replaces that lease with
a real one — and the already-open page cannot know it, so every later request
carried a capability the table no longer recognized and the page died with
`local route not found`. The user's only recourse was to relaunch habits from
the TUI to get a fresh URL.

The lease table therefore records the one capability a superseding lease took
over (`inherited_capabilities`), and `begin_local` accepts either the live
lease's own ID or that inherited one. It is deliberately narrow: one capability
per workspace, only from the background-to-TUI takeover, retired the moment the
holding lease unregisters or expires. Nothing else about the route relaxes —
the ticket still resolves to the *live* lease, so authority revision, generation,
and post-IO revalidation are unchanged, and a capability that never owned the
ingress is still a 404. The alternative (having the TUI adopt the background
lease's ID) would have entangled registration, heartbeat, and unregister
identity for a purely presentational URL.
## Why receiver enablement is persistent intent, not process state

The shared server exists only while at least one workspace TUI lease is live,
so starting or stopping receiver ingress cannot mean starting or stopping a
daemon. Enablement instead belongs to the exact workspace registry record.
CLI start/stop, startup `--with-receiver`, and both command palettes share one
pure transition and one canonical-name plus immutable-UUID transaction. This
keeps CLI and runtime labels in lock-step and prevents a stale selection from
changing a replacement or peer record.

After persistence, a caller may notify an already-running process by generation
and workspace UUID. The process reloads authoritative intent and refreshes only
that live lease; it does not trust a client-supplied boolean. No process or live
lease is a successful no-op because the next registration reads the persisted
value. Route loading also rechecks persistent intent on the exact record before
workspace-sensitive data or the state DB is opened, closing the notification
race. Status deliberately prints intent, TUI liveness, process reachability,
and effective acceptance separately. This preserves TUI-only execution while
durable ingress remains workspace-scoped and the shared process gains no queue
consumer, headless agent, manual lifecycle, or always-on responder.

## Why receiver setup joins machine credentials to portable users by workspace

Provider credentials and public routing origins describe one machine's
connection to one workspace, so setup writes them only into the already
selected schema-v2 machine record. Inbound identity describes a portable
person, so the corresponding phone or email belongs in that workspace's
`users.json`, not in process state or a machine-global allowlist. The setup
planner requires only the address family selected by the channel and carries
an explicit inbound-allowed value for headless parity.

The portable manifest remains the sole owner of ingress identity, which now
serves local capability URLs and lease routing rather than any provider URL.
Only new workspace initialization creates an ingress; attach, rename, alias, and
default changes preserve it. Provider URLs are stable for a different reason:
there is one per channel for the machine, and it is derived from the
machine-global public origin alone.

Guided and headless input converge on one validation boundary before any
write. A public base is an HTTPS origin rather than an arbitrary concatenated
string; selected-channel credentials cannot be blank, and sender phone/email
values are normalized without appearing in an error. Because provider env,
portable users, and frontend hook settings live in separate stores, setup
cannot use one filesystem transaction. It instead snapshots those exact
selected artifacts, holds one persistent workspace-local advisory lock across
snapshot, ordered writes, commit, and bounded rollback, and then releases it.
Acquisition checks its monotonic deadline before every lock attempt and again
before returning ownership. It returns an actionable typed timeout before
snapshot or mutation, including when a free lock is observed at an already
elapsed deadline.
This transaction-wide ownership prevents an identical concurrent after-image
from being mistaken for the failed attempt's bytes. Selected env rollback mutates only the UUID-pinned record, so a
peer workspace update is never replaced by a whole-registry snapshot. Rollback
failures are aggregated rather than hiding the original error.

Only a fully committed setup sends one exact-workspace reload notification.
The notification reuses the generation-bound enablement refresh,
which already reopens authoritative selected state and updates only that live
lease. No setup path elects or restarts the shared process. Since request
handlers load provider and user data only after ingress selection, this reload
mechanism does not introduce cross-workspace cache ownership or weaken the
routing-before-secrets boundary.

Receiver setup places credentials and personal addresses on argv for complete
headless parity, so raw argv is not safe observability data. The logging entry
point centrally redacts those option values and `receiver set` assignments
before both file persistence and verbose mirroring. Env assignments consult the
same `env::is_sensitive` classifier used by config display, including the whole
`agent_capabilities` document and nested MCP credential fields. Names are first
canonicalized exactly as the env command canonicalizes them. Mode-`0600`, exclusive run
log creation is an additional local defense, not a substitute for redaction.

## Why rollout acceptance composes production seams behind fake external edges

A real TUI, PTY, cloud provider, and agent provider would make the rollout
scenario slow, credential-dependent, and timing-sensitive without proving
Brain's own decisions more directly. The Phase 5 acceptance harness therefore
uses real temporary registries, manifests, users, caches, locks, shared-server
control and HTTP routing, task script mutation, CSV reconciliation, triage
configuration, capability planning, and `AgentController`. Only the signed
provider request and agent transport are doubles at boundaries Brain does not
own.

This composition keeps one scenario responsible for the personal-plus-family
lifecycle while focused suites retain exhaustive branch coverage. It also
prevents test convenience from becoming a production acceptance flag or a
second workspace lookup path. Shared-process and watcher transitions wait on
observable conditions with bounded deadlines; they never use fixed sleeps.
The real-rclone complement remains prerequisite-gated and local-only.

## Why identity mapping adopts an existing person instead of only creating one

A legacy workspace assigns work to whatever string its owner typed: `me`, a
first name, an ID that was retired years ago. The rollout's mapping gate used to
treat every unresolved `assigned_to` value as a new person and ask only for a
display name, so the one answer a human most often wants — "that is me, and I am
already in this registry" — could not be given. The result was a duplicate
person for the same human, which the owner then deleted by hand, leaving the
task rows pointing at nobody.

So a mapping answer now chooses between the people who exist and adding someone
new, and adopting an existing person is a first-class outcome. Because the
portable model stores the member ID directly in `assigned_to`, adoption cannot
be recorded in `users.json` alone: it is an `AssignmentRewrites` entry that the
journaled task-schema cutover applies to both CSVs, inside the same transaction
that establishes UUID merge identity, with the retained backup holding the
pre-rewrite values. That is also why the rewrite happens there rather than in an
earlier step: the durable backup is captured before the cutover, and a second
writer between the two would make the backup and the migrated files disagree.

Adoption also removes the old requirement that a legacy assignment value parse
as a portable user ID. `Wife` could previously stall the whole rollout; it can
now be adopted onto `sam` and disappears from the data. Keeping a value as a new
ID still requires exact lower-case kebab case, so the registry never gains a
malformed ID by accident.

The same decision is available outside the rollout as `brain user reassign`,
which is both the headless equivalent of the interactive answer and the repair
for a workspace that already migrated with a duplicate person. It never mutates
`users.json`, so a mistaken value cannot silently create or delete a member; it
reports how many rows moved and writes nothing when none do.

## C6 — habits are excluded from every cleanup pass, enforced at the writer

A habit's pending row *is* the habit. `habits.csv` holds no separate definition
of a recurring habit — only its occurrences — so the single `not_started` row is
the only record of the cadence, the priority, and the `ideal_time`. Completion
appends the next occurrence and the chain walks forward one row at a time.

That makes a habit row look exactly like a stale task to a cleanup pass, and
catastrophic to treat as one: dropping a past-due habit row deletes the whole
chain, silently taking every future occurrence with it. A past-due habit is not
deadwood — it is the normal resting state of a habit the user hasn't gotten to
yet, and being weeks late carries no signal that they want it gone.

This bit us for real: a triage pass dropped 21 live `not_started` habit rows
(daily and weekly chains the user still kept), and because each row was the
chain, the habits simply stopped existing. Nothing errored and nothing was
reported, because deleting a habit row is a perfectly legal CSV write.

So the exclusion is enforced at the writer rather than only asked for in prose.
`remove_task.py` resolves needles through `_csvlib.locate`, which searches
`tasks.csv` *and* `habits.csv`; it now refuses a habit row unless the caller
passes `--habit`, and refuses `--habit` for a task. The bundled `triage` skill
is forbidden from ever passing that flag, so the destructive path is unreachable
from a cleanup pass even if the model misjudges a row. `backlog_task.py` already
refused habits; `cleanup_done_habits.py` only ever removes `status=done` rows
past their 7-day retention window, never a pending one.

The escape hatches keep chains alive instead of ending them: `brain habits skip`
(cadence-aware) and `defer_habit.py` push an occurrence forward, and
`brain habits revive` repairs a chain whose rows are all `done`. Retiring a habit
stays possible, but only as an explicit user decision through `/todo remove`,
never inferred from a row's age.

The recurrence rule this protects is deliberately cadence-preserving: the next
occurrence is the first rung of the `due_date + N × interval` ladder **strictly
after** today. A late completion therefore keeps its original cadence even when
that puts the next occurrence as soon as tomorrow (a 3-day habit due the 2nd and
completed the 4th comes due the 5th), and a rung landing exactly on today is
skipped for a full further interval. Anchoring to the completion date instead
would have drifted every weekly habit off its weekday, so cadence wins;
`recurrence_anchor` in `src/tasks/complete/tests.rs` pins each case.

## C7 — `tasks set` is absolute-value and defer-count-free; `--linear-issue` is a filter

Two capabilities existed only as bundled Python (`list_linked_tasks.py`,
`defer_task.py`), so anything outside the `/todo` skill had to shell into those
scripts or read `tasks.csv` directly. Both are now native, which is what lets an
external caller (a Linear-side skill, a cron job, another agent) drive Brain
through the CLI alone.

**Finding the local mirror of an issue is a filter, not a subcommand.**
`--linear-issue` joins the existing global `Filters`, so it composes with every
view and with `--include-done` / `--include-deferred` instead of inventing a
parallel lookup path with its own output shape. Reaching a closed or parked
mirror — the common case when reconciling a completed issue — is then just the
flags the caller already knows. Matching is case-insensitive exact on the column;
substring matching would let `AVA-17` silently claim `AVA-177`.

**Editing is absolute-value, and deliberately not a defer.** `defer_task.py`
exists to record slippage: it increments `defer_count`, which feeds the
high-defer warnings and the chronic-ignore sweep. But when a tracker moves an
issue's due date, or a title or priority changes upstream, that is not the user
avoiding the work, and counting it corrupts the signal those passes depend on.
So `set` writes exactly the columns named and never touches `defer_count`;
relative, penalty-counting pushes stay with the defer path. The two are different
operations that happened to share a column.

`set` reuses `add`'s flag names so one mental model covers create and edit, and
resolves rows through the same `locate` as `complete` (ID, bare number, or unique
fuzzy name). A no-op edit reports "unchanged" and writes nothing, so a mirror
pass can run repeatedly without churning the file or its `last_touched`. Per
C6, a habit row requires the explicit `--habit` opt-in: rescheduling a habit is
legitimate but must never be something a cleanup pass reaches by accident.

The pure/impure split is `set::plan` (every validation and the exact
before/after list) versus the thin read-modify-write in `set::set_in_root_with_today`,
so all the rejections are unit-testable without a filesystem.

## Env vs. config is a two-question test, and the daily-triage opt-out failed it

Two stores can hold a setting, and "it feels machine-ish" is not a criterion.
[docs/config.md](config.md#deciding-which-store-owns-a-new-variable) now states
the test explicitly, in order:

1. Does the value have to exist *before* a workspace does? Then it cannot live
   inside the workspace it bootstraps — it is **env** (`root`, `sync.*`).
2. Otherwise: must every machine connected to the workspace agree on it? If
   machines may differ, **env**; if they must agree, **config**.

The unit in question 2 is a machine, not a user: one person's laptop and desktop
are two machines on the same workspace, and so are two people's. That phrasing
matters because it explains results that "personal vs. shared" gets wrong. The
receiver credentials (`twilio_*`, `resend_*`, `brain_receiver_public_url`) look
shared — one workspace, one phone number — but exactly one machine serves
ingress for a workspace at a time, and the credentials belong to whichever
machine that is. They stay in env. `default_agent_frontend` is the same shape: a
machine that has only Claude installed must not be dragged onto Codex because
another machine prefers it.

The opt-out for the daily-triage nudge was a CLI flag (`--no-daily-triage-check`)
and failed the test in the other direction. Which shells may nag you about
today's triage is a property of the *workspace*, not of one invocation: if a user
does not want that modal, they do not want it on their laptop this morning and
their desktop tonight. It is now `enable_daily_triage_check` in portable config.

The palette toggle remains, because a TUI that stays open for days needs to
silence the nudge *now* without quitting. It **writes the config value** as well
as the live field: flipping it is the same decision as
`brain config set enable_daily_triage_check=false`, and a user who silences a
recurring nudge does not expect it back at the next launch or on their other
machine. (An earlier revision of this entry made the palette flip
process-scoped; that was wrong for exactly that reason.) A failed write does not
fail the toggle — the running session still honors it — but it is reported,
because quietly turning a persistent choice into a session-only one is worse than
either outcome. `App::skip_daily_triage_check` stays the single field both paths
reach, so they cannot drift.

Nothing is both a flag and a stored variable. A setting with two persistence
stories has two answers when they disagree, which is the exact failure the
CLI ↔ palette parity rule in `AGENTS.md` exists to prevent.

## Personas are keyed by person, and only your own is ever prompted for

`personalization.json` held one unowned object: a name, a role, an org, a
namespace list, tag styles. That schema quietly assumed a workspace has one
user, which stopped being true when workspaces gained portable members. Two
people sharing a family brain had one role and one org between them, and
whichever machine wrote last won.

So the store is now keyed by portable user ID — the same IDs as `users.json` —
with one `Persona` per member. Note that this is not the env-vs-config question
(see the entry above): a persona is not a setting a machine or a workspace holds
one of, it is a fact about a *person*, so the right key is the person. It lives
in portable config because everyone on the workspace should see the same people,
and identity, not location, decides whose values apply.

**Migration keys the legacy object onto its reader.** A version-1 file names no
owner, and the only person who can truthfully claim it is the local user of the
machine reading it: whoever wrote it was sitting at a machine, and on a
single-user brain that is the same person. Migration happens on read (so no
command has to run first) and persists on the next write. An *empty* legacy file
migrates to no personas at all rather than to one blank record — otherwise every
migrated workspace would immediately start nagging its user to fill in a persona
that was never there.

**Reads pick one person; the roster view shows everyone.** Tag styling and the
namespace checklist use the local person's persona, because those are how the
human at this terminal wants their own board and their own project buckets to
read. `brain persona list` is the all-members view, and it is what the bundled
skills call: an agent assisting in a shared workspace needs to know both who it
is serving (marked `(this machine)`) and who else's name might appear on a task.
The roster block deliberately includes members with no persona (as `(unset)`)
and personas whose user has left `users.json`, because a skill silently not
seeing a person is worse than seeing an empty one.

**Only the local person is prompted.** A missing persona is collected by
whatever `brain` command runs next, which is the only moment brain reliably has
the person's attention. Prompting for *another* member's persona on your machine
would be asking you to invent facts about someone else, so those surface instead
as the `other members' personas` optional feature in workspace status. The prompt never
fails the command that triggered it: with no terminal it degrades to one line
naming the fix. `brain persona …` and `brain workspace migrate` skip the gate —
one is already collecting the answer, and the other must not interleave prompts
with a transactional schema change.

The command is `brain persona`, with `personalize` kept as a hidden alias:
"personalize" describes an action on a singular *you*, which is exactly the
assumption that broke.

## `markdown_to_pdf_path` is machine-global, because a machine has one of them

Brain env was per workspace: every value lived in the selected workspace's
record, siloed so one workspace could never read another's. That is right for
almost everything it holds — a receiver URL, a sync block, provider credentials,
a frontend launch command are all things two workspaces on one laptop may
legitimately answer differently.

`markdown_to_pdf_path` was never one of those. It names where the
`markdown-to-pdf` binary is installed on **this machine**. Two workspaces on the
same machine pointing at different copies is not a configuration, it is a
mistake waiting to be discovered. The per-workspace shape produced exactly that:
auto-discovery ran per workspace, so the answer was stored once per workspace,
`brain env` listed the same path under every block as if each owned its own, and
a user who fixed the path in one workspace still had a stale one in the next.

`brain_receiver_public_url` joined it in v4. It was per-workspace only because
each workspace's webhook URL used to carry its own ingress path; once one
machine-wide URL per channel replaced that, a second answer for the origin would
mean a second URL, which is exactly what the change removed.

So schema v3 adds a top-level `env` map for values scoped to the machine, and
the env layer routes reads and writes by scope
(`env::schema::MACHINE_GLOBAL_VARS`); v4 hoists one more key through the same
rewrite. Because `-w` is accepted on every env command, a machine-global write
also *says* it landed once for the whole machine, rather than letting the
selector imply a scope it does not have. The question that decides scope is in
[config.md](config.md#deciding-which-store-owns-a-new-variable) as 2a: *could
two workspaces on the same machine sensibly hold different values?*

**The upgrade runs on the next ordinary command, not on request.** A schema bump
the user has to know about is a schema bump most users never perform. A v2 file
fails the exact-version check, which already routes through `env::migrate`; the
upgrade preserves every record untouched and moves only the hoisted keys. When
several workspaces carried a path, the first in canonical-name order wins. Any
of them would do — they name one binary — but picking *deterministically* means
the result does not depend on which command happened to trigger it, and a retry
after an interrupted run reaches the same answer. A blank value never displaces
a real one, since an empty string resolves as "unset" and hoisting it would lose
the only real path on the machine.

**Read-only probes upgrade in memory and write nothing.** `brain workspace list`
and the status commands are documented as literal read-only probes. Refusing to
report on an old schema would be the worst of both: the user updated Brain and
the first thing they typed failed, with no way forward that a status command is
allowed to take. So `RegistryStore::load_readable` applies the same pure upgrade
in memory, reports normally, and leaves the file for the next ordinary command
to rewrite properly — with its backup and its transaction.

## `brain workspace list` reports health for every workspace unless you name one

The list rendered every registered workspace's identity rows but only the
*selected* workspace's requirements, so on a two-workspace machine the second
one's feature health was invisible — including the setup it was still missing.
The header said "Workspaces" while the body answered a narrower question.

The selector decides the scope, which is what `-w` means everywhere else in
Brain: `brain workspace list` is a machine inventory and reports every
workspace's health; `brain workspace list -w family` asks about one and reports
one. A peer workspace gets its own read-only `CommandContext` built from its
record for the inspection; a peer that cannot be inspected (still needs setup,
unreadable root) renders a one-line note naming the repair command instead of
failing the command. The inventory is exactly where a user looks to discover
that a workspace needs setup, so a half-configured workspace must not be able to
take the listing down with it.

## A registered workspace is set up on first use, not reported as missing

`env.json` rides between a user's machines, so registering a workspace on one
registers it on all of them. The second machine then knew about `family` and
refused to do anything with it: "workspace root ~/family is unavailable; restore
it or detach the workspace". Every fact needed to fix that was already in hand —
the root path, the workspace UUID, and the sync credentials — so the message was
asking the user to perform a setup Brain could perform itself.

`initialize_workspace_directory` now runs before readiness on every ordinary
command: create the root, write the manifest from the UUID the record already
carries, sync, and seed PARA when there is nothing to pull. It is idempotent, so
the steady state costs two filesystem checks.

**The one thing it will not do is invent a root over a missing parent.** An
unmounted volume and a never-created workspace are indistinguishable from the
path alone, and creating an empty workspace over a detached drive would look
exactly like losing the data on it. A missing parent keeps the old error.

**The first sync from a machine is bidirectional.** Startup sync had always been
a pull, which is right for joining an established workspace and wrong for the
machine that *is* the workspace: content created before sync was configured had
never been uploaded, and no pull would ever upload it. The `family` workspace on
the author's laptop sat with an empty sync journal and an empty bucket for
exactly this reason. So the direction is chosen from whether this machine's
journal has any completed run: none means establish (both ways), otherwise pull
only when the root is empty, otherwise leave it to the ordinary startup pull and
the change-triggered push.

**Sync and registry commands opt out.** `brain sync` doing a different sync
first would sync twice and seed CSVs for its own pull to reconcile;
`brain workspace default` writing portable config as a side effect of a registry
edit surprised an acceptance test that (correctly) asserted the opposite.

## An empty read is not a corrupt manifest

`rclone cat` of a missing object exits 0 with no output on some backends. The
remote-identity probe took `success` as "a manifest was read" and parsed the
empty bytes, so a pristine bucket reported
`remote workspace manifest is invalid or incompatible: EOF while parsing a value
at line 1 column 0` and refused every sync — including the first one, which was
the one that would have created the manifest. A brand-new bucket could never be
initialized, and the failure named a data-integrity problem that did not exist.

A successful read of zero (or whitespace-only) bytes now falls through to the
listing, which classifies the remote as empty or manifestless exactly as before.
Bytes that are *present but malformed* still fail closed: those could be a
damaged ownership claim, and refusing is the safe reading. No bytes claim
nothing.

**The setup ownership claim needed the same reading, and did not get it.** The
claim election (`src/sync/identity/claim.rs`) reads
`.config/workspace-claims/<uuid>.json` before publishing, and took `success`
alone as "a claim is already there". On B2 that read succeeds with no bytes, so
the empty stdout was compared against the local manifest, disagreed, and setup
died on `remote workspace ownership claim does not match the local manifest` —
against a bucket holding nothing to disagree with. Every workspace initialized
after the election shipped in 0.35.1 was unable to run `brain sync setup` at all;
older remotes were unaffected only because they already carry a canonical
manifest and never reach the election. Both readers now share one rule, so a
blank claim read means *absent* and the publication proceeds. The post-publish
readback distinguishes the two failures too: a blank readback is a verification
failure that reports rclone's own stderr, not a phantom ownership conflict.

The generalization worth keeping: **whenever Brain decides something from a
remote read, the exit status is not the answer — the bytes are.** A fake that
models a missing object as an error hides exactly this class of bug, which is
why the identity test doubles now return exit 0 with empty output for a missing
object, matching B2.

## Codex could always resume; Brain just never asked

`CodexFrontend::command_for` had built `codex resume <id>` from the start, and the
session store recorded Codex ids like any other frontend. But
`resume_candidate_exists` and `can_resume_response_session` both returned a flat
`Ok(false)`, so no Codex session was ever *selected* for resume. The visible
symptom was an SMS or email conversation that could not continue once the panel
closed: each message began a new session with no memory of the last.

The missing piece was evidence. Claude resumes when a transcript file exists;
Codex offers no
machine-readable session listing at all (`codex --help` has `resume` but nothing
like `session list`), so there was nothing obvious to validate against and the
safe answer was "never".

Codex does record every session on disk, as
`~/.codex/sessions/<YYYY>/<MM>/<DD>/rollout-<timestamp>-<uuid>.jsonl`, which makes
the check the same shape as Claude's: the session is resumable when its rollout
is there. Two details had to be settled empirically before trusting it, because
guessing either would have shipped a check that silently never matches:

- **Which id the filename carries.** A rollout's `session_meta` payload has both
  `id` and `session_id`, and they are *not* always equal — on subagent threads
  `session_id` is the parent. Across 400 real rollouts the filename UUID equalled
  `id` every time, and for top-level sessions `id` equalled `session_id` too.
  Since the session-start bridge ignores payloads carrying a parent, every session
  Brain registers is top-level, so matching the filename resolves the stored id
  whichever field Codex reported it under.
- **That matching must be exact.** The id has to occupy the whole trailing
  segment after a `-`. A prefix match would let one id claim another's rollout and
  resume a stranger's conversation, which is worse than not resuming at all.

The walk descends only to the day level and visits day directories newest-first,
so a live session is found in the first directory examined and an unexpected deep
directory cannot turn one resume check into a full-disk scan.

**Both channels read the same evidence.** `can_resume_response_session` delegates
to the same predicate as the interactive path, so SMS, email, and the panel cannot
drift apart about whether a session can be picked back up.

## An agent frontend's dependency tree is not workspace content

Running the brain panel on OpenCode made it install `@opencode-ai/plugin`'s
dependencies into the workspace it was running in: 3,649 files and 61 MiB under
`.opencode/node_modules`. Correct behavior for OpenCode, and nothing in the
bisync exclude set covered it, so the change-watcher saw thousands of new files
and pushed them. `family-brain` went to 3,286 objects of which **3,262 were
`node_modules`** (24 objects of actual content); `pablo-brain` reached 6,782
objects with **3,435 `node_modules`**, over half its object count.

That last figure recontextualizes the sync-performance work in the PM log: the
"6,700-object remote" whose listing cost motivated `--fast-list` was more than
half agent dependencies.

OpenCode states the intent itself — the `.opencode/.gitignore` it writes lists
`node_modules`, `package.json`, `package-lock.json`, `bun.lock`, and
`.gitignore` — but rclone does not read `.gitignore`. Those paths are now
excluded, with `node_modules/**` left unanchored so it matches at any depth,
whatever tooling a workspace grows. Brain's own bridges under `.brain/hooks/`
stay synced: that is content every machine needs, and a test pins the
distinction.

**The watcher had to learn the same set.** It mirrors the exclude list by
design, and mirroring it *partially* is its own bug: excluded writes that still
trigger produce a debounced sync that transfers nothing, once per agent launch.

The general rule this shares with the hook-script entry above: **anything Brain
or its tooling generates inside a workspace root is a candidate for exclusion,
because a workspace root is a sync surface, not a scratch directory.**

Brain no longer runs OpenCode, and the exclusions stay: a workspace can still
hold a `.opencode/` tree that its owner uses directly.

## The task store must exist before the first sync, not after it

> **Superseded** under protocol 2 by [A root joining the new sync engine is seeded after first contact](#a-root-joining-the-new-sync-engine-is-seeded-after-first-contact).

Root initialization seeded the PARA skeleton and both task CSVs *after* the
startup sync, on the reasoning that a sync which pulls content makes seeding
unnecessary. That reasoning does not hold for the task store: `tasks/tasks.csv`,
`tasks/habits.csv`, and `tasks/SCHEMA.json` are all **excluded from bisync**, so
no sync can ever bring them down. The CSV lane creates the CSVs, and it reads the
schema document to decide how to merge.

So a machine joining an established workspace ran its first sync with no local
document at all: local read `Legacy`, the remote read `Current`, and the merge
refused. `tasks/` was then still completely empty, which made the suggested
`brain workspace migrate` fail too, on `reading required task schema input
.../tasks/tasks.csv`. A fresh machine had no way in.

The task store is now seeded before the sync, and the rest of the skeleton after
it. That split needs one care: emptiness is decided **once**, before Brain writes
anything, and that captured answer drives the later seeding. Re-checking
afterwards would see Brain's own `tasks/` files and skip the PARA directories,
lookup CSVs, and portable config.

**The remote's document wins when there is one.** `resolve_task_schema_document`
fetches it and only falls back to Brain's canonical copy when the remote has
none. A workspace may carry a customized schema, and the document is excluded
from bisync, so seeding the canonical copy over a customized remote would fork
the two with nothing able to reconcile them — the same trap as minting a
`receiver_ingress_id`. Verified against a live remote: a simulated joining
machine ended up with a byte-identical document and the same
`receiver_ingress_id` as its peer.

## Existence is not legacy-ness, and a dead end is never an acceptable state

Seeding the canonical `tasks/SCHEMA.json` flipped every local workspace to
schema `Current`. A remote that had never received the document still read
`Legacy`, because `remote_schema_status(None)` treats *no document* the same as
*pre-v2 document*. The CSV preflight compared the two and refused. The document
is excluded from bisync and was published only by `brain sync setup`, and
setup's own guard then refused too, because it keyed on `state.has_csvs` —
whether CSV files **exist** — as a proxy for whether the remote holds legacy
rows. The remote's CSVs were header-only with the current header: zero rows,
nothing legacy about them. So `brain sync` refused, `brain sync setup` refused,
and the message claimed the data was legacy when it was not. **No command the
user could run would fix it.**

Two rules came out of this:

- **Classify by content, not by existence.** `classify_remote_csvs`
  (`src/sync/csv_merge/remote_csvs.rs`) returns `Absent`, `Current`, or `Legacy`
  from what the CSVs contain. Empty or whitespace-only content proves nothing
  and must not veto initialization. Both the sync preflight and setup's guard now
  refuse only on `Legacy`. Setup pays two extra rclone runs to download the CSVs,
  and only when files are present, so the per-sync fast path is untouched.
- **Brain heals the remote, not just the local side.** When this machine declares
  the current schema, the remote has no document at all, and the remote's CSVs
  hold no legacy rows, the sync **publishes the document** — exactly what setup
  would have done. Requiring a separate command to repair a state Brain itself
  created is the failure, not the missing command. Genuine legacy rows and a real
  pre-v2 document still refuse, and now name `brain workspace migrate` as the
  remedy instead of asserting something false about the data.

The general principle: a state Brain can reach must have a path out that Brain
takes on its own. Auto-heal on sync and on TUI launch; ask the user for nothing.

## A joining machine must adopt portable identity, never mint it

A second machine with the same registry could not open a synced workspace at all.
It created the root, ran the startup sync, and died on `validate local workspace
manifest`, because the sync's identity gate reads `<root>/.config/workspace.json`
and root initialization wrote that file *after* the sync. The step that creates
the identity ran after the step that refuses to run without it.

Reordering alone would have been wrong, and quietly so. `WorkspaceManifest::new`
issues a **fresh `receiver_ingress_id`**, and `.config/workspace.json` is the
first entry in the bisync exclude list — "the separately identity-gated portable
workspace manifest". So a locally minted manifest carries a different receiver
ingress identity from its peers for the same workspace, and the one file that
could correct it is the one file bisync never touches. It would have looked like
success and forked portable identity permanently.

Every other identity write publishes local → remote; nothing ever brought the
manifest *down*. `src/sync/identity/adopt.rs` adds that missing direction:
when the root has no manifest and sync is configured, Brain reads the remote's
manifest, refuses it unless its `workspace_id` matches the registry's, and writes
it locally, preserving `receiver_ingress_id`. Minting from the registry UUID
survives only as the fallback for a remote that has no manifest either, which is
a genuinely new workspace. Identity is now resolved *before* the first sync.

`tests/root_creation.rs` had covered a machine joining a workspace registered
elsewhere, but its own comment scoped it: "With no sync configured, setup falls
back to seeding PARA and the CSVs." The unsynced case, the one that never needed
to adopt anything, was the only one tested.

**Reading a remote file has one rule, in one place.** This was the third lane to
re-derive "success plus no bytes means absent" (`src/sync/identity/read.rs` now
owns it, and the claim lane delegates). The manifest probe learned it, the
ownership claim learned it separately and got it wrong, and adoption would have
been next.

**The failure also has to say what failed.** `validate_local_manifest` wrapped a
perfectly descriptive `ManifestError` in a `context` string, and the workspace
renderer prints only the outermost `Display`, so the user saw four words. Folding
the cause into the message — rather than switching the renderer to `{:#}` — was
the right fix: the renderer's curated top-level messages are deliberate, and a
blanket `{:#}` appended internal cause text to authored messages like the
manual-cleanup warning, which a test correctly caught.

## Nothing created the file every schema decision requires

`initialize_if_empty` seeded a new workspace's PARA tree, both task CSVs, both
id counters, and two lookup CSVs. It never seeded `tasks/SCHEMA.json`, and no
template for one existed anywhere in the repo. Every schema decision reads that
document through `read_required`, so `brain sync setup` died in its baseline
stage on a bare `fs::read` error naming a path, with no hint that the file was
supposed to exist or what should be in it. **Any workspace Brain created itself
could not complete sync setup.** The original workspace was unaffected only
because it predates the workspace system and carries a hand-written document.

Two details made this worth writing down:

- **The workspace was already schema-current; it just could not say so.** The
  seeded CSV headers carry `task_uuid` first plus `task_id`, `assigned_to`, and
  `system_key`, which is exactly what `csv_has_current_identity` wants. Only the
  declaration was missing, so the fix is a document, not a data migration.
- **The one existing document had silently drifted.** It declared `assignee`
  long after the CSVs moved to `assigned_to` — a column
  `csv_has_current_identity` explicitly *rejects* — omitted `task_uuid` and
  `system_key`, and documented a `backlogged_date` that no header has. Its
  version metadata was migrated; its column documentation was not. So the
  canonical document is generated from the same headers Brain writes, and a test
  asserts the documented columns equal those headers and are all known columns.
  Schema documentation that drifts from the columns Brain actually writes is
  worse than none, because it is read as authoritative.

Brain now embeds the canonical document and seeds it write-only-when-absent, the
rule the portable manifest already follows, on both the empty-workspace path and
the ordinary root-initialization path so an existing workspace repairs itself.
**Sync needed its own seed call.** Sync dispatches before the workspace gate, so
it never passes through root initialization: seeding only there fixed every
command except the one that was broken. `command::sync::run` seeds too, which
covers `setup`, `repair`, `status`, and a plain run from one place. A self-heal
that misses the command that needs healing is not one.
`RequirementScope::TaskSchema` reports a workspace still missing it, because
`sync status` had been printing `✓ cloud sync: ready` for a workspace whose next
sync could not possibly succeed. A health check that can say `ready` about a
guaranteed failure is not a health check.

The bundled document stays generic per the house rule: no personal categories,
no names, no absolute paths, no external tracker keys. A guard test enforces it.

## A suggestion without the selector is a suggestion to the wrong workspace

`workspace::suggest` exists so a message composed while `family` is selected says
`brain sync setup -w family`. The rollout was partial, and the gap showed up in
the worst place: the staged-claim message a first-time `brain sync setup -w family`
prints told the user to "run `brain sync setup` again", which on their machine
targets the default workspace. The refusal one step earlier had it right, so a
single screen contained both spellings.

Nineteen literals across sync, tasks, persona, and config bypassed the helper.
They now route through it, and `tests/workspace_suggestion_selector.rs` scans
production source so the next one fails the build instead of a user's afternoon.
The guard needs three judgment calls encoded rather than guessed:

- **Which families are workspace-scoped.** `sync`, `config`, `persona`, `tasks`,
  `habits`, `todo`, `reindex`, and `user` resolve one workspace. `env`, `skills`,
  `server`, and `workspace` are machine-local or registry-level, where a selector
  would be noise, so they are excluded rather than allowlisted case by case.
- **Naming a command is not suggesting one.** "`brain sync init` was renamed to
  `brain sync repair`" must stay bare, so those two literals are listed
  explicitly with that reason attached.
- **Where the source ends.** Cutting each file at the first `#[cfg(test)]`
  looked right and silently skipped everything after an early
  `#[cfg(test)]` helper — including the offending line in
  `src/sync/identity/mod.rs`, so the guard's own first run passed over the bug
  that prompted it. It now cuts only at the trailing `#[cfg(test)] mod tests`.
  A source-scanning guard that quietly reads less than it claims is worse than
  no guard, because its green is load-bearing.

## Brain was pushing its own hook scripts to the cloud on every launch

Every TUI startup reinstalls the lifecycle artifacts (`.brain/hooks/*`,
`.claude/settings.json`, `.codex/hooks.json`) by writing a temp file and
renaming it over the destination. That is correct for atomicity and wrong for
idempotence: renaming gives the file a fresh mtime even when the bytes are
identical. Those files live inside the workspace root, so the change-triggered
watcher saw a change, debounced, and pushed — every launch, forever.

The B2 version history showed it plainly: three launches in one afternoon, three
uploads of byte-identical hook scripts. It also explained a confusing symptom —
"why does the TUI push before it pulls?" The startup pull and the watcher's push
are two independent one-way syncs racing for the workspace sync lock, and the
push kept winning because it was triggered by writes Brain itself had just made
while the pull was still listing a 6,700-object remote.

Installation now compares first and writes only on a difference, so
reinstallation is idempotent on disk as well as in content. The general rule for
anything Brain writes inside a workspace root: **a rewrite is a change to
everything watching the tree, so write only when the content actually changed.**

## Sync output names findings and decisions, not just steps

"Starting rclone sync; live file progress follows…" followed by a long silence is
indistinguishable from a hang, and identical whether the run moved 400 files or
none. Each phase now reports what it *found* and, where it branches, what it
*decided*: the identity probe says the remote belongs to this workspace, the file
sync says how many files differed (or that none did), the merge says how many
rows differed, and a skipped phase says why it was skipped. The counts come from
the same `RunOutcome` the journal records, so the narration cannot drift from
what was persisted.

This is also what makes a live log worth reading, which is what the palette's
**Show sync status** modal tails.

## The sync-log modal shows only a running sync

> **Superseded** under protocol 2 by [Sync is a background service, not a mode](#sync-is-a-background-service-not-a-mode); the modal shows the runner's status.

`Show sync status` used to set a one-line flash ("syncing now (pull)"), which
answered whether a sync was running but not what it was doing. It is now a modal
over the running sync's `current.log`, re-read every frame so it tails rather
than snapshots.

It deliberately refuses to show an *older* run's transcript. A finished run's log
answers "what happened last time?" while looking exactly like the answer to the
question the user asked by opening it — "what is happening now?" — and a stale
transcript that looks live is worse than no transcript. With nothing running the
modal says so in one line. The status line stays a one-liner; the modal is the
place for detail.

Under protocol 2 there is no transcript: the runner records a status, not a
log, and that status is current by construction. So the modal shows the
`brain sync status` report, re-read every frame.

## Brain's own children must name their workspace

A two-workspace machine makes a missing `-w` dangerous rather than merely
imprecise: a command that means `family` and omits the selector silently syncs,
reindexes, or mutates `brain`. Reviewing call sites catches that once; it does
not keep catching it.

So Brain sets `BRAIN_REQUIRE_WORKSPACE` on every child it spawns for its own
work, and a process that sees it refuses to run without an explicit
`-w`/`--workspace`. Any code path that builds a `brain …` command and forgets the
selector now fails loudly the first time it runs, in development, with a message
naming the cause.

It is deliberately scoped to Brain-spawned children. A person typing `brain sync`
should get the default workspace — that is what a default is for — and forcing
`-w` on agent- and skill-issued commands would break every bundled skill. The
agent panel already has a stronger guarantee anyway: it receives
`BRAIN_WORKSPACE_ID`, so a command that resolves a different workspace fails on
identity rather than on a missing flag.

## `BRAIN_WORKSPACE` selects, not just describes

Every process Brain launches already received `BRAIN_WORKSPACE` (the canonical
name) and `BRAIN_WORKSPACE_ID` (the UUID). Only the UUID was *used*, and only to
validate: bootstrap selected a workspace from `-w` or the machine default, then
refused if the result disagreed with the launching UUID.

That made the common case fail rather than work. A bundled skill that runs
`brain config get …` inside a `family` panel passes no selector — 97 of the 98
`brain` invocations across the bundled skills don't — so bootstrap selected the
default workspace and then aborted on the identity mismatch. Safe, in that it
never operated on the wrong brain, and useless, in that the skill just broke.

`BRAIN_WORKSPACE` is now an implicit selector: explicit `-w` wins, otherwise a
Brain-launched process inherits the workspace it was launched for, otherwise the
machine default. It is resolved once in `bootstrap` by filling the parsed
`Cli::workspace_selector`, so selection, readiness, scope checks (`is_some()`),
and suggested commands all read one answer instead of each deciding again. The
UUID check keeps its job: it validates the resolution rather than substituting
for it.

An environment variable is the right carrier precisely because of subagents. They
run in their own shells, and a shell inherits its parent's environment, so any
descendant of an agent panel gets the same workspace without cooperating. The
alternative — teaching 98 skill invocations to pass `-w "$BRAIN_WORKSPACE"` —
would have to be re-taught to every skill anyone ever writes, including the ones
in a user's own `~/brain/.config/plugins/`.

The remaining case — a skill running in a shell Brain never launched — is covered
by current-directory discovery, in the entry below.

## The current directory selects a workspace, the way git finds a repository

`BRAIN_WORKSPACE` covers every process Brain launches. It does not cover the case
where someone starts an agent themselves in `~/family`, or simply types a command
there: with no variable set, `brain sync` acted on the machine default, which on a
two-workspace machine is the wrong brain.

So with neither a flag nor an inherited workspace, Brain walks up from the current
directory and selects the workspace whose registered root contains it. This is
git's rule, and it is chosen for the same reason: the directory you are standing
in is the most reliable available statement of what you are working on, and it
needs no flag, no variable, and no cooperation from the tool being run.

**Nearest ancestor, not first match.** The registry already forbids overlapping
roots, so at most one can be an ancestor today — but the rule is written as
nearest-ancestor anyway, because a rule that only happens to be unambiguous is a
rule that breaks quietly when the constraint changes.

**Symlinks are resolved before comparing.** On macOS a root registered as `/tmp/x`
and a working directory reported as `/private/tmp/x` are the same directory, and a
lexical comparison silently fails to discover it. Both sides are canonicalized,
falling back to the literal path when canonicalization fails (a root on an
unmounted volume, say), which discovers nothing rather than guessing.

**The launching workspace outranks the current directory.** An agent panel opened
for `family` that reads a file under `~/brain` must stay on `family`: otherwise a
`cd` mid-session silently retargets every later command, and the resolution would
contradict the `BRAIN_WORKSPACE_ID` the panel carries — turning a working command
into an identity failure. Precedence is therefore flag, then launching workspace,
then current directory, then machine default: each step is a more specific
statement of intent than the one below it.

**Strict mode is unaffected**, and is checked before any of this. Its job is to
catch a Brain-built command line that forgot `-w`, so it looks at what the command
line actually said — not at what discovery could have recovered. A forgetful code
path that happened to run inside the right directory would otherwise pass and stay
broken.

## rclone marches per directory, which is why sync was slow

> **Superseded** under protocol 2 by [One rclone daemon per workspace runner](#one-rclone-daemon-per-workspace-runner).

A no-change `brain sync` took 19.4 s, of which an equivalent dry-run bisync was
17 s. The first guess — that per-process rclone authentication dominated — was
wrong, and an early measurement made it look like `--fast-list` did not help:
`rclone lsf --recursive` is the same speed with and without it, because that
command already lists recursively.

bisync does not. Its `march` walks both sides **directory by directory**, and on
a bucket backend each directory level is its own list API call. With ~1,000
directories in the workspace, that is ~1,000 round trips to enumerate 6,769
objects that a single recursive listing returns in 2 s.

`--fast-list` is now passed to both remote walks (`bisync_args` and the
change-triggered `push_args`):

| | Time |
| --- | --- |
| Dry-run bisync, default march | 15.6 s |
| Dry-run bisync, `--fast-list` | 6.9 s |
| No-change `brain sync`, before | 19.4 s |
| No-change `brain sync`, after | **7.2 s** |

Its documented cost is memory — the whole listing is held at once — which for
thousands of objects is nothing. Two other candidates were measured and rejected:
`--checkers 32` changed nothing, and excluding the large media library was
*slower*, which confirms the constraint was round trips rather than object count.

The lesson worth keeping: a listing benchmark is only evidence about the command
benchmarked. `lsf` and `bisync` enumerate differently, and testing the cheap one
answered a question nobody had asked.

## The daily-triage nudge shows immediately and is withdrawn if the sync disproves it

> **Superseded** under protocol 2 by [Nothing in Brain waits for a sync](#nothing-in-brain-waits-for-a-sync); the nudge waits at most 5 seconds for one remote check.

The nudge used to wait for the startup sync, so on a sync-configured workspace it
appeared some seconds into the session — after the point where you have started
reading or typing, which is exactly when an interrupting modal is worst. It waited
for a good reason: another machine may have completed today's triage, and the
local `habits.csv` will not know until the pull lands.

Both properties are now available by separating the question from the answer. The
nudge is raised at startup from local state, and the post-sync refresh
*reconciles* it: `resolve_triage_alert` compares whether triage is still
outstanding against whether a nudge is on screen, and opens, withdraws, or leaves
it. A withdrawn nudge flashes why, so the modal disappearing is explained rather
than mysterious.

Withdrawing is the important half. Leaving a stale nudge up invites the user to
answer a question that has already been answered — and answering "yes" re-runs a
triage pass that already ran on another machine. The dismissal only fires for a
`ConfirmKind::RunTriage` modal, so an unrelated confirmation the user opened in
the meantime is never closed under them.

Under protocol 2 the reconciliation is the same, and so is the arming: the
shell defers the nudge until a fresh remote check has nothing left to apply,
or for five seconds at most (see "Why the daily-triage nudge waits for the
startup sync"). The wait is short because the runner, not the shell, does the
pull, so the shell never waits on a transfer.

## Why inbound email identities are parsed as mailboxes, not addresses

`normalize_email` deliberately refuses to guess: it rejects any value with
whitespace, so `pablo@example.com` normalizes and anything else fails. That is
right for a *configured* identity, where a person typed the value and an
ambiguous one should be a validation error. It is wrong for a value lifted out
of a mail header, because `From`, `To`, and `Cc` carry RFC 5322 mailboxes —
`Pablo Sarmiento <pablo@example.com>` — far more often than bare addresses.

Applying the configuration rule at the provider boundary produced two failures
that both look like "email is broken" and neither of which logs a cause. The
sender was rejected as not-allowed, so a normal email from a normal mail client
got HTTP 403 and never reached an agent. And every thread participant failed
the allowlist intersection, so on the paths that did run, the reply had no
recipients and was discarded.

`normalize_mailbox` reduces a mailbox to its addr-spec and then delegates to
`normalize_email`, so exactly one rule decides what a valid address is. The
boundary applies it (`fetch_verified` for the sender and participants,
`allowed_thread_recipients` for both sides of the intersection and the
receiving address); configuration still uses `normalize_email` and still
refuses to guess. This is the email analogue of the E.164 work on the SMS side:
accept the shape the provider really sends, normalize once, compare normalized.

The receiving address matters for the same reason. It is the self-echo guard,
and it comes from free-form env, so a perfectly reasonable
`resend_from_email` of `Brain <brain@example.com>` would have compared unequal
to the address it names and let brain answer its own mail.

## Why an inbound email is converted to text and bounded

The isolated receiver launch receives the email body inside its initial prompt.
Mail from a rich client is often HTML-only, where raw markup buries the actual
message, and the receiving API permits a body far larger than useful model
context. `body.rs` therefore drops `script` and `style` bodies, keeps element
text with block boundaries as line breaks, and caps the result at 16 KiB with
an explicit truncation notice. A plain-text part, when present, is still
preferred and passed through verbatim.

## Why every receiver reply now uses one durable delivery boundary

Isolated answer completion, control commands, and terminal notices derive
recipients from the exact immutable accepted job and freeze one semantic outbox
row in the same transaction as their source-job transition. None starts
provider IO. The separately claimed executor applies one provider-result policy
to every response kind. This preserves acceptance-time response authority, so
no later registry or user change can substitute a different identity.

## The receiver's own address is not a secret it should hide from its owner

Requirement status deliberately reports provider values as present or absent
and never prints them, and that rule is right for a credential. It was also
being applied to `twilio_from_number` and `resend_from_email`, which are not
credentials: they are the number and the address the receiver *publishes*, the
ones a person has to type into their phone or their mail client to reach it.
Answering "is it set" and refusing to answer "what is it" left the owner of the
workspace re-reading `brain env get` for a value brain already knew.

`brain receiver email` and `brain receiver phone` print exactly that value,
bare and unstyled on stdout, because the point of naming a channel is to pipe
the answer into something else. Routing by destination made the value load-
bearing as well as publishable — it is what selects this workspace out of every
workspace sharing the machine's one URL — which is one more reason the owner
gets to read it rather than only confirm it exists. A missing address is an error that names the
variable and both ways to set it, mirroring `receiver url`'s missing-origin
message rather than printing an empty line. The three real secrets
(`twilio_auth_token`, `resend_sending_api_key`, `resend_full_access_api_key`,
`resend_webhook_signing_secret`) are
still never printed by any of these commands, and an integration test asserts
it.

## Bare `brain receiver` is machine-wide because receiver configuration is

Every other receiver subcommand acts on the selected workspace, which is
correct for a mutation: enabling ingress for the wrong workspace is a real
mistake. But one machine hosts several workspaces, each with its own providers
and published addresses, and the question the bare command answers — what is my
receiver set up as — is almost never about exactly one of them. So bare
`brain receiver` opens with the machine's own webhook URLs, which belong to no
workspace, then reports every registered workspace and lets `-w` narrow those
blocks, the
same shape `brain workspace list` already uses, down to sharing its
`workspace::peer_context` helper for building a read-only context per record.

That sharing carries the failure rule with it. A half-configured peer must not
take the inventory down: an unreadable record reports `unavailable` with its
repair command and the listing continues. The liveness probe follows the same
principle in the other direction. When the shared process cannot be asked, the
block says `live state unavailable` instead of printing `Server not running`,
because inventing a fact about a process nobody reached is worse than admitting
the gap — the user would go looking for a stopped server that is running fine.

## A receiver command must be the whole message, and the two act at different times

A sender with no screen has exactly one input: the message body. So brain reads
`/new` and `/restart` out of it — but only when the command is the *entire*
message. Matching a prefix or a substring would let "what does /new do?" and
"restart the sync and tell me how it went" be silently obeyed instead of
answered, and the sender would get no reply to a question they are waiting on.
On this channel, swallowing a real message is the worst available failure, so
the match is exact (whitespace and case forgiven, because a phone adds a
trailing newline and capitalizes the first letter without being asked).

The two commands are applied at different points, which looks inconsistent
until you ask what each is *for*.

`/restart` is a rescue. Its entire value is immediacy: the sender is stuck
behind a backlog and wants out. Queueing it behind the very backlog it clears
would make it a no-op, so the durable coordinator finds and applies it before
any new dispatch gate. It still does not interrupt the answer in
flight (that message is being worked on, not stuck), and it keeps anything
sent after it, because that is work nobody asked to abandon. The cut is through
the queue, not a wipe of it.

`/new` is a conversational boundary. Its entire value is *where* it lands, so it
waits its turn and is applied only between messages. Applied immediately it
would cut mid-answer, discarding a reply someone is already waiting for and
placing the boundary somewhere the sender did not choose.

The commands are represented as durable jobs, not runtime-only intentions.
`/new` atomically retires only the exact logical conversation key, creates an
empty unbound replacement, and moves later unclaimed work in that conversation
onto it. `/restart` atomically fails every older unclaimed queued or
pre-acceptance retry job in the addressed workspace, even when an older job
belongs to another actor, channel, or conversation, then establishes the fresh
boundary only for the command's exact conversation. The active owned run,
later arrivals, and every other workspace remain unchanged. All conversation
records, transcripts, and bindings remain stored, including the records behind
unrelated older jobs failed by the workspace-wide queue cut, so a mistaken
command does not destroy history.

The restart scan and ordinary claim are separate event-loop stages, so their
database ordering must close the ingress gap between them. The claim uses
`BEGIN IMMEDIATE` and checks queued exact restart controls before selecting a
FIFO candidate. SQLite therefore produces two valid orders: ingress commits
first and the claim refuses, or the claim commits first and later ingress
preserves that legitimately active job. There is no order in which a restart
is visible yet older backlog becomes newly active. A claimed `/new` is likewise
allowed to finish after disable, but its success path rechecks intent before
claiming anything from the fresh conversation.

## Email markdown is rendered by a parser we did not write

SMS and email are opposite problems. A phone renders nothing, so markdown is
stripped. An email client renders HTML, so markdown had to be *translated* —
and until now it wasn't: the HTML part escaped the answer and wrapped each
paragraph in a `<p>`, which means every reply arrived with its hashes,
asterisks, and bracketed links intact, as visible punctuation. A structured
answer — the case where email is chosen over SMS in the first place — read
worst of all.

The strip pass (`reply/plain_text/`) is deliberately *not* a parser: it is
line-oriented, cannot fail, and is allowed to miss things, because on SMS a
stray marker is a cosmetic loss. HTML has no such tolerance. Getting nesting,
tables, fences, and entity escaping right is a CommonMark implementation, and
writing one to send email is not this project's work, so `pulldown-cmark` does
it. That asymmetry is the decision: the medium that tolerates being wrong gets
our own code, the medium that does not gets a library.

Two things the library correctly leaves to the caller are handled in
`reply/html.rs`. `pulldown-cmark` passes raw HTML in the source straight
through, which is right for a document you wrote and wrong for one that quotes
an inbound SMS: those events become text, so markup is shown, not run. Link and
image destinations are checked the same way and dropped unless they are
`https:`, `http:`, or `mailto:` — a link is the one thing in an email a reader
is invited to click.

Element styling is a `<style>` block rather than inline `style` attributes.
Inlining survives more mail clients, but reaching it means emitting every tag
ourselves, which is the renderer we just declined to write. A `<style>` block
is honored by Gmail, Apple Mail, and Outlook.com, and where it is ignored the
reply degrades to a correct unstyled HTML document — still structured, still
clickable. Losing the styling is an acceptable worst case; losing the structure
is what we were fixing.

## SMS markdown is stripped in code, not merely asked for in the skill

The bundled skill now tells the assistant to write SMS as plain text, and that
guidance is worth having: text written for a phone is shorter and clearer than
markdown with its markers deleted. But a prompt is a request, not a guarantee.
Models trained to format helpfully will occasionally emit `## Today` and
`**Rent**` anyway, and on SMS the reader sees the punctuation literally. So the
guarantee lives in `server/reply/plain_text/`, a pure pass every outbound SMS
goes through, and the skill's instruction is the optimization on top of it.

Placing it inside `reply::sms` rather than inside the provider transport keeps
the isolated receiver reply and any future SMS body on one shaping boundary,
so no delivery path can quietly post raw markdown. Stripping precedes the length check for the
same reason it exists — four asterisks that render as nothing must not be what
pushes a 480-character answer into a truncated one.

The pass is deliberately not a markdown parser. It is line-oriented, cannot
fail, and never drops text it did not recognize: an unpaired `**`, `2 * 3`, and
`snake_case_name` survive verbatim, because mangling a user's arithmetic or an
identifier is a worse outcome than leaving one stray marker. Code-span and
fenced content is passed through untouched for the same reason — inside code the
markers are data. Where the medium genuinely cannot carry structure, the pass
converts rather than deletes: bullets flatten to one `- ` line (indentation a
phone cannot show is pure character cost) and table rows become comma-separated
cells.

Links are the one place the pass deliberately spends characters instead of
saving them. `[the invoice](https://…)` reduced to `the invoice` is shorter, but
a phone reader cannot click a label, so the answer becomes unactionable — the
opposite of the goal. The URL is therefore kept after the label, and only a
target that is genuinely reachable from a phone qualifies: a relative or local
path (`../areas/money/a.md`) is unreachable there, so it is dropped as noise.

Email is untouched. It has a renderer, `reply::email_html` already builds the
HTML part, and the plain-text alternative there wants the full answer, not a
de-marked one.

## A config variable that another store answers must say so

`brain receiver setup` writes portable `users.json` and never touches
`config.json`. `brain config` resolved `response_email`,
`allowed_sms_senders`, and `allowed_email_senders` from `config.json` alone, so
a receiver that had just been configured end to end — provider credentials,
webhook URLs, an inbound-allowed phone and email — reported all three as
`(unset)`. That output is indistinguishable from a workspace nobody ever set
up, and it is the output a user checks first when they want to confirm setup
worked. The setup had worked; the report was wrong.

Marking the rows "legacy migration input" in the description column did not
save it. A value column that says `(unset)` is read as the answer, and no
amount of explanatory prose next to it competes with a wrong value.

So `brain config` resolves these three from the live roster first and falls
back to `config.json` only when no portable user answers, which is precisely
the pre-migration case that key exists to serve. Three consequences follow.
`brain config get` returns the enforced value, so an agent querying one of
these is not told a stale legacy string. `config list` prints a muted note
naming `users.json` and `brain user`, because a value whose store you cannot
guess is only half an answer. And `brain config set` now **refuses** all three:
writing them to `config.json` persists something nothing enforces, which is the
same silent no-op in the opposite direction — the user would have every reason
to believe they had just set an allow list.

Only `inbound_allowed` identities are reported. That flag is the entire
authorization decision, so rendering a listed-but-disallowed number as an
allowed sender would misreport security state, which is worse than the
`(unset)` this replaced.

## A machine picking its person should be offered the roster, not quizzed

Readiness repair only asks for a local user when the workspace already has
members and none of them is this machine's — a two-person `family` root on a
second laptop, or any workspace whose `local_user_id` was cleared. It asked
`Local user ID (for example, pablo):` and accepted free text, so the one thing
brain knew and the human might not — who is actually in this roster — was the
one thing it did not say. A wrong answer was not rejected at the prompt either;
it travelled into the repair transaction and came back as `local user 2 is not
a portable member`.

So the prompt lists them: `Who is this machine?` with `<n>) <id> (<name>)` per
member, answered by row number. An exact ID still works for anyone who knows
it, and an answer matching neither re-asks rather than ending the command the
user actually ran — being unable to name yourself is not a reason to abandon a
`brain receiver setup`.

The numbering and answer-interpretation are the helpers `brain user` already
used, moved from `command::users::select` down into `users::select` so both
callers share one behavior. A prompt that numbers rows differently from the one
next to it is its own small betrayal.

The fallbacks stay narrow and unchanged. A sole member is still adopted with no
prompt at all, headless still errors with the exact repair commands, and a
roster that cannot be read falls back to the plain ID prompt — readiness repair
is the last thing that should fail.

## One receiver URL per machine, routed by the address the message arrived at

Every workspace's webhook URL used to carry its own opaque ingress:
`https://host/w/<ingress>/sms`. That made the URL self-selecting, which is why it
was built that way. It also made the URL the thing a user had to keep straight.
Setting up a second workspace meant fetching a second pair of URLs, pasting a
different one into each provider portal, and never mixing them up — while the
Twilio number and Resend address *already* differed per workspace and already
identified them unambiguously. The ingress in the path was a second identity for
a question the payload had already answered.

So there is now one URL per channel for the whole machine, `<public-url>/sms` and
`<public-url>/email`, and the workspace is selected from the destination the
provider names: Twilio's `To` against `twilio_from_number`, a Resend payload's
`to`/`cc` against `resend_from_email`. One portal entry per channel, for every
workspace, forever. `brain_receiver_public_url` became machine-global in the same
change, because "one URL" and "a per-workspace origin" cannot both be true.

**Routing reads the payload before the signature is verified, and that is safe.**
It has to: with no identity in the path, the destination is only knowable from
the body. What the unverified destination buys is exactly one thing — which
workspace's signing credential the request is then checked against. A forged
request naming another workspace's number still has to carry that workspace's
own valid signature, so it is rejected exactly as an ingress-scoped forgery was.
Nothing is read, loaded, or delivered on the strength of the unverified value.

The one gap that argument leaves is a machine whose workspaces share a provider
account, and therefore share a signing credential: there, a signature alone
cannot tell two workspaces apart. So after verification, brain re-checks the
now-authenticated destination against the routed workspace's own published
address (`confirm_destination`). That also closes the narrower race where the
registry changes between routing and credential load. Two workspaces publishing
one address is refused outright as ambiguous rather than delivered to whichever
sorted first: guessing there would hand one workspace another's private message.

**What this costs.** A provider request's body is now read before brain knows
whether any workspace answers, so an unavailable or unknown destination no longer
rejects before body IO — only local routes still do. The read stays bounded by
the same 1 MiB limit and the same connection deadline, and the control loop keeps
answering while a body is outstanding, which is the property that actually
mattered. The ingress itself is not gone: it still identifies local
capability URLs and remains the lease-table key a routed provider request
resolves through.

## Interactive programmatic prompts are pasted, not typed

The ordinary interactive `AgentController` input contract sends programmatic
text as bracketed paste, with control characters stripped, so vim-mode
frontends cannot reinterpret message data as editing commands. This decision
followed a historical receiver bug in which character-by-character multiline
input corrupted a reused interactive composer. Receiver runs no longer use this
path: an isolated launch receives its bounded prompt as initial launch data.

## Interactive submit follows pasted input in a separate write

For ordinary interactive follow-ups, paste application and submit are separate
transport writes with a bounded settle interval. Claude historically applied a
paste state update after a submit key received in the same PTY read, leaving
valid text in the composer. The writer thread owns this pacing, so the UI thread
does not block. Receiver runs supply an initial launch prompt and do not use the
interactive follow-up or submit path.

## Historical: a dispatched warm-panel turn needed a terminal escape

The superseded warm-panel receiver once required a timeout because only a
completion signal released its in-memory queue. That policy prevented one
wedged turn from blocking every later message, but it could not prove durable
agent progress. Isolated receiver runs now use exact claim renewal, lifecycle
completion evidence, and child exit. BR-16 remains responsible for recovery of
a progressed run after restart.

## Historical: remote work once locked local panel input

The superseded receiver reused the interactive PTY, so local keystrokes could
enter a remote composer and required an input lock. Isolated receiver work now
owns a background controller and tab. Local input continues to target the user
selected tab, and no receiver-specific input lock remains.

## A hook command may not depend on the working directory

This section records the earlier `.claude/brain-hooks/` repair. The later
workspace-lifecycle migration at the end of this document supersedes its exact
paths and removes the home-directory fallback; the root-anchoring principle
remains current.

Brain registered Claude's lifecycle hooks as `python3 .claude/brain-hooks/<script>.py`,
relative to the workspace root, on the documented assumption that "Claude runs
project hooks from the selected workspace." That assumption was wrong. Claude
runs a hook in the session's **current** working directory, and its Bash tool's
`cd` persists for the rest of the session. So the moment an agent ran something
like `cd ~/brain/projects && …`, the turn-complete hook could no longer be
found.

The historical failure mode was expensive. The hook wrote the completion
artifact the former receiver polled, so a missing command could strand the
in-memory turn after the agent answered. A path that merely looked correct cost
a delivered reply. The current isolated durable runner still depends on an
exact lifecycle artifact, so the root-anchoring principle remains relevant.

The command is now
`python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT:-$HOME/brain}}/.claude/brain-hooks/<script>.py"`.
`CLAUDE_PROJECT_DIR` is what Claude exports for precisely this problem, and it
is correct even for a session Brain did not launch; `BRAIN_ROOT` covers the
launched case; `$HOME/brain` is the last resort. Verified by probing a real
session: with the agent cd'd into a subdirectory, the hook's cwd was that
subdirectory while `CLAUDE_PROJECT_DIR` still named the project root.

**Why not an absolute path.** `.claude/settings.json` lives inside the synced
workspace and is read on every machine, so `/Users/pablo/brain/...` would break
the machine whose root is `/Users/someone-else/brain`. That portability is what
motivated the relative path originally; the variable keeps it while dropping the
working-directory dependency. Codex already used this shape for the same reason.

The general rule: **a path recorded for later execution must be anchored to
something the recorder controls** — an exported root variable — never to
ambient state a tool call can change out from under it.

## Historical: panel activity once distinguished stalled receiver turns

The superseded warm-panel watchdog combined a deadline with PTY screen changes
to avoid abandoning a slow model while eventually releasing a stalled
in-memory turn. That heuristic was frontend-neutral but could not prove agent
lifecycle state. BR-14 removed screen sampling and interactive activity waits;
the isolated durable run now relies on exact lifecycle completion, claim
ownership, and child exit. Progressed-run recovery remains deferred to BR-16.

## Recipient rejection acknowledges email without exposing configured addresses

Resend delivers shared-account events to webhooks used by different apps.
An unrelated recipient is an expected routing outcome, so the email endpoint
acknowledges it with HTTP 200 and `unknown_recipient`. SMS retains its empty
404. Neither public response lists addresses this machine serves. Operational
failures and invalid signatures retain their error statuses; deliberate email
discards carry stable codes and readable messages in JSON and the server log.

The detailed run log gets the address that arrived, every address this machine has
configured for that channel, and the `brain env set` command that fixes it. A
mismatch is then obvious on sight (`brain@new.example` arrived, this machine
publishes `brain@old.example`) instead of requiring the operator to guess which
of the two ends is wrong.

The logged destination is attacker-supplied and unverified at that point, so it
is stripped of control characters and truncated: an unrouted request must not be
able to forge log lines or flood the log. A payload that names no destination at
all is reported as its own fault rather than as a configuration mismatch, since
nothing about the configuration is wrong in that case.

An optional machine-global `resend_recipient_domain` filters email recipients
before exact workspace selection. This deployment policy belongs to the shared
endpoint, while each workspace still owns its exact address and credentials.
Keeping the domain in runtime configuration avoids embedding one installation's
domain in shared source. Wildcards match complete subdomain labels and exclude
the base domain. Only eligible recipients may select a workspace; an unrelated
permitted CC must not authorize a forbidden recipient. No eligible recipient
means HTTP 200 with `recipient_domain_not_allowed`, without provider fetches,
queue writes, or agent work. The acknowledgement grants no processing authority.

## Two Resend keys, because one key cannot hold two permissions

Retrieving an inbound email needs a Resend key with read access; sending a reply
needs one with send access. A single full-access key satisfies both, and that is
what brain assumed. But a full-access key used for sending reportedly fans every
outbound event out to *every* webhook on the account, not just the domain the
workspace cares about — so the natural fix is a sending-only key, which then
cannot read inbound mail. The two requirements pull the single key in opposite
directions and no value satisfies both.

So the capability that needs the stronger permission gets its own credential.
`resend_full_access_api_key` is consulted for retrieval and attachment refresh;
`resend_sending_api_key` sends. Both are required and neither falls back to the
other: a fallback would let a workspace look configured while one of the two
capabilities was silently using a key that cannot perform it, which is exactly
the failure that is invisible until an email stops arriving.

The names carry the scope on purpose. `resend_full_access_api_key` is the one
place a full-access credential is wanted, and saying so in the name means a
reader never has to look up which of the two is allowed to be narrower.

This is least privilege arriving through the front door: the key that reads a
mailbox and the key that sends as a domain were only ever the same value for
convenience, and the webhook fan-out is what made the convenience cost visible.
The rename from `resend_api_key` is deliberately breaking — the email channel
reports `incomplete` until both are set, which is louder and safer than carrying
one key forward into a role it may not have permission for.

A refused retrieval now logs the HTTP status with its likely cause, because
401/403 (a key that cannot read) and 404 (a key from a different account) need
completely different fixes and are indistinguishable from the provider-facing
502 that a bare upstream failure produces.

## A transaction journal is machine-local, even though it lives in a synced root

Brain's multi-file writes (portable users, triage habits, task schema) stage a
journal plus per-file backups *beside* the live files, which puts them inside the
synced workspace root. That was originally described as a feature: another
machine could see the journal and recognize an interrupted publication.

It is not a feature, because recovery is a **rollback**, and a rollback is only
ever correct on the machine that crashed. The journal says "restore these live
files from these backups", and those backups hold that machine's pre-edit bytes.
Transferred to a peer, the same journal makes the peer overwrite its own live
`users.json` with a stranger's older generation and then push the result, so one
interrupted `brain user` edit on one laptop silently reverts the roster for the
whole workspace. If the backups do not arrive with it, recovery instead fails
hard and every load, including inbound receiver requests, reports users
unavailable until someone deletes the file by hand. A journal is the one artifact
whose meaning does not survive leaving its machine.

So the artifact families are sync excludes, in both the bisync argv and the
one-way push: `.brain-*` (every journal plus its staged/backup/restore scratch),
`*.brain-triage-*` (the siblings named after the live file, like
`.tasks.csv.brain-triage-<id>-0.staged`), and `*.transaction.lock` (per-machine
flocks with nothing portable in them). `watch::is_watch_relevant` mirrors them:
mid-transaction is the worst moment to fire a push, since the only thing such a
push could carry is a half-applied group.

Plain `--exclude` changes do not make rclone demand `--resync`; that checksum
safety check belongs to `--filters-file`. Newly hidden records in older listings
can instead look like deletions and trip the deletion guard. The generated-skill
boundary below therefore updates only its excluded records in cached listings,
without resetting user-file history. Previously uploaded excluded objects stay
on the remote and are no longer transferred.

## Managed lifecycle hooks belong to workspaces, and migrations are invisible

Global lifecycle hooks made one workspace's Brain integration visible to every
agent session a user started. Codex also needed a global hook command to infer a
root from ambient environment. That is broader than the behavior Brain owns:
the lifecycle bridge is meaningful only inside a configured Brain workspace.

The current contract installs `agent_session_start_hook.py` and
`agent_session_stop_hook.py` under each existing configured root's
`.brain/hooks/` directory. Claude and Codex keep their hook registration in that
same workspace. Codex requires
project hook trust, so a Codex process launched through Brain carries the
explicit bypass intended for automation that vets its hook sources. Brain owns
and byte-verifies those scripts. The tradeoff is visible: unrelated enabled
project hooks share that bypass, so adding one to a Brain workspace requires the
same review as adding executable project configuration.

Python remains the bridge runtime. All three frontends can execute other
commands, but the existing standard-library bridge already supplies JSON,
SQLite, locking, and atomic publication without a second compiled artifact or
installer path. pi would still need its TypeScript event adapter. Python 3
is treated as an explicit prerequisite and checked by the installers.

Workspace-local registration does not mean every process opened in that
workspace belongs to Brain. Claude and Codex may load the project hooks when
started directly, but those sessions have no Brain instance or response
authority. Their hook commands therefore test for the `BRAIN_ROOT` value that
`AgentController` injects and exit successfully before starting Python when it
is absent. This preserves project-scoped installation without making direct
frontend prompts depend on Brain's runtime environment.

Migration cannot be a release-note chore. Every command except help and version
runs the ordered machine migration table before ordinary dispatch. Each entry
has an `up` and `down` operation, removes superseded state, transforms retained
state, and creates missing target state. Current entries reconcile even after
their version stamp matches, because managed artifacts can be deleted or
rewritten after an upgrade. Workspace-local lifecycle directories remain setup
metadata for empty-workspace detection, so reconciliation before bootstrap does
not suppress first-run PARA and task seeding. An ordinary startup records its
version stamp best-effort: if that machine-local directory is read-only, the
idempotent reconciliation repeats later instead of masking the command's own
diagnostic. The installer still requires its explicit migration and stamp to
succeed. The main installer compares binary versions: the
new binary migrates an upgrade after replacement, while the still-installed
newer binary migrates a downgrade before replacement. This keeps the user out of
the migration protocol in both directions.

Removing a registration does not update an agent process that already read it.
The 0.71 migration therefore removes the global registrations immediately but
replaces the legacy workspace script paths with forwarding shims. A frontend
started before the upgrade can finish its session through the new generic
workspace hook instead of failing on a deleted file. No current frontend
setting points at these compatibility paths, and a later migration may remove
them once the compatibility window is no longer needed.

A skill sync reconciles rather than accumulates, and it recognizes its own
output by a marker rather than by a manifest. Rendered skills share
`.agents/skills` with skills the user writes there by hand, so an installer that
only ever adds cannot tell a deleted plugin's leftover copy from a hand-written
skill: the leftover is re-adopted as user-authored and relinked forever. Every
rendered directory therefore carries a `.brain-rendered` marker file, and a sync
deletes marked directories it no longer produces. A marker inside the directory
was chosen over a manifest in the state DB because it survives a cache wipe,
needs no extra path plumbing for the `--root` sandbox or the cross-workspace
migration, and fails safe in the one direction that matters: anything brain did
not render is unmarked, so the worst outcome of a lost marker is a leftover that
stays, never a user's skill that is deleted. The same asymmetry rules the
frontend sweep, which removes only symlinks that point into `.agents/skills` at
a target that no longer exists.

## Why native completion syncs the agenda instead of leaving it stale

The day's agenda markdown is a snapshot of the CSVs. Every *script* mutator
(`defer_task.py`, `touch_task.py`, …) had always re-synced it; brain's own
native completion never did. Nothing in `brain tasks complete` or the tasks
view's mark-complete touched the file, so the only documented way for a
completion to reach the agenda was `/todo`'s operating principle 7 telling an
agent to notice and rewrite `/tmp/<today>.md` by hand — a freehand rewrite of a
file whose other sections the agent had no reason to reproduce exactly. That is
how a live agenda lost its title, load line, MIT callout, and suggested order
in one edit.

The alternative was to make the staleness *official*: let a native completion
change nothing and wait for the next agenda build to re-derive everything. It
is simpler, and it is what `brain habits skip` still does. It was rejected
because the agenda is not a report you regenerate on demand — the user works
off it, and prints it, for the whole day. A completion that visibly leaves a
done task sitting in "Suggested order" trains the user to distrust the file,
and "the next build will fix it" can be hours away.

So completion syncs, under three constraints that make the sync safe to run on
every mutation:

- **It only rewrites what it owns.** The MIT callout, Suggested order, Cut
  order, Today's habits, and Completed today. The document is parsed into a
  preamble plus `## ` sections and reassembled; anything else, including
  sections brain has never heard of, comes back byte-for-byte. This is the
  property the freehand rewrite could not offer.
- **It is best-effort, never a gate.** The CSVs are already written when the
  sync runs. A missing agenda, an unreadable file, or a broken PDF renderer is
  logged and swallowed. A mutation that succeeded must not be reported as
  failed because a downstream snapshot could not be refreshed.
- **It is idempotent, and silent when there is nothing to do.** Re-running on
  an accurate agenda writes nothing and regenerates nothing, so callers can
  fire it after every mutation without thinking about it.

## Why the agenda sync moved into the binary and Python delegates to it

The task-mutation sync existed in Python and needed to exist in Rust. Keeping
both was the obvious cheap answer and the wrong one: two implementations of
"which lines may I delete from a file the user is reading" drift, and the
drift is invisible until it eats a section.

The logic moved to Rust (`src/tasks/agenda/`) rather than Rust shelling out to
the Python, because the sync is now on brain's own completion path. Depending on
a bundled skill script being installed, and on a `python3`, for a guarantee the
binary makes about its own mutation, inverts the dependency: the skill is
brain's output, not its runtime. In Rust the decision is also a pure function
over parsed markdown and CSV rows, which is where this repo tests things.

`brain tasks sync-agenda` then exposes it, and
`update_agenda_on_mutation.py` became a thin delegator that calls it. The
scripts keep their existing best-effort contract (60s timeout, log and exit 0),
and they gain the configured `agenda_markdown_dir` instead of a hardcoded
`/tmp`. The script's caller-side `backlog` / `restore` actions — which the old
argparse rejected outright, so `backlog_task.py`'s agenda updates had silently
never run — map onto `defer` and `touch`.

## Why the agenda markdown's directory is a declared env variable

`/tmp/<date>.md` is where the agenda lives, and hardcoding it seemed harmless
until a test proved otherwise: an integration test that runs the real binary
against a temporary workspace, with `HOME` and `XDG_CONFIG_HOME` isolated,
still resolved the *machine's* `/tmp` — and rewrote the developer's real agenda
for today from the fixture's two-row CSV. That is the exact corruption this work
was fixing, reproduced by the fix.

`agenda_markdown_dir` (brain env, default `/tmp`) makes the location declarable,
so a test can point it at a temporary directory and an end-to-end test can prove
the wiring without touching anything real. It is env rather than portable config
for the usual reason (see config.md): `/tmp` is a fact about one filesystem. Its
sibling `agenda_dir`, which holds the printable, stays portable config, because
where you file something you print is a preference that should follow you
between machines.

The trap it removes is worth stating plainly for whoever writes the next test:
**any test that runs a mutating tasks command through the binary must isolate
`agenda_markdown_dir` first.** `HOME` and `XDG_CONFIG_HOME` do not cover it.

## Why *every* mutation path syncs the agenda, not just completion

BR-19 wired completion. That left `brain habits skip`, `complete-managed-triage`
(and the daily-triage nudge's Skip button), the habits browser page's done
button, `brain tasks add`, and `brain tasks set` still writing CSVs and walking
away — the same defect, one command over. A rule that holds for one mutation and
not its neighbours is not a rule; it is a coincidence the next contributor will
break. So the seam is now a standing obligation: **a function that writes
`tasks.csv` or `habits.csv` ends by syncing the agenda.**

What each mutation *means* for the plan is a separate, deliberate decision, and
it is not always "drop the row":

- **Completion-shaped mutations drop it and add it to the snapshot.** A daily
  `skip` counts here: cadence-aware skip marks a daily habit done and respawns
  it, so it is a completion wearing a different name.
- **A defer only drops it.** Nothing was finished, so nothing joins Completed
  today.
- **An ordinary field edit changes nothing about the plan.** Renaming a task or
  adding a note is not a statement that it left today, so `set` refreshes the
  CSV-derived snapshots and leaves the authored order alone. The two edits that
  *do* say it left — `--status done` and a `--due` on another day — are read off
  the same `SetPlan` the write already computed, so the decision cannot drift
  from what was written.
- **A creation cannot touch the plan at all.** Only the agenda's author decides
  what is on today's list; a new row just makes the snapshots stale, so `add`
  refreshes those.
- **`revive` provably cannot change today**, because the occurrence it spawns is
  dated strictly after today and the row it revives was completed earlier. It
  still calls the sync — the rule is the rule — and the sync's no-op path costs
  a file read. The test asserts the no-op, so the reasoning stays checked.

To make this reachable everywhere, the agenda targets are resolved from
`(RegistryStore, WorkspaceContext)` rather than a `CommandContext`. The HTTP
habits route holds a verified workspace and its registry but no command context,
and it is a first-class mutation surface; keying on the command context would
have quietly excluded exactly the path a user is most likely to be looking at
while the agenda is open.

## Why `cfg(test)` moves the agenda directory somewhere that cannot exist

`agenda_markdown_dir` defaults to `/tmp`, a machine-shared path that `HOME` and
`XDG_CONFIG_HOME` isolation does not redirect. Three separate times while this
work was being written, a test resolved that fallback and rewrote the
developer's own agenda for today from a two-row fixture CSV — the exact
corruption the feature exists to prevent, produced by the feature.

Explicit isolation per test suite was not enough, because the failure is silent
and the next mutation path added is one nobody remembers to isolate. So the
default itself is now unreachable from a unit test: under `cfg(test)` the
fallback is a path that cannot exist, and any test that needs a real agenda
injects `Targets` directly. Integration tests, which link the library without
`cfg(test)` and can spawn the binary, still isolate explicitly — the fixture
that serves the habits page writes `agenda_markdown_dir` into its own registry —
and a guard test asserts the two branches stay two branches.

## Why the bundled skills stopped shipping Python

`skills/todo/scripts/` held twenty-two Python scripts and `skills/contacts/`
one more. They existed for a good reason — an LLM doing calendar arithmetic in
context gets it wrong, and gets it wrong differently each time — but the shape
was upside down. The scripts were **brain's own output**: rendered and installed
by `brain skills sync`, then shelled back into by `brain reindex --tasks`. A
core command depended on a copy of a skill being installed, and on a `python3`
being present, to do its own job.

They also could not be tested the way this repo tests things. The rules lived in
Python with no Rust test able to reach them, so the one guard that mattered —
that a mutation does what the docs say — was a review obligation rather than a
test.

Everything deterministic in them is now a `brain` subcommand, and the scripts are
gone. The rules, scans, and calendar maths are pure functions over CSV rows;
`brain reindex --tasks` needs nothing but the binary; and each command was
verified against the real workspace before its script was deleted (`chronic`,
`stale-waiting`, `linked`, `backlog`, the monthly-triage state, and both dry-run
passes all returned identical counts, and `tasks chronic --json` was
byte-identical to what `find_chronic_ignored.py` produced).

Three things came out of the port that were not in the scripts:

- **`brain contacts` is workspace-scoped.** `contacts.py` resolved `~/brain`
  directly, so on a machine with more than one workspace it read and wrote the
  wrong book. Nobody noticed because the failure is silent.
- **`backlog`'s `restore` action works at all.** `backlog_task.py` called the
  agenda updater with `backlog` and `restore`, which its own argparse rejected,
  so those agenda updates had silently never run.
- **`brain tasks streak` replaced a personal artifact with a generic one.**
  `track_late_work.py` counted consecutive "late work nights" — a concept from a
  private extension that had no business in core. The primitive underneath (a
  named set of dates, and the length of the run ending today) is generic, so
  that is what core keeps. What the name means is the caller's.

A guard test now extracts every `brain …` command named in any bundled skill —
from code spans only, so prose is not mistaken for a command — and asserts each
one resolves. The skills are instructions an agent follows literally; a renamed
command does not fail loudly, it makes the agent improvise, and improvising
around a task mutation is how a CSV gets edited by hand.

## Why `brain clean` exists

Four bundled skills instructed the reader to run
`bash "$BRAIN_ROOT/.agents/skills/second-brain/cleanup.sh"` at the end of any
session that touched the brain. That file does not exist in this repository and
never did. Every one of those runs either failed silently or was skipped.

Byproduct cleanup is exactly the kind of thing that should not be a script the
skill carries: it is deterministic, it needs no judgement, and it is the same on
every machine. `brain clean` is that command, and its pattern list is
deliberately **conservative and closed** — every entry is an artifact a tool
created and can recreate, recognizable by name alone. Deleting a note someone
wrote is unrecoverable; leaving a stray cache costs nothing. So the list only
grows for things that are unambiguously regenerable, and a name that merely
looks generated (`cache.md`, `pipeline.json`) is left alone.

## Why `brain project` exists, and where it stops

The `second-brain` skill's project flows were prose instructions to hand-write a
JSON file with a fixed field set, hand-move a folder, and remember to reindex
afterwards. Every one of those is mechanical, and every one of them has been got
wrong: a `name` that no longer matches its folder, a `directory` still pointing
at `projects/` after an archive, a status typo that nothing downstream catches,
a lookup CSV that silently stopped mirroring the tree.

So `brain project` owns the record-keeping: `new` writes the scaffold, `set`
validates and writes one field at a time, `archive` moves the folder *and*
repoints the record, and each of them rebuilds `projects-lookup.csv` before
reporting. A `.METADATA.json` the lookup does not know about is the most common
way this tree drifts from itself, so the reindex is not a step a caller can
forget — it is part of the mutation.

**The line is judgement, and it is drawn deliberately.** Which namespace a
project belongs to, what its outcome slug should be, whether the reusable
material has been harvested, whether it is really done — none of that is here,
and none of it should be. The skill still walks the user through those, and the
safety checks before marking a project `done` are still a conversation. What
changed is that once a decision is made, executing it is one command that cannot
half-apply.

`brain project show` is the one addition that is not a straight port. Archiving
used to include a `jq` pipeline over `brain tasks chronic` to answer "did every
open task under this project go quiet?" — a real question, asked in a form
nobody would type twice. It is now a field: `died_quietly`. It blocks nothing;
it exists so archiving a project that *stopped* is a decision rather than a way
of papering over rot.

## Why every receiver-owned reply uses one durable lane

A process-local queue can prove only that work reached another thread. It
cannot prove provider acknowledgement, and a crash between that handoff and a
SQLite update loses the distinction. Final answers, unavailable notices, and
control acknowledgements therefore use the same immutable envelope, exact
claim tuple, pre-provider fence, and provider-result policy. `/new` and
`/restart` insert their semantic replies in the same transaction that changes
conversation and source-job state, so the command boundary and its promised
reply cannot disagree.

Fallback authority is intentionally frozen and narrow. The pure planner sees
only alternate destinations authenticated at acceptance, rejects the failed
provider and attempted recipients, and emits at most one short notice. It never
reads later users, environment, or configuration. Current single-channel jobs
usually have no safe alternate and stop with that content-free outcome. Every
terminal result stores its decision in the source row. If an alternate exists,
the source transition and one unique `fallback-notice` insert commit atomically;
fallback-notice failure is fenced from recursion. Reconciliation and final
pre-provider-IO expiry call the same planner, so restart and timing boundaries
cannot acquire new authority.
An acknowledged fallback row and its same-job failed or ambiguous source with a
stored `fallback-planned` decision are the durable success relation. Repair and
downgrade use that relation, never delivery ordering, to keep the job done and
prevent another send.

Legacy pending-notice conversion has the same error boundary as same-version
repair. Only the typed deterministic render or authorization error may clear the
pending bit and record `notice-no-authorized-destination`; storage failures abort
the transaction so the exact source can retry without notice loss. An existing
semantic delivery is idempotent only when its typed immutable envelope and state
exactly equal that render. Invalid serialization and valid-but-different content
both abort without clearing legacy authority.

## Why unavailable-notice cleanup gating belongs on the outbox row

The durable response is the provider-retry authority, while the receiver job's
cleanup tuple is only the authority to release one exact agent session. Keeping
a second pending bit and notice-writer lease on the job made those two facts
diverge across crashes. Schema v13 therefore inserts the immutable unavailable
response in the same transaction that terminalizes recovery. Its state is
`cleanup-gated` only while an exact cleanup tuple remains, and the exact cleanup
acknowledgement promotes it to `ready` in the transaction that clears that tuple.
No provider failure can replay the agent, and no delivery worker can race ahead
of cleanup.

The v12 upgrade applies that rule transactionally, then removes the pending bit
and its two claim columns. The down migration takes an immediate writer before
schema inspection, maps gated rows back to exact v12 pending state, retains all
representable ready or terminal delivery rows, and rebuilds the canonical v12
tables. This makes both directions idempotent and keeps a crash on one side of
the representation boundary, never between two independent authorities.

## Why receiver observability is a typed post-commit projection

Receiver status must explain durable work without turning private receiver
payloads into a diagnostic API. Brain therefore derives one `ReceiverWorkSummary`
inside a read-only SQLite snapshot using only finite state, count, attempt, and
oldest-row ordering columns. Delivery counts join through jobs in the selected
workspace, so foreign rows cannot affect that projection. All status surfaces consume the same summary and
formatter. An absent or unreadable peer database is unavailable, not zero.

Lifecycle logs follow the same boundary. Each record is constructed from a
finite typed event that has no identity, content, or path field, and is emitted
only after the transaction it describes commits. This keeps rolled-back work
out of diagnostics, prevents IDs from becoming actor or workspace side
channels, and lets `brain server logs` remain the faithful viewer of the
machine-wide infrastructure stream without decoding durable payloads.
Mutation paths retain one finite fact per crossed boundary until commit,
including acceptance plus progress, answer readiness, and delivery
terminalization. A secondary summary read enriches but does not authorize the
record: failure is rendered explicitly as unavailable. Recovery ordinal display
is separately gated by the oldest row's finite `attempt_kind`, so ordinary work
cannot look like recovery zero. Unknown durable delivery or job states are
rejected at lifecycle construction; treating an unrecognized state as failed
would invent a transition the database never committed.

## Why Main is special and Additional session kinds are explicit

Main is a Manual session with persistent identity whose controller slot remains
structurally separate from `SessionTabs` so Main always projects first in
`AdmissionRegistry` whenever admitted and closes into
`MainHistoryState::Reserved` (retaining its durable mapping and native lock
until TUI quit) instead of deleting its mapping or auto-relaunching. Panel
visibility itself is optional and derived strictly from `AdmissionRegistry`, so
closing the last tab collapses the panel to full width. Additional Manual,
Skill, and Receiver entries share one checked, lifetime-monotonic
`SessionTabId` order, while typed metadata keeps their close, rename, and
persistence authority distinct.

Manual mappings record user intent: the same named conversations should return
in the same order after quitting (or after bulk preserve-close via **Close all
manual sessions (keep saved)**). Native `brain_sessions` history records
frontend conversations and locks. Keeping the stores separate lets `/new`,
`/clear`, compaction, or refused resume change a native conversation without
renaming or moving the user's tab. Once Main has a saved mapping, selecting it
with `Ctrl+M` cannot choose a different conversation merely because that one is
more recent. First adoption is the only Main launch that searches recency.

An explicit Additional Close removes its mapping, while closing Main reserves
its exact conversation and orderly shutdown only releases confirmed stopped
mapped locks. Skill sessions remain ephemeral single-prompt runs with their own
TUI-registered completion slot (`skill_session/signal/{mod,slot}.rs`) and no
mapping. Receiver sessions retain exact job-owned cleanup; explicit Close
(`Ctrl+X` or Close picker) routes through `App::close_session_target` into
`Db::cancel_receiver_run` to atomically cancel only that unanswered job (with a
cross-kind final-answer guard and `RECEIVER_CLOSE_WARNING` in the picker). Both
palettes project all open tabs (`all_open_session_rows`, including Receiver
tabs with occupied slot hints), using stable handle/tab identities rather than
positions or skill-definition indices to prevent a stale action from targeting
a neighbor. The shared Close picker takes a fresh all-session snapshot of every
admitted tab plus waiting skills, marks every row closeable, and revalidates
its captured `CloseTarget` on execution.
An Additional rename updates only the mapping title and its live tab label.
The stable manual ID, native frontend session ID, controller, order, and lock
remain unchanged, so Brain's display choice cannot alter frontend conversation
identity.

Manual-session failures use a persistent error banner shared by all main views.
Task-only flashes hid failures triggered from Brain Search, and the next key
cleared them before a view switch could reveal them. The banner owns a separate
status slot and keeps its message until explicit Esc acknowledgement. It does
not occupy the exclusive modal slot, so a background session failure cannot
replace a naming prompt or swallow its cancellation key.

## Why every manual-session generation has a startup guard

A successful process spawn does not prove that the frontend initialized. Main
and Additional manual sessions therefore share a `Starting` / `Established` /
`Failed` state. Brain reuses the existing five-second resume-arrival grace as a
conservative health boundary for fresh generations too: the child must actually
be observed alive beyond that window. A delayed observation of a dead child, or
an unavailable liveness probe, cannot establish a session merely because time
passed. This is a liveness heuristic, not a frontend-specific readiness signal.

Elapsed time or an unexpected child exit alone never infers resume refusal or
triggers an exit-only fresh respawn: only pre-spawn missing history or a
definite resume refusal with proof of no submitted turn permits at most one
explained fresh replacement under the same manual identity (with its own
guard). An early fresh or ambiguous exit instead retains the saved manual
mapping, shuts down the failed controller, releases only confirmed stopped
locks, removes the failed tab (collapsing the panel to full width if empty),
and records retry metadata in `FailedSessionRegistry` without passive respawn
loops. Once a generation is established, normal Additional exit removes its
mapping and normal Main exit retires Main into `MainHistoryState::Reserved`
without auto-relaunching. This prevents initialization failures from deleting
saved chats or creating a process-spawn loop without weakening explicit close
or orderly shutdown behavior.

## Why Brain's pi launch declines project-local trust

pi asks before loading a project's own `.pi` settings, extensions, skills, and
system prompt, and a Brain workspace root always contains `.agents/skills`, so
the first pi panel in a workspace would stop on a trust prompt. A panel that
waits for an answer nobody is watching reads as a hang, and a saved "yes" would
mean pi silently executes whatever a synced workspace later contains.

Brain passes `--no-approve` on every pi launch instead, and hands pi exactly
what it needs on the command line: its lifecycle extension with `-e` and its
rendered skills with `--skill`. pi loads both before trust is resolved, so
declining costs Brain nothing. The user's *global* pi configuration, skills, and
extensions are untouched; only project-local `.pi` resources inside the Brain
root are ignored, which is the same boundary Brain already keeps for every other
frontend's project configuration.

## Why the pi bridge is a CLI extension, not a project plugin

pi discovers project extensions in `.pi/extensions/`, but that directory is trust-gated
and auto-discovered, so a Brain launch would need trust and a directly launched
`pi` in the same root would load Brain's bridge in a session Brain knows nothing
about. Installing it at `.brain/hooks/pi_brain_extension.ts` and passing `-e`
makes the bridge load exactly when Brain launches pi, and never otherwise. It
also puts the bridge beside the three frontend-neutral Python bridges it calls.

## Why one pi flag serves both a fresh and a resumed session

`pi --session-id <id>` opens an existing project session with that exact id and
creates one when it is missing. Brain already owns session identity, so both
`SessionPlan::Fresh` and `SessionPlan::Resume` emit the same flag, and Brain's id
stays authoritative either way. Nothing is lost by the collapse: Brain only
plans a resume after proving pi still holds that session's file, and a fresh
plan uses an id pi cannot already have.

## Why pi reports every requested MCP as unavailable

pi has no MCP mechanism at all; its design note says so explicitly. Reporting a
requested MCP as `advisory-only` there would describe a selection the agent
could choose to honor, and there is nothing to honor. `EnforcementEvidence`
therefore carries "this frontend has no MCP mechanism" as a distinct fact, and
`brain skills status` prints `pi=unavailable` for every requested MCP.

The mirror image is skills: pi is the one frontend whose skill selection Brain
can make exact, because `--no-skills` turns off discovery while an explicit
`--skill` path still loads. When `pi_cmd` is a plain `pi` invocation, Brain
reports those skills as `strictly-selected` rather than advisory.

## Why the pi probe reads the machine's real model catalog

Compatibility probes run with a disposable HOME so they cannot touch or depend
on the user's configuration. That is right for "is this binary new enough" and
"does it advertise the flags Brain appends". It is wrong for the question a
Brain user actually hits first: pi starts fine with no provider credentials and
only fails when the first turn runs, which inside a panel looks like Brain
broke.

So the third check reads the real configuration deliberately, because that *is*
the question. `pi --list-models` prints only models whose provider credentials
resolve, so a table with no rows is exactly the "not configured" signal. It runs
with `PI_OFFLINE=1`, takes no arguments that could change state, and writes
nothing; the cost is one bounded offline read, and the payoff is
`brain tasks doctor` saying "log in to a provider" instead of a panel that dies
on its first turn.

## Why the stored frontend contract is generated, not written out

Three tables constrain `agent_kind` to the frontends Brain knows. Adding pi
meant widening three hand-written `CHECK` lists, and `CREATE TABLE IF NOT
EXISTS` repairs none of them in a database that already exists: the rows would
simply be rejected.

The list is now generated from the frontend registry, and a table whose stored
definition no longer matches is rebuilt when the database is opened. A new
frontend needs no schema edit and no new migration, and the same rebuild runs in
reverse for a downgrade: the pi migration's `down` restores the pre-pi list and
drops the rows only pi could own, so the older binary accepts the database it
inherits.

## Why pi's busy-turn follow-up is Alt+Enter, sent as a CSI u sequence

pi distinguishes two things other frontends conflate. **Enter** while a turn is
running queues a *steering* message, injected into that running turn once it
finishes its tool calls. **Alt+Enter** queues a *follow-up*, delivered after the
agent finishes all of its work.

Brain's `FollowUpAfterActiveTurn` is the second one. The prompts Brain injects
into an open panel (a tasks-view action, a receiver message that arrived
mid-turn) are separate requests, not course corrections for whatever the panel
happens to be doing, and steering would fold them into that work. Alt+Enter is
also strictly safer for the common case: pi's follow-up handler falls back to an
ordinary submit when it is not streaming, so injecting into an idle panel still
just sends the message.

The encoding is not the obvious one. pi reads the legacy `ESC CR` as `alt+enter`
only while its kitty keyboard protocol is *inactive*; with that protocol on, the
same bytes are `shift+enter`, which inserts a newline and submits nothing. Its
key matcher accepts the kitty `CSI 13 ; 3 u` form in both states, so that is
what Brain sends. This was verified against pi's own `matchesKey`, not inferred
from the keybinding table.

## Why `capture/` is a fifth top-level directory instead of a PARA folder

PARA sorts material by actionability, and that sort is a *decision*. The
material a person actually generates during a week (a photo of a whiteboard,
three lines of markdown, a PDF someone emailed them) arrives before that
decision has been made, and forcing the decision at capture time is exactly
what stops people capturing. GTD names the missing piece: an in-basket, whose
entire job is to be the place where undecided things are allowed to sit.

The alternative was `resources/inbox/`, which fails for two reasons. It makes
the in-basket look like reference material, so retrieval treats unfiled scraps
as answers; and `resources/` is agent-organized, which means the one directory
that must tolerate the user's own mess would sit inside the one bucket that
enforces kebab-case topic folders. A sibling of the four buckets keeps the
distinction visible in `ls`: four directories an agent organizes, one the
user does.

`capture/` is deliberately **not** a `Bucket` destination. Nothing is ever
filed into it; the `second-brain` skill routes items *out* of it, into a PARA
bucket or into `tasks.csv`. It is a `Bucket` variant only because the search
view groups by bucket and the in-basket has to be searchable: an answer the
user is looking for is often something they captured last week and never
filed. It sorts **first** for the same reason, recency and unfiledness make it
the likeliest hit, the mirror of Archive sorting last.

## Why Brain guarantees the in-basket exists and nothing more

Brain creates `capture/` and keeps it walkable. It does not name, move,
summarize, prune, or lint anything inside it, and it ships no
`brain capture` command family.

That restraint is the feature. The in-basket's value is that the user can put
anything in it in any shape without a tool having an opinion, and the moment
Brain enforces a convention there, capture becomes a filing decision again,
which is the friction the directory exists to remove. Everything Brain *could* do to
the contents requires reading them and judging what they mean (is this one
note or three? is it reference or a to-do?), which is skill work, not CLI
work. So the code contributes a directory and a search root, and
`skills/second-brain/SKILL.md` contributes the judgment.

The same reasoning is why a processing pass reads every item rather than
classifying by filename, and why it regroups by *idea* before routing: several
files are often one thought, and one file is often a meeting note, a book
recommendation, and "call the plumber" stacked together. A one-file-one-note
assumption would scatter the first case and bury the third.

## Why the in-basket is ensured in two places

`workspace::ensure_capture_directory` runs for the selected workspace on every
command that resolves one, and the `capture_directory` startup migration runs
`up` for **every registered** workspace root. Either alone leaves a gap.

The migration alone is not enough because migrations are machine-scoped and
run before registry bootstrap: an unreadable or absent registry yields no
roots at all, and a root this machine has never had does not exist yet when
the migration walks it; it is created moments later by bootstrap. Bootstrap
alone is not enough because a machine can hold several workspaces and the user
reaches them one at a time; an upgrade should provision all of them, not
whichever one they happen to select next.

Both are idempotent `create_dir_all`s that never touch existing contents, so
running both costs a pair of filesystem checks and removes the case where the
directory the user was told to use isn't there yet.

The migration's `down` removes the in-basket again, **but only when it is
empty**. An older binary simply ignores a directory it does not know about,
which is a far better outcome than deleting a person's notes to make a version
rollback tidy. Emptiness is the whole guard: one file, and the directory stays.

## Why an empty `capture/` does not count as workspace content

`is_empty_workspace` decides whether Brain may seed a root. Because
`ensure_capture_directory` runs before that check, every root Brain touches has
a `capture/` by the time emptiness is evaluated, so counting the directory
itself as content would permanently block first-run seeding for exactly the
workspaces that need it.

`capture/` therefore joins the scaffold set (`SCAFFOLD_DIRECTORIES`) whose
*presence* is ignored and whose *contents* are not: a workspace with
`capture/idea.md` in it holds the user's material and is never seeded over.

## Why a workspace is seeded with `AGENTS.md` and no `README.md`

A new workspace used to get two orientation documents: `AGENTS.md` for an agent
and `README.md` for a person. They said largely the same thing (what the
buckets are, how material flows, the naming conventions), which made the second
one a maintenance liability rather than a second audience served.

Nothing resolves a workspace `README.md`. Every supported frontend reads
`AGENTS.md`, the `second-brain` skill carries the real decision rules, and the
README's only reader was a person who happened to open the folder. A file no
tool reads is the file that goes stale, and both of the author's own workspaces
proved it: when `capture/` landed, their READMEs still described four buckets,
still omitted `tasks/`, and still linked a skills directory that had moved.

So `AGENTS.md` absorbed the layout (one line per top-level directory, plus the
one-way flow into `capture/` and out to a bucket) and the README template is
gone. The human audience loses nothing: `AGENTS.md` opens by saying what the
directory is before it says how to behave in it, and it is now the single place
that answer lives.

Dropping the template is a decision about what Brain **writes**, never a licence
to delete. A workspace that already has a `README.md` keeps it: the moment that
file existed it became the user's document, exactly like an edited `AGENTS.md`,
and no migration removes it.

## Why there is one command palette, and why it lists everything

Brain used to have two palettes with two vocabularies: `TaskAction` for the
tasks and logs views, `SearchAction` for the brain directory. Each hid rows it
judged inapplicable — task rows vanished with no task highlighted, the "Create
PDF" row appeared only on a markdown file, the logs view whitelisted six
commands — and each carried its own catalog, its own `shortcut_for`, and its
own renderer.

That produced two problems a user actually hits. First, **discovery went
backwards**: the palette is where you look when you don't already know how to
do something, and it answered "that isn't possible here" for things that were
perfectly possible one keystroke away. Second, **the two halves drifted**: the
same action carried different labels, different shortcut hints, and in some
cases existed on one side only, so "use the palette" stopped being reliable
advice for a terminal that swallows a chord.

So the two merged into one `Command` vocabulary
(`Global(GlobalAction) | Task(TaskCommand) | Entry(EntryCommand)`) behind one
catalog, one renderer, and one `PaletteControls` set that is the union of what
each surface previously accepted, so no muscle memory was dropped.

The rule that replaced conditional visibility is: **a command's variant says
what it needs, not whether it shows.** Every command is listed in every
context. What context changes is the *wording* ("Mark T123 as complete" when a task is
highlighted, "Mark a task as complete" when none is) and what running a generic
row does first, which is ask. That question is the two target pickers
in `palette/target.rs`.

Two consequences worth stating, because both were deliberate:

- **A target counts only while the view that owns it is showing.** The tasks
  view keeps its selection alive behind the brain directory, but a user looking
  at files is not pointing at a task, so acting on that stale highlight would be
  a surprise. `PaletteContext` is built with that gate, which is why the same
  command reads named from one view and generic from another.
- **The task actions modal keeps hiding rows.** It is the one surface already
  committed to a specific entry, so a habit showing "Defer +1d" would be
  offering something it cannot do. The global palette has the picker as its
  escape hatch; a modal bound to one row does not.

The single exception to "always listed" is a capability the **workspace**
lacks: a single-member workspace has no assignees, so Add task, Reassign, and
Filter by assignee stay out. That turns on how the workspace is configured, not
on what is on screen, which is exactly the distinction the rule is drawing.

## Why the shortcut table names the command each key runs

The invariant — no keyboard shortcut without a command-palette row — is easy to
state and easy to break, because the two live in different files and a new
binding only has to compile.

Rather than trust a convention, `tasks::shortcuts::ALL` now carries a
`commands: &'static [Command]` field per row, and a guard test fails the build
when the palette does not list one. Nothing dispatches through that field; it is
a specification the test reads, which is why it carries an explicit
`allow(dead_code)` outside test builds.

A slice rather than a single command because several bindings legitimately
reach more than one: `t m p w h b a` jumps to seven sub-views, `Alt+H`/`Alt+L`
move focus two ways, `Enter` on a task opens the whole task-scoped slice.

The escape hatch is an **empty** list, and a second guard pins exactly which
rows may use it: cursor movement, paging, panel scrolling, `Esc` dismissing an
error banner, and `Ctrl+P` itself. Those are not commands (they move, scroll, or open the palette), and each says
so in its own description. Pinning the list
means widening it is a visible, deliberate edit rather than a quiet omission.

The same reasoning drove routing the key handlers through
`App::execute_command` / `execute_global_action` instead of reimplementing each
action inline: parity you have to remember is parity you eventually lose, so
the key and the row now run the same code.

The tree sub-view's `→` / `←` / `Space` were the first addition to that exempt
list since it was pinned. They expand, collapse, and toggle a node — movement
and disclosure, not an action on an entry — so they take the declared exemption
rather than inventing a palette row that would do nothing a user could name.
Everything else the tree binds runs an `EntryCommand` that was already listed.

## Why the tree is `Alt+Enter`, not `Shift+Enter`

`Shift+Enter` was what we originally wanted, and it cannot be made to work.

The shell pushes only `KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES`
(`src/tui/runtime/terminal.rs`), and the kitty keyboard protocol **explicitly
exempts Enter from that flag**: its C0-controls table gives Enter the byte
`0xd` for no-modifier, Ctrl, Shift, *and* Ctrl+Shift alike. `Shift+Enter` is
therefore byte-identical to a plain `Enter` — not "unreliable on old
terminals", but indistinguishable on every terminal, including the ones that
implement the protocol fully. (This is the same table that makes `Ctrl+M`
share Enter's byte, which is why `Ctrl+M` needs the protocol; Shift on Enter is
a step beyond what the protocol will report at this level at all.)

Reporting it would need `REPORT_ALL_KEYS_AS_ESCAPE_CODES`, and that is not a
flag we can push for one binding. It stops the terminal sending text as text,
which puts the search sub-view's query line, the brain panel's `key_to_bytes`
PTY forwarding, and every non-ASCII keystroke at risk — an enormous blast
radius for one shortcut, on a surface whose whole job is forwarding a user's
typing to an agent.

`Alt+Enter` arrives as `ESC 0x0D` on every terminal, with no protocol needed.
That is not a guess: `keymap::enter_inserts_newline` already relies on exactly
that byte sequence for the brain-input modal's newline, so the binding is
proven in this codebase before the tree used it.

## Why the tree is a sub-view, not a fourth main view

`MainView::CYCLE` is three, and the tree does not make it four.

The tree is not a *different place*; it is a different way of looking at the
same thing the brain-directory view already shows — the same entries, the same
scope, the same commands. A fourth main view would put it a `Ctrl+L` away from
tasks and logs, as though "the tree" were a peer of "my tasks", and would make
`Ctrl+L`/`Ctrl+H` a four-stop cycle for every user, including the ones who
never open it. So the axis is *inside* the view: `BrainDirView { Search, Tree }`
on `ShellState`, switched with `Alt+Enter`, exactly as the tasks view has its
own sub-view axis (`View::CYCLE`) inside one main view.

That also settles a question the CLI ↔ palette parity rule would otherwise
raise. `default_tui_view` is a *main-view* selector — its declared values are
`tasks`, `brain_dir`, and `brain_llm` — so a sub-view needs no startup surface
of its own, the same way no one can start directly in the tasks view's `week`
tab. The startup target is the brain-directory view; which sub-view it opens on
is a runtime choice, and `Alt+Enter` plus the palette's **Explore** row are both
runtime surfaces. Nothing about the tree is persisted configuration, so there is
no half of a parity pair missing.

## Why the tree is built from the collected entries, not a lazy `read_dir`

The obvious implementation of a directory tree reads each directory when the
user expands it. We build from `picker::App::entries()` instead — the list the
search sub-view already walked.

Three things follow, all of them properties we wanted rather than happy
accidents:

- **Entering the tree costs no disk I/O.** `Alt+Enter` is a state change over
  data already in memory, so it is instant and cannot fail.
- **The tree shows exactly what search showed.** Same scope, same hidden-file
  exclusion, same entries. A lazy `read_dir` would quietly disagree with the
  list the user was just looking at — showing dotfiles the picker hides, or
  material outside the current scope — and "the tree found something search
  didn't" is a bug report, not a feature.
- **The shape of the tree is a pure function.** `build.rs` reads `Entry::is_dir`
  (recorded during the walk) rather than the filesystem, so every question about
  nesting, ordering, and the `../` row is answered by a unit test with no temp
  dir. That is what let the whole model land before the sub-view that drives it.

The cost is that the tree is as fresh as the walk, which is why `Ctrl+R` now
rebuilds **both** sub-views from one walk: a refresh from the tree must not
leave the search list holding a deleted entry, or the other way round.

The single exception is the `../` row. Re-rooting deliberately widens **past**
the current scope, so it is the one action the picker's entries cannot answer
and the one that re-walks. `root::ascend` still ceilings it at the brain root,
so widening can never leave the workspace.

## Why `tui-tree-widget`

The widget is **state-only**, which is the whole reason to take it: `TreeState`
exposes `key_up`/`key_down`/`key_left`/`key_right`, `open`/`close`/`toggle`, and
`selected`, and does no event handling and no filesystem access. Brain keeps the
walk, the keymap, and every decision in its own pure functions (`src/tree/`) and
hands the widget nothing but built items and a selection — which is exactly the
pure/impure split the rest of this codebase follows.

Rejected alternatives:

- **`ratatui-explorer`** — not a tree at all but a single-directory list you
  `cd` in and out of, and it owns its own filesystem reads, input handling, and
  theme. That duplicates `entry`, `open_target`, and `keymap` and would give
  brain a second, differently-behaved idea of what a directory contains.
- **Hand-rolling it** — roughly 150 lines of flattening, opened-set bookkeeping,
  and scroll math that the widget already provides and tests.

It moves together with ratatui: `0.24` is built on ratatui 0.30's split crates,
and each later ratatui line will need its own. See the next section.

**One gotcha, recorded because it costs an hour to rediscover:** `TreeState`'s
navigation (`key_up`, `key_down`, `select_first`, `select_last`) reads the
identifier list the widget recorded on its **last render**, so it is inert until
the tree has been drawn at least once. This is harmless in the running app,
where a frame is drawn between keystrokes, but it means a test must **select
directly** (`ShellState::select_tree_path`, `TreeState::select`) rather than
navigate to the node it wants to act on. A navigation-based test passes
vacuously against an unrendered tree.

The same gotcha is why `input::navigate` restores the previous selection
whenever a move empties it (see below), and why a test that wants to observe
where a vertical move *lands* renders the panel once first
(`tree::input::tests::render_once`) instead of asserting on an unrendered tree.

## Why the terminal crates move together

`ratatui`, `crossterm`, `tui-term`, `tui-tree-widget` and `vt100` name each
other's types in their public APIs: a tree is drawn into ratatui's `Frame`, the
agent panel's widget reads a `vt100::Screen`, and brain matches on crossterm's
`Event`. Two versions of one of them in a build do not fit together, so they
are upgraded in one change: ratatui 0.30, crossterm 0.29, tui-term 0.3,
tui-tree-widget 0.24 and vt100 0.16. Both manifests declare Rust 1.88, the
oldest version that builds that set.

`install.sh` compares the compiler cargo will use with the selected checkout's
`rust-version` before building, because cargo's refusal gives no command. It
rejects only a version it can read on both sides; anything else is left to
cargo, which stays the authority. A compiler named only by `build.rustc` in a
cargo config file is not consulted.

Three corrections came with them in the agent panel:

- Text an agent prints as faint is drawn faint. The older emulator dropped it.
- The block that marks the agent's cursor scrolls away with its line. It used
  to stay on the same row over the history.
- A pane scrolled back further than its own height reports one screen of rows.
  It used to report every row from there to the live end.

The upgrade also changed some things that brain puts back:

- vt100 0.16 draws nothing for U+FFFD, or for a sequence cut short, so the rest
  of the row moved left. `pty_pane/replacement.rs` hands the emulator a
  noncharacter it does draw, and the frame and the text snapshot map it back. A
  byte that cannot start a sequence is still not drawn, as before. The bytes
  that follow a cut sequence are now kept, and a sequence that the end of the
  output cuts short shows U+FFFD too.
- ratatui 0.30 drops control characters, so a tab joined the words on either
  side. `screen_text` draws each tab as one space as text becomes spans. Stored
  text and text sent elsewhere are not touched.
- ratatui 0.30 counts the half-width katakana marks U+FF9E and U+FF9F twice,
  which left a column unwritten and, in the agent panel, hid the next
  character. `screen_text` draws them through a stand-in and gives the cell
  holding one a forced width of one column.
- In the panel, vt100 gives U+17D8 two columns and ratatui counts three, which
  hid the next character. `screen_text` forces the emulator's width on that
  cell. Text brain lays out itself keeps ratatui's count, as it did before.
- ratatui 0.30 writes the column an emoji with U+FE0F covers, without moving the
  cursor, and does not write it again once the emoji goes. A terminal that draws
  the emoji two columns wide shifted the rest of the row. `screen_text` forces
  the width of every wide character and skips the columns it covers, which makes
  a later frame write them again once it goes. A covered cell that is wide
  covers on, so side-by-side emoji in the panel are drawn as before the upgrade.
  The emoji keeps its look. The price is on a terminal that draws an emoji with
  U+FE0F one column wide: the covered column keeps what it showed before, as it
  did before the upgrade. On such a terminal the upgraded ratatui alone draws
  fewer rows wrong, and brain gives that gain back.
- A narrowing leaves history rows at their old width, so a wide character can
  reach past the end of one. `screen_text` leaves its column blank until the
  pane is widened, both at the panel's own edge, which can be the middle of the
  screen, and at the end of the screen's rows. An emoji that only U+FE0F makes
  wide is kept, since a terminal may draw it one column wide.
- ratatui 0.30 draws nothing for a zero-width mark that starts a span, so search
  highlighting could drop the mark of a name and make two names look alike. In a
  picker row a mark takes the style of the character before it. The wrapped
  "Message brain" and task removal text keeps a mark up with its letter at a
  wrap point, so no row starts with an attached mark and no wrap point moves.
  Where U+FE0F would widen its sign past the edge and hide it, every mark taken
  up at that edge is left out. The fit is measured a grapheme at a time, as the
  paragraph lays the row out, not across the whole string.

`vt100` 0.16 drops the second column of a wide character that a narrowing cuts
and keeps the first, and the next erase or overwrite there ends the reader.
Newer tables make more characters wide, so `pty_pane/narrow.rs` blanks a cut
character, on both screens, before the resize. It stays blank until the program
redraws.

These differences are accepted:

- Bold and faint are now exclusive in the panel: bold plus faint keeps only
  faint, bold after faint ends faint, and an underline-color sequence can turn
  text faint.
- The tasks scrollbar thumb is rounded differently.
- CSI E and CSI F now move the cursor.
- A wrapped line that is only whitespace, or that has text and long trailing
  spaces, can take one row fewer.
- Some character widths changed with newer Unicode tables. A mark that those
  tables treat as combining (U+1715 and U+A953, for example) is not drawn, and
  is missing from the panel's text snapshot, when nothing precedes it in its row
  or styled span.
- On brain's own surfaces, wrapping or clipping at the edge can separate a
  half-width katakana sound mark (U+FF9E, U+FF9F) from its kana, because the
  stand-in is its own character to ratatui. A row can start with the bare mark,
  or the mark can be clipped.

## Why the tree widens only when Explore's target is outside the scope

`App::explore_entry` has two paths, and the asymmetry is the point.

`Alt+Enter` explores the entry the search sub-view has highlighted, which by
construction is one of the picker's own entries, so the tree can be built from
what is already in memory: no disk I/O, and the scope carried over intact. But
**Explore is also a palette command**, and the palette's target picker is built
from a fresh walk of *every* bucket (`open_entry_target_picker`), precisely so
it can offer a target when nothing is in context. Rescope the search to one
bucket and pick a path in another and the two disagree: `root::scope_root`
would root the tree at the scoped bucket, `build::identifier_path` would return
an empty identifier for a target that is not under it, and the tree would open
on the wrong bucket with **nothing selected** (blank, if the scoped bucket is
empty).

Neither half can be dropped. Always re-walking would cost the free `Alt+Enter`
entry and lose the scope the user chose; always trusting the scope would break
the promise that "the chosen path is what the tree opens to and selects". So
`root::covers` asks the question once, and only a `false` re-walks. Keeping the
check in `root.rs` next to `scope_root` is what makes it impossible for the two
to disagree about where a given entry set puts the tree.

## Why no movement may leave the tree with nothing selected

`TreeState::key_left` closes the selected node when it is open, and otherwise
**pops the last identifier** to move to the parent. On a depth-0 row there is
no parent, so it pops the selection empty; the vertical moves do the same thing
by a different route, falling back to an empty identifier whenever the widget
has no rendered identifier list to search. An empty selection is not a neutral
state: the widget reserves the highlight gutter only when something is
selected, so the whole tree shifts three columns, there is no cursor to read,
and `Enter` does nothing until an arrow key happens to recover.

`input::navigate` therefore captures the selection before the move and restores
it if the move emptied it. It sits in `navigate` rather than in the `Collapse`
arm because every arm can produce the same state, and because "a movement keeps
a cursor" is a property of movement, not of one key.

## Why a refresh drops a selection the new walk no longer holds

`rebuild` deliberately keeps the widget state, so a `Ctrl+R` that changes
nothing leaves the cursor where the user left it. After a delete that is
exactly wrong: the selection still names the trashed path, the palette offers
`Open '<gone>'`, and `Enter` acts on a file that no longer exists. So `rebuild`
now clears a selection the new entry set does not render: one that is neither
the `../` row's target, nor an entry's own path, nor a directory some entry
sits under (the synthesized levels are rows too, and
`entry::collect` emits no `Entry` for a walk root).

The check reads the entries rather than the built items because that is the
same input `build_items` renders from, so "is this still a row?" cannot drift
from what is on screen.

## Why `Bucket::dir_name` exists

The bucket-to-directory mapping was written three times: the search walk's
roots, the palette's rescope rows, and the tree's derived root, two of them by
lowercasing `Bucket::label()`. Three copies of a mapping are three chances for
one to disagree, and the tree's copy fails *silently*: `scope_root` returns a
path no entry starts with, `group_children` filters everything out, and the
sub-view renders empty with no error anywhere. `dir_name` makes the mapping one
`const fn` next to `label`, and a test pins that it still equals the lowercased
label today, so the refactor changed no behavior and a future divergence is a
deliberate edit in one place.

## Why the tree's colours are a kind, not a rule per view

The tree needed colour, and there were two shapes available: let `view.rs`
decide a `Style` per row, or name the *kinds* of thing a row can be and keep the
colours in one table. We took the second.

`kind::classify(path, is_dir)` answers "what is this" with no colour in it at
all, so it is a pure function over a path and a bool, and every rule in it
(a directory beats its extension, an extensionless name is prose, matching is
case-insensitive) is a one-line unit test. `render::tree_row_style(kind,
hidden)` is the only place a hue appears, which is the house rule the rest of
the palette already follows: a view module never constructs a `Style` from raw
colours. Adding a kind is one enum variant, one arm, and one row in the table;
retuning the palette touches `render/` and nothing else.

Three choices inside it are worth recording:

- **A bare dotfile is a note.** `Path::extension()` returns `None` for
  `.gitignore` (a leading-dot name is all stem), so it falls into the
  extensionless branch and lands with `README` and `LICENSE`. Re-splitting the
  name to call it "config" would mean a second, disagreeing idea of what an
  extension is, for a row the walk does not even show today. `.eslintrc.json`
  *does* have an extension and classifies as data, which is the case that
  actually matters.
- **Hidden is a modifier, not a kind.** A hidden row keeps its kind's hue and
  adds `DIM`. Making `Hidden` a kind would have thrown away what the thing is
  to say only that it is out of sight, and the two facts are independent.
  Synthesized ancestor directories have no `Entry` to read the flag off, so
  they take it from the path with the same rule the walk uses
  (`entry::hidden_below`).
- **A directory's label carries a trailing `/`.** Colour is the fast signal but
  not the only one; the slash keeps folders-before-files legible with colour
  off, and costs one `format!`.

## Why the tree's cursor brightens the row's own colour, in Oklab

`Tree::highlight_style` is applied with `buf.set_style` **after** the row's own
text is drawn, and ratatui's `Cell::set_style` only overwrites a colour the
style actually names. The original `selected_row_style` named
`fg(TEXT_PRIMARY)`, which was harmless while every row was one colour and
destructive the moment rows had hues: the cursor would repaint whatever it
landed on, so the one row you were looking at was the one row whose colour you
could not read. That is why the highlight became `bg(SELECTED_BG)` + `BOLD`
with **no** foreground at all.

Bold-on-highlight reads well for files and does **nothing** for directories:
`tree_row_style(Directory, _)` is already bold, so on the rows a reader moves
through most the cursor changed only the background. The fix is not a constant
foreground again — it is a foreground computed from the row the cursor is
actually on.

**One style can still be per-row.** `highlight_style` is a single `Style`, but
only the selected row receives it (`if is_selected { buf.set_style(…) }`), so a
style derived from *that* row's kind is exactly right. `TreeView` keeps a
`HashMap<PathBuf, Node>` beside `items`, both returned from one
`build::build_tree` call so they cannot describe different builds, and
`selected_row_style()` answers with `render::tree_row_selected_style(kind,
hidden)` each frame. No item rebuild, no per-frame allocation, and nothing
re-walked.

**Oklab, not an sRGB multiply.** `render::oklab` lifts the row's colour by 12.5%
of its Oklab lightness (Björn Ottosson's conversion, implemented directly —
this is one matrix pair and two transfer functions, not a dependency). Oklab is
perceptually uniform, so `amount` means the same amount of brightening on a
near-black row as on a near-white one; the same multiply on sRGB bytes lands
between 1.10 and 1.13 of the perceived lightness across this palette, and by a
different factor for every colour. Only `L` is touched, so the hue survives.

The size of the lift was measured against the palette rather than picked. By
0.18 the two commonest rows — notes and directories — are far enough outside
the gamut to clip to near-white, which discards exactly the colour the
highlight exists to show off. At 0.125 every kind still reads as itself while
gaining a clear step.

Three consequences worth recording:

- **A hidden row stays dimmed under the cursor.** Hiddenness is a fact about
  the file, not about where the cursor is. Dropping `Modifier::DIM` on
  highlight would make a dotted row you are one keystroke from acting on look
  exactly like an ordinary one, at the moment it matters most. The lift is
  measured from the row's own unselected colour, so a hidden row still
  brightens relative to itself.
- **A lift past the sRGB gamut spends chroma, not correctness.** Four of the
  palette's ten colours already sit close enough to a channel ceiling that a
  12.5% lift clamps (`ACCENT_CYAN`'s blue is 255 before it starts). Clamping per
  channel lands on the nearest colour sRGB can show, which moves the hue; the
  alternative — scaling chroma back to stay on the hue line — would make the
  cursor desaturate rather than brighten, which is the opposite of the ask.
  The hue tests therefore assert exactness only where the gamut can deliver it,
  and say so.
- **`selected_row_background()` survives as the no-selection fallback.** With
  no row selected there is no kind to take a colour from, and the widget is
  free to paint whatever row it considers current, so naming a foreground would
  be the original bug again. Its absent foreground is still the load-bearing
  part and still has its own test.

## Why showing hidden files is a second walk, not a wider `collect`

`collect` prunes dotted names inside `walkdir`'s `filter_entry`, so the picker's
entry set does not contain them — not filtered at render time, *absent*. That
left three ways to let the tree show them, and only one of them is honest.

Widening `collect` itself would have been the smallest diff and the worst
outcome: the fuzzy picker is the one surface where a `.git/` subtree is pure
noise, and every entry the walk emits is a row the picker can rank and open.
Ranking a workspace's `.obsidian/workspace.json` above the note the user meant
is the search view getting worse so the tree can get better. Loading both sets
always and filtering per sub-view would pay the walk cost — in a brain with a
`.git/` directory, by far the biggest part of it — on every launch and every
`Ctrl+R`, to serve a mode that is off by default.

So `collect_with(…, Hidden::Include)` is an **additive** second entry point,
`collect` keeps its exact meaning, and the tree's toggle owns the extra walk:
flipping `show_hidden` re-walks every bucket and rebuilds the tree where it
stands. The cost lands on the keystroke that asked for it, the picker is never
touched, and a fork with the toggle permanently off behaves exactly as before.
The same reasoning is why `App::restore_hidden_rows` re-walks after a rescope
or refresh instead of teaching `resync_tree` to carry hidden entries: the
picker-fed path stays the cheap one, and the tree tops itself up only when it
is actually showing them.

Two details fall out of it:

- **Hidden means any dotted component below the walk root**, not just the final
  segment. The tree synthesizes the directories its entries nest under, so a
  visible-looking `.obsidian/notes.md` would drag `.obsidian/` back on screen
  as its parent — hiding the directory while showing its contents is not a
  state a reader can make sense of. One rule (`entry::hidden_below`) serves
  both `Entry::is_hidden` and the synthesized ancestors, so the two cannot
  disagree. Re-rooting *into* a dotted directory still shows its contents,
  because the rule is relative to the root you asked for.
- **Hidden rows are dimmed, not recoloured.** The colour already answers "what
  is this" (see above); hiding answers "should this normally be in your way".
  Recolouring hidden rows to one hue would have collapsed the first question
  into the second, and the reader loses the ability to tell a dotted config
  file from a dotted directory at a glance. Dimming composes with any kind,
  which is also why nothing new was needed in `render/` to land this feature.

## Share exact objects through S3 with explicit expiry

B2's native download authorization is prefix-scoped, even if that prefix is a
complete filename. Sharing one PDF must not also authorize a same-prefix sibling.
Brain therefore uploads through its identity-verified B2 remote and signs the
same encoded object through B2's S3-compatible endpoint using rclone. The bucket
stays private. Durations above seven days are rejected before cloud or archive
work; accepting month/year syntax does not imply a longer-lived link service.
Client-encrypted remotes fail explicitly instead of leaking a plaintext copy
or giving recipients an unusable encrypted download.

Directory shares are deliberate local artifacts, stored as `<dir>/<name>.zip`
and atomically replaced after successful compression. A closed metadata/tool
filter preserves ordinary JSON and hidden user content. Symlinks and special
files are skipped to avoid unintentionally following links outside the selected
tree. ZIP outputs exclude themselves. Existing sync locks serialize archive
creation and upload against automatic sync; no migration or cleanup scheduler
is needed because expiry changes authorization, not object storage.


## Removal commit evidence is independent of mutable operation progress

Removal takes operation ownership before task ownership. Native writer startup
recovery already holds task ownership, so taking an operation lock during that
recovery would reverse the order and permit deadlock. The grouped removal
journal therefore embeds all data needed to publish a separate immutable commit
receipt under task ownership alone. A committed journal remains until that
receipt is durable. Status and resume honor that evidence over stale progress;
completed progress can add derived-output warnings without changing local commit
facts. Read-only preview checks for pending journals under inspection ownership
and fails closed instead of performing recovery writes.

## External removal uncertainty is durable before invocation

A remote mutation cannot share the local file transaction. The coordinator
therefore saves unknown intent before launching each cancel, records success
before advancing, and keeps all local rows until every external action succeeds.
Neither a transport failure nor an adapter error proves that the provider did
nothing. Resume must query unknown actions before retrying, and only a provider
pending result authorizes retry of a previously invoked cancellation.

Resume's provider-status reconciliation may record old external history after
local edits, but only through the unchanged saved integration. This lets an actor safely abandon
a partial operation without restoring local rows merely to learn its outcome.
Reconciliation never authorizes new cancellation or local effects: both require
complete original snapshot equality. A running executor owns its operation, so
abandon rejects immediately instead of waiting and acting on a later state.


## Removal refresh uses explicit effects and preserves the previous printable

A removed row cannot supply completion's family evidence after commit. Removal
therefore sends one saved batch of removed IDs and explicit successors to the
agenda synchronizer. Current eligibility can suppress a supplied successor,
without guessing a fallback. Original agenda order selects the earliest slot
independently of effect order. Existing successor callouts are preserved;
introduced placements are deduplicated, ordered lists renumber once, and current
habits and completed history are derived once.

Canonical commit and downstream refresh have different recovery boundaries.
Removal's separate result reports safe failure stages and saves warnings in
Complete progress without editing immutable commit evidence. An unacknowledged
LocalCommitted refresh retries an existing printable even after Markdown was
written; completed resume returns saved results without another refresh.

Removal-only PDF rendering writes to a unique directory on the destination
filesystem and requires successful exit plus a nonempty regular output before
atomic replacement. Symlink output is rejected. This validates production and
existence, not PDF syntax. Failure retains the previous printable, with a warning
that it was not refreshed. Renderer streams are suppressed so they cannot leak
private diagnostics or corrupt the CLI's single JSON object. Ordinary completion
and explicit printing retain their existing API and behavior.

### Maintenance cleanup shares removal consent and recovery

Purge breadcrumbs and dedupe survivor substitutions are typed planning inputs,
not appended file patches. This keeps every before-image, policy, identity, and
execution date inside the existing fingerprint and full-plan regeneration check.
Saved batches cannot silently acquire later candidates or replacement survivors.
Notes are inspected only for selected purge projects. All project edits are
composed once from original bytes, and malformed history blocks the entire batch.
Duplicate substitution preserves unrelated tokens and original duplicate counts;
only collisions introduced by substitution are coalesced. Cross-project reverse
memberships are replaced literally while the survivor's forward fields remain.

## Why managed skill installation has a recoverable ownership transaction

Clearing a rendered directory before rebuilding it could leave an incomplete
skill after a failed write, discard local extras, and replace unrelated frontend
objects. The installer now stages every tree and link before publishing a
versioned journal, then uses same-filesystem rename backups. The committed
SHA-256 manifest is the ownership record; a generation marker alone cannot prove
which historical bytes are still untouched. First adoption therefore retains a
verified complete backup and preserves unknown legacy content.

Recovery uses derived, allowlisted sibling slots and authenticates all recorded
objects before rollback. It refuses post-crash edits instead of overwriting them.
The manifest publication boundary separates restoring old content from finishing
the new installation and its fallible success stamp. For byte-identical old/new
manifests, a fully verified after-state is an equivalent committed installation;
partial states remain rollback candidates only after complete authentication.

The files-only manifest deliberately does not claim ownership of frontend links
for unmarked user skills. Safe fan-out can create missing links, but later orphan
cleanup requires prior managed-root ownership. Global registries and source
extensions/plugins are outside the transaction's mutation allowlist. Actor
capability renders retain their separate disposable-cache lifecycle.


Rollback detaches installed output into recorded sibling discard slots before
restoring originals. A durable disposal phase then permits only missing-node
subsets of authenticated fingerprints, so interruption during recursive cleanup
can resume without treating new or changed content as disposable. Journal planning
checks the longest encoded phase against the shared reader/writer size bound
before creating stages, and ordinary and recovered completion use one report
builder to keep retained-content reporting consistent.


## Why downgrade rendering uses an isolated target replica

A historical selected-workspace sync can run all-root startup callbacks, create
missing roots, clear generated trees and replace unrelated frontend entries.
A registry restricted to one real root would still expose that root to these
writes. The installer therefore runs the trusted, audited target in a private
replica with exact selected-workspace argv and byte-preserving customization
copies, then imports only validated generated buffers through the existing
ownership transaction. The target's own empty-source render supplies its core
inventory. Helper-embedded skill content is never relabeled as older output.

Preflight and apply independently validate identity, inputs, local operation
state and ownership. A frozen executable plus one expected SHA-256 binds their
separate helper processes. Both directions migrate and apply the complete package
from the staged candidate before executable replacement. A separate protocol
1 acknowledgement rejects historical installers that cannot retain the helper
and finish refresh. Neither value is authentication. No download framework,
persistent ticket, provider recovery or second live installer is introduced.

Package publication alone cannot fence executable replacement: an ordinary modern
startup could re-upgrade a just-published legacy package before the old binary
lands. The existing Rust helper therefore owns finalization under one exclusive
machine invocation guard, including migration, package apply, digest revalidation,
atomic replacement and final verification. Ordinary main holds shared ownership
through its entire lifetime, including a TUI and work waiting on workspace sync.
Try-lock refusal prevents queued commands from surviving installation; a process
loaded before replacement also checks compiled versus on-disk version after
shared acquisition. Help/version stay side-effect free. Direct hidden maintenance
must acquire ownership too. Existing historical TUI/server evidence conservatively
refuses installation without stopping a process or deleting evidence.

Protected finalization begins at coordinator 0.106.14. The current script refuses
downgrade through modern-split 0.106.0-0.106.13 helpers before live transition,
with an exact current-installer-first command. Historical pre-split fallback keeps
its historical behavior. Already-running uninstrumented historical ordinary CLI
processes cannot participate in the new guard, so their existing workspace locks
remain the limit of coordination. No persistent installation ticket is needed.

Profiles support audited 0.101.0 (manifest schema 1, revision 0), audited 0.105.3
(schema 1, revision 1), and the running coordinator's exact version (schema 2,
revision 2). New profiles require source and actual-binary acceptance evidence.
The old targets' ordinary sync reads the persisted legacy projection, so it
retains canonical customizations exported by downgrade. Other old-release
behavior remains historical.

The live read-only boundary validates retained archives against their canonical
root and UUID. Private replicas receive the resulting typed plan, never rebound
archive copies. Archive existence cannot prove a committed downgrade: applicable
evidence must match the target identity and actual migration-owned instruction,
config and source postimages. Unrelated config fields and skill entries do not
invalidate that evidence. Re-upgrade compiles current live sources instead of
restoring old source/config backups. Identical alias definitions deduplicate;
differing old-client and canonical definitions retain both sources and refuse.

Portable inputs can arrive before a machine has package receipts. Capability
representability therefore runs independently of restoration history. A current
package receipt establishes modern selector semantics; without it, legacy-only
and plugin names keep their legacy meaning, while canonical selectors still need
an equivalent complete legacy selection. History authorizes only removal of
recorded additions. A managed portable instruction frame does not by itself prove
local ownership for reversal. Legacy planning refuses that case and directs the
user to current-version reconciliation before retry, preserving the entire
document. No receipt is synthesized and no managed frame is silently left beside
legacy skill output.

Downgrade holds sync ownership before operation/task and install ownership, and
refuses pending receive state. Every registered root must be available before any
downgrade publication, because the old executable cannot repair a missing root
when it later returns. Upgrade keeps the existing pending-root behavior. A failed
publication or failed executable rename leaves the modern executable available;
the existing journal recovers the coherent old or new package on retry.
The exact frozen legacy instruction template is recognized as one span at a real
Markdown heading even with surrounding user prose. Fenced and duplicate complete
templates remain unclaimed; no fuzzy prose matching is used.


### Consent and recovery diagnostics share safe projections

Deletion consent needs the surviving task identities and relationship changes,
not only changed file paths. A pure projection of captured plan edits supplies
both CLI and TUI, excluding private columns, reference prose and metadata fields.
Saved plans retain only the captured labels needed by those effects, including
prerequisites in an unchanged task or habit store. Older records default this
field to empty. Execution comparison ignores only these display labels; every
executable field remains compared, and canonical source bytes in the fingerprint
still invalidate consent when names change.
Post-persistence failures retain the original operation ID without changing their
typed cause, so receipt-read failures remain discoverable after effects.

Managed skill ownership failures can block mandatory startup, so the repair
surface retains their typed category, workspace identity and relative artifact.
Only validated diagnostic data crosses this boundary; arbitrary error chains,
source bodies, parser values and child output remain excluded. The installer
checks plugin names against the actual target's inventory before the customized
child, preserving the same diagnostic without trusting child error text.

### Task deletion uses explicit choices, not internal policy controls

The native deletion dialog describes consequences and offers selectable actions.
A plan fingerprint still binds confirmation to the reviewed inputs, but is not
useful information for the person deciding whether to delete. Dependency choices
name what waiting tasks will do; issue choices name whether linked issues will
be canceled. Changing either rebuilds the plan and resets selection to Cancel.
The action list is derived from the same state for both input and rendering, so
hidden or blocked actions cannot execute through an unadvertised letter key.


### Native task mutations share a FIFO and project optimistic effects

A synchronous completion can wait behind sync ownership and freeze terminal
input. Running native work on one FIFO keeps that wait, recurrence, agenda work
and refresh IO off the event loop. Previews share the FIFO so they observe prior
queued changes without weakening deletion fingerprints. A changed external
snapshot still invalidates consent and requires confirmation again.

Optimism is a job-scoped projection over current authoritative rows, never a
saved list to restore. This lets one failed mutation roll back without losing a
new sync edit or another queued mutation. Known commits survive refresh errors;
unreadable disconnected outcomes remain uncertain and are reconciled against
fresh evidence without replay. UUID capture prevents a refreshed display ID from
redirecting completion, and native already-done checks prevent repeated habit
recurrence. The in-memory queue deliberately guards normal quit instead of
claiming durable delivery across crashes. CLI operations retain bounded lock
waiting; workers retry only typed acquisition contention before ownership.

Delayed result snapshots must not undo an intervening authoritative refresh.
Enqueue-time revisions conservatively reject ambiguous snapshots and request
fresh evidence through the same FIFO. This avoids both stale row resurrection and
permanent suppression of committed derived rows, such as the next habit occurrence.
Read failures for existing deletion operations retain their captured recovery ID;
absence of an ID in an error is only evidence about a newly submitted Apply.

Canonical values alone cannot establish projection freshness: a later writer may
legitimately reopen a completed UUID or restore a deleted one. FIFO snapshot
coverage and refresh-after-settlement ordering retire committed overlays based
on evidence timing, rather than waiting forever to see the original outcome.
Evidence-only disconnect recovery also respects ordinary status integrity checks.
A valid receipt cannot override a contradictory existing operation fingerprint;
only a proven missing operation record permits the receipt-only fallback.


## SMS queue and start receipts

The HTTP ingress boundary only stores a job, so its acknowledgement must say
queued or syncing rather than imply the frontend received the prompt. Start
notifications use persisted frontend acceptance, not process spawn. They have
a separate best-effort receipt and bounded worker because they are progress
updates, not terminal answers: sending one must never finish the job or release
agent ownership. Consume-before-send favors avoiding duplicate SMS on ambiguous
provider failures; a crash at that boundary can omit a progress notice.

A verified final completion also proves receipt when the submit hook was missed;
its pending start notice is attempted before the final answer.

An idle receiver that needs a freshness pull reports sync preparation immediately.
If older agent work is ahead of this message, it reports queued instead; a
future freshness pull must not disguise the current agent wait.

## Generated skill builds never cross the cloud boundary

A workspace's skill receipt records the exact bytes installed on that machine.
Cloud sync previously included `.agents/skills`, so a peer's older or differently
rendered copy could overwrite an owned file and make the next startup refuse
with a managed-content mismatch. Frontend links are outputs of the same local
installation. Every root-level skill tree now stays local. Extensions and
plugins are portable sources; nested project or plugin asset trees are not
mistaken for the workspace's generated output.

Adding exclusions alone is insufficient for an existing bisync baseline.
Rclone's ordinary `--exclude` flags hide files from new listings without
invalidating old ones, making generated records appear deleted. Resetting the
entire baseline would also discard pending note deletions and conflict history.
Instead Brain recognizes rclone's documented v1 listing records and removes
only generated-skill entries, preserving every other line verbatim. The ASCII
root prefixes remain literal in Go-quoted paths, so unrelated quoted filenames
and escaped newlines require no reinterpretation. Unknown formats and nonregular
listing files are refused before replacement. Original listings are durably
backed up before any atomic replacement; interrupted transitions retry the
remaining records. The existing deletion limit and conflict rules are unchanged.
Read-only previews filter a disposable copy, so previewing cannot consume this
transition or change the next real sync's history.

## Bundled skills invoke only bundled skills

Core todo's command catalog once kept a Linear section whose filing step handed
placement to a user's personal Linear skill. Nothing guarantees a user has that
skill, so core silently depended on one person's setup. The catalog now
describes only the generic link column (`link-issue`, `unlink-issue`,
`brain tasks linked`) and leaves filing and sync commands to the `todo:linear`
extension. A guard test reads every bundled file and fails when a `` `/<name>` ``
invocation names anything other than a bundled skill. Paths and backticks that
close an inline span are not invocations, so the guard has no allowlist.


## Require complete email settings when configuring users

User creation, updates, receiver setup, first-user setup, and migration preflight
require an enabled inbound email and an outbound address selected from that list.
They never silently grant inbound permission to an arbitrary outbound address.
Legacy users remain parseable so they can be listed and repaired individually;
inactive migration proposals can remain incomplete until preflight collects the
missing settings. This preserves existing keys and avoids locking users out of
the command needed to repair their configuration.


## Pure compatibility projection for focused Brain skills

The `skills::compatibility` foundation maps effective hooks rather than rewriting
extension prose, shell fragments, or plugin sources. The audited map covers all
16 existing hooks: company context becomes `workspace:context`, reference-manager
content becomes `organize:reference-manager`, four agenda hooks move from `todo`
to `agenda`, and task, contact, and triage hooks retain their semantic phase.
Legacy filenames and hook IDs remain aliases. Unknown hooks in other skills keep
their original skill owner. Checked parsing rejects repeated section headers
before the old map parser could discard an earlier definition. Equal effective
alias definitions deduplicate; differing nonempty definitions report their hook
and both relative source identities. An empty alias cannot erase a definition.

Raw source bytes and each projected block's original path, hook, and byte range
travel alongside the effective `Extension` model. Relative resource bases stay
associated with their original source rather than being inferred from prose.
The pure layer does not rewrite resource links or opaque shell content. Legacy
`second-brain` catch-all and unknown content remains shared workspace guidance;
legacy `todo` catch-all and unknown content becomes one logical task/agenda
context without guessing its domain. An absent extension remains a no-op.

Both audited legacy target projections plan narrowly scoped source additions.
Each physical destination has one observed before-image, one complete after-image,
and a provenance list recording canonical source hashes/ranges, logical hooks,
and inserted hashes/ranges. Empty existing hook sections can receive content
without duplicate headers; existing user bytes are retained. Before/after
validation rejects intervening edits, and re-upgrade compares live canonical and
legacy definitions instead of restoring a stale backup. The canonical sources
remain present. This pure layer plans patches and never applies them.

Always-on canonical workspace catch-all uses the generated `[workspace:catch-all]`
alias in the legacy `second-brain` extension. Old renderers append that unmatched
section as global context; the current projection recognizes and deduplicates
it. Canonical unknown workspace hook IDs are retained in that legacy source,
with the same equality/conflict checks. Known source-owned mappings take
precedence over workspace alias matching. A workspace block with an otherwise
unmatched ID that would acquire a reserved phase in the legacy destination
refuses down rather than changing its activation scope. A nonempty unmapped
extension in a newly focused skill cannot safely acquire the broader old
activation scope, so down refuses it. Down also refuses a moved canonical hook
authored directly in its legacy destination file: preserving that source and adding the old hook would
execute the same block twice. The diagnostic identifies the source and canonical
file to use. Current rendering still accepts that alias layout.

Capability expansion preserves the input order, appends only selected legacy
successors, and deduplicates. `second-brain` grants `projects`, `process-capture`,
`organize`, and `brain-sync`; `todo` grants `agenda`. Empty and canonical-only
selections stay within their original scope.

## One checked extension compiler across skill renderers

Ordinary installation, selected actor capabilities, and installer source rendering
consume the same checked extension snapshot and compatibility projection. Only an
absent optional directory is empty by default. A discovered source that disappears,
invalid UTF-8, unreadable files, symlinks, duplicate section headers, and conflicting
nonempty aliases fail before generated output is published. Bundled consumers also
reject duplicate hook placements; plugins retain their existing marker behavior.

The compiler retains every raw source and projected block even when its focused
consumer is outside the selected catalog. Effective hook content chooses a matching
nonempty origin, including when an empty legacy alias coexists with a canonical
block. Source annotations identify the original workspace-relative resource base;
opaque prose, links, scripts, and binary assets are not rewritten. Registered
sources retain `.config/extensions/` identities, while sandbox `skills sync --root`
continues reading its `extensions/` and `plugins/` sources. Supported sandbox
layout is `R/extensions` alongside `R/.agents/skills/<name>/SKILL.md`: its resource
annotations resolve `../../../extensions` from that owning SKILL.md directory,
including inside generated `references/` files. Registered and actor-cache
annotations resolve `.config/extensions` from the selected workspace instead.
Machine-absolute source bases are not embedded in portable bodies or fingerprints.

Installed bundled skills share a short read-AGENTS prelude after YAML frontmatter.
Plugin bodies receive no Brain prelude. Nonempty mixed legacy task context is one
logical SHA-256-identified reference packaged independently with each selected
`todo` or `agenda` consumer. Its guidance asks a handoff to reuse loaded context
and avoid repeating completed side effects. Tests verify packaging and identity;
agent behavior across the handoff requires the separate behavioral acceptance run.

Workspace compilation preserves fresh-seed parity when customization is absent.
Its package composer binds instruction receipts to framed raw source identities
and bytes plus the shared contract, compiler revision, and package version. Rendered-body ownership
has its own digest. Machine-absolute roots affect neither the portable instruction
body nor its source fingerprint. Composition only plans the typed package; the
installation coordinator remains responsible for locking and atomic publication.


## Focused knowledge workflows retain compatibility navigation

Shared workspace policy and channel presentation no longer require loading a
large knowledge-workflow umbrella. `projects`, `process-capture`, `organize`,
and `brain-sync` own their procedures; `second-brain` keeps small forwarding
routes and every supported heading anchor. Project/task linkage has one owner
under projects with a forwarding reference at the old todo path. This retains
plugin navigation without rewriting any user source.

The move preserves native mutation/removal gates, staged-IP review, capture
accounting, resource originals and indexing, all-bucket retrieval, and partial
sync outcomes. It corrects contradictory placement confirmations, stale manual
project edits/chronic heuristics, machine-person assumptions, and per-skill
reply formatting. Resource summaries keep canonical saved headings, including
when their source is an existing abstract. New custom skill authoring points
to `.config/plugins`; existing unmarked user skills remain supported.


## Package generation evidence determines split eligibility

The 0.106.0 split uses compatibility revision 2 without raising existing portable
version floors. Positive legacy evidence is an authenticated old managed version,
an explicitly recorded old machine or installer from-version scoped to roots
registered before setup, or an exactly recognized frozen legacy contract. A
supported, byte-verified current portable region takes precedence over old local
state. A missing receipt or a legacy-looking skill name is insufficient; when
evidence is ambiguous, preserve the explicit list exactly. This lets a new
machine adopt a current todo-only workspace without granting agenda again.

Optional-sync suppression applies to instructions and capability extension
content as a single generation. A bounded checked extension snapshot is retained
in package metadata so later machine-skill selection cannot mix new raw workspace
extensions into old published instructions. Explicit sync or mandatory repair
advances both, and controller preparation captures both under one publication
boundary before slow frontend probes.

Receive-in-progress evidence is durable and UUID-scoped because a completed-run
journal cannot distinguish a crashed partial pull from an ordinary user edit.
Only that evidence enables the explicit recovery continuation. Completed
mismatches fail without replaying transport, and ordinary modified documents
never gain an overwrite bypass.

A prepared capability catalog needs retained output paths as well as retained
extension inputs: another same-actor launch must not replace files already referenced
by the first. Content-addressing the complete selected output gives each generation
a stable path and reuses equal inputs without writes. All frontends receive that
path centrally through trusted, budgeted guidance, with only the narrow generated
resource read exception needed for workspace-only use. Native discovery remains
frontend-specific and advisory where it already was; this is not a promise of
immutable global workspace files during an entire agent session.

A complete current package must preserve ordinary status no-write behavior. The
compatibility fast path uses bounded installation-only inspection, rechecking
receipt and pending/active sync evidence around it, and releases installation
ownership before taking the sync-to-install writer boundary for repair. Shared
private SQLite snapshots preserve committed WAL evidence without creating source
sidecars. Skill ownership preflight reads typed skill declarations only, so
unrelated malformed MCP material cannot block an ordinary environment repair.

Explicit `sync repair` retains its existing recovery role after an aborted
baseline attempt. It and the hidden `init` alias share the same Receiving-only
continuation as explicit pull, with existing resync safeguards and exactly one
consumed invocation. Ordinary bidirectional sync, push and completed mismatches
gain no continuation or overwrite bypass.

A completed receive can fail for local publication or receipt persistence as well
as portable instruction conflicts. Its diagnostic therefore retains the safe typed
cause and repair target; raw parser, subprocess and source text remain private.


## Skill release verification: scalable observation and recoverable configuration

A small managed-skill receipt must not impose a size ceiling on unrelated SQLite
state. Private streaming copies preserve the original no-follow/WAL-aware reader
contract with bounded memory; repeated content and identity observations refuse
unstable files. Raising an arbitrary whole-database cap would only defer the same
availability defect. Historical schema callbacks retain their existing checkpoint
behavior, which is measured separately from read-only receipt currentness.

Strict machine skill ownership must not make its own configuration correction
unreachable. Only the named capability object/skills setters enter the existing
one-shot preparation boundary. They retain invocation ownership, selected identity,
typed validation, and mandatory reconciliation after the committed correction.
Unrelated commands remain behind the compatibility gate.

The release [verification record](verification/brain-skills-2026-10-26.md) retains
raw independent synthetic traces and exact default release checks. Synthetic
frontend labels exercise shared guidance semantics; they are not claims of live
Claude, Codex, or pi model compliance. Deterministic transport tests own
actual adapter argument/payload coverage.

A live sync lock is ownership state, not a package artifact. Compatibility
acquisition validates its kind without snapshotting its bytes. A deterministic
owner-release test reproduces the former metadata/content-read disappearance
race; the correction preserves the same lock primitive and acquisition deadlines.

## Why workspace instructions are fully generated

The earlier instruction migration retained all customized legacy sections outside
a managed frame. That left obsolete and contradictory core rules active beside
their replacements, and could exceed the launch allowance before trusted context
was added. Full replacement is now the workspace contract: customizations are
source extensions, not edits to generated `AGENTS.md`. The 0.106.18 reconciler
replaces old, mixed, missing, or edited documents with one complete generated frame.
It deliberately does not copy obsolete inline instructions into an extension.

Receipt revision 3 verifies whole-document shape as well as the body digest.
Earlier revisions remain readable only for historical transactions and downgrade
compatibility; they cannot satisfy current package completeness. Existing automatic
package up/down coordination handles the patch transition. The same transactional
before-image checks, path protection, and machine-cache recovery evidence remain
in force. No legacy instruction backup is published into the workspace.


Skill-session launch contention is a wait condition because background auto-sync can
begin after the triage nudge appears. Keep the package lock and validation boundary
intact, preserve typed contention, and retry the accepted request from the TUI tick. Do
not sleep on the event loop or retry arbitrary launch errors, which may represent
invalid packages or frontend failures.


## Installer recovery precedes read-only target preflight

An interrupted receive previously wedged installation at `receive_pending` even
though an explicit pull could complete it. A separate preparation phase makes that
same continuation automatic without weakening preflight or deleting evidence.
It runs in-process beneath the installer's exclusive invocation guard and acquires
the existing UUID sync lock; spawning an ordinary Brain child there would conflict
with exclusive invocation ownership. Preparation performs no migration traversal,
version stamping, or target schema seeding, so a rejected downgrade cannot leave
the machine stamped for an unaccepted target. Missing downgrade roots fail before
preparation; upgrades continue to leave unavailable roots pending.

One interrupted pull is the limit. Ordinary sync's baseline/check-access fallbacks
are intentionally disabled in this path, and completed conflicts retain their
reconciliation phase. Clean and completed-receive workspaces require no network
access. Failure leaves the installed executable available and reports the actual
cause with a shell-quoted recovery command for its custom install path. Historical
coordinators retain their existing refusal rather than receiving an unsupported
new phase.


### Optimistic deletion defers effects until validation

A deletion preview must not wait for a network sync to release task ownership.
The TUI therefore permits speculative reads and projects confirmed deletions
locally. Speculative reads neither recover transactions nor authorize writes.
After acquiring ownership, the worker rebuilds the plan and checks the affected
data and consequences. It can preserve unrelated CSV edits while rejecting
changed targets, relationships, project edits or integration settings. This
avoids rollback of synced files or irreversible external issue actions. CLI
saved plans continue to require their original complete fingerprint.


## Daily triage proposes one plan and asks one round

Daily triage used to group past-due tasks, walk groups one task at a time,
prompt for every at-risk hit, and let each extension open its own question
round. Real runs took 7 to 10 blocking rounds and 2 to 4 hours of wall-clock
before the day's plan existed, because the user kept leaving between rounds.
Most answers were deferrals that a default would have produced anyway.

Daily triage now gathers every candidate silently, proposes one action per row
(today while capacity lasts, spread across the next five days, or backlog at
five or more defers and for chronic-ignore hits), and asks at most one round.
Free-form exceptions replace the old per-task menus. At-risk and stale-waiting
hits are report-only. Extensions contribute at most one question to the same
round instead of opening their own. An /agenda build delegated from triage
treats the round as settled: it asks nothing, leaves passed habit windows
pending (triage may not read habits, so it cannot ask on the agenda's behalf),
and puts overflow in Cut order. Confirming the plan is the explicit user choice
that "never auto-mutate" requires; hard-deadline rows still get their own
decision inside the round and never join a proposed defer. Spreading across
days, rather than a uniform +7d, keeps one future day from collecting the
whole slipped set.

## Triage names tasks and keeps IDs parenthetical

Triage questions and plans used to say "Defer T123" or list rows as bare IDs.
The user does not memorize IDs, so every such question required a lookup before
it could be answered, which slowed the one round down. Triage now refers to a
task by name in every step, question, option, and extension, with the ID in
parentheses so it can still be looked up. Interim communication uses a short
name of at most four words to keep plan rows and option labels compact. Reports
and digests are deliverables the user reads later without context, so they use
the full name. Commands still take bare IDs, and the user may answer with either
form. A contract test rejects any task ID in the triage skill that is not
parenthetical or a command placeholder.

## Pigeon is a pi harness beside the binary, not inside it

Brain's TUIs will eventually run their own agent instead of a general coding
agent. Pigeon is that agent: a branded build of pi with brain-specific
instructions, built on `@avandar/aiviary-core` the same way the other aiviary
birds are, which wraps pi rather than forking it, so pi upgrades stay a
version bump. It starts as a separate TypeScript project in `pigeon/` and is
deliberately not wired into the binary, the frontend registry, or the brain
panel: those seams have contracts and tests (see
`adding-an-agent-frontend.md`), and Pigeon should enter them in one complete
change once it is useful, not piecemeal. `@avandar/aiviary-core` is linked
from a local checkout named by `AIVIARY_DIR` until it is published, so no
machine-specific path is committed to this repository.

## Sync conflicts: newest wins, the loser is restorable, no conflict files

Under protocol 2 a conflict never writes a second file. The newest version
(by edit time, then replica, then revision) is current on every Mac, and the
versions it beat stay in the ledger as restorable candidates. Keep-both copies
made every machine grow `(conflict …)` files that a person or an agent had to
merge and delete by hand, and an unreviewed copy could itself sync and
conflict again. With registers, review is optional: nothing is lost while it
waits, and `brain sync conflicts` shows what lost.

Restoring and dismissing are requests to the workspace's runner, not edits by
the command: the runner is the only process that writes revisions, so a
choice can never race a pass. Each choice records a revision that observes
every candidate, which closes the conflict on every Mac once it is published;
the command follows one sync so it returns with the chosen version on disk
here and published. A missing value is asked for in a guided picker on a
terminal, and without one the command fails naming the flag rather than
guess, so an agent never restores the wrong version by default.

A choice also names the version that was current when it was made, and the
runner refuses it when that changed. Restoring or dismissing acts on the
ledger's state when the runner serves it, which can be a pass later than what
a person saw in the overlay or an agent read from `conflicts --json`; a newer
edit arriving in between would otherwise be the version silently replaced or
kept. A refusal changes nothing and says to review again.

The choice also names every losing version it was made against, and the
runner refuses it when the losers are another set (M7.6). Pinning the winner
alone missed a late loser: a version from a third Mac that arrived after the
review but lost to the same winner. The recorded revision observes every
candidate, so that version would have dropped out of the conflict without
anyone seeing it. Comparing the whole set, not only looking for new ids,
also refuses a choice after a reviewed version left. The losers travel as an
optional request field, like the winner: a runner that predates it ignores
it, and a request without it is checked against its winner only, so neither
side needs the other upgraded first. The engine's refusal is a typed
`ConflictChanged` for code that calls the engine directly; the runner stores
only its message as the request's outcome, so a client sees text that ends
`review it again`, not a type.

A choice on a row also names the candidates of the row's fields (M7.6
review). Restoring or dismissing a row observes every candidate of its
fields, so the restored deletion is later than every edit of the row and the
conflict closes. A field edit that arrived after the review, from a Mac that
never saw the conflict, left the row's own winner and losers unchanged and
was observed too: the row went away with an edit nobody had seen, and the
row rule no longer listed it because it was observed. The field candidates
travel as one more optional request field. Brain takes them from the listing
the choice was made from, `conflicts --json` does not print them, and there
is no flag for them: a script's row choice is checked against the field
candidates of the command's own listing, which covers the wait for the
runner but not the time between the script's review and the command.


## Sync is a background service, not a mode

Under protocol 2 nothing in Brain takes, tests or waits on a sync lock (design
D10 and 4.12). The legacy engine compares two listings with `rclone bisync`,
so the tree must not move while it runs: agent launches, skill installs,
startup refreshes, shares and setup all took its workspace lock, and an
interrupted pull left a `receiving` mark that refused launches until a manual
pull. A large upload therefore made the whole app wait for minutes. The v2
engine needs no quiet workspace: capture skips a file that is still changing,
and install re-checks a file before swapping it in. So each former lock user
asks one seam, `sync::v2::quiet::needs_quiet`, and for a v2 workspace gets an
empty hold and no receive state. That keeps the call sites unchanged until the
legacy engine is deleted (M8), rather than branching in each of them, and a
guard test (`tests/sync_never_blocks.rs`) keeps new code from naming the
legacy lock or the runner's election lock outside `src/sync/`.

What may still wait is local work only. An agent launch waits, boundedly, for
the skills install lock, which a local re-render holds for a moment, instead
of failing; it never waits for a transfer. Skill sources that arrive from
another Mac are re-rendered once per settled pass on a thread of the runner's
own, under that same install lock, so a launch in between uses the package
published at that moment. A legacy workspace keeps every refusal it had,
including `WorkspaceSyncBusy`, until it is migrated.

## A root joining the new sync engine is seeded after first contact

Under the legacy engine, first-run seeding ran after a startup sync that
finished first, so it only filled what the pull left empty. The new engine's
startup request returns at once (nothing waits for a sync), so seeding right
after it would write `.config/config.json`, the instruction templates, the
lookup CSVs and the managed habit rows before the runner had seen the remote.
After first contact (C16) capture would read each one as a local edit newer
than the remote's version, and newest wins would publish Brain's defaults over
the workspace's real files on every Mac.

So an empty root bound to protocol 2 records that its seed is owed, and a
later command writes it once a discover cycle has completed and nothing is
downloading, installing or waiting for a missing object. At that point every
remote file is on disk and the absent-only writes add only what the remote
lacks. The task store is the exception and is written at once: header-only
tables carry no cells, and the counters and schema document are not synced
(C4), so task commands work on a joining machine immediately. Other per-command
writers into the root (the portable access mode, the managed `AGENTS.md`) are
not seeding and are not covered by this rule.

## Only a project's task list is derived, and every runner start derives it

A project's `.METADATA.json` lists its tasks, and that list follows the task
tables, so the new engine never syncs it: each Mac derives it (plan
clarification C3). The rehearsal's new Mac showed three ways that left two
Macs with different files (plan unit M6.7b). The engine skipped `tasks` in
every document, but only project documents derive it, so an area's or a
resource's own `tasks` key never travelled: now only a project document's
`tasks` is derived and any other is an ordinary key. A Mac that creates a
project's document left out an empty list, while `brain project create` and
the legacy sync always write one: now every derivation gives a project
document a list, empty or not. And a list was derived only after a table
write, while a Mac installing the document derives it at once, so a list a
person or an older writer left stale stayed on the Mac that held it: now the
runner derives every list when it starts, as the legacy sync did on each
sync, writing only a document whose list changed.

The unit review added three rules. **A derived list is no edit, so its
rewrite keeps the document's modification time.** The engine dates a key
edit it captures in a document by that time, and the start-time
regeneration runs before the first capture: a rewrite dated now made a
status edited while the runner was down, or a joining Mac's old status
beside a stale list (a join has no common base for a metadata document),
beat a newer status from another Mac. Keeping the time was chosen over
regenerating after the first capture because it also covers the rewrite
after a table write, where an uncaptured key edit can sit beside the list,
and it needs no hook in the engine's loop: the new file gets the old time
before it is swapped in (`replace_if_unchanged_dated`, `std` only), read
with the bytes as one version. **A `tasks` value that is not a list of IDs
is left alone and logged**, since rebuilding it would drop the IDs of a
table that is unknown. **A project document is the path Brain writes,
letter for letter**: the regeneration matches folder and file names with
the directory's own entries, so on a disk that ignores case it never
writes a derived list into `Projects/`, whose documents sync their own
`tasks` key. One limit is accepted: a ledger that captured an area's
document before M6.7b sends its `tasks` key only once the file is next
edited, and no such ledger outlives the change outside tests and
rehearsals, so no ledger migration is made.

## One owner cuts over, with rollback, and no mixed-version operation

The move to the new sync engine is not run Mac by Mac with the two engines
syncing side by side. The legacy engine compares listings of the whole
bucket, and the new one writes a content-addressed store inside that bucket;
nothing reconciles one with the other, so a Mac on each would each miss the
other's edits. Instead the owner upgrades every Mac, and the upgrade itself
does the binding (plan unit M6.1, design 5): a startup migration, offline and
idempotent, sets `protocol` 2 on each complete legacy `sync` block, and the
runner does the heavy work as ordinary background sync. Genesis raises the
legacy remote manifest's minimum Brain version to `SYNC_ENGINE_VERSION` before
it writes anything under the store's prefix, so a Mac still on an older Brain
refuses to sync rather than mixing engines, and every block keeps the store's
`/<v2_path>/**` excluded, so a legacy sync by any version never downloads the
store as files.

Rollback is the same act in reverse, and also applies to every Mac together.
`down` puts back the manifest genesis saved, removes the binding, and keeps
the exclude and the local engine state. The legacy files, listings and
baselines were never touched, so the older binary resumes where it stopped and
sees edits made under v2 as ordinary local changes. `down` needs the network
for that manifest. Each workspace returns on its own (M6 milestone review):
its remote is read before anything of it is written, and its binding goes
only together with its own manifest, so a workspace that fails stays bound
while the others return, and the message names each one left with its
reason and the ones already returned; running the downgrade again finishes.
One bad workspace no longer holds the whole machine on the new engine. A
workspace `brain sync setup` created under the new engine has no legacy
original, so it is unbound with its remote untouched. `down` also records
the store's path in the kept state directory, and `up` binds to it again, so
a kept ledger never meets a different store. A `protocol` key of any value is the user's choice and
stays, which makes `"protocol": 1` the hand-set way to keep one workspace on
the legacy engine.

The installer stops each runner before it takes its exclusive guard
(clarification C9). A runner outlives the TUI by up to a minute and holds the
shared invocation lock like any Brain process, so without this every install
would be refused while one lived.

## A genesis without its original manifest refuses a populated bucket

Plan unit M6.2 (unit review). Genesis keeps the legacy workspace manifest
unchanged, then raises its minimum Brain version so an older Brain refuses
to sync, then saves the kept copy in the store (refreshed at every raise,
M7.6 B3); a downgrade puts its minimum back. A runner can find the remote manifest already raised with no copy on
this Mac and none in the store for two reasons:

| Case | What the legacy tree holds | What the runner does |
| --- | --- | --- |
| `brain sync setup` wrote the manifest into an empty bucket, with its own version | Only `.config/` (the manifest, setup's ownership claims) | Builds a fresh store: there is no older original, and an older Brain refuses the manifest anyway |
| A migration raised it and the state directory was lost before the store's copy was saved | A populated workspace | Refuses with a message naming the path, and says to finish the migration on the Mac that started it |

Building a fresh store over a populated bucket would leave a workspace that
no downgrade can return to the legacy engine, silently. Refusing keeps the
choice with the owner, and the setup case, which every new workspace goes
through, still works. Telling them apart lists the legacy tree once, for at
most two minutes; a tree that takes longer to list is populated.

Every runner start also raises a lowered manifest again, whatever the mode:
a downgrade puts the original back and leaves the store, so upgrading again
is a join or an ordinary start, and nothing else would raise it. On an
established store a failure to check it is logged and the runner goes on,
so a Mac that starts offline still captures; the next start raises it.


## The engine records what a join found

Plan unit M6.3. A join's report says, for every path the second Mac held or
lacked, whether it was adopted, installed, published as new or found
differing, and which side was newer. Only the engine can tell an adopted
file from an installed one: afterwards both are a file on disk equal to the
store's winner. So the engine notes each path a join sees for the first time
in its ledger (schema step 12), and Brain only turns the notes into
`migration-report.json`.

| Choice | Why |
| --- | --- |
| A join is any first contact with a store that holds another replica's revisions and no genesis running | The second Mac of a migration, a Mac that lost its state and a new empty Mac follow the same rule, and a fresh store's first Mac is not a join |
| A note is written before the change it describes, keyed by path | A crash in between leaves the path unrecorded, so the next look notes it again; nothing is counted twice |
| The join starts before first contact is recorded | The reporter stops on a contacted ledger with no migration, and must never see that between the two writes |
| It ends at the first quiet step after a whole-root capture | Later edits and arrivals are ordinary sync work, not what the join found |

A table counts as one path, and is merged against the legacy engine's CSV
baseline when one exists (milestone review). Every cell of a table carries
its file's one modification time, so without a base the table written last
wins every differing cell: a Mac that edited one task after the other Mac
had completed ten would revert all ten. The baseline is the three-way merge
base the legacy engine kept, so a cell equal to it is no edit and takes the
store's value, and an edit of a cell the store still holds at the base
observes that version and supersedes it. Only a cell both Macs changed is a
conflict, decided by time. Without a baseline the old rule stands, and the
runbook's first step, syncing both Macs with the legacy engine, keeps the
damage away.

## A joined Mac may lay out a table or a document differently

Plan unit M6.7c, decision R. The rehearsal's new Mac ended with the same
content as the first Mac but other bytes in two kinds of file: a task table
whose rows it installed sorted by `task_uuid` where the first Mac's file
had them in the order they were added (RC2), and `.METADATA.json`
documents it wrote with sorted keys and two-space indentation where the
first Mac's had Brain's struct order, the legacy sync's sorted order, or a
hand-written layout (RC3). The owner chose to accept that, not to make
every Mac write the same bytes.

| Choice | Why |
| --- | --- |
| No existing file is rewritten, normalized or reordered, and no layout goes on the wire | Layout would be a new synced target that every edit could conflict on, for an order nothing reads. Rewriting files to one layout would touch every workspace's tables and documents once, on every Mac, for no change in content. |
| Merging stays cell by cell, so layout never causes a conflict | A table's cells are keyed by `task_uuid` and column name, a document's by key with canonical values; two layouts of the same cells are one state, adopted on a join and untouched by later edits. |
| The rehearsal and `fresh_join.rs` compare by content | A `.METADATA.json` pair is equal when its JSON values are; a claimed table pair when its columns and rows, as cells by column name, are the same multisets. Such pairs are counted apart as `layout only`; anything else, or a side that does not parse, still fails. |

Row, key and column order carry no meaning in Brain. Tasks are looked up by
`task_uuid` or display ID, never by position; the task loaders read each
row by header name (`csv` with `has_headers` and serde `deserialize`, in
`tasks/task/load.rs`); and `serde_json` is built without `preserve_order`,
so every document read into a `Value` drops its key order anyway. Each
`--sort` order breaks ties by ID except one: `--sort defer`
(`tasks/view/sort.rs`) keeps tied tasks in file order, so two Macs can list
ties differently. That display leak is a backlog item and is not changed
here.

## A table write reworks only the rows it brings together

Plan unit M6.7d. The rehearsal's new Mac ended with a task table that
differed from the first Mac's in a row's cells, at the same size. A
synthetic join reproduced it: the first Mac's table held a display ID twice
and two tasks without one, as Brain's own task writers leave them, and the
joining Mac, writing every row it installed through the table adapter, ran
the legacy merge's display-ID reconciliation over them. It gave the later
duplicate and one ID-less task fresh IDs (`T3` became `T9`, the same
length), recorded those as its own edits and published them. The first Mac
kept its file until its next write. A second clone joining without a
common base then met that edit as a conflict on a table it had not
touched. The habit duplicate rule would do the same to an occurrence the
first Mac held twice, removing a row.

| Choice | Why |
| --- | --- |
| Reconciliation and the habit duplicate rule act only on a group holding a row the current file held with those cells and a row arriving with them | That is a collision this write creates: two Macs each gave a new row the next ID, or each spawned the same occurrence. The Macs whose own rows collide resolve it as before and publish the result; every other Mac receives it. |
| A group whose rows all arrive together, or that the file already held, is written as it is | On a joining Mac every row arrives together, from a file another Mac wrote and keeps. Reworking it would make the two Macs differ for content nobody changed, and an edit nobody made would travel to every Mac. |
| A duplicate a Mac holds on its own stays as it is | Brain's own task writers let it through and keep it; a sync write now changes only what the merge requires. A rule that should repair such a table belongs to a command a person runs, whose edit then syncs like any other. |
| A row whose grouping cells are all empty (no display ID; a habit row with neither name nor due date) belongs to no group | Empty is not a shared value. Grouping ID-less tasks under the empty ID renumbered a held, untouched one whenever another arrived, and every receiving Mac published that edit (M6.7d review). |

This narrows an existing rule rather than adding one: a Mac whose own rows
collide still renumbers exactly as the legacy merge did, references
following the renumbered row.

## A domain rule's edit is dated after what it saw, not now

Final branch review, I5. A domain rule's edit (a display ID renumbered, a
cell an adapter rewrote) was dated `now`. Mac B created task Q and deleted
it at 150; Mac A received only the creation, renumbered Q at 151, and the
row rule (a deleted row stays visible while a field's winner is newer than
the deletion) brought Q back on every Mac. The edit is now dated one past
the newest candidate of the cells involved (the target's, and for a field
its row's `Row` candidates), through `clamp_at`, so it sorts after what it
observed and before anything it did not see. The cost: a rewrite loses to a
concurrent edit of the same cell made in between, and the rule runs again
on the next write.

## A block the start binds already waits for first contact

Plan unit M6.7d. The rehearsal's new Mac joined with one path differing and
ended with its own `AGENTS.md`, not the first Mac's. Its registry held the
`sync` block an older Brain wrote, as every Mac's does right after an
upgrade. The start-up migrations run in the order their versions were
introduced, so the skill refresh (0.102 and 0.106) runs before the
migration that binds the block to the new engine (0.112). The refresh asked
`contact` whether the empty root must wait, saw a legacy workspace, which
never waits, and published `AGENTS.md` rendered without the customizations
the store held. The join met that file as a local version newer than the
store's, kept it, and would have sent it to every Mac.

| Choice | Why |
| --- | --- |
| `contact` treats a block the start binds (`binding::bound_at_start`) as bound | It answers for the binary that is running, whose start-up binds that block before ordinary dispatch. Every writer that asks it, whatever its place among the migrations, now gets the answer the bound block will give. |
| The migrations keep their version order | Reordering them would change `down`'s order on a rollback for every migration in between, to fix a question one module answers. |
| A block pinned to `"protocol": 1`, or one not complete, still never waits | The start leaves those on the legacy engine (`bind_ready`). |

## Agent lifecycle files wait for first contact and regenerate only what is missing

Plan unit M7.0, owner decision E1. Every Brain start and TUI launch previously
wrote the agent lifecycle files (`.claude/settings.json`,
`.claude/brain-hooks/*`, `.codex/hooks.json`, `.brain/hooks/*`) immediately into the workspace root. On a joining
Mac whose root had not yet seen the store, that fresh `.claude/settings.json`
or `.codex/hooks.json` was dated now and won the join over a customized copy in
the store, turning the owner's own permissions or hooks into a conflict loser
on every Mac.

| Choice | Why |
| --- | --- |
| Every automatic lifecycle writer checks `sync::v2::contact::awaiting` (or `awaiting_record`, including `bound_at_start`) and skips while true | Startup migrations (`lifecycle`, `receiver_lifecycle_observation`), TUI workspace startup (`tui::runtime::builder`), and post-sync triage refresh (`tui::app_actions::triage`) all defer until first contact and any join have finished installing. |
| Right after `brain sync` completes first contact, `install_missing_workspace_hooks` regenerates only missing files | Existing static files installed from the store are skipped, and existing `.claude/settings.json` / `.codex/hooks.json` files merge only missing Brain hook entries without overwriting owner keys. |
| `hooks::json` skips rewriting when the parsed JSON value did not change, and `replace_entry` keeps an already-canonical hook in place | Store copies that already carry Brain's hooks keep their exact bytes, custom indentation, key order, and hook order across later reconciliations, so no spurious edits or publishes occur. |

## B2 is the only sync infrastructure

Sync between Macs needs one place that every Mac can reach and that holds the
data across machines. The design compared a metadata server and a notify
relay with B2 alone (design D1). A server buys about ten seconds of
propagation latency and a simpler merge model, and costs a second
infrastructure with its own failures, its own backups and its own auth.

| Choice | Why |
| --- | --- |
| The workspace's existing private B2 bucket holds the store, under a reserved prefix (`brain-sync-v2`) | No new bucket, no new credentials, and server-side copy reuses bytes the bucket already holds (design D6). |
| No Brain server, relay, or peer-to-peer link | Correctness rests on immutable objects and the causal log, so a Mac that is offline only waits to catch up. |
| Each Mac talks to B2 only through its own `rclone` daemon | One transport, one set of credentials, and nothing else to run or bill. |

Consequence: propagation takes the runner's polling interval (5 to 15 seconds while in use) rather than about one second.

## Revisions with a causal order, and the newest edit wins

Concurrent edits must converge on every Mac without anyone merging them, and
nothing may be lost. A three-way merge per file type could not give that for
every file, and keep-both copies made each Mac grow files that someone had to
merge by hand.

| Rule | Effect |
| --- | --- |
| Every change is a revision. Each mutation names the revisions it replaces (`observed`) | A target's candidates are the mutations that no known mutation observed. |
| A target with two or more distinct candidate values is in conflict | Equal values are not a conflict. The bytes saved on two Macs are one value. |
| The current value is the candidate with the newest `(at, replica, revision id)` | Every Mac picks the same winner, whatever order it heard the revisions in. |
| The losers stay in the ledger as restorable versions | Nothing is lost while a conflict waits, and a person or an agent can restore one. |
| Each mutation carries its own edit time, and a restore is clamped above the candidates it replaces | A later choice always wins over the versions it saw. |

Consequence: the candidates match a reference reducer for every delivery
order, which the tests check for every permutation of hand-built histories
and for random ones. Task tables merge per field, and a row is shown by the
row rule in `docs/sync-engine.md`. The integer id counters are not synced. Each
Mac raises its own counter past the highest display ID it has seen.

## The sync engine is its own crate

The engine has to be correct for files, tables and a remote object store
without knowing about tasks, the TUI or Brain's config. A separate crate makes
that boundary a compiler error rather than a convention (design D3).

| Choice | Why |
| --- | --- |
| `crates/brain-sync` depends only on `std`, `rusqlite`, `serde`, `serde_json`, `sha2`, `sha1`, `uuid`, `anyhow` and `rustix` | Nothing that can pull Brain's types in. `rustix` gives an atomic exchange without `unsafe`. |
| It receives plain paths, IDs and two traits, `Remote` and `TableAdapter` | Brain teaches it its own stores through `src/sync/v2/`, and that module is the only Brain code that talks to the engine. |
| It keeps version `0.0.0` and `publish = false` | The root manifest stays the single version source. |

Consequence: the engine's tests run with `cargo test -p brain-sync`, without building Brain,
and a change that leaks a Brain type into the engine fails to compile.

## One rclone daemon per workspace runner

The legacy engine started rclone for each step, and paid authentication and listing costs each time. One long-lived `rclone rcd` process per runner
authenticates once and runs every transfer as a job (design D5, D11).

| Choice | Why |
| --- | --- |
| One daemon per runner, on a private unix socket in a directory with mode 0700 | Authenticates once. The socket is per state directory, so two workspaces never share one. |
| Every upload and download is a daemon job, polled by the runner | Starting a transfer never waits for it. Small and large files use separate slots, so a 4 GB upload does not delay a note. |
| A listing that grows with history is a job too, and its reply is read as a stream | A direct call is only for listings that stay small, like `heads/`. A stream's log (catching up, M7.5) and the legacy tree (genesis) can take longer than a call's 30 s timeout, so they run in the listing slot and no step waits for them. A log listing hands its names over one at a time and keeps only those past the reader's cursor, so a Mac years behind catches up in bounded memory instead of stalling, or never catching up at all. Repair lists each stream's log the same way (M7.6 B11) and keeps only the covered ranges. It reads each name with the segment parser discover uses, which is stricter than repair's old one (16-character decimal sequences, a 16-character hash, `.jsonl`, 1 <= first <= last), so a malformed name is reported as a gap instead of counted as coverage: a name the engine would never write cannot vouch for sequences. Before first contact the discover cycle waits for the listing, since capture must wait for every stream; after it, the listing belongs to a catch-up beside the cycle (M7.6 B9, see "Discover holds nothing back after first contact"), so polls and the other Macs' changes never wait on it. |
| Credentials go only into the daemon's environment | Never in argv, a config file, or a log line. |
| A leftover daemon from a crashed runner is asked to quit before a new one starts | An orphan would keep the socket path, so the next start replaces it. |

Consequence: the runner is the only process that talks to rclone, and the
commands that a person types never do.

## A transfer keeps its slot until a poll shows its job ended

A slot runs one job so that the work replacing a job never overlaps it. A
failed poll used to free the slot while the rclone job went on, so an old head
upload could finish after the next one and put the stream's head back to an
older `last_seq` (final review B8).

| Choice | Why |
| --- | --- |
| A poll the daemon did not answer (`Unavailable`) keeps the job in its slot and asks again later | The job most likely still runs. The contract's meaning of `Unavailable` is "retry later", and restarting the work would race it. |
| A poll that failed otherwise tells the job to stop, then polls it, and frees the slot only once `job()` reports it ended (or the daemon does not know it) | The error says nothing of the job, which may still land. rclone's `job/stop` only asks: it returns at once, and the job runs on until it notices, so a successful stop proves nothing. Only an ended job cannot land later. One that lands before it ends does so before the work that replaces it starts. |
| A stop the remote does not take, or a job that has not ended, holds the slot and is tried again each step when due, without failing the step | A step never waits on a stop, and the failed poll already was the step's error. An unreachable daemon fails the generation read anyway, and a restarted one forgets the job. |
| The pumps still see `Failed` at once | Each already starts its work again when it finds its slot busy, so none of them changed. |

Consequence: a flaky daemon no longer restarts uploads, and the head of a
stream never moves backwards because of a poll.

## Nothing in Brain waits for a sync

A sync that can take minutes must not hold up a command, a screen, an agent
launch or a receiver reply. The legacy engine held a workspace lock for the
whole run, and every one of those surfaces queued behind it. The rule is now
stated for all of them (design D10, section 4.12).

| Surface | What it does now |
| --- | --- |
| Commands, TUI, shares, startup refreshes | Submit a request to the runner and return. Nothing takes a sync lock. `brain sync` and `brain sync setup` follow the request they make on purpose, and Ctrl-C stops only the following. |
| Agent launches, skill installs | Wait only for the local skills install lock, and only for a local re-render. Never for a transfer. |
| A receiver message | Asks for one remote check and starts after it finishes with nothing left to apply, or after 3 seconds. |
| The daily-triage nudge | Is decided after one remote check, or after 5 seconds. |
| Editor protection | Holds back an incoming change for one file, while someone edits it. Nothing else waits. |

Consequence: each command returns at once. A sync that is not done shows its phase in `brain sync status` and in the shell's footer.

## A Mac's hardware identity never falls back to a cached one

The ledger binds to a hardware ID, and a different ID reads as a state directory copied to a cloned machine: a new replica and stream, with a head left behind for each flip. On macOS the ID is `IOPlatformUUID`, which `ioreg` can fail to report for a moment. Falling back to the cached UUID on that failure would make one Mac look like two, flip after flip.

| Choice | Why |
| --- | --- |
| A failed or empty `ioreg` read stops the engine before it opens, with the reason and the command that checks it | The ledger never opens under a wrong identity, and a retry is the whole recovery. |
| macOS never reads or creates `~/.cache/brain/machine-id` | Its UUID is not the Mac's identity, so it must not stand in for one. |
| Other platforms keep the fallback | Linux reads `/etc/machine-id`, the platform's own ID. Elsewhere a UUID created once is the only stable ID there is. |

Consequence: a transient `ioreg` failure ends that one run with a clear error, and the next run reads the same ID as before.

## A put of an object already stored is not read back

A crypt remote has no hashes, so an immutable put of bytes already stored used to download the stored copy and compare it, on the publish path. Every re-put of a large blob read it in full. An object's key is the SHA-256 of its bytes, so the stored copy already holds them, and `start_put_objects` had skipped the read all along.

| Choice | Why |
| --- | --- |
| An object's key is never read back to verify a put, through `start_put` or `start_put_objects` | The key names the bytes: a put that finds the key present is done, and another copy adds nothing. |
| A stored object of another size is still refused, by rclone | The sizes differ, so the immutable copy fails without a read. |
| Other immutable keys keep the read back on a remote without hashes | The format document's name is not its bytes' hash, and a segment's name holds only a 64-bit prefix of its hash, so the rule stays with the full-digest object keys. |

Consequence: on a crypt remote, a stored object of the same size but different bytes is not caught at put time, and an immutable put could not replace it anyway. A reader checks each download against its digest before staging it, so such a copy is never installed.

## A lost blob is forgotten as soon as the remote holds it

The publish pump keeps the blobs it found lost (not remote, not staged, not recoverable) and placement counts their revisions as deferred. The set used to change only when the upload scan looked at a blob again, and a scan that has gone round without starting anything rests. A lost blob that reached the remote another way, such as a download of the same content from another Mac, then stayed lost: its revision was placed and published but still counted, so the outbox emptied with `deferred` above 0 and the pass never settled (M7.6 B4).

| Choice | Why |
| --- | --- |
| Every pump's harvest drops from the set each blob the ledger knows remote, after recording its own finished jobs | It covers every route a blob can reach the remote by, with no route having to know about the set, and it runs even while the scan rests. |
| It reads the ledger once per lost blob, each pump | The set is empty in normal operation and holds only blobs whose staged copy and workspace file are both gone, so the cost stays far below the placement it feeds. |
| Every change to the set goes through one method | Whatever must follow a change (placement recounting `deferred`) has one place to hook. |

Consequence: the pass after such a blob arrives places and publishes its revision and settles. The pass in which it arrives could still settle first, on the count of the last placement, until M7.6 B5 (next decision).

## Placement runs again only when something it reads changed

A placement decodes every outbox revision and reads each blob row. It used to run on every step in which nothing was placed, so while one large upload ran, a big outbox was decoded again on every step (M7.6 B5). Its `deferred` count also went stale within a step: a lost blob that arrived later in the step, by a download of the same content, let the pass settle on the last placement's count before its revision was published.

| Choice | Why |
| --- | --- |
| The publisher keeps what its last placement read (`next_ord`, the stream, the ledger's count of blobs turned remote, and a count of changes to the lost set) and places again only when one moved | Every input of a placement's choice is covered by one cheap comparison, with no route that changes an input having to know about placement. Readiness changes only when a blob turns remote, and every blob an outbox revision names already has a row, because capture records it before the revision, a choice records it with the revision, and no row is ever deleted. |
| The ledger counts blobs turned remote in memory, per connection, and only rows that were not remote before | No schema change. A placement runs at the start of each session anyway, and counting only real changes keeps unstaging or re-downloading a blob already known remote from waking placement. |
| A step settles on `deferred` only while nothing placement read has changed since it ran | The count describes the outbox only as of that placement. A blob that arrives after it in the same step now keeps the pass going until the next placement takes its revision. |

Consequence: while an upload runs and nothing else changes, a step costs a few reads of the ledger, not a decode of the outbox. A download of new content does not wake placement, since no outbox revision can name a blob that had no row.

## Discover holds nothing back after first contact

A Mac that fell behind used to hold its own work behind discover: a cycle that
fetched heads or segments held every blob download, and a stream's log
listing held its cycle open (M7.6, backlog B9 to B12).

| Choice | Why |
| --- | --- |
| After first contact no discover state holds a blob download; before it, every cycle does | Before contact nothing installs, and a joining Mac must never download a superseded version (design 4.5). After it, holding downloads made a long cycle stall every file for its whole length. Discover still runs before materialize in each step, so what a step inserts is resolved before anything downloads; a version a later segment supersedes can cost one extra download and install, never a wrong result, because winners are decided by observation. |
| A stream whose head does not reach back to the cursor is handed to a catch-up beside the cycle | A cycle means "every changed stream was consumed", which first contact and `checked` rely on, so two cycles cannot share streams. With the listing out of the cycle, the cycle completes after first contact: polls end, new cycles discover the other Macs' changes, and the lagging stream joins a later cycle with its listed segments. Before first contact the cycle still waits for it (C16). A failure drops the catch-up and is reported once, so a listing that keeps failing never holds a pass open, and waiting for the slot is not an error. Nothing is persisted: a crash costs one listing, since the head stays unconsumed and the cursor is durable. |
| After first contact a cycle applies at most 16 of a catch-up's segments | A catch-up can hold tens of thousands of segments; a cycle fetching them all at 150 to 300 ms per get would run for hours and block new cycles again. Slices bound a cycle at 64 segments per head-fed stream plus 16 per lagging one, and the engine starts the next slice at once, so throughput is about the same, plus one `heads/` listing per slice. A slice's cycle does not retry parked blobs and is not `checked`, so the runner never takes it for a poll: polls keep their cadence during a catch-up, and each one retries parked blobs. A slice whose segment fails makes its stream wait like a failed catch-up listing (5 s, doubling to 300 s), so a segment that keeps failing does not relist the whole log on every poll. |
| A failed catch-up is reported with the end of a cycle, and its stream waits the poll's backoff before it is listed again | The runner reads `discover_error` as "a cycle ended without consuming every stream" and `checked` as "a cycle consumed them all": it backs its polls off on the first and resets them on the second. Reported in the middle of a cycle, a catch-up's failure backed off a cycle that then completed, whose `checked` cleared the error from the pass, and the next unrelated `checked` reset the backoff, so a listing that kept failing ran every minute forever. So the failure rides with a cycle's end (the running cycle, or one started for it), and the stream then waits 5 s, doubling to 300 s, with every cycle that reads its head failing it meanwhile: a listing that keeps failing runs about as rarely as it did inside the cycle (M7.5), and `StepReport` keeps its meaning without a new field (M7.6 review I1). |
| A catch-up keeps at most 50,000 names, and a window that dropped any holds back its last segment | Memory stays bounded per lagging stream (about 8 MB each) whatever the gap. The kept names are the smallest by sequence, so every dropped name starts at or after the largest kept `first`; applying every kept segment but the last means no applied segment can overlap a dropped name, so two placements of one sequence are still never chosen silently (I3). Each window applies at least one segment, and the next listing continues from the new cursor. |
| Genesis, catch-ups and repair take the listing slot in first-come turns | The step's pump order would let a chain of catch-up windows take the slot each time it frees and starve a repair. A second slot would run two listings of one bucket at once for a rare command. A waiter in its retry delay does not block those behind it, and one that stops asking leaves the queue after a step, so a pump that stopped running never blocks the slot. A genesis's listing is polled on every step, so one that outlives its genesis ends and frees the slot instead of holding it for the session. |
| A catch-up that finds its stream unreadable makes the stream wait 5 s, doubling to 300 s, before its log is listed again | Without it the head, still unconsumed, handed the stream over on every cycle, so a log with a hole was listed in full on every poll and back to back during another stream's slices, and every `brain sync` waited for it. The wait reuses the failed catch-ups' record, so a transient defect (a spoiled download) is read again after 5 s. Remembering the head's `(mtime, size)` until it changes was the other choice; it is simpler in one way but leaves a stream unread for good when the defect was transient and the writer is idle. The `unreadable_revision` row is the report, so the wait adds no `discover_error`: a cycle meanwhile marks the stream unreadable again and completes, as an unreadable stream always did. |
| After first contact a ready catch-up does not hold a pass open while `heads/` cannot be listed | No cycle can apply its segments then, so a pass offline between two slices never settled and `brain sync` waited for the network. The pass settles with the `discover_error`; the catch-up stays in memory, and the next cycle that lists `heads/` (the engine's own retry after the `heads/` delay, or a poll) applies it. Before first contact a pass still waits (C16). |
| A cycle the engine starts for a slice skips a stream that waits after a failure instead of failing it | A requested cycle fails such a stream so that no `checked` resets the poll backoff while it waits (review I1). A slice's cycle is never `checked`, so failing it there only reported the same failure on every slice, each a failed poll attempt that grew the poll backoff further. |

Consequence: after first contact files keep installing while discover works,
and a Mac back from a long absence may download a version that a later
segment of the same pass supersedes.

## A rollback can be repeated

M7.6 B3. A rollback wrote the first manifest Brain ever saved back over the
bucket's, whatever had happened since: a second rollback undid a change made
between the two upgrades, and the second Mac's rollback undid a change made
after the first Mac's.

| Choice | Why |
| --- | --- |
| `down` puts back only the minimum Brain version, and only into a manifest that requires exactly the sync engine's Brain | The design's `down` restores the manifest's previous minimum. Every other field, including one changed while the new engine ran, is the bucket's current truth. A manifest below the engine's Brain was never raised, was restored already by the other Mac, or was changed since a restore: writing it can only undo someone's change. |
| A manifest raised above the engine's Brain, with a saved copy, refuses that workspace's rollback | A newer Brain raised it on purpose. Every rollback target is older than that minimum, so lowering it would let an older Brain sync a workspace a newer one declared it cannot (owner answer Q2). Without a saved copy the earlier rules stand: a bucket `brain sync setup` created carries the setup Brain's own version and is unbound with its remote untouched. |
| Both copies hold the manifest as it was just before the most recent raise, refreshed by the Mac that raises | The copy is what the next rollback restores, so it must describe the latest state before an upgrade, not the first. A re-raise refreshes the store's copy before it raises, so a raise that fails leaves a copy equal to the bucket, which `down` then leaves alone. A first raise still saves it only after raising (C21). Genesis's recovery saves this Mac's kept copy only when the store has none, since the kept copy can be older than another Mac's. Copies written before this change hold the first-ever manifest; no Mac has cut over yet, so no data step is added and the runbook requires a binary with this change (spec 2.4). |

## The TUI follows its workspace's sync binding

M7.6 B2. The TUI chose its sync engine once, at launch. A binding changed
while it was open (`brain sync setup` in another terminal, the startup
migration run by any other command, `brain env set sync.protocol=...`,
`sync.enabled`, a rollback) left it routing to the wrong engine: a receiver
message waited about 15 s on legacy pulls that could never land, and a
pinned workspace kept the new engine's runner alive beside legacy syncs.

| Choice | Why |
| --- | --- |
| The shell re-reads the binding at most every 500 ms and follows it, instead of asking for a restart | A restart hint is a wait the owner did not ask for, and the receiver's failure happens before anyone reads it. One `stat` per poll, and a registry read only on change, is cheaper than a file watcher and needs no thread. Launch and every later change go through one planner, so the two cannot drift. |
| A registry that cannot be read, parsed or found is no answer, and the mode stays | The registry loader turns any failure into an empty `sync` block, which would read as "sync off" and stop sync on a transient error or a half-written file. |
| Leaving the engine for the legacy services drains first: the runner is asked to stop, and the watcher and puller start on the first poll whose status shows no runner (owner answer Q1) | The runner may still install files while a legacy bisync lists the tree, the side-by-side case the runbook forbids. `stop_runner` would wait up to its timeout on the UI thread; a request plus a polled read-only status waits for nothing. A status that cannot be read keeps the drain waiting rather than risk two engines. |
| While draining, a receiver message starts on local state and an answer starts no push | Both would otherwise start legacy work beside the stopping runner. The drain's first pull is a bisync, so the answer's files still go up. |
| Every move away from an engine drains, both ways, which departs from spec 3.2's table: Legacy to Engine waits for no live legacy sync before `StartEngine`; Legacy to Off and Engine to Off drain too; a drain moving back to its outgoing engine waits like any other target. `RouteReceiverToEngine` is gone: leaving Legacy releases the receiver wait, and every `StartEngine` drops a legacy gate (M7.6 review I2, M1, M2, M3) | `StopLegacy` only drops the watcher and puller; a detached legacy pull or push they started keeps running, and the runner does not take the legacy sync lock, so starting it at once would sync the tree beside that bisync. Draining to `Off` keeps a quick second change (Off, then the other engine) from starting beside the one still stopping. A move back to the engine during its drain cannot cancel the `Stop` already enqueued: taking the lease at once would leave it with no runner once the old one exits, so the lease and the `Discover` wait for that runner to go, and the `Discover` then starts a fresh one. The legacy check reads `current.json` with a live owner, read-only; a legacy sync spawned less than one poll before the change that has not yet recorded itself is the one residual window, and the change itself lands at least one poll after the services stop. |
| The legacy watcher is built on a helper thread and installed by a later tick | On macOS the watcher is a `PollWatcher`, whose first `watch` stats every file under the root. Built in the tick, a mid-session legacy start would freeze the shell for that scan (M7.6 review I1). The channel that hands it back also stops it: a stop before it is ready drops the receiver, so the late watcher is dropped. |

## One due-date grammar, and `+Nd` stays defer's own

`tasks add --due` stored whatever it was given, `tasks set --due` took four
spellings, `tasks defer` took two, and the view selector took weekday names. A
small model writing `--due tomorrow` put the word `tomorrow` in `due_date`,
which every view reads as no date.

| Choice | Why |
| --- | --- |
| One pure `resolve_due_phrase` owns every spelling, and `add` refuses what it cannot read | Code decides dates, never the model and never a guess. A refusal that lists the accepted forms turns a bad call into one corrected retry instead of a row no view shows. |
| The forms are ISO dates, `today`, `tomorrow`, weekday names, `next <weekday>`, and `in N days` or `in N weeks` | They cover the phrases recorded requests use, and each has exactly one reading. Phrases such as "next week" or "end of month" have more than one, so they are refused rather than guessed. |
| A bare weekday includes today; `next <weekday>` excludes it | It is the selector's existing rule, and keeping it means `brain tasks friday` and `--due friday` agree. |
| `+Nd` is not part of the shared grammar | In `defer` it counts from the task's current due date. Shared, it would count from today somewhere else, and one spelling would mean two days. |
| The JSON of `add` and `set` echoes the resolved `due` | A caller can show the weekday a phrase landed on, so a wrong date is visible in the answer rather than discovered later. |

## `brain project list` reads records the way the lookup does

| Choice | Why |
| --- | --- |
| Records are read with the lookup rebuild's tolerant parser, not the strict `project::model::load` that `show` and `set` use | A hand-written `.METADATA.json` missing `due` or `status` is still a project, and `projects-lookup.csv` already lists it. A listing that dropped it would disagree with the lookup. Only a file that cannot be read as JSON is skipped, and it is named on stderr. |
| With `--status`, the counts describe the listed projects | `total` always equals the number of rows, so a caller never reconciles two different sets. |
| It takes no lock | It writes nothing. `show` holding the task-store lock comes from sharing a dispatcher with the mutations, not from a need. |

## `brain stats` counts what the views show

| Choice | Why |
| --- | --- |
| Each task and habit count runs the views' own selector, filter, and default visibility | A count that disagreed with the list a person or agent opens next would be a false fact in every request's context. |
| `tasks.types` lists every category on any row, without `mit` | It is how a caller offers valid categories without hardcoding any; `mit` is a flag, not a category. |
| Note counts are bounded walks | The snapshot runs before every agent turn, so its cost must not grow without limit with the workspace. A count past the limit is a floor, which is enough for context. |
| No lock, no remote | It writes nothing, and waiting on a sync or a mutation would make a cheap read slow at exactly the wrong moment. |

## `brain search` matches words on one line, with no index

| Choice | Why |
| --- | --- |
| Every word on one line, or all of them in the path | Deterministic and easy to predict, which a small model needs more than ranking. A fact split across lines is missed; if recall needs it, the fix is a whole-file fallback here, not logic in a caller. |
| A path-only hit only when no line of the file matches | A file named for the topic is still found, and a file with matching lines is not reported twice. |
| A plain walk with a size cap, no index | Workspaces are small enough for a walk to be fast, and an index would be one more thing that goes stale or has to sync. |
| Active buckets before `archive/` | Retired material stays findable but never crowds current notes out of a `--limit`. |
| It shares nothing with the picker | The picker ranks names fuzzily for a person; this matches contents exactly for a script. |

## Pigeon: typed tools over brain commands, skills only for workflows

**Date:** 2026-12-06

**Decision.** Pigeon answers everyday requests (task changes, recall from
notes, counts) through typed tools that each wrap one `brain` command. It
loads a skill only for multi-step work. Any logic a tool needs lives in the
`brain` CLI as a non-interactive command, never in Pigeon.

**Why.** Measured on recorded use and in a sandbox, most of what an agent
read while doing brain work was instructions and command syntax, not
workspace data, and a small model following long skills with general tools
failed most requests, sometimes claiming success. Narrow tools with checked
arguments, facts injected up front, and deterministic work done in code cut
model calls to about a third and made the same requests succeed on a small
model. Keeping the logic in `brain` gives every other agent frontend and
every person at a terminal the same capability, and keeps one source of
truth for brain's own files.

**Consequences.** New agent-facing capability starts as a `brain` command
with `--json`. Pigeon's prompt, tool descriptions, and eval data name nothing
that belongs to one workspace's extensions. Changes to Pigeon's prompt or
tools are accepted on the eval suite's numbers (`pnpm eval` in `pigeon/`),
not on a single good run.

**Facts that change often go last.** The clock and the counts are sent as a
hidden message at the end of each request, not in the system prompt. A change
at the top of the context forces the model, and a local model's cache in
particular, to re-read everything after it.

**Measured outcome (2026-12-07, after the whole-branch review).** The small
model scored 42/42 with a mean of 2.45 calls and the mini model 42/42 with a
mean of 2.45 calls, with no provider errors (before the review fixes: 42/42 at
2.50 and 39/42, 93%, with provider errors). One tuning round
came from reading failing traces: counts are answered from the facts, and
`search_notes` is given one distinctive word. A rule telling the model to pass
a task name straight to `update_task` and `defer_task` was tried and reverted
because brain's fuzzy name match missed a reordered name.

**Tool names do not share a prefix.** Local `inkling-2-mini` often wrote a
tool call's name as `tasks` while the header said `tasks_add`, and Ollama's
`inkling2` parser rejected it: replaying one captured request, 6 of 10 failed
with `tasks_list` and `tasks_add` both registered, 7 of 10 with camel-case
names, 0 of 30 with verb-first names (`add_tasks`, `list_tasks`, ...) and 0 of
10 with no separator. The underscore is not the cause; the shared leading word
is. The tools are named verb first so no two share a prefix. This is inferred
from the replay, not from Ollama's source, so a new tool name is checked with
the replay before it ships.

**brain's mutation reports are read from stderr.** `brain tasks defer` and
`complete` print their report to stderr, as the other human-facing
mutations do. Rather than change brain, the tools take stdout when it has
text and stderr otherwise, drop the persona reminder brain prints first, and
`defer_task` appends the resolved date with its weekday so the model never
states a date it worked out itself.

## A plain fsync for tests, full flushes for people

On macOS `sync_all` is `F_FULLFSYNC`: the drive empties its whole write cache
before brain continues. That is what makes a save survive a power cut, so
`brain` keeps it everywhere. It is also slow, and a fresh workspace's skill
install issues dozens of them; parallel tests queued behind each other's
flushes until single commands took tens of seconds. Tests now get a plain
`fsync` through `BRAIN_TEST_PLAIN_FSYNC=1`, set only in `.cargo/config.toml`
and read by the one `brain_sync::durable` module that brain and brain-sync share.
Batching the installer's flushes into one barrier per commit would keep the
same guarantee and speed up real use too; it was deferred until a first run or
skill refresh is slow enough for people to notice.

Faster tests exposed three races the slow flushes had hidden, each fixed in
the product: a new `state.db` migrated by several processes at once (its first
steps now run under one write lock that re-reads the version, and switching to
WAL retries a busy answer within the lock-wait budget); a skills receipt that
keeps changing while it is copied (typed as contention, so automatic refresh
defers); and a skills parent directory another writer created between the
check and the create (accepted when it is a real directory).

## Active run logs live in a machine-wide cache directory

Active run logs live under `~/.cache/brain/logs/` (directory mode `0700`,
files mode `0600`), named
`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log`.
They used to live as anonymous timestamped files under `/tmp`, which
disappeared on reboot, mixed unrelated runs together, and carried neither
process role nor workspace in the name. A machine-wide cache directory
survives reboot and captures the runs that have no workspace UUID yet
(pre-bootstrap startup, the shared server, installer migrations, and the
installer script itself), which a per-workspace
`~/.cache/brain/workspaces/<uuid>/logs/` directory cannot. One directory
also makes cross-workspace search (`Search brain logs`,
`brain logs list` and `brain logs search`) and one retention sweep trivial,
with role and workspace visible from the filename alone. Early init opens
the file as `global` before bootstrap and `bind_workspace` renames it
atomically onto the canonical slug, keeping one inode per run.
`WorkspacePaths::logs_dir` is reserved and unused: pointing run logs at the
UUID-scoped path would strand exactly the pre-bootstrap and shared-process
logs that matter most when bootstrap itself is broken, so the accessor stays
reserved rather than becoming a second, misleading destination.

## Run logs keep 10 days under a 500 MiB cap, rotating at 10 MiB

Finished run logs are deleted after 10 days, total size is capped at
500 MiB with the oldest finished files deleted first, each file rotates at
10 MiB into its next `__r<part>` segment, and cleanup runs on a 6-hour
non-blocking cadence (a detached thread in long-lived processes, a capped
daily check in short-lived CLI commands) so it never blocks the TUI,
server, or CLI. Ten days covers a full calendar week plus a 3-day weekend
or holiday buffer, so an intermittent receiver or sync issue noticed days
later is still diagnosable, while 30 days of clutter would slow search and
hoard disk for cases nobody revisits. The 500 MiB cap and per-file rotation
bound runaway logging inside the window: a tight-loop bug fills at most the
cap instead of the disk, and no single file grows past a size tools can
tail comfortably. The sweep touches only regular `.log` files directly in
the logs directory without following symlinks, never deletes an active file
or one touched in the last five minutes, and rotates an oversized
`server.log` into the same directory so it ages out under the same rule.

## Clipboard copies are environment-aware and report honestly

Copies use `pbcopy` locally on macOS and `wl-copy` / `xclip` / `xsel`
locally on Linux, and OSC 52 over `/dev/tty` in SSH sessions
(`SSH_CONNECTION` or `SSH_TTY`) and inside tmux (`TMUX`). Inside tmux the
choice probes `allow-passthrough` and `set-clipboard`: passthrough `on` or
`all` uses the tmux DCS passthrough sequence, `set-clipboard` `on` or
`external` uses the tmux clipboard, both explicitly `off` (or `TERM=dumb`,
or no `/dev/tty`) copies nothing and says why, and an unprobeable tmux
attempts passthrough while saying options could not be verified. Always
using `pbcopy` silently did the wrong thing over SSH and in tmux, where the
user most needs to hand a log path to another machine or an agent, and
always using OSC 52 would have broken the existing local contract. OSC 52
payloads stop at 74,000 raw bytes, so an oversized recent-logs excerpt over
SSH or tmux fails with a pointer to **Copy current log path** or
**Open brain logs as text file** instead of truncating or pretending to
succeed. Honest failure is the point: a user debugging remotely must know
whether the path actually reached their clipboard.

## `crates/brain-sync` logs through a zero-dependency callback

`crates/brain-sync` takes a `LogSink` (`Arc<dyn Fn(&str) + Send + Sync>`,
default no-op) instead of depending on a logging crate such as `log` or
`tracing`. The repo keeps its dependency set small on purpose, and the
engine is deliberately decoupled from Brain internals: it knows files,
tables, and a remote object store, and nothing about Brain's logger,
workspaces, or log directory. A callback preserves that boundary, lets
existing engine constructors and tests compile unchanged with the no-op
default, and lets Brain wire `logging::log` in `src/sync/v2/` so runner
lifecycle, election, pass, transfer, daemon, and lease diagnostics land in
the same run log as everything else. The daemon spawn path also rotates
`rcd.log` past 10 MiB, which needs no logging framework either.

## Compat-epoch live updates and deferred breaking migrations

Brain binaries can now be upgraded while TUIs and the shared HTTP server keep
running, instead of refusing every install whenever a Brain process is active.

**Why compat epochs classify upgrades instead of version numbers alone.** Most
Brain updates change UI, prompts, or commands while keeping the on-disk SQLite,
registry, task, skill, sync-v2, and server control-protocol contracts
compatible. A single monotonic `RUNTIME_COMPAT_EPOCH` (starting at `1`) paired
with a compile/test contract guard (`runtime_compat_epoch_contract_guard` in
`src/startup_migration/compat.rs`) pins every shared protocol and schema
version constant. Routine same-epoch upgrades apply migrations and publish the
binary immediately with zero interruption to open TUIs or servers; only a real
incompatible change bumps the epoch.

**Why short-lived `startup.lock` is separated from `invocations.lock` and paired
with `~/.cache/brain/live/`.** Holding a single shared lock for the entire
lifetime of a TUI or server made every update fail while Brain was open.
Splitting the startup/migration critical section into `startup.lock` (acquired
exclusively with a bounded 5-second wait during forward installs) and handing
off to a kernel-locked `~/.cache/brain/live/<kind>-<pid>.lock` guard before
dropping `startup.lock` guarantees zero overlap between an installer and a
starting process while letting long-lived processes remain open. Kernel flocks
also make crash detection exact and avoid PID-reuse hazards, with corrupt or
legacy records conservatively treated as epoch `0`.

**Why breaking-epoch upgrades defer migrations into `pending.json` with exit
code `75`.** Killing active user TUIs mid-thought is unacceptable, and running
a destructive schema migration underneath an old-epoch TUI would corrupt state.
Deferring migrations in `~/.cache/brain/migrations/pending.json` (preserving
the earliest unmigrated `from_version` across chained live upgrades) lets the
new binary install cleanly while protecting live state. Until old-epoch TUIs
restart, ordinary CLI invocations fail fast with `EX_TEMPFAIL` (`75`) and an
actionable message, while `--help`, `--version`, `brain server status`, and
`brain killall` stay outside the gate so users and scripts can always inspect
or recover.

**Why idle background servers auto-stop only when needed, and downgrades stay
quiescent.** Leaving the shared server running on same-epoch updates keeps
open `/habits` browser tabs alive with zero disruption. On a breaking upgrade
or downgrade with no incompatible TUI open, the installer checks `live_leases`
and cleanly stops an idle background-only server (`live_leases == 0`) so a
forgotten background server never wedges updates. Downgrades keep full
quiescence (checking both `startup.lock` and legacy `invocations.lock`, plus
refusing unsettled `pending.json`) because reverse migrations are intentionally
rare and destructive.

## Shared registry launch-compatibility gate and `CheckedCommand` binding

**Why `doctor` and every live launch path share one registry compatibility gate.**
Previously, `FrontendRegistration::check_compatibility` was only consulted by
`brain tasks doctor`, while `AgentFrontend::ensure_available` defaulted to
`Ok(())` and `CodexFrontend` did not override it — allowing an unsupported
`codex-cli 0.179.0` build to pass `doctor` warnings and launch in the TUI.
Routing `doctor`, `ensure_available*`, `resume_candidate_exists*`,
`can_resume_response_session`, and `Preparation::begin` through
`registry::compatibility` and `controller::compatibility` (parameterized by
`LaunchMode::Interactive` vs `LaunchMode::PromptedResume`) eliminates drift
between health checks, manual/skill launches, and ordinary/recovery receiver
launches, and aligns Claude's probe floor with its `2.1.345` narrow-trust
requirement.

**Why `CheckedCommand` binds the resolved executable, forwarder chain, and Codex
native vendor binary across probes, instructions, discovery, and spawn.**
Validating a command string once and later spawning or probing the raw string
leaves a TOCTOU window for `PATH` mutation, symlink retargeting, or npm
`@openai/codex` vendor binary swaps. `CheckedCommand` captures the canonical
executable, sanitized `PATH`, metadata identity, shell-forwarder chain, and
native vendor binaries (failing closed if a recognized Codex Node package lacks
a resolvable vendor binary), re-verifying them via `recheck_fast` before
instruction probes and spawn, and once more
immediately after spawn. `FileIdentity::matches_metadata` intentionally compares
`(dev, ino, len, mtime, mtime_nsec, mode)` without `ctime` because parallel
Cargo tests hard-link shared test binaries and bump `ctime` on unchanged files.

**Why failed post-spawn shutdown retains `active_bundle` and `owner.lock`.**
If a post-spawn `recheck_fast` mismatch triggers `transport.shutdown()` and
shutdown itself fails, the spawned child's liveness is uncertain. Dropping the
bundle would release `owner.lock` and let cleanup or a retry race a live child.
`Preparation::spawn` therefore marks the bundle spawned with the child PID,
stores it in `AgentController.active_bundle`, blocks any duplicate spawn while
populated, and returns a distinct uncertain-child error until an explicit
controller shutdown succeeds.

## M2 session-grant fence and mixed-client compatibility cutover (`0.122.0`)

**Why `0.122.0` bumps `RUNTIME_COMPAT_EPOCH` to `3`, `CONTROL_PROTOCOL_VERSION`
to `3`, and `REGISTRY_SCHEMA_VERSION` to `5` (scoped supersession of the
initial M2 non-bump assumption).**
Real two-binary testing against the frozen M1 binary (`0.121.29`, epoch `2`,
registry schema `4`, control protocol `2`) showed that existing epoch-2 guards
cannot fence an independently launched M1 binary once an M2 machine has cut
over to grant-gated lifecycle hooks: M1 treats `migrations/version`
`0.122.0 > 0.121.29` as an empty downgrade loop, rewrites the version stamp
back to `0.121.29`, and on the next invocation reconciles `lifecycle::up`,
silently overwriting M2's grant-gated hooks back to M1 bytes while an M2 TUI is
running. Bumping `REGISTRY_SCHEMA_VERSION` from `4` to `5` (a lossless,
minimal, reversible `4 <-> 5` metadata fence with identical fields) forces M1
to fail closed before mutating `migrations/version` or workspace hooks, while
`session_grant::down` restores exact M1 hook bytes (`assets/m2/*`) first while
v5 still blocks stray old clients and downgrades `env.json` `5 -> 4` last.
`state.db` schema `14`, task/user schemas, provider contracts, and supported
agent builds remain unchanged.

**Why `PendingMigration` carries `minimum_settler_epoch` on epoch-3+ deferrals.**
M1's `PendingMigration` deserializes with `#[serde(deny_unknown_fields)]` and
previously had no settler-epoch floor. Emitting `minimum_settler_epoch: Some(3)`
on epoch-3+ deferrals ensures M1 refuses to settle an M2-deferred
`pending.json` and preserves it untouched on disk, while M2 validates
`RUNTIME_COMPAT_EPOCH >= minimum_settler_epoch.max(required_epoch)` before
settlement.

**Why Control Protocol v3 uses a typed versioned wire envelope while keeping
read-only `Snapshot` cross-version.**
M1's control server and client exchanged untagged `ControlRequest` JSON on
protocol v2 without wire-level version negotiation. Protocol v3 wraps all
mutating and lease/registration requests in
`ControlWireRequest::Versioned { protocol_version: 3, request }` while keeping
read-only `Snapshot` (`brain server status`) accepted across versions. An M2
server rejects unversioned v2 registration/publication requests without
mutation, and an M2 client refuses to register against a v2 server without
killing a live or `/habits`-active server.

**Why launch hooks check a revocable `0600` `grant.json` inside SQLite
`BEGIN IMMEDIATE`.**
When a user closes a tab or cancels a launch while a spawned agent process is
still starting, late `session_start` or `session_stop` hooks could otherwise
re-lock `brain_sessions`, rotate manual mappings, or write a `ready` marker
after Brain has already revoked ownership. `Preparation::spawn` writes a `0600` `grant.json` inside `<bundle>/lifecycle/`
(bound to `launch_nonce`, `generation`, `role`, `owner_lock_id`, `workspace_id`,
`actor_id`, `frontend`, `channel`, and optional `instance_id`/`pid`/`expected_native_id`/`response_id`)
inside SQLite `BEGIN IMMEDIATE` (or a private `0600` `grant.lock` flock for untracked skill launches) right after DB ownership is acquired and immediately before spawn, exposing controller-owned `BRAIN_LIFECYCLE_DIR`
and `BRAIN_LAUNCH_NONCE` (stripped from ambient env, with no ambient bypass flag).
Controller revocation acquires the same boundary, atomically unlinks
`grant.json`, and retains `active_bundle` + `owner.lock` with `cleanup_pending` on any revocation or
cleanup failure. All Python bridges (`agent_session_start_hook.py`, `agent_session_stop_hook.py`, `receiver_observation_bridge.py`) open `grant.json` with
`O_NOFOLLOW | O_NONBLOCK`, enforce the global lock hierarchy (`state.db BEGIN IMMEDIATE` before `<observation_path>.lock` `flock`), verify `owner.lock` kernel lock contention and `expected_native_id` (chained through `0600` `binding-receipt.json` with `binding-receipt.pending.json` crash reconciliation) inside `BEGIN IMMEDIATE`, require exact expected-native, PID-locked, and current-mapping (or staged provisional) authority before mutating state and release only the exact prior owned row, commit SQLite first, and then re-acquire `BEGIN IMMEDIATE` to renew grant and DB authority before publishing `binding-receipt.json` and `ready`; the delegated TypeScript bridge (`pi_brain_extension.ts`) pre-filters via `grantIsCurrent` before dispatching to the Python bridges.

Ordinary CLI invocations crossing a breaking compatibility epoch (or an older
registry schema) acquire exclusive `startup.lock`, re-check live compatibility
inside the exclusive lock (deferring with `minimum_settler_epoch: 3` and exit
`75` when incompatible TUIs or servers including active habits servers are
running), and publish schema v5 FIRST (preserving the v2/v3/v4 hoist chain and
single active XDG registry path) before mutating the first workspace hook.

## Why PTY teardown pins the leader unreaped and tracks explicit process-group drain (`0.122.56`-`0.122.57`)

**Why `PtyPane` observes leader exit without reaping and keeps the leader as a
zombie until drain completes.**
`portable-pty` launches every child via `setsid()` in `pre_exec`, making the
spawned PID both leader PID and process-group ID (`pgid == pid`). Previously, a
detached waiter thread called `child.wait()` immediately on leader exit (and
logged before updating `exit_status`), which released the PID/PGID back to the
OS while `shutdown()` and `Drop` could still issue `killpg(pgid, ...)` or
`kill(pgid, ...)` against a recycled process group. Worse, `PtyPane::shutdown()`
short-circuited on `!self.is_alive()`, which stranded live process-group
descendants whenever the leader exited early or died during Attempt 1 of a
timed-out shutdown retry.

`src/pty_pane/shutdown.rs` retains `child` on `PtyPane` and attaches a
non-reaping leader-exit observer immediately after `spawn_command` (`kqueue`
`EVFILT_PROC` with `NOTE_EXIT | NOTE_EXITSTATUS` on macOS, `NOTE_EXIT` on other
BSDs, and `waitid(WEXITED | WNOWAIT)` on Linux), updating `exit_status` and
notifying the condition variable BEFORE emitting any log line. Keeping the
leader unreaped pins both PID and PGID in the kernel throughout the bounded
2-second 3-stage escalation (`SIGHUP` 400 ms -> `SIGTERM` 600 ms -> `SIGKILL`
1000 ms) and across any retained-controller timeout retries. On macOS XNU,
`killpg(pgid, 0)` returns `Ok(())` iff at least one live non-zombie member
remains in `pgid` and `EPERM` when only the pinned zombie leader remains; on
Linux, where `killpg(pgid, 0)` succeeds on a zombie leader, `/proc/<pid>/stat`
checks for non-leader live members in `pgid`. `PtyPane` reaps the leader only
after both leader exit and group drain succeed, then clears `child_pid` /
`pinned_pgid` and latches `group_drained = true` so subsequent `shutdown()`
calls and `Drop` become idempotent no-ops that can never signal a recycled PID
or PGID.

**Why `Drop` uses bounded synchronous reaping plus observer-thread handoff for slow exits (`0.122.57`).**
On an undrained `PtyPane`, `Drop` sends best-effort `killpg(pgid, SIGHUP)`
(never falling back to `kill(pgid, ...)` on `ESRCH`), clears `pinned_pgid` /
`child_pid` / `killer` so nothing can ever signal the group again, and polls
`child.try_wait()` for up to `DROP_REAP_GRACE` (50 ms) to reap already-exited
or fast-exiting leaders synchronously. Simply dropping `Box<dyn Child>` when
that 50 ms grace expires would discard the PID without calling `waitpid`,
permanently leaking a `<defunct>` zombie for the rest of the TUI's lifetime
whenever a child takes > 50 ms to exit after `SIGHUP`. Instead, `reap_after_drop`
takes `child` by value and publishes it into a mutex-protected `ReapHandoff`
slot shared with the already-running leader-exit observer thread; once
`kevent`/`waitid` returns, the observer marks itself exited and calls
`child.wait()` (avoiding extra threads and avoiding any Linux `waitid`-vs-`waitpid`
race). If the observer already exited before `Drop` acquires the handoff lock
(or no observer thread was spawned), `Drop` retries one non-blocking
`try_wait()` and falls back to a detached reaper thread on `Ok(None)`, keeping
`Drop` strictly bounded while guaranteeing eventual reaping.

## Why launch bundle cleanup and grants pin `(dev, ino, uid)` via descriptor-confined `openat` (`0.122.56`)

**Why path-based bundle removal and grant boundaries fail under multi-iteration retries.**
A dying agent or hook can briefly race bundle removal with late writes inside
recognized subdirectories (`claude/`, `lifecycle/`, `codex/`, `opencode/`,
`pi/`), so cleanup uses bounded `DirectoryNotEmpty` retries (12 attempts x 25 ms).
However, checking `symlink_metadata(bundle_root)` once before a retry loop and
then removing paths via `bundle_root.join(...)` / `fs::read_dir` leaves a TOCTOU
window where swapping `bundle_root` or a subdirectory to a symlink or an
unrelated replacement directory between retries (or before `grant.rs` opens
`grant.lock` / unlinks `grant.json` / `fsync`s `lifecycle/`) could traverse the
symlink or delete an unrelated tree.

`LaunchBundle::create` and `try_claim_for_reap_at` now pin `(dev, ino, uid == geteuid())`
for `bundle_root` (and `lifecycle/` on `LaunchBundle`) before opening
`owner.lock` via `openat`. All four bundle removal paths
(`confirm_exit_and_cleanup`, `cleanup_before_spawn`, `create` rollback, and
`reap_stale_bundles`) route through `src/agent/controller/bundle/{fd,cleanup}.rs`
using `openat(O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`, `fstat`
identity re-verification on every retry iteration and immediately before
`unlinkat(launches_fd, name, RemoveDir)`, `nix::dir::Dir` enumeration, and
`unlinkat` (zero `unsafe`). Non-regular entries (FIFOs, sockets, symlinks) inside
recognized subdirectories are unlinked via `unlinkat(NoRemoveDir)` without ever
descending into symlinks. `owner.json` and `owner.lock` are unlinked ONLY after
all recognized subdirectories are empty and zero unrecognized entries remain, so
retry exhaustion or fail-closed unrecognized entries keep the bundle safely
reapable after a crash, while an externally removed `bundle_root` (`ENOENT`)
converges cleanly to `Ok(())` instead of trapping retained controllers in
retries. `grant.rs` and `owner.rs` use the same `openat(O_NOFOLLOW)` descriptor
anchoring, `fstat`-verify `grant.lock` (`S_IFREG`, owner UID, `nlink == 1`, no
group/other bits), and perform private file writes through a two-step exclusive
`openat(O_EXCL)` + `(dev, ino)`-verified reopen with zero `unsafe`.

## OpenCode leaves the test suite before it leaves the product (2026-12-23)

The M2 closeout stopped on real OpenCode startup probes exceeding the 2-second
limit on a busy machine. The owner chose to drop OpenCode rather than tune for
it: its dedicated tests, its M1/M2 acceptance cases and its compatibility script
are gone (M1 is 68 cases, M2 is 115). The adapter shipped, covered only by shared
tests, until 0.124.0 [removed the frontend](#brain-stops-running-opencode-01240).

## Tests run fast by dropping waits, not coverage (2026-12-25)

The session that finished M2 took 29 hours, most of it waiting for tests:
matrices rerun for one flaky row, a shipping build repeated for every edit,
parallel tests queueing for the drive's cache flush, and real 30 to 300 s
timers. Pablo asked for the causes to be fixed before adding workers. What we
chose, and why:

- **A separate `fast-test` profile** instead of a faster `release`. What ships
  keeps link-time optimization; tests do not pay for it.
- **Recovery leases are cut by a Cargo feature, not a variable.** A variable
  would exist in every shipped binary, and anything able to set it could weaken
  recovery. A feature leaves nothing behind. Scaling the whole clock was
  rejected too: it would also scale the provider and process timeouts the live
  cases rely on. Two canary cases still wait out the shipped leases.
- **A flaky live case is settled alone and stays on record.** Rerunning the
  matrix until it is green hides the flake and costs an hour. Three passes in a
  row are required, the row keeps the first failure, and more than five
  failures are never retried.
- **Live rows with three axes run every pair, not every triple** (M1 68 to 56
  cases, M2 115 to 88). Those rows had become truth tables: `P02` started a
  real terminal and agent 24 times for a decision a unit test already covers.
- **`SIGTERM` ends rclone, not `core/quit`.** rclone runs the same cleanup for
  both, but sleeps 1.5 s after answering `core/quit`.
- **`BRAIN_TEST_SKILL_WAIT_MS` is a variable** because it can only shorten a
  wait that Brain already handles running out of: a skill update at startup is
  put off, and an agent launch stops and says to retry.

Measured and rejected: mocking the filesystem (the flush was the cost, not the
file work), deleting small unit tests (3,244 of them take 9 s in all), and
faster sync polling (9%).

## A slow agent is not a missing one (2026-12-25)

Brain checks an agent before launching it, and gave the version check 2 seconds.
`pi --version` takes 0.2 s on an idle machine and was seen to take 2.1 s on a
loaded one, so Brain refused to start an installed agent and said to install it
(BR-45). The same limit had stopped the OpenCode acceptance runs two days
earlier. What we chose, and why:

- **10 seconds for every check that had 2 or 5.** `pi --list-models` takes 0.5 s
  idle, so its 5 second limit would have been the next to fail at the same
  slowdown. The 30 second limit for a whole launch still bounds the total, and
  the checks run off the UI thread, so only a command that hangs costs more.
- **A timeout keeps its own error, `AgentError::NoAnswer`,** up to the screen.
  Every adapter used to turn any failed check into "unavailable, install it".
- **No automatic retry.** A second attempt under the same load would mostly
  repeat the wait. **Retry failed session** is one command away.

Rejected: removing the limit for single checks. A command that hangs would then
use up the whole launch budget and say nothing for 30 seconds.

## Brain accepts Claude builds it has not seen (2026-12-25)

M1 pinned Claude Code to exactly 2.1.345, the build its private profile was
tested with, and M2 enforced that pin at every launch. Claude Code releases
often and installs its own updates, so 2.1.358 was already on both Macs when M2
was installed, and Claude could not start inside Brain at all. What we chose,
and why:

- **2.1.345 is the minimum, not the only version.** Pi already worked this way.
- **The per-launch checks stay.** Before each launch Brain compares
  `claude auth status` under the native and private profiles and stops when
  they differ. A build that ignored the private profile's trust record would
  show its folder question, so it would fail in view, not run with more trust.
- **One minimum, one message.** A second, older floor (2.1.196, for the
  `prompt_id` hook field) told people to install a version that the pin then
  refused.

Rejected: a list of tested builds, which fails on the next release exactly as
the pin did, and a warning for untested builds, which would show after almost
every Claude update and ask for nothing.

Codex kept its exact pin that day and lost it the next, for the same reason:
see "Codex starts in the workspaces people really have".

## A linked Claude settings file is the user's own file (2026-12-25)

Dotfile managers keep `~/.claude/settings.json` in a repository and link it into
place, and Claude follows that link. The layer scan accepted it, but the read
that builds the private profile refused every link, so Claude could not start
inside Brain on either Mac. What we chose, and why:

- **Follow the link, then check the file it leads to.** The target must still
  be a regular file of bounded size, and the read cannot block on a pipe.
- **A link to nothing counts as no settings.** The layer scan already treats it
  that way.
- **Files inside a workspace stay strict.** Those can come from someone else.
  The user's home directory is the user's own.
- **Live runs now use linked settings.** They always wrote a plain file, which
  is why none of them caught this.

Rejected: dropping the strict check from the shared bounded reader. It also
reads files that have no reason to be links.

## The login check compares the stored login, not copied account details (2026-12-25)

Brain leaves account details (email, account and organization names) out of the
private Claude profile on purpose. The login check then required those same
details to match, so it refused every claude.ai login. Live runs use an API key,
which reports none of them, so they all passed. What we chose, and why:

- **The stored login decides.** Login state, method, provider, plan and
  `storedLoginOrganizationUuid` must match. Claude reads these from the login
  itself, so they are present under the private profile too, and a login for
  another organization is refused. That last field was not compared before.
- **Account details count only when both sides report them.** This is what the
  M1 design asked for.

Rejected: copying account details into the private profile so that the old check
passes. It would compare Brain's copy with its source and prove nothing.

## Codex starts in the workspaces people really have (2026-12-26)

Codex could not start inside Brain in either of the author's workspaces. The
live runs passed because they use a new workspace, one pinned Codex and no
settings of their own. Three separate rules refused it. What we chose, and why:

- **0.178.0 is the minimum, not the only version.** The pin protected hook
  hashes and a config shape captured from that build. Brain does not rely on
  those captures at launch: it asks the running Codex for its hook list, adds
  trust for its own four hooks, asks again, and stops if anything else changed.
- **A workspace the user trusts in Codex keeps its own Codex settings.** Brain
  refused every plugin a workspace turns on, to stop a shared workspace from
  running code. When the user's own Codex configuration already trusts that
  workspace, plain Codex loads the same plugin, so refusing it protected
  nothing. An untrusted workspace is still refused, and so is a hook nobody
  approved.
- **Brain replaces an older form of its own hooks.** One workspace held each
  hook twice, once in a form that tests for an empty `BRAIN_ROOT` first. The
  repair now recognises that exact form as Brain's. It is never accepted for a
  launch.

Rejected: a list of tested Codex builds, which fails on the next release, and
ignoring a workspace's Codex settings. Codex 0.180.0 lists no option for that,
and the user would lose the plugins they turned on.

Watch for: Codex 0.180.0 calls its `-c` option deprecated, and Brain passes its
narrow trust through it. A release without `-c` would fail Brain's second look
at the hook list, so Codex would be refused at launch, not started with less
protection.

The live runs prove the refusal with a compiled stand-in that reports 0.177.0,
so they no longer need a second real Codex on the machine.

## Claude inside Brain keeps the user's own rules, skills and plugins (2026-12-26)

Since M1 every Claude session has a private configuration folder. That hid the
user's `CLAUDE.md`, rules, skills and plugins, and Claude showed a warning about
it at each start. The M1 design ruled out copying the whole profile and writable
links to global configuration, so what comes back is chosen item by item. What
we chose, and why:

- **Rules go to every session, also replies to texts and emails.** They say how
  the user wants work done, and that does not depend on who asked.
- **Skills, commands and plugins go to unrestricted workspaces only.** A
  workspace-only workspace already lists the skills it allows. Loading the
  user's whole collection next to that list would make it meaningless.
- **Claude reads the user's files and writes to its own.** Rules are imported,
  each skill is a link of its own, and the two plugin lists are copies that
  point at the installed plugins, with automatic updates off.
- **A broken plugin list does not stop a launch.** Three refusals over small
  configuration details kept Claude out of Brain for a day (see above).

Rejected:

- Pointing `CLAUDE_CODE_PLUGIN_CACHE_DIR` at the user's plugin folder. It works,
  but Claude then updates and cleans that folder from inside Brain.
- `CLAUDE_CODE_PLUGIN_SEED_DIR`, the documented read-only way. With 2.1.358 the
  first run in a new profile only registers the plugins, and every Brain launch
  is a first run.
- One link for the whole `skills` folder. Claude keeps account skills and a
  trash folder in it.

## A folder Claude marks as not trusted yet is not refused (2026-12-26)

The M1 design rejects "an explicitly refused root". For Claude we took
`hasTrustDialogAccepted: false` in the user's `.claude.json` to mean that. It
kept Claude out of one of the author's own workspaces, which had a three-hour
Claude session behind it. What we found with 2.1.358:

- **Declining records nothing.** Claude exits and writes no entry for the
  folder. Its documentation also describes declining as an exit.
- **`false` is common.** It was the value for 49 of 138 folders on that Mac, and
  33 of those had real sessions.

So Claude has no recorded refusal that Brain could respect, and the rule is
gone. A folder with this mark is now treated like a folder with no entry, which
Brain always accepted: registering the workspace in Brain is the user's
decision, and the trust lasts for that launch only. Codex is different. It does
record `trust_level = "untrusted"`, and Brain still refuses that.

Rejected: asking the user to run `claude` in the folder and accept there. It
works, but every folder with the mark would need it, for a question the user
never answered with no.

The live runs now start Claude in a folder with this mark, except in the cases
that test a folder the user already trusts.

## Brain stops running OpenCode (0.124.0)

Pablo decided on 2026-12-23 to drop OpenCode instead of tuning for its slow
startup checks (BR-44). Every change to the brain panel had to be built and
tested for it, it had the only session discovery that ran a subprocess, and it
was the only frontend whose readiness depended on screen navigation. What we
chose for machines that still used it, and why:

- **An upgrade never stops on OpenCode leftovers.** Files Brain wrote are
  removed; an edited plugin or a symlink stays and is named once. A frontend
  Brain no longer runs is not worth a machine that cannot start.
- **A default of OpenCode becomes Claude, and Brain says so.** Refusing to
  start until someone edits the setting would punish the one machine where it
  mattered. The old values are saved first, so a downgrade returns them.
- **The flags and settings are refused by name.** "Unknown option" reads like a
  typo. "Brain 0.124.0 removed OpenCode support" says what happened and what
  works now.
- **Saved sessions are archived in the same database, not deleted.** The
  `agent_kind` rule in each table lists only frontends Brain runs, so the rows
  have to leave. Keeping them in `retired_frontend_rows` lets a downgrade
  restore them without a second file to lose. Conversations keep their
  transcript, so the next message continues on another frontend.
- **A database is opened for writing only if it can hold OpenCode rows.** The
  migration runs again on every start, and opening a database can rewrite its
  files. One read of its table definitions answers the question.
- **`down` restores the exact 0.123.1 files or changes nothing.** That release
  stops at a managed file it does not recognize, so an approximate restore would
  leave the older Brain unable to start.
- **The compatibility epoch goes to 4.** An older Brain still open during the
  upgrade writes OpenCode rows and files that the new one is removing. The
  migration waits until it restarts.

Older migrations keep their frozen OpenCode files, because their `down` steps
still write them for the releases that expect them. The sync exclusions for
`.opencode/` stay too: someone may use OpenCode in a workspace without Brain.

## M3 approved ownership choices

- **G1:** Use one machine-local database shared by TUIs, hooks and the server. Server memory would require rebuilding after a restart; per-workspace databases cannot directly enforce cross-workspace ownership.
- **G2:** Once the TUI is proven gone, stop an identified leftover gradually; otherwise protect it and show recovery. Waiting for a request or natural exit leaves unattended work stuck.
- **G3:** Stop a tab that switches into an owned conversation, retain the tab and offer its previous conversation. Warning while both write or transferring ownership would compromise the first owner.
- **G4:** Defer migration until older TUIs restart and name them. Mixed versions would leave gaps in ownership protection.
- **H1:** Require proof of agent termination or a computer restart for manual release. The rejected warning-and-force option could clear an unproven active claim; deferring the design was also rejected.

## Why live ownership uses one unreplaceable SQLite record per boot (M3)

Machine-wide conversation exclusivity lives in a single SQLite record per boot
(`~/.cache/brain/ownership/<boot-id>.db`) paired with an out-of-cache witness
note (`~/.config/brain/ownership/<boot-id>.json`). What we chose, and why:

- **One file per boot is the reboot evidence.** No agent process can survive a
  reboot, so naming the record after the OS boot ID makes every reboot start
  cleanly with an empty record without separate reboot-verification logic, and
  lets the first TUI of a boot delete files left by earlier boots.
- **A lost record is never replaced or rebuilt.** The witness note lives under
  `~/.config/brain/ownership` so wiping `~/.cache` cannot look like a fresh
  first use. Once a boot's record could have been used, live TUIs know only
  their own tabs and nobody can speak for a leftover agent or an interrupted
  start. Creating a replacement file would risk handing an active conversation
  to a second agent, so any missing, replaced, or unverified record fails closed
  (`RecordError::Lost`) until the next boot.
- **SQLite's rollback journal stays (no write-ahead log).** With a write-ahead
  log, a connection opened before the database file was unlinked or replaced can
  still commit writes to the old inode. Keeping `journal_mode = delete` makes
  SQLite reject writes to a moved or deleted file (`SQLITE_READONLY_DBMOVED`),
  and `RecordFile::require_current` also checks `(dev, ino)` before and after
  every transaction so reads or commits racing a deletion never count.
- **Claims are keyed by `(frontend, native_id)` only.** Claude, Codex, and pi
  all use UUID session IDs. Keying claims strictly on frontend and session ID
  enforces exclusivity across workspaces and profiles: if two profiles ever
  collided, Brain would fail closed and refuse a launch rather than allowing two
  agents to write one conversation.
- **Manual restore checks ownership before replacing a saved ID.** Claude can
  reject resume because another Brain tab is using the conversation. A fresh
  launch would claim a different ID and erase the mapping needed for retry.
  The check only reads ownership evidence. It cannot stop a leftover agent.
- **`synchronous = OFF` is safe.** The ownership record never has to survive a
  power loss, because a power loss boots the computer with a new boot ID and an
  empty record. The witness note uses an atomic temp-file rename without drive
  flushes for the same reason.
- **Pending proof needs an authoritative workspace commit.** Stop may recover
  the original binding revision after record loss only after rechecking the
  current grant, owner lock, exact target row, and mapping or receiver
  registration under the workspace transaction. This preserves completion after
  a crash without promoting pre-commit intent. Damaged claim keys or indexes
  permit exact receipt continuation but never claim creation or cleanup.

## Why leftover agents are stopped only through their own guard (M3)

After a TUI crashes, another Brain process may need to prove whether a leftover
agent ended or stop it. What the operating system can and cannot prove rules out
signaling by process ID or start time:

- **A matching start time proves nothing.** macOS reports process start times in
  whole seconds and Linux in hundredths, so a reused process ID can carry the
  same reported start time as the dead agent. A different start time (or an
  empty process group) can prove the old agent ended because the kernel does not
  reuse an ID while its group still exists, so start times can clear a claim but
  never identify a live agent to signal.
- **Any check-then-signal by PID has a race.** A check that was right a moment
  ago proves nothing at the moment `kill` or `killpg` runs, because the ID can
  change hands in between.
- **Process-bound OS calls do not cover the requirement safely.** macOS can
  signal one exact process (`proc_signal_with_audittoken`) but not its process
  group. Linux can signal a group through a process handle (`pidfd`) starting in
  6.9, but that handle ends with the TUI that holds it. Both also require
  `unsafe` code (which this repository forbids) or a new dependency.
- **The guard needs neither and covers the whole group on macOS and Linux.**
  `brain __agent-guard` leads the agent's process group, holds an exclusive
  kernel lock (`<nonce>.lock`) for its whole life, and addresses only its own
  process group via `kill(Pid::from_raw(0), ...)`: the kernel never looks up a
  process ID that could belong to another process. While its TUI is live it does
  nothing (ignoring stop requests) and passes on the agent's exit code; the live
  controller still signals its own unreaped child group directly. Once the TUI's
  live lock drops, the guard hangs up its own group and runs the staged
  `SIGHUP -> SIGTERM -> SIGKILL` shutdown only when requested via `<nonce>.stop`.

## Why claiming never waits on another TUI and frees leftovers only after a second look (M3)

Claiming (`src/ownership/handle.rs`) and recovery (`src/ownership/recovery.rs`)
keep one owner per conversation without blocking across live windows or clearing
unproven launches:

- **A leftover agent is stopped only through its guard and only after its TUI's
  end is proven (G2).** `Judge::settle` refuses to act (`Settled::InUse`) unless
  `tui_life` is `TuiLife::Gone` (live lock released plus dead, reused, or
  superseded TUI process), and only writes `<nonce>.stop` when the launch's
  guard holds `<nonce>.lock` (`AgentLife::Running`). Nothing in `recovery.rs` or
  `handle.rs` sends a signal directly, and any unguarded or unproven agent
  remains `Settled::Protected`.
- **A conversation is freed only after a second look.** Requesting a stop or
  seeing `<nonce>.lock` become free proves nothing by itself (a guard can be
  `SIGKILL`ed while its agent or descendants survive). `Judge::stop` re-runs
  `Judge::agent` until both the guard lock is free and process-group evidence
  proves `AgentLife::Stopped` before `Record::clear` deletes the row at its
  exact `revision`. In `Ownership::claim`, `ClaimDecision::StopThenDecideAgain`
  then loops back to re-read `owner_of` and decide again rather than claiming in
  place, so a surviving child, a lost record, or a concurrent winner cannot be
  overwritten.
- **A second launch never waits for another TUI.** If another live or `Unknown`
  TUI owns the conversation (`ClaimDecision::RefuseOpen`), `Ownership::claim`
  refuses immediately instead of polling or queuing behind that window. All
  probes and guard waits run outside SQLite transactions and off the UI thread,
  with a bounded retry cap (`MAX_DECISIONS`) only when the record changed
  between reading and `BEGIN IMMEDIATE`.

## Why manual release has no force option and unproven claims wait for a reboot (M3, H1)

Manual release (`Home::release` behind `brain server release` and the palette's
**Clear a stuck session**), bulk cleanup (`Home::clear_all`), and TUI upkeep
(`src/ownership/service.rs`) obey the same proof contract as automatic recovery
without an override:

- **No force option (H1).** `release_decision` requires the same `TuiLife::Gone`
  and `AgentLife::Stopped` proof (or a live guard lock confirmed by the user) as
  `claim_decision`. An override flag that clears a claim after a warning would
  break the one-owner guarantee whenever a background agent is still writing.
- **Nobody to ask means nothing is stopped.** Without a terminal and without
  `--yes`, `brain server release` prints the command that would stop the agent
  and exits 2, so a script cannot stop somebody's agent by accident. `--yes`
  answers the question and never overrides a refusal.
- **Machine settlement and workspace reuse are separate checks.** A protected
  dead-PID workspace row can outlive startup. The TUI reuses the guarded
  workspace reaper after palette clearance, maintenance, saved manual claim
  preparation and a refusal that finds the target free. Saved preparation
  checks after taking the machine claim so it covers external release and
  settlement during that preparation. A failed workspace check cannot justify
  a success notice or a launch. The regular workspace claim still requires a
  free row. Worker logs identify the operation and failure stage to protect
  workspace paths and SQLite error details.
- **Choosing a row agrees only to what the row says.** The palette's picker asks
  no second question. Only the row of a running agent says that choosing it
  stops the agent. If the agent of another row turns out to run, Brain stops
  nothing and shows the list again. That text comes first in the row, because a
  narrow terminal cuts the end, and a workspace name has no length limit.
- **A key keeps the picker closed.** The list arrives from a worker, with
  its first row selected, while the person may be typing to an agent. So it
  opens only if no key came after the command or the choice. A second question
  would also have been safe, but it would slow down everybody who waited.
- **Unrecorded launches and a lost record wait for a restart of the computer.**
  If a TUI crashes after advancing a launch to `spawning` and before recording a
  process ID (`Unproven::NoProcessRecorded`), no later process check can prove
  whether the agent started or stopped; similarly, if the per-boot record is
  deleted or replaced (`RecordError::Lost`), nobody can speak for leftover or
  interrupted launches. Both fail closed until the next OS boot ID starts a
  fresh record.
- **A matching process start time identifies nothing.** Because macOS reports
  whole-second start times (and Linux hundredths), a reused process ID can carry
  the same start time as the dead agent. Brain never signals or clears such a
  process (`Unproven::Unidentified`); `Home::release` lists the remaining
  process group members only when group evidence agrees before and after the
  listing. These are unverified observations, never verified termination
  targets. Changed evidence suppresses the list and asks for a retry. Fresh
  proof of an empty group or a different start time still permits release;
  restarting the computer remains the recovery when no proof is available.
- **Read-only inspection first and re-checked settlement.** `Home::release`
  opens the record read-only so live, protected, absent, or user-declined
  targets never create or modify the database. Live or unproven TUIs are
  refused before inspecting their agents, because their agents remain those
  TUIs' responsibility. When the first look was
  `ReleaseDecision::Clear`, settlement uses `Reach::ClearStopped` so an agent
  can never be stopped without confirmation, and `Judge::settle` re-reads
  process evidence before deleting the row at its exact `revision`.
- **Stop authorization is checked after slow probes.** The shared
  `Judge::settle` boundary rechecks the original record and the complete owner
  snapshot immediately before guard stop I/O. Release, refusal, claim, and both
  sweep paths use the same `SettlementStore` contract. Lost or changed evidence
  sends no stop request. No transaction or ownership mutex spans a process
  probe or the guard wait; only the guard signals its own process group.
- **A receipt proves one binding attempt, not merely a conversation name.**
  `Ownership::maintain` snapshots only its TUI's launches before invoking the
  receipt reader. `Record::settle_rotation` requires the owning TUI and matching
  nonce, frontend, and receipt/snapshot/current revision in its transaction.
  `add_claim` advances revision even for an already-held ID. This rejects both
  rotation during a receipt read and a receipt already stale before that read,
  including reacquisition of an earlier ID. Missing transition proof retains
  claims. The Start hook captures this revision in its claim transaction and
  carries it through receipt publication and final binding;
  filling it with the current revision after reading a receipt is unsafe.
- **Selections keep the complete owner identity.** `Home::stuck` constructs
  each selection target from the recorded native ID or full launch nonce.
  Display addresses still abbreviate an unnamed launch to eight nonce
  characters, but a shared display prefix cannot make a selected launch
  ambiguous, and a native ID beginning with `launch:` stays a native ID.

## M3 controller ownership and partial spawn cleanup (2026-12-29)

The controller's optional machine ownership lease follows its private launch
bundle from preparation through confirmed group exit. The frontend registry
owns whether a fresh session accepts Brain's ID; controller logic never branches
on provider names for that decision. Ordinary TUI attachment remains a later
M3 step.

A failed transport spawn is not proof of an empty group. An owned controller
attempts shutdown, retains uncertain custody, and retries both bundle and record cleanup.
An owned lease blocks replacement by another spawn, including when only its
record release is pending. Resetting the shutdown latch on controller reuse
prevents a later child from inheriting the previous child's completed shutdown.
The reset occurs immediately before the transport spawn call, after readiness
and pre-spawn checks. Success or retained bundle/lease state cannot identify every
new child: an unowned partial spawn can fail while retaining neither. Readiness
refusal does not begin a new cleanup cycle.

Transport reuse refusal is distinct from failure during a new spawn attempt.
`AgentTransport::prepare_spawn` checks PTY child/group custody before that
attempt, so refusing replacement cannot overwrite the previous live bundle or
stop its child when machine ownership is disabled. Drained PTYs still reuse.
A failed launch also marks its lease for release without releasing it early.
That disposition survives deferred bundle cleanup and record-release retries;
only a successfully launched Main may become reserved after group-exit proof.

Unowned controllers preserve the existing spawn-error rollback and private-bundle
cleanup path without adding an internal transport shutdown. Receiver callers own
that shutdown decision: an extra attempt inside the controller could fail, then
succeed in the caller during the same tick, bypassing the durable cleanup and
terminalization required for an uncertain ordinary or recovery launch. D64 pins
the caller's first failed shutdown and later retry on both email and SMS.

PTY observer failures distinguish an unobserved, unreaped child from the macOS
fast-exit reap path after proven group drain. The first keeps the child/PGID and
retries observation before signaling; unused PTY handles close because there is
no reader to drain terminal output during exit. The second never retains a
signal target after its reap attempt. This preserves group-exit proof without
signaling a PID that may have been reaped or reused.

The final spawn barrier repeats ownership validation after grant publication,
because grant and workspace locks can wait after `mark_spawning`. It compares
the captured launch against the original record, then either spawns or revokes
the new grant. A previous successful check cannot authorize a later spawn.

Cleanup for a preparation proven never spawned belongs to the shared ownership
lifecycle as well as its temporary worker. Failed release on a busy record keeps
the exact row snapshot for claim, upkeep, shutdown, and leave retries. The
transaction compares the complete snapshot before deleting; it cannot clear
advanced or foreign rows, and file identity checks reject replacements.

The `Spawning` update and its complete snapshot belong to one immediate
transaction. Reading after publication could fail behind another SQLite writer
and leave cleanup holding an obsolete `Claimed` revision. The lease receives
the snapshot immediately after a successful commit, before post-commit file
checks can fail. Lost and damaged record errors preserve queued cleanup too:
the exact original file may return, and an earlier refusal cannot erase its
never-started proof. A replacement still confers no write authority, and a
changed original row still fails the complete-snapshot comparison.
Retaining that queue on loss or damage does not block an already-stopped
controller's shutdown; launch and upkeep retain their own record checks.

An owned spawn failure can already have attempted shutdown inside the controller.
Ordinary and recovery receiver callers preserve pending cleanup before another
attempt, so the existing durable uncertain-work path runs on Email and SMS.
Unowned preparation refusal alone confers no such custody. Detailed ownership
errors are for the user: diagnostics and banner logging use closed labels that
contain neither tab titles nor full release addresses.


## M3 TUI registration and launch naming (2026-12-29)

Task 7 validates existing ownership content and claim storage inside the same
immediate transaction that registers a TUI. Validation outside that transaction
would allow a schema or content change between checking and inserting. Launches
without native IDs still require the claim table's columns and keys, because
unknown identity does not make damaged storage safe. The final barrier validates
the original conversation claim independently of the published launch row in one
bounded read snapshot; copying or substituting a native ID in that row cannot
authorize a different conversation. Grant rollback and exact cleanup custody keep
their Task 6 semantics. These checks change no schema or protocol.

Task 7 acquires machine ownership after the existing singleton/live-lock boundary
and before the server lease. It carries the same handle through immutable app
context snapshots and both controller construction paths so recovery cannot
silently bypass ownership or adopt the TUI's current frontend. Tests deliberately
keep ownership optional; production startup always registers it. A later startup
failure retires its idle registration after normal resource unwind.

Titles describe sessions without carrying prompts or receiver message content.
Workspace rename commits before the best-effort machine title update. A pending
Additional preparation retains its captured machine title: changing that row would
invalidate the lease's exact cancellation snapshot and strand an unstarted claim.
An attached controller's launch bundle identifies an accepted spawn, so active
renames synchronize immediately. Successful preparation reloads the current saved
name and publishes it after spawn, including multiple renames while it was pending.
The lease and record keep their complete-row and original-file checks unchanged.
Main keeps its machine reservation only while its history remains reserved; a
fresh start releases it after replacing the workspace mapping. Existing D64 cleanup custody
continues to apply on ordinary and recovery Email/SMS launches. The matching
lifecycle hooks ship with the 0.125.0 migration.

## M3 Stop protects missed starts during workspace contention (2026-12-29)

Stop needs workspace authority to reconcile committed pending proof and publish
completion, but a busy workspace cannot prevent it from protecting an unseen
conversation. If workspace open, connection setup, or transaction start fails,
Stop closes any connection and attempts ownership protection alone. This preserves
the workspace-before-ownership order whenever transactions overlap, and retains a
free conversation or reports its conflicting owner while completion stays
suppressed. The separate attempt grants no pending-reconciliation or cleanup
authority; exact active-receipt fallback keeps its existing restrictions.


## M3 overlapping hook attempts preserve newer authority (2026-12-29)

A matching native ID is insufficient after Start releases its first workspace
transaction. Another Start can bind that same conversation before the earlier
attempt publishes or tries to compensate. Each Start therefore stages a unique
pending attempt together with the original claim-transaction proof, including
same-ID retries. Its second workspace transaction requires that exact pending
object, unchanged grant, and current target/mapping/receiver authority before
publication or compensation. Stale work leaves newer receipts and claims intact.

An allowed Start removes only the refusal file identity it observed before its
attempt. Refusal writes and compare-and-clear use one private filesystem lock;
its holder never requests a database lock. This covers Stop's independent
protection when the workspace is unavailable and preserves identical-content
notices published later. Record-directory permissions are part of ownership
availability at open and every recheck. pi's successful empty-text settlement
still reaches Stop once because ownership protection does not require an answer.

## Why ownership migration requires a quiet machine to downgrade (0.125.0)

An epoch-4 TUI or server cannot participate in the claim protocol. Epoch 5
therefore defers the update until older processes exit. Brain introduces epoch
5 in 0.125.0 and bumps the server control protocol from 3 to 4 in 0.125.13.
Both versions use the same registry format. Preflight must run before the
earliest lifecycle writer on every reconciliation. Otherwise it could
overwrite an edit before the ownership step could refuse it.

On macOS a writable directory can contain an immutable hook, and an
append-only directory can accept a temporary file but block its rename.
A new file can also inherit a delete denial that applies to neither
the existing file nor its parent. Even a test file could become impossible
to remove. Brain reads the ACL without creating a file or editing
permissions. It checks each required replacement and any SQLite journal
that ownership creation or recovery can generate. That keeps a later
workspace from leaving earlier ones on different hooks, and allows a
failed first record creation to be retried. An exact match requires no
rename.

Creating a file can succeed even when its new ACL prevents the next open.
The checks model individual operations, including reading the installed file
and its metadata. The database needs a read-write open. Reading the witness
and writing its new lock are separate operations. A directory can deny
child removal while the new file itself grants deletion. That grant covers
only the new entry. Immutable and append-only flags and an existing
target's permissions still apply.

A failed first open in an earlier release can leave a private empty file
and an explicit unfinished note. Ordinary startup can recover that state
after checking it again under the witness lock. It leaves nonempty files,
additional links and existing journals alone.

An older Brain can reopen a conversation without consulting the ownership
record. A downgrade first asks each identified leftover agent's own guard
to stop it and clears only proven-stopped launches. A protected launch, a
live or unproven TUI, or a lost or damaged record blocks the restore.
SQLite only checks foreign keys the schema still declares. Registration
and downgrade also look for missing parents directly, so a damaged schema
cannot hide a launch or claim from recovery. There is no force option. A second
writer could corrupt a conversation, and a computer restart proves that no
process from the earlier boot survives.

A directory lookup error cannot prove the record or its note absent.
Only a JSON object with a single explicit `"record": null` can mark an
interrupted creation or removal. Treating a positional array such as
`[1, null]` as a note would let an older Brain discard protected claims.

The witness lock spans the hook restore. Brain checks an existing lock
before recovery and avoids creating a missing lock for a protected launch.
An immutable database could otherwise leave an unfinished note over a
complete record. Brain checks the note replacement and every entry in both
ownership trees before recovery.

The directory scan cannot see a stop request that recovery has yet to
create. Brain therefore checks each request it would need before clearing
the first launch. A guard checks file metadata without reading the empty
file. Only the launches identified during this check may receive requests,
and each still needs fresh proof at settlement. SQLite can silently open a
read-only connection even when asked for write access. Brain checks that
connection before asking a guard to stop. SQLite can also reuse an existing
journal, so a second link to that file would expose another file to writes.

Even a writable connection can be blocked. In rollback journal mode a reader
can let `BEGIN IMMEDIATE` succeed and still block the eventual commit.
Before asking any guard to stop, Brain tries `BEGIN EXCLUSIVE` on the
recovery connection and immediately rolls it back. A competing writer could
have changed the record during that wait, so Brain rechecks its identity.
The check cannot reserve access for a later write. Holding the transaction
across process probes or a guard wait could block other ownership operations.

Brain also checks the mandatory installer
stamp before any migration. Ordinary startup can repeat reconciliation if
its stamp cannot be written. After restoring every hook, Brain marks the
note unfinished before deleting the record so an interrupted removal can
be retried. The note directory
is removed last. An older agent left by a crash before the upgrade has no
ownership evidence and is outside this guarantee.

## Absent receiver cleanup waits off the event loop (0.125.9)

A dead receiver PID does not authorize cleanup while the ownership record may
protect its instance. The stale-registration and protection queries therefore
run on a worker with the exact reconciliation effect and immutable workspace
context. A separate workspace change-version sample avoids holding a workspace
transaction across ownership waits. The final acknowledgement transaction checks
that sample before file removal; any intervening commit conservatively retries
the proof. This also fences same-instance PID or registration replacement, while
retaining the existing exact job, token, actor, channel, frontend and native-session
guards. Cancellation is checked before file effects; after that boundary the
worker finishes the already-authorized cleanup. No new worker starts until its
predecessor settles. This changes no launch authority or durable schema.

### Refused-switch shutdown keeps controller custody off the event loop

The refused switch uses the existing controller shutdown contract, including confirmed process-group exit and retained cleanup. A worker owns the complete controller slot while the visible admission is Closing. Keeping slot metadata together preserves the receiver's job and instance identity. A runtime check of handle, kind, Closing phase, and empty destination prevents a late completion from attaching to a replacement; stale slots keep their cleanup custody through orderly quit. The UI polls worker results; only orderly quit waits to recover this custody before normal shutdown. Receiver quit cancels absent-cleanup and both delivery workers before waiting, so a pending refused stop cannot bypass cancellation or allow unrelated cleanup to release a registration during quit. After confirmation, manual tabs preserve their saved conversation, skills offer close, and receivers follow normal child-exit recovery.

A disconnected refusal-judgment worker is retried because it returned no verified record decision. This deliberately differs from the plan's sample Unprotected fallback: a hook file alone never supplies authority to stop a launch. Ownership errors returned by a completed judgment still produce the Unprotected explanation.

## Protocol 4 reads ownership without assigning it (2026-12-29)

A server lease governs receiver reachability; the machine ownership record
protects conversations independently of server lifetime. Registration therefore
reads the current boot record and verifies the exact TUI/workspace/PID plus live
lock, without inserting, recovering or releasing any ownership rows. Lost or
unreadable evidence refuses registration. The production heartbeat worker
checks its original record before entering recovery, so a TUI that lost it
cannot elect a replacement server only to have its registration refused.
Existing heartbeats remain valid. `StopIngress` advances receiver authority and
revokes pending admission while keeping the lease alive. Its draining state
survives replay, heartbeat and receiver-intent refresh until unregister/expiry.
The content-free TUI listing omits all entries when it cannot fit one frame,
rather than exposing partial status as a complete view.

## The receiver waits for the server, running answers do not (2026-12-29)

A TUI whose server is gone still holds its conversations, so nothing forces its
agents to stop. Starting another message is different: until this TUI has
registered again, no server knows it, and a server that comes back checks the TUI
before it accepts it. The receiver therefore reads one flag that the heartbeat
worker sets after each exchange. The flag starts as true because a TUI registers
before it builds the app.

A job that was being prepared when the server disappeared is given back to the
queue, and that counts as no attempt. Keeping it was the first idea. It failed:
a claim lasts 30 seconds and a launch 120, so an outage of two minutes cost an
ordinary message an attempt and ended a recovery. Renewing both does not help
either, because the preparation itself has a fixed budget of two minutes. The job
gets the state `retrying`, due at once, so its next claim starts all limits again.
A recovery keeps its own five-minute window, so a longer outage still ends it.

A lost ownership record is different. The preparation's cleanup needs that
record, so the run stays where it is and only its claim and launch deadline are
renewed, once less than half of the claim is left so that a tick does not write
the database. Holding does not extend `recovery_expires_at_unix_ms`, so a held
recovery still ends after its five-minute window while the record is lost. If its budget has ended when the record returns, the job is given back
in the same way. The launch deadline is what tells the two cases apart: a
preparation that nobody held reaches it first, and then costs an attempt.

## A local completion belongs to a registration, not to receiver authority (2026-12-29)

A TUI that quits stops its ingress first and keeps its lease so that agents can
report back. `StopIngress` advances the authority revision to cancel messages
that are being checked. Local routes compared the same revision, so a habit or
session completion that was loading at that moment got a 503 from a live lease.
Comparing only the lease's identity would accept too much: the same TUI can
register the same lease ID again after losing it, and losing a lease retires the
browser capability it had inherited. Local tickets therefore record the revision
of the registration itself. Receiver changes leave it alone; any later
registration changes it.

## A linked workspace root is refused only when Brain would write (2026-12-29)

Every ordinary command reconciles the hooks, also one that only reads. From
0.125.0 to 0.125.13 that check refused any workspace root that had become a
symlink, even with nothing to replace, so `brain receiver status` failed. The
check exists to keep managed files from being written somewhere else, so it now
asks per root whether this start would write there. A root that is a symlink or
belongs to another user is refused only then, before the first write to any
workspace. Another workspace that needs a repair still gets it. A registry
upgrade still requires a real directory for every ready workspace, since it
shuts older Brain versions out before the hooks are replaced.

The question has to cover every writer, not only the hook transition. 0.125.14
compared the managed scripts and settings, and then the older lifecycle
installer still rewrote a repeated hook entry, restored a lock file or replaced
a script in `.claude/brain-hooks/` through the symlink. Each writer now has a
read-only counterpart that names the first file it would write. The comparison
is exact, so a settings file that was only reformatted counts as well: Brain
would rewrite it.

Bundled skills are left out because their refresh, which runs after the
migrations, already refuses a symlinked root itself. It does so whenever skills
are due, and every Brain upgrade makes them due. A symlinked root therefore
works only until the next upgrade; that was already so before 0.125.0.
Removing leftover OpenCode files is optional, so it skips such a root instead of
stopping the command.

## An acquired claim is not a completed Start binding (2026-12-30)

The frontend has already switched when Start runs. Workspace contention and receipt failures therefore request normal controller shutdown even when this launch acquired the target claim. Dropping that claim, or treating it alone as proof of success, would leave a silently active writer. Operational reports retain only exact launch/session identity and nullable receipt/claim revisions. Current final receipt proof makes an older failure obsolete. Tab renames and delayed process observations also advance the launch revision, so a revision change alone cannot settle a refusal. The exact claim and bound native ID keep a completed receipt valid across these updates. Releasing a previous claim still requires exact revision equality. Workspace connections close before the independent failure check, and acquired claims remain until shutdown. When compensation cannot commit, the existing pending proof is retained for exact later settlement rather than erasing committed recovery evidence.


## Why open ownership handles also require the boot authority note (M3)

The database and the separate note jointly identify this boot's authority.
Checking the note only when opening a connection lets existing TUIs and hooks
continue granting ownership after fresh readers correctly report `Lost`.
Every retained record check now requires the original safe note too, including
final spawn and guard-stop authorization and heartbeat re-registration. Restoring
the original note restores reuse without replacing the database.

Hooks already receive the authenticated fixed record path, which identifies
both its home and boot. Deriving the sibling note from that path keeps grant
schema 2 compatible and avoids ambient home substitution or a boot-ID process
probe. No new authority is granted: the established exact binding-receipt
exception still permits only the already-bound conversation to complete, while
all ownership writes require the record and note together.

## Why every ownership transaction reads the record's own ID (M3)

The inode and the note prove which file a connection opened, not what is in it
now. Opening a record compared the ID in `meta`, but a connection opened earlier
never looked again. After `meta` was changed, emptied or duplicated, a fresh
process reported `Lost` while an open TUI kept claiming, starting and settling
agents in the same file.

The check runs inside each transaction. A check before it could pass and then
wait for another writer that changes the ID. It counts rows as well, because
reading only the first row accepts a second identity. A lost ID is `Lost`, not
damaged, since the record can no longer prove that it is this boot's record.

`RecordFile::require_current` does not include it. The TUI calls that check on its
own thread, where a query could wait for another process's lock. The TUI therefore
learns of this loss from its next maintenance or ownership operation. Older rows
restored into the same file under the same ID cannot be told apart this way, and
Brain does not claim to detect them.

## Claim integrity belongs to every ownership boundary (M3)

Registration and downgrade already validated claim keys, values, and references,
but ordinary snapshots could hide a damaged claims table or an orphaned launch.
The same record could therefore refuse a new TUI while appearing usable to status,
receiver admission, or recovery. All operational reads and mutations now use the
same integrity check inside their own SQLite transaction. Recovery revalidates
after its process probes before authorizing a guard stop, then again before
clearing. A valid earlier snapshot is not sufficient authority after damage.

The shared boundary performs one claim-content scan per transaction. Targeted
reads retain their indexed owner lookup instead of decoding every TUI and launch,
and no process or guard probe runs inside the transaction. This preserves exact
revision checks, rollback of unsuccessful claims, and post-commit spawn cleanup
custody without changing the schema or lifecycle grant.

A launch's `native_id` and its claim are written in the same transaction, so one
without the other is damage and not a state to recover from. Recovery must not
clean it up: the missing claim makes a possibly running conversation look free,
and a claim moved to another launch names the wrong owner. Everything stays
protected until the exact claim is restored or a restart begins a new record.
Extra claims stay legal because rotation and missed Starts add a claim before the
launch names it.

The standalone hooks cannot call Rust, so they repeat the checks. Checking only
the claim keys let a hook write to a record that every TUI already refused. The
hooks decode all rows, not only the launch they change, because maintenance
refuses the whole record on any unreadable row and a hook must not extend it.
One file of damage cases drives both the Rust and Python tests, and the parity
test keeps the two hook copies equal.

## Defer status and abandonment without retargeting authority (partial F49)

Palette status now uses `tui/app_ownership/status.rs` and tick polling, preserving
the command reader's exact-generation registration check. Only one read runs at
a time, with one latest replacement waiting behind it. Keys, global actions, and
receiver-intent refresh cancel pending results so a slow read cannot restore an
old enabled flag or overwrite a later flash. A canceled running read may finish;
it is read-only and its result has no application authority.

`ownership/abandoned.rs` keeps each exact never-spawned snapshot in its shared
queue until checked cleanup finishes. Drop only appends. Drains clone the pending
batch and release the queue mutex before SQLite or guard-file I/O, preserving
concurrent enqueues and retry custody through contention, record loss, and final
ordered leave. This changes when cleanup runs, not what it may clear.
Queued custody wakes the existing maintenance worker on the next tick instead of
waiting up to 30 seconds for its ordinary period. A remaining queue backs off for
one second after the worker finishes; only one maintenance worker runs at a time.
A new claim in the same TUI and final leave also drain before proceeding. Other
windows can reuse the conversation only after the checked cleanup completes.

This is the first F49 corrective unit. Title/reservation updates and interactive
spawn/close transitions remain pending. Deferring their current calls alone is
incorrect: `app_manual_session/launch.rs` releases the old reservation after a new
`PreparedLaunch` already exists, while `Ownership::release_reserved_main` selects
whatever is reserved at execution time. A delayed call could therefore select a
newer reservation. `sync_manual_session_title` targets an instance, which could
likewise change a newer preparation's exact snapshot. Their continuation must
carry exact targets and cancellation/version ordering through the spawn/cleanup
handoff; this unit introduces no second authority registry to approximate that.


## Keep deferred title and reservation work on the originating launch (F49, second unit)

A title belongs to the controller that was active when the rename was accepted.
The UI therefore captures its existing bundle nonce and queues intent in
`ownership/updates.rs`. The accepted-launch path supplies that same identity
before attaching an Additional controller. Pending preparations keep their exact
claim snapshots intact and receive the latest saved title after accepted spawn.

Main's workspace reservation previously retained only its native binding and
retired admission generation. Its original machine launch identity would be lost
when a stopped controller was discarded. `MainRetirement` now carries that nonce
through deferred finalization; the existing refused-stop result carries it too.
`MainReservation` keeps it transiently. An interactive release captures this
nonce from the triggering reservation instead of selecting all Reserved rows at
worker execution time. Final ordered quit retains its existing whole-TUI release.

The shared update queue retains at most one intent per launch. Supersession
cancels an old attempt, including while SQLite is busy. The worker compares a full
row and revision after acquiring the writer, checks cancellation, and only then
writes. A stale snapshot retries the same nonce with fresh role/state checks;
missing, foreign, or inapplicable targets are discarded. An unavailable original
record retains intent. The queue uses the existing next-tick maintenance wake and
one-second retry backoff, and never holds its mutex over record I/O.

This second corrective unit leaves interactive spawn and close ownership waits
pending. It changes their metadata handoff only, preserving final grant checks,
transport behavior, cancellation generations, uncertain cleanup custody, and
ordered final quit. No schema, dependency, or wire changes are required.


## Retry interactive close without waiting for ownership (F49, third partial unit)

Moving a prepared spawn into the existing preparation worker is not a mechanical
thread switch: cancellation currently discards its outcome and retains only its
join handle, which is safe only before a child can exist. Receiver registration
also borrows its store across final spawn. Those handoffs remain separate work.

Manual and Skill close already retain the exact controller and defer workspace
cleanup until confirmed exit. They now use `shutdown_interactive`, which returns
pending for record contention. `ownership/immediate.rs` tries the shared mutex
and scopes a zero SQLite busy timeout to that owned mutex guard, restoring its
previous value on every exit and unwind. It preserves the same original-file,
authority-note, transaction-content, TUI and nonce checks. Typed `RecordError::Busy`
separates genuine contention from lost/damaged authority, exact-row mismatch and
transport failure; external busy wording and status remain unchanged.

Before transport shutdown, pending work keeps the revoked bundle and lease.
After confirmed transport exit, a busy final reservation/release keeps the lease
and guard. Existing retained-controller polling retries automatically. This
applies to explicit manual close, bulk preserve-close, Skill close and the shared
failed-controller drain. A pending close does not become a failure banner. Real
transport or workspace errors retain their existing reporting. Bulk preserve-close
also cancels the exact pending/readiness target before detachment, preventing a
late readiness poll from reporting an intentional pending close as failed launch.

Ordered quit explicitly selects the original waiting shutdown for retained
controllers. It must not mistake a pending interactive result for completed
cleanup. Baseline transport/workspace operations remain synchronous. All final
spawn barriers, receiver cleanup states, and shutdown within launch failure,
retry and replacement handoffs remain outstanding F49 work. No schema, protocol,
dependency or final spawn authorization changes belong to this partial unit.

## Retry existing receiver cleanup without ownership waits (F49, fourth unit)

Receiver cleanup already has exact pending states for active cancellation,
committed answers, uncertain ordinary launches, recovery before spawn, and
detached or tabbed recovery after spawn. Their interactive continuations now use
`AgentController::shutdown_interactive`. Contention preserves the same controller,
lease, registration, artifact and durable effect until a later tick can complete
the stop. Existing per-state deferral remains in place. It never becomes a new
launch or permission to release cleanup early. A stopped ordinary child similarly
stays Active until its ownership cleanup can complete, then becomes Exited.

`SessionTabs` shares one exact tab/job/instance comparator between immediate and
ordered receiver shutdown. Refused-stop custody remains checked at the panel
boundary. Answer controllers retain their existing independent queue and explicit
shutdown acknowledgment: a durable answer can deliver while its controller is
still awaiting cleanup. Canceled notices remain cleanup-gated. The ordered quit
path selects a separate waiting answer drain, preserving its previous ordering.
Pre-spawn cleanup no longer synchronously drains unrelated abandoned leases;
those retain the existing maintenance and final-leave custody.

This is a bounded corrective unit. `remove_receiver_run` and initial
launch-failure, manual retry/replacement, and stale-result handoffs can discard a
controller and need a different retention boundary before becoming pending.
Their callers in receiver `launch_effects`, `cancel`, `cancel_spawned_recovery`
and the ordinary lost-owner terminal branch are not silently changed here.
Final `spawn_prepared` ownership transitions also remain for the next F49 unit.
No transport, delivery, schema, wire protocol or dependency change is introduced.

## Keep manual launch ownership through final spawn (F49, fifth unit)

A preparation can be discarded because its transport has never run. After
issuance even a failed or interrupted spawn can leave a live group. Main and
Additional therefore register once, then keep the real controller outside the
worker's stack and retain the join handle through cancellation. The last
cancellation check follows the ownership and grant waits. After that check
Brain requires a confirmed stop before it can undo registration. A dropped
handoff returns the controller and cleanup metadata to the retained queue.
Only ordered shutdown waits for an unfinished worker.

A hook can rotate the session before attachment. Cleanup uses the private
receipt frozen when the grant is revoked and checks the exact workspace lock.
A successful reopen has already transferred the machine claim, so closing it
before attachment must carry the new reservation nonce through quit. A failed
reopen keeps the existing workspace lock. Closing another Additional tab can
change display order without changing ownership, so fresh rollback reads the
current position under its write transaction.

This change adds no persistent state. Skill and receiver spawn, raw receiver
removal and manual retry or replacement stops remain outside this unit.

## Reject unprepared ordinary receiver launches without ownership waits (F49)

The ordinary probing result owns a fresh controller that has never entered
`prepare_launch` or transport spawn. Early owner loss, registration failure and
durable launch-preparation rejection still call the transport's shutdown, but
now select the existing interactive path. With no active lease, that path cannot
return pending ownership cleanup and does not drain unrelated abandoned claims.
Those claims retain maintenance and ordered-leave custody.

The production `cleanup_receiver_launch` helper also uses interactive shutdown
and retains registration on an error, pending result or pending cleanup. Its only
production caller remains the unregistered, unprepared ordinary controller;
the existing registration-retention test continues to exercise the real helper.
Workspace registration, claim checks, retry policy and diagnostics keep their
existing ordering. Issued/active receiver shutdown and final quit are separate.

## Distinguish issued ordinary receiver spawns from preparation (F49)

A finished preparation is safe to discard before transport entry. Once
the final spawn is issued, even a worker panic can leave a live process.
The TUI keeps the existing job and registration with the worker until it
can collect the controller. During that interval the coordinator reads
established cleanup fences without expiring this launch. The normal timeout
transition would release its registration and could replay its prompt.

Allocation now reserves the exact Starting slot across the final durable
owner check. Deferring installation until that check succeeds lets Brain
stop a rejected controller without removing a replacement tab. A confirmed
stop after a committed launch leaves its observation for normal recovery.
An unconfirmed stop enters the existing fenced cleanup path. A failed
worker that may have started a child cannot use the planning retry path.

The order in which the event loop observes authority and completion matters.
If the worker has already reported an ordinary error and shutdown is confirmed,
Brain releases the exact registration and checks the current clock for the
retry. An expired claim fails that check, leaving the job Launching with no
recorded retry. If a tick observes claim loss while the worker is unfinished,
it cancels the attempt and keeps the registration. The worker may already
have entered the transport, so even a later error goes through the uncertain
launch fence and checked cleanup. A subsequent tick cannot reopen that attempt.

## Preserve typed audit edges through issued receiver spawns (F49)

The receiver architecture guard does not infer controller types from an
untyped match-arm destructure or through an inferred mutex guard. Ordinary
issuance and its worker therefore use small typed forwarding functions.
The ordinary forwarder returns the original spawn-and-binding tuple, preserving
the binding's lifetime in the caller. The worker forwards the same locked
controller and prepared launch without changing their custody or ordering.

Only the exact ordinary and recovery forwarding calls qualify as allowed issuance.
The guard continues traversing its body, the controller implementation and the
worker. Production reachability begins at the actual preparing method;
keeping an unused helper cannot hide a missing edge. Synthetic mutations in
the reachable bodies prove that controller input and waits remain detected.

## Keep recovery authority through the final worker handoff (F49)

Before issuance a recovery preparation can still be discarded without
stopping an agent. After issuance the worker may have entered the transport
even if its result is unread or it panicked. Brain retains that worker,
the original admission and the committed Resume registration. Temporarily
losing receiver intent or server registration permanently revokes adoption
of this attempt. Close requests a cleanup-gated notice for a possible child.

A visible launch commit can precede a caller error. Keeping the Starting
admission until the exact recovery owner and observation are confirmed lets
Brain retry that check without relaunching. Recovery then allocates its Live
tab as before and retains the new generation through the final owner check.
A superseded admission cannot authorize adoption or removal of its replacement.
Shutdown failures keep the controller and registration available for retry.
The exact cleanup transaction and acknowledgement still protect the native
lock and any pending notice.

## Keep an active ordinary receiver through a pending local stop (F49)

The controller can revoke its grant before an ownership write succeeds.
The observation cursor can also become readable again while a stop is
pending. Returning to ordinary polling would allow that run to accept
new observations after shutdown began. Brain keeps the original active run
and retries only the stop. The exact tab stays Closing through a failed
Close so keyboard input cannot reach that controller.

Another reconciler can establish a cleanup fence after this tick's scan.
Detaching the tab immediately on a successful stop would lose the local
proof needed to acknowledge that fence while the TUI is alive. Brain checks
the stopped job directly because an older failed job may also await cleanup.
An exact effect continues through the existing shutdown, artifact removal
and acknowledgement sequence. Launch failure fencing would be inappropriate
here because an active job may already have been accepted or answered.

## Keep an explicit Main open through a busy ownership stop (F49)

An open request can be the first operation to notice that Main's child
exited. Its prompt belongs to the next launch, and the user may have
requested an open without a prompt. Retirement discards the old generation's
queue. Keeping one request on the retirement itself preserves both forms
without accepting new input while Closing.

Only the controller's pending ownership result can defer the request. The
retained lease still identifies the launch if contention begins after the
transport and its private bundle have stopped. A different nonce or admission
cannot authorize a launch. A real shutdown or workspace error ends the
request so cleanup retries cannot replay it. Comparing the navigation
revision from the original request keeps later user navigation in effect.

Grant revocation precedes the machine-record stop transition. If revocation
fails and that transition is busy, returning only pending contention would
hide the earlier failure and authorize a later reopen. The controller keeps
the grant error after marking cleanup pending, preserving the same bundle and
lease for retry. Only a stop with no genuine error may defer the request.

## Why a hook lets go of its lock while the machine record is busy (F58)

The lock order is `state.db` or `grant.lock` first, then the ownership record. A
hook that waited for the record in that order kept the first lock for up to five
seconds. Revoking a grant needs the same lock, so one slow writer elsewhere on
the machine could stall a tab close or the receiver tick. Reversing the order
would only move the wait to the record, which every TUI shares.

The hook therefore treats a busy record as a reason to start over. Anything it
read under the lock may be stale once the lock is free, so the next try checks
the grant, registration and saved rows again. The first grant is remembered only
to notice a replacement. Without that comparison, a hook from an earlier
generation could adopt the authority of a later one.

Each gap is at least 120 ms because a rival waiting in SQLite may sleep 100 ms
between polls. A shorter gap could pass unnoticed every time. That alone holds
for one hook only. Hooks of different launches share `state.db` but not their
order, so several that each took its writer back every 120 ms filled one
another's gaps: four kept it taken for most of the wait, and an idle receiver
tick could stall for a second or more.

A waiting hook therefore looks at the machine record between tries, with no
shared lock held, and takes its lock back only once the record looks free or its
wait is over. However many hooks wait, they leave `state.db` alone. The look
authorizes nothing, and the try after it still checks everything again. It asks
for an exclusive lock because a reader lets a claim begin and then blocks its
commit, so a write lock alone would look free and bring the repeated tries back.
It gives up at once instead of waiting, since a pending exclusive lock turns
other readers away. The wait also ends when the grant changes, so a revoked hook
does not wait out its time.

One shared turn for all waiting hooks of a workspace was the alternative. It
would bound the tries too, but each hook would then wait for the ones ahead of it
within its own five seconds, and the last ones could be refused for that alone.

The hook measures the 25 ms itself instead of giving SQLite a 25 ms timeout.
SQLite's busy handler adds up the sleeps it asked for, not the time that passed.
macOS stretches short sleeps of a low-priority process: at the utility level, which
everything under an SSH login can run at, a 5 ms sleep takes about 40 ms. The 25 ms
timeout therefore kept `state.db` taken for about 200 ms per hook, and the first
tries of four hooks stalled the receiver tick for up to 1.3 seconds. A timeout of
fewer milliseconds was the alternative. It would have given up the tolerance for a
short write elsewhere at normal priority. SQLite's longer waits stretch as well: a
5-second one takes about 12 seconds there. They hold no lock that revocation needs,
so they keep SQLite's timeout.

A rival that does not wait at all can still land on a 25 ms try: each hook's
first one, the one that follows every free look, and the one at the end of its
wait. Only such a caller needs to retry, as the next section describes; a caller
that waits in SQLite gets in during a gap.

Holding the lock used to keep one launch's hooks in order as well. A separate
turn on the lifecycle directory now does that. It is a courtesy between hooks and
not a fence: losing it costs order, and the claim revision and pending attempt
still reject a stale Start. For that reason a hook that cannot take the turn goes
ahead without it. Start keeps the turn between its two transactions, where no
lock was ever held. A Stop that claimed there advanced the revision, so the
binding no longer matched and the previous conversation stayed held.

The final binding is different, because the conversation is already claimed and
the workspace already saved. Refusing a running agent at that point would be
wrong, and holding back its readiness would make a busy record look like a failed
launch. The receipt is published first and the binding retried. A crash there was
already a supported state.

A commit can also be followed at once by another writer. The check that the
connection is still on the record then finds it busy. That is no evidence of a
replaced file, and the claim is already saved, so the hook reports the claim it
made. Trying again would report it as held by an earlier event.

## Why a stop on the event loop tries the grant's lock only once (F58)

Short tries in the hooks bound the usual wait, but the event loop should not
depend on them. Any writer can hold `state.db`, and a stop revokes the grant
twice: before it stops the agent and again before it removes the bundle. Each
could freeze the keyboard for five seconds. Both now try once, and the retained
controller is tried again on a later tick.

A held lock at the first revocation leaves the agent running. Stopping it with a
valid grant would let its last hook publish for a launch that Brain already
treats as closed. At the second, the agent is already gone. The controller
remembers that, so the retry finishes the cleanup without stopping it again.

A held lock has its own error type because the two outcomes need opposite
treatment. It clears without help, so it stays silent and may defer an explicit
Main open. A missing or unreadable workspace does not, so it is still reported
and still cancels that open. Comparing error text would have tied this to
SQLite's wording.

The receiver fence waits for the revocation too. It records the session that the
launch bound last, and a hook with a valid grant can still change that. It also
writes to `state.db`, so trying it at once would wait on the same lock. While the
fence is outstanding, the job is not reconciled either, or it could be queued
again while its agent runs.

Quitting still waits for both locks. Nothing is left to stay responsive for, and
the workspace must not be released before cleanup ends. Launch workers wait too,
because they run off the event loop.

## Historical qualifier for the partial F49 entries (2026-12-31)

The entries above that name F49, including the change-log lines marked partial
F49, describe the tree at the time each was written. Since then, deferred status
and abandonment cleanup, title and reservation updates, interactive manual and
Skill close, receiver cleanup, the final spawn custody for manual, Skill,
ordinary receiver and recovery launches, a pending local stop and an explicit
Main reopen have been completed. The hooks now make short tries, and a stop on
the event loop tries the grant's lock once.

Some baseline paths are unchanged. The final ordered quit waits, on purpose.
Ordinary receiver and cancellation writes to `state.db`, such as
`reconcile_receiver_delivery_state` called from
`src/tui/app_brain/receiver/dispatch.rs`, can still wait up to 5 seconds.
Retrying or replacing a manual session (`retry_manual_session`) still waits for
the old controller to shut down, but that path is dormant: production never
supplies the refusal proof that starts it.
