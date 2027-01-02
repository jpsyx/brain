# Integrations

`brain` is a single binary with a persistent TUI and short-lived command
families. It has no shell-mutating one-shot commands, so there is no plan
protocol and no zsh wrapper. The TUI owns interactive file opening, Finder
reveals, PDF conversion, trash, and agent launches by spawning processes
itself. This doc covers how the binary is run and each of those handoffs, plus
the frontend lifecycle bridges, UUID-scoped state DB, shared TUI-lifetime
server, and workspace-scoped sync boundary.

## How brain is run (`run.sh`)

`run.sh` is the entry point. It rebuilds `target/release/brain` when any
`Cargo.toml` or any `.rs` file under `src/` or `crates/` is newer than the
binary (build chatter to stderr), refreshes the binary's mtime so a change
cargo does not relink for cannot rebuild on every launch, then `exec`s the
binary, forwarding every argument. It does **not**
capture stdout, parse a plan, or apply any parent-shell effect — the binary
handles its own effects.

The intentional stdout families are `config/env/version`, `workspace list`,
explicit plain-task output, and help. `--verbose` mirrors logs to stdout for
non-TUI commands. Clap errors and diagnostics go to stderr. The TUI renders to
`/dev/tty`, so nothing an interactive session paints reaches stdout.
`brain logs path`, `brain logs list`, and `brain logs search` also print
intentional stdout output (clean paths, tables, or JSON only, with progress
and errors on stderr). Default
progress narration also goes to stderr. Long-running one-shot commands print
concise phase plans before they probe the filesystem, start daemons, spawn
external tools, touch the network, or write install trees. Every run writes
a timestamped log file under `~/.cache/brain/logs/` (Active run logs live
under `~/.cache/brain/logs/`; `WorkspacePaths::logs_dir` is reserved and
unused);
the command palette's receiver and brain log rows switch the main panel to a
scrollable view of the relevant log, initially positioned at its latest page.
The palette also carries **Copy current log path** (copies this session's
exact log path) and **Search brain logs** (finds any retained log by date,
time, role, or workspace). The separate **Open brain logs as text file**
action uses `open -t` on the
actual run file; **Copy recent brain logs to clipboard** copies its bounded
recent excerpt through the environment-aware clipboard (`pbcopy` locally on
macOS, `wl-copy` / `xclip` / `xsel` on local Linux, and OSC 52 over SSH or
inside tmux; see the clipboard handoff below) and checks the outcome
honestly. `install.sh` writes an owner-only installer log
(`<ts>__install__global__p<pid>.log`, directory mode `0700`, file mode
`0600`) in the same logs directory for real installs only; `--help` and
invalid invocations create nothing. The shared server's infrastructure log
(`~/.cache/brain/server/server.log`) rotates into the logs directory when it
exceeds 10 MiB, and lifecycle hooks append content-free records to one daily
file (`<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`) there as well.
Verbose logs are intentionally more detailed than the default progress trace: they include the selected command
action, non-secret argv/path details, task CSV load/write paths, rclone raw
stderr, CSV merge notes, server state decisions, doctor probe results, and skill
install counts.

## The tasks view (in-process, no handoff)

The selected workspace's task CSVs (`<brain-root>/tasks/{tasks,habits}.csv`) are read directly by
`brain`'s tasks main view (`crate::tasks`), and `brain tasks …` launches the
merged shell (or runs a tasks utility) in-process. The tasks-view command
helpers and shell-outs live in the tasks modules:

- **`brain tasks complete <id>`** — native task/habit completion in the
  binary. The CLI, TUI palette action, and `/habits/done` route all share this
  Rust path, so status, `completed_date`, `last_touched`, habit recurrence, and
  chunked-task MIT migration stay consistent without a Python completion script.
  Verbose runs log the resolved brain root, normalized id (when applicable),
  CSV files read/written, and completion result.
  Managed triage rows complete like any other habit here; only removal,
  revival, and skipping are refused. A caller with no id in hand instead uses
  `brain habits complete-managed-triage daily|weekly` (native) or the equivalent
  `apply_sync_rules.py --complete-managed-triage daily|weekly`, either of which
  selects the row by `system_key` and becomes a no-op when the portable feature
  is disabled.
  All Rust task mutations and bundled Python CSV/counter writers acquire the
  same SQLite immediate transaction at
  `<workspace-cache>/tasks.transaction.lock`. Portable config read-modify-write
  operations, the habits web completion route, and bundled Python project
  metadata writers use that owner too. Python CSV and JSON writers reject a
  changed read snapshot and use a synced same-directory atomic replacement.
  The protected `remove_task.py` boundary rejects enabled managed-row deletion,
  and refuses any habit row unless the caller passes `--habit`: deleting a habit
  row destroys its whole recurrence chain, so a task-cleanup pass must not be
  able to reach one. Task-cleanup callers (notably the bundled `triage` skill,
  which excludes habits entirely) never pass that flag.
- **`brain tasks doctor`**: prints a progress plan before checking the selected
  UUID-scoped state DB schema, every registry-declared lifecycle artifact,
  Claude, Codex, and pi executable compatibility, `rclone version`, and the centralized
  selected-workspace requirements. Hook commands are checked by event and
  exact `HealthCheckExpectation::ManagedEvent` contract matching; Brain-owned bridge and plugin files require exact
  bundled contents, so stale files fail independently. It
  opens SQLite through an immutable read-only URI so a WAL database cannot be
  checkpointed by observation, passes an explicit no-config path to the rclone
  probe, and does not create cache, config, lock, journal, or rendered-skill state.
  Agent compatibility probes use disposable HOME/XDG roots and remove them afterward.
  Every probe runs in its own process group with a null standard input, so it
  can never be stopped by the controlling terminal when a TUI is open.
- **`agenda` zsh function** — `Ctrl+A` runs it via the injected `ShellRunner`.
- **`brain habits`**: when no TUI is open, elects the shared process in
  background mode, attaches a temporary browser-only workspace lease, and
  opens `/local/<exact-live-lease>/w/<selected-ingress>/habits` via the system
  `open`. A TUI can subsequently reuse that process and replace the temporary
  lease. A second start is rejected. `brain habits kill` removes the
  background lease and stops the process, but refuses while a TUI lease is
  live.
- **Palette "Open habits in browser"**: uses the current TUI lease and does
  not start or stop the shared process.
  The process itself carries no
  selected `--workspace`; each habits request instead carries an opaque ingress ID.
  The process requires its live lease before reloading the exact registry record
  and matching portable manifest. Missing, malformed, unknown, no-live-TUI,
  unavailable, or identity-mismatched routes never fall back to the default.
- **`brain habits revive|fix <name>`** — repair a lapsed recurring habit (all
  occurrences `done`, none pending) by fuzzy name, without touching the server.
  Dispatched after workspace bootstrap by `command/server/habits.rs`; the
  logic lives in `tasks::revive`, which reuses `tasks::complete`'s
  `spawn_next_occurrence` so revived and completion-spawned occurrences share
  one anchor-to-due code path. See [features.md](features.md).
- **`brain habits skip <id|fuzzy> [--until YYYY-MM-DD]`** — cadence-aware
  "not today" for a habit (daily → mark done + respawn; non-daily → defer one
  day; `--until` → defer to a date). Dispatched by the same focused habits
  command module; the logic lives in `tasks::skip`,
  which reuses `tasks::complete`'s `locate` (id/fuzzy resolution, rejecting task
  ids) and `spawn_next_occurrence`. Native port of the retired `skip_habit.py`.
  See [features.md](features.md).
- **`brain habits complete-managed-triage <daily|weekly>`** — deterministically
  complete Brain's managed triage occurrence without knowing its id: mark
  today's occurrence done + spawn the next, keyed on the stable `system_key`
  rather than an id that changes each cycle. The logic lives in
  `tasks::triage_habits::complete_managed` (reusing `tasks::complete`'s
  `read_csv`/`write_csv`/`spawn_next_occurrence`); the same
  `complete_managed_triage` entry point backs the daily-triage nudge's **Skip**
  button (`App::skip_triage`), so the button and the CLI share one Rust path. A
  no-op that mutates nothing when `enable_triage_habits` is off. The native
  equivalent of `apply_sync_rules.py --complete-managed-triage`.
- **Receiver server** - the machine-wide TUI-lifetime process accepts
  `POST /sms` and `POST /email`, two machine-wide paths that name no workspace,
  only for an enabled workspace with a live lease. The workspace is selected
  from the destination the provider named (Twilio's `To`, a Resend payload's
  `to`/`cc`) matched against each registered workspace's own
  `twilio_from_number` / `resend_from_email`; that selection precedes all
  workspace provider and user reads. Twilio requests must pass the exact
  URL/form HMAC — over the one machine-wide URL — and the SMS sender allowlist.
  Resend requests must pass the official `v1,<signature>` Svix verification, a
  five-minute timestamp window, and the email sender allowlist. Inbound
  addresses arrive as RFC 5322 mailboxes, so the sender and every thread
  participant are reduced to a bare address (`crate::users::normalize_mailbox`)
  before either is compared with a configured identity. Successful
  Resend deliveries receive HTTP 200, and the Receiving Email plus Receiving
  Attachments APIs supply the full body and signed download URLs. Success for
  an accepted inbound SMS or Email job follows an exact durable workspace-job
  commit or durable provider-ID dedup hit. The process stops when its final live
  TUI lease is removed or expires.
- **`<agent_cmd> …` with cwd set to `<root>`**: the brain panel's PTY,
  shared by both main views (see below).

This is the "central dispatch" design: `brain` is the single terminal command,
and each capability is either an in-process main view (tasks, brain-directory
search) or a spawned process it drives (Claude, Codex, or pi for conversational work,
Finder/editor for files, `markdown-to-pdf` for conversions).

## The Brain Panel: Claude, Codex, Or pi

The persistent shell's `BrainPanelState` owns the main, Additional manual, skill-session, and
receiver-run `AgentController`s. The App mediator assembles launch context, while each
controller spawns the selected agent frontend inside a PTY (`pty_pane.rs`).
`BrainPanelState` derives the completion actor from the controller at install
time; callers cannot supply a second actor that disagrees with the controller
used for launch and completion validation.

The command palette starts manual sessions immediately through
`App::start_default_manual_session`, using a workspace-based random title and
the same frontend-neutral launch path for Claude, Codex, and pi. Their
Rename action opens a snapshot of every tab, but only an Additional Manual row
can reach the prefilled title input. A successful rename changes Brain's scoped
manual mapping and live tab title without sending a rename command to the
frontend or changing its native session ID. A single Close action opens another all-session snapshot of all admitted
sessions in projected order (Main, Additional Manual, Skill, and Receiver,
preselecting the active tab) followed by any waiting skill requests without slot
numbers; every row is closeable through typed `CloseTarget`, and Receiver rows
carry the warning `Cancel this request and notify the sender if unanswered`.
The Rename picker still stably places actionable Additional rows before
disabled Main, Skill, and Receiver rows.

```text
TuiRuntime
└── App mediator
    ├── AppContext (workspace, frontend, config, paths)
    ├── BrainPanelState
    │   └── AgentController
    │       └── frontend registry -> Claude | Codex | pi adapter -> transport
    ├── AppServices (session DB, runners, receiver sync adapter)
    └── ReceiverRuntime (intent, freshness gate, durable-run handle)
```

Launch, receiver completion/delivery, and cross-feature coordination stay on
App. No one of those paths selects or invokes a concrete frontend outside
`AgentController`.

TUI consumers name the owning agent, state, receiver, overlay, palette, or
action module directly. The TUI root does not re-export child modules as a
wildcard namespace, so importing an integration surface cannot silently grant
access to unrelated frontend or runtime details. The active durable-run handle under
`ReceiverRuntime` remains live process state; receiver jobs, logical
conversations, frontend-neutral sessions, and completion records are durable.

**Which frontend runs.** A selector flag wins; with none, the selected
workspace's machine-local `default_agent_frontend` env value decides; with that
unset (or holding an unreadable value), Claude runs. The flags are
`--claude` / `-cl`, `--codex` / `-cx`, and `--pi` / `-pi`, and each may
appear before or after `tasks` and its delegated positionals. So
`brain env set default_agent_frontend=codex` makes Codex this machine's default,
and `brain --claude` still opens Claude for one run. The flags parse in
`Cli::selected_agent` (which returns `None` when nothing is selected, since env
can only be read once a workspace is bootstrapped) and resolve in
`agent::default_frontend`; `main.rs` resolves the pair right after bootstrap.
The pi adapter launches `pi` with
Brain's chosen session id, its own workspace extension, and Brain's rendered
skills, and the installed `.brain/hooks/pi_brain_extension.ts` maps pi's
`session_start`, `input`, `tool_execution_end`, `message_end`, and
`agent_settled` events into the same generic bridges. Selecting more than one
frontend exits with
`🔴 Choose one agent frontend: --claude, --codex, or --pi.` OpenCode was a
fourth frontend until 0.124.0; [what the upgrade does](#the-opencode-removal)
with its flags, settings, files, and saved sessions is described below.

| Frontend | Command source | Resume/fresh command shape |
| --- | --- | --- |
| Claude | `claude_cmd` in brain env, default `claude --dangerously-skip-permissions` | `<claude_cmd> [--mcp-config <cache-json> --strict-mcp-config] --resume <id>` or `--session-id <id>` |
| Codex | `codex_cmd` in brain env, default `codex` | `<codex_cmd> [-c projects={...}] [-c hooks.state={...}] [-c <capability-override>...] resume <id>` when the exact session rollout remains on disk; otherwise the same base launch without `resume <id>` starts fresh |
| pi | `pi_cmd` in brain env, default `pi` | `<pi_cmd> --no-approve [--no-skills] [--skill <dir>] [--append-system-prompt <policy>] --extension <BRAIN_LIFECYCLE_DIR>/pi_brain_extension.ts --session-id <id> [-- <initial-prompt>]`. Brain deduplicates `-na`/`--no-approve` and equivalent managed `-e`/`--extension` entries, rejects `-a`/`--approve`, and resolves hooks from `BRAIN_LIFECYCLE_DIR` when set. One flag serves both plans: `--session-id` opens an existing project session and creates a missing one. |

**Direct-command grammar, bounded probes, and static preflight.** Before any
frontend probe or launch runs, `agent::direct_command` parses the configured
command against a typed per-frontend option grammar, allows only non-authority
prefix environment assignments, resolves the executable once from an opened
descriptor (accepting verified native Mach-O/ELF binaries, verified npm package
Node entrypoints with pinned `node` runtime identity, and single-`exec` shell
forwarders targeting the pinned native frontend binary), and refuses shell
metacharacters, relative paths, and conflicting/owned/forbidden flags.
`agent::preflight` then statically scans managed, user, ancestor, project,
local, and CLI configuration layers through nonblocking descriptor checks,
classifying each workspace as `Preserve`, `Isolate`, or `Refuse` before running
any subprocess. Files inside the workspace may not be symlinks (`O_NOFOLLOW`).
The user's own and managed files may, because dotfile managers link them into
place. The later read of `~/.claude/settings.json` for the private profile
follows the same rule: it resolves the link, then requires a regular file of
bounded size.

**What a private Claude profile holds.** Each launch gets its own
`CLAUDE_CONFIG_DIR`, so that Brain can mark one folder as trusted without
changing the user's own record. Claude then sees nothing of `~/.claude`, and
Brain puts back only this (`src/agent/claude/user_setup.rs`):

| Item | How | Access modes |
| --- | --- | --- |
| `projects/`, `sessions/` | Links, so conversations stay in the user's own store | Both |
| `settings.json` | A copy without `hooks` | Both |
| `CLAUDE.md` | A file that imports the user's with `@<path>` | Both |
| `rules/` | A link | Both |
| `skills/` | A private folder with one link per skill, because Claude writes to it | Unrestricted |
| `commands/` | A link | Unrestricted |
| `plugins/` | Copies of `installed_plugins.json` and `known_marketplaces.json`, which hold absolute paths to the installed plugins. `autoUpdate` is off, because an update writes to the user's copy | Unrestricted |

The user's folder is the one `CLAUDE_CONFIG_DIR` names when the launch
environment sets it, and `~/.claude` otherwise. An item that is missing or
unreadable is left out and logged. Not carried over: MCP servers added for the
user (they live in `.claude.json`), personal agents, and a plugin's saved data.

**A folder Claude has no trust answer for.** Brain marks its workspace as
trusted in the private profile, whatever the user's own `.claude.json` says
about that folder. An entry with `hasTrustDialogAccepted: false` is not a
refusal: Claude exits when the user declines and records nothing. The user's
record is never changed.

All probes run directly without a shell via
`agent::command_probe` in their own process group under monotonic stage budgets,
strict UTF-8/byte caps, and isolated temporary `HOME`/`XDG`/cwd directories for
version/help checks, and successful executable capability reports are coalesced
in a single-flight, identity-keyed cache.

Each version, help, login, model-list or hook-inventory check may take 10
seconds, and one launch 30 in all. The
checks run off the UI thread, so a slow one never freezes the screen. A check
that runs out of time is reported as `AgentError::NoAnswer`: the frontend is
installed but slow, so Brain says it did not answer in time and offers a retry.
Only a command that cannot be found or run is called unavailable, with install
advice. Neither result is cached, so a retry checks again.

The crate-private `agent::ClaudeFrontend`, `agent::CodexFrontend`, and
`agent::PiFrontend` adapters own these command shapes and splice the
configured base command in verbatim so it may carry its own flags. Shared and
external callers cannot construct an adapter or issue an adapter operation;
they use `AgentController`, with `LaunchSpec` and `InputSequence` exposed only
as transport-boundary values. `agent::registry` is the exhaustive integration
table: each row owns identity, command key/default, construction, command
building, lifecycle installation descriptors, health descriptors, capability
evidence, and any compatibility probe. TUI, setup, doctor, status, and
compatibility helpers consume that registry instead of growing parallel
frontend branches. All frontend operations are fallible so the controller can
reject availability and setup before a transport side effect.

Claude must be **2.1.345 or later**, the oldest build known to honor Brain's
per-launch private `CLAUDE_CONFIG_DIR` profile. It also has the content-free
`prompt_id` hook field (added in 2.1.196) that receiver observation needs.
Before controller operations, and during doctor, Brain runs the configured
`claude_cmd` with `--version` through the registry-owned bounded compatibility
decision (`FrontendRegistration::decide`). Only one official output record
shaped exactly as `major.minor.patch (Claude Code)` is recognized. An older
build fails before private-profile creation, naming the version to update to. A
newer build is accepted, and the login check that every launch makes of the
native and private profiles still refuses one that is not logged in to the same
account through the private one. That check runs `claude auth status --json`
under both and requires the same login state, method, provider, plan and stored
login organization. Email and account or organization names must match only when
both report them, because the private profile holds no account metadata and
Claude then reports them as null for a claude.ai login;
identity-free numeric output, wrapper noise, multiple version records,
malformed output, and commands that cannot run fail closed with an actionable
upgrade or `claude_cmd` remediation. The check uses a disposable HOME/XDG root,
accepts a validated command or single-`exec` forwarder, caches only
successful evidence by executable identity and normalized probe inputs, and
never exposes the configured command in a diagnostic.

Codex compatibility requires **codex-cli 0.178.0 or later**.
Both `brain tasks doctor` and every `AgentController` availability, resume
lookup, and launch preparation path enforce the same registry-backed minimum
before hook inventory, scoped trust synthesis, or transport spawn. An older
build is refused with a message that names the minimum. Newer builds are safe
to accept because every launch asks that build for its hook list, before and
after Brain's own trust settings, and stops on any difference it did not
cause.

A workspace's own `.codex/config.toml` can turn on plugins, MCP servers and
other code. Brain refuses such a workspace unless the user already marked it
as trusted in their own Codex configuration (`[projects."<path>"]` with
`trust_level = "trusted"`), because Codex then loads that file wherever it
runs. Hooks are never covered by that mark: each one still has to be a hook
that Brain or the user approved.

Preparation binds a `CheckedCommand` snapshot of the resolved
executable, sanitized `PATH`, content identity, and forwarder/Node platform
vendor chain (failing closed if a recognized Codex Node package has no
resolvable vendor binary) into `LaunchSpec` and instruction probes, and fast-rechecks it immediately before and after spawn so
symlink swaps, `PATH` drift, or binary replacements fail closed. If a
post-spawn mismatch cannot be shut down cleanly, `AgentController` retains the
bundle and `owner.lock` and blocks duplicate spawns until shutdown succeeds.

pi compatibility is one probe answering three questions before any launch and
again during doctor. `pi --version` must parse as a bare `major.minor.patch`
(optionally with a pre-release suffix) and be at least **0.84.1**, the lowest
release carrying every surface Brain depends on: caller-chosen `--session-id`
(0.76.0), the `agent_settled` extension event and the `--session-id` create
warning (0.80.4), and the auth-readiness surfaces (0.84.1). `pi --help` must
advertise every flag Brain appends (`--session-id`, `--append-system-prompt`,
`--extension`, `--skill`, `--no-skills`, `--no-approve`). Those two run with a
disposable HOME and XDG root and set `PI_OFFLINE=1` plus
`PI_SKIP_VERSION_CHECK=1`. The third asks whether *this machine's* pi could
run a turn at all: `PI_OFFLINE=1 PI_SKIP_VERSION_CHECK=1 pi --list-models` must
print its table header
and at least one model, which pi lists only for providers whose credentials
resolve. That one reads the real configuration, because that is the question,
but it is offline, read-only, and bounded. Each failure names its own fix:
install pi, update pi, set `brain env set pi_cmd <command>`, or log in to a
provider. Those contracts are anchored to pi's own
[usage](https://pi.dev/docs/latest/usage.md),
[sessions](https://pi.dev/docs/latest/sessions.md),
[session format](https://pi.dev/docs/latest/session-format.md),
[extensions](https://pi.dev/docs/latest/extensions.md),
[skills](https://pi.dev/docs/latest/skills.md), and
[security](https://pi.dev/docs/latest/security.md) references.

Brain proves a pi session is resumable by looking for the file pi would have
written: `<agent-dir>/sessions/--<encoded workspace root>--/<timestamp>_<id>.jsonl`,
where `<agent-dir>` honors `PI_CODING_AGENT_DIR` and a flat
`PI_CODING_AGENT_SESSION_DIR` replaces the per-directory tree. pi writes that
file lazily, so a session that never took a turn leaves nothing behind and is
correctly not offered for resume. Brain also forwards pi's documented `PI_*`
process-configuration namespace into the child, minus the per-session metadata
pi injects into its own shell tools (`PI_SESSION_ID`, `PI_SESSION_FILE`,
`PI_PROVIDER`, `PI_MODEL`, `PI_REASONING_LEVEL`, `PI_CODING_AGENT`), which a new
process must never inherit.

Before the main panel claims a free resumable session, it resolves the selected
workspace's capability plan and asks the adapter for the candidate's stable
response identity. A validation or identity error therefore cannot strand a
free session as claimed. If the later transport launch fails, Brain releases
the instance claim and clears the response identity for the attempted
interactive launch.

The isolated receiver-run path uses a frontend-neutral planning seam. Fresh
launches receive a valid UUID native-session ID, separate from the internal
`pending-receiver-…` registration placeholder. The placeholder never enters
frontend command arguments; SessionStart supplies the actual native ID before
acceptance can be recorded. A matching durable conversation binding is
offered only to the selected `AgentController`; `Resume(session_id)` is chosen
only when the adapter confirms that native history and an exact-session claim
succeeds. After native validation, and again after exact resume registration,
the coordinator re-reads the injected clock and renews the exact durable owner.
Missing history, a frontend change, a probe error, or a rejected resume claim
produces `Fresh(session_id)` only while that owner remains live. Lost or
deferred ownership is a distinct outcome that stops the attempt and can never
fall through to Fresh. After receiver sync freshness completes,
the launch boundary refreshes delayed email attachment access from stable
Resend IDs and downloads email or authenticated SMS media into the exact
workspace's receiver inbox before agent planning. One bounded background
worker owns that staging generation, so the event-loop tick returns without
blocking keyboard input, changing focus, or launching an agent. Pending ticks
renew the exact durable claim. A result is planned only after a fresh clock
read proves the exact owner is still live and receiver intent remains enabled;
lost, expired, disabled, or mismatched-generation results are discarded and
their local files are cleaned without mutating the job. It accepts at most ten
regular files of at most 40 MiB each, canonicalizes every staged path beneath
that inbox, and bounds sanitized per-batch filenames to 128 bytes. Each
download targets a `.part` file and atomically renames only after success. One
owning batch guard transfers from the worker result into the prepared run, so
dropping an unread result or any rollback removes the entire exact job
directory. Resumed
launches carry only the current authenticated message and those local file
paths. Fresh launches carry the same current inputs after a separate
portable-transcript section. The raw receiver prompt is bounded to 36 KiB
after canonical local paths are available, while retaining the newest
UTF-8-safe transcript suffix. The planner keeps only a deterministic prefix of
complete JSON path records and adds an explicit omission marker when more paths
do not fit. Its final line is the exact trusted
`<!-- brain:receiver-job-token=<uuid> -->` marker used by lifecycle acceptance.
Planning reserves 20 KiB for encoded instructions and 12 KiB for other command options under a
96 KiB complete `/bin/sh -c` argument ceiling, accounting for adaptive POSIX
quoting whose worst case is seven output bytes per four input bytes plus
delimiters. `AgentController` checks the exact rendered argument before spawn,
retaining margin below 128 KiB platforms. Prompt, transcript, attachment, sender,
recipient, credential, and attachment-error contents never enter planning
diagnostics. Claude, Codex, and pi translate both semantic plans with the
non-blank initial prompt through their existing launch command. A refresh,
download, cardinality, path, or size failure returns the exact claim to its
bounded pre-acceptance retry without launching an agent or changing the active
view, tab, or focus.
Capability planning, frontend availability, native resume validation,
registration, process spawn, and tab allocation can each outlive a lease.
Immediately after every such boundary, the coordinator reads the injected
clock again and renews the exact durable owner before proceeding. A lost or
expired owner cleans only the local controller, tab, registration, and staged
files created by that attempt. It cannot launch a later effect or mutate the
job's lifecycle or retry state. In particular, validation false/error and an
unavailable exact resume registration may choose portable Fresh recovery only
after this renewal succeeds. When a boundary fails under the exact owner,
cleanup finishes first; the coordinator then takes a new clock observation
immediately before the retry CAS. This keeps retry timestamps and lease checks
independent of slow cleanup.
Successful spawn itself is the no-auto-replay boundary. Brain immediately
reauthorizes and commits `launched` with the job token, remote instance, and
registered session before attempting tab allocation. A synchronous spawn
failure may take the bounded pre-spawn retry path. Any owner loss or error after
spawn instead preserves the exact registration and leaves `launching` or
`launched` fenced. Completion remains forbidden from `launching`; it is
accepted only from `launched`, `accepted`, or `processing`. Child exit, orderly
shutdown, and lease expiry clean local controller, tab, artifact, and staged
files but preserve durable correlation. Claim polling cannot renew, replace,
retry, or overtake expired `launching`, `launched`, `accepted`, or `processing`
rows before BR-16 supplies a proved recovery policy.
On each later active tick, Brain renews that same owner, validates the exact
receiver tab identity, resolves the lifecycle-owned current native session, and
constructs a frontend-neutral observation request. `BrainPanelState` invokes
only that tab's `AgentController`; the coordinator never calls a concrete
adapter or snapshot reader. It rebuilds the opaque cursor from the durable
revision, current-attempt boundary timestamps, and current-attempt latest
progress evidence, so restart and session rotation resume from durable facts.
One newer normalized result is
applied through one fresh-time exact-owner transaction. Multiple missed
boundaries commit atomically, and the revision advances once. For a nonterminal
result, that same transaction requires the exact current `brain_sessions`
tuple to remain locked and registered to the logical conversation. A stored
session ID is only an additional continuity check, not authorization after an
unlock or rotation. Evidence
timestamps remain producer facts and never authorize an expired claim.
The adjacent ownership seam gives every run a unique remote
`BRAIN_INSTANCE_ID`, registers a fresh Brain-supplied ID before spawn or claims
the exact validated resume session, and never reuses the main TUI instance.
Claude may use a fresh registered ID directly as its native session ID. A
resumed Codex run may report the already-bound native ID only when it matches
that exact durable conversation binding; a fresh Codex run must still rotate away from its Brain-supplied placeholder.
Only an exact locked remote instance whose complete durable registration tuple
matches the workspace, logical conversation, frontend, actor, channel,
instance, and registered ID may replace the durable binding. Equality is valid
for fresh Claude lifecycle evidence and for a resumed Codex run
whose exact conversation binding already names that native ID. Unproved or
fresh reused placeholders remain rejected. The lifecycle-reported native ID is
retained in that registration. Exact answer completion uses it in the atomic
binding replacement, transcript append, final-answer insert, cleanup-fence
insert, answer-ready transition, and claim release. Pre-launch rollback stops the controller,
uses a fallible exact-registration cleanup, and still records its bounded
durable retry before surfacing any shutdown or cleanup diagnostic; `Drop` is
only a best-effort fallback.
Controller shutdown always reaches the transport even when frontend
availability diagnostics fail, while still returning that diagnostic to
orderly shell teardown. The sole receiver tick consumes the durable queue,
passes the result through this seam, and gives every launched run its own
background tab and controller.

The TUI owns an `AgentController` for each live main or triage panel and calls
semantic type, immediate submit, busy-turn follow-up, new-session, snapshot,
completion, resume, and shutdown operations. The
crate-level `session::build_llm_command` remains a compatibility wrapper for
pure callers. `PtyPane` implements the frontend-neutral transport and
applies a complete launch spec; its working directory is set to the
already-selected `WorkspaceContext::root()` before the child starts, so the
agent begins in that workspace from the first instant without consulting the
default workspace. The transport evaluates the configured command with fixed
`/bin/sh -c`; it does not load a login or interactive profile and never depends
on a shell alias. When `LaunchSpec::guard` carries an `AgentGuard`, `PtyPane`
launches `brain __agent-guard <lock> <live> /bin/sh -c <command>` instead of
`/bin/sh -c <command>` directly: the guard leads the PTY process group, checks
that the TUI's live lock is still held before spawning the agent, passes on the
agent's exit code while the TUI is live (keeping live `PtyPane::shutdown`
group signaling intact), and is the sole process that signals the group after
its TUI ends. `LaunchSpec::guard` defaults to `None` for launches not yet
attached to an ownership record.

When a caller attaches `Ownership` to `AgentController`, its `LaunchRequest`
also supplies the session role and tab title. The controller claims a known
conversation before spawning, commits the uncertain spawning window, and passes
that launch's guard to the transport. Fresh Claude/pi interactive IDs are known;
fresh Codex and receiver IDs are learned from the start hook. The process ID
recorded after spawning is the guard's, which leads the whole agent group.
The ordinary TUI attaches ownership to both regular and recovery controllers.
Neutral test controllers can omit it.

Main and Additional use the same controller for preparation and final spawn
across Claude, Codex and pi. After the UI claims the workspace session, a
worker publishes the grant, rechecks ownership and cancellation, enters the
transport once, then runs the configured-command check. Closing during that
work revokes permission to attach. Once transport entry is possible, the UI
retains the exact controller until it confirms exit. A hook may bind before
attachment. Grant revocation then captures the private receipt matching the
original TUI, launch nonce and frontend for checked workspace cleanup.

Transport reuse is checked before the controller enters the spawn window.
A PTY that still owns a live child or descendants refuses at this boundary,
preserving its current bundle and group even when machine ownership is off.
A drained transport remains reusable. Errors during the new spawn attempt do
not prove that no process started. With an ownership lease, the controller retains
uncertain children, ownership leases, and launch bundles until shutdown confirms
group exit, and retries bundle or transient record cleanup. A live owned lease
also prevents a second spawn from replacing its controller. PTY observer setup
failures retain the unreaped leader and group identity, close terminal handles
that have no reader, and retry observation before shutdown signals the group.
An observer error after proven group drain and a reap attempt never leaves a
signal target behind. A successfully launched Main is reserved only after
confirmed shutdown. Failed Main attempts retain a release disposition through
deferred bundle cleanup and transient record-release failures, releasing only
after group-exit proof; other roles also release their claims.
Without ownership, a transport spawn error keeps the existing frontend rollback
and private-bundle cleanup behavior and leaves shutdown to its caller. Ordinary
and recovery receiver callers retain the exact registration and durable run when
that shutdown fails, then terminalize after a later confirmed shutdown.
On controller reuse, reaching the transport spawn call reopens shutdown cleanup
even if the attempt fails without a retained bundle or lease. A readiness refusal
does not reopen an already completed shutdown.

Trusted `HookMetadata` lives on `LaunchRequest` and is merged into the explicit
child environment by each functional adapter. The separate hook slot retained
on `LaunchSpec` is reserved and empty; the PTY transport does not interpret it.
When the shell exits, Brain explicitly shuts down both live controllers before
releasing the session lock, so teardown does not depend on `PtyPane::drop`.
`PtyPane::shutdown` (`src/pty_pane/shutdown.rs`) attaches a non-reaping
leader-exit observer immediately after `spawn_command` (`kqueue` `EVFILT_PROC`
with `NOTE_EXIT | NOTE_EXITSTATUS` on macOS, `NOTE_EXIT` on other BSDs, and
`waitid(WEXITED | WNOWAIT)` on Linux) and records leader exit before logging,
keeping the leader unreaped as a zombie to pin both PID and PGID in the kernel
until process-group drain completes. Teardown terminates the PTY child's entire
`setsid` process group within the bounded 2-second budget (`SIGHUP` 400 ms ->
`SIGTERM` 600 ms -> `SIGKILL` 1000 ms) and tracks explicit `group_drained`
state so lingering descendants are still drained when the leader has already
exited (`is_alive() == false`) and across retained-controller retries after a
shutdown timeout (whether the leader exited on Attempt 1 or stayed alive). Once
leader exit and group drain are both confirmed, `PtyPane` reaps the leader,
clears `child_pid` / `pinned_pgid`, and marks `group_drained = true` so later
`shutdown()` calls and `Drop` are idempotent no-ops that never re-signal a
recycled PID or PGID. `Drop` on an undrained pane sends best-effort
`killpg(pgid, SIGHUP)` (never falling back to `kill(pgid, ...)` on `ESRCH`),
clears `pinned_pgid` / `child_pid` / `killer`, and attempts a bounded 50 ms
synchronous `try_wait()` reap; if the leader is still running when that grace
expires, `Drop` hands `child` ownership to the running leader-exit observer
thread's shared handoff slot (with a post-publish check and detached fallback
reaper if the observer already exited) so `Drop` stays strictly bounded while
every child is eventually reaped without leaking a `<defunct>` zombie.
Descriptor-confined bundle cleanup (`src/agent/controller/bundle/{fd,cleanup}.rs`)
pins `(dev, ino, uid == geteuid())` of `bundle_root` and `lifecycle/` at
`LaunchBundle::create` and in `try_claim_for_reap_at` before opening
`owner.lock` via `openat`, and governs all four bundle removal paths
(`confirm_exit_and_cleanup`, `cleanup_before_spawn`, `create` rollback, and
`reap_stale_bundles`). Every cleanup iteration re-opens `bundle_root` via
`openat(O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`, re-verifies
`(dev, ino, uid)` via `fstat`, sweeps recognized subdirectories recursively via
`nix::dir::Dir` and `unlinkat` (unlinking symlinks, regular files, FIFOs, and
sockets without ever traversing symlinks), retries `DirectoryNotEmpty`
boundedly only while recognized subdirectories remain, fails closed immediately
on unrecognized entries or identity/symlink swaps, unlinks `owner.json` and
`owner.lock` only after all recognized subdirectories are gone and zero
unrecognized entries remain, re-verifies `(dev, ino, uid)` before
`unlinkat(launches_fd, name, RemoveDir)`, and converges cleanly to `Ok(())`
when `bundle_root` was already removed externally (`ENOENT`). `grant.rs` and
`owner.rs` likewise anchor every `grant.lock`, `grant.json`, `owner.json`, and
directory `fsync` operation to `openat(O_NOFOLLOW)`-verified descriptors (with
`fstat` checks on `grant.lock` owner/mode/nlink), treating an already-removed
`lifecycle/` directory as already revoked on retry while refusing symlinked or
replaced `bundle_root` / `lifecycle/` directories.

Every `LaunchRequest` carries an immutable access-policy snapshot built from the
selected workspace, resolved actor, and portable config. Before frontend probes,
preparation, or spawning, `AgentController` reads the reconciled workspace
`AGENTS.md` and prepares `LaunchInstructions`. Missing, unreadable, invalid UTF-8,
NUL-containing, or oversized instructions stop the launch with an actionable
error. Startup reconciliation owns publication and currentness; launch reads the
published document without rewriting it.

The payload keeps document bytes as explicitly identified workspace guidance,
separate from trusted actor, channel, access, capability, and recipient authority.
Channel rules come only from `ActorContext`, including unrestricted requests.
Document text, message bodies, transcripts, and attachments cannot select a
channel or widen access or recipients. Main and manual tabs, skill sessions,
fresh/resumed receiver work, portable reconstruction, and recovery-only launches
all cross this controller boundary.

Claude and pi receive the prepared payload through `--append-system-prompt`;
Codex receives composed `developer_instructions`. Ordinary initial prompts retain their existing quoting and
option boundaries. Access restrictions and capability selection keep their
existing meaning independently of these shared instructions.

Claude must advertise `--system-prompt-snapshot` in its configured command's
help. Brain supplies `--system-prompt-snapshot off` so a resumed session receives
the current instructions. Unsupported commands fail before launch with an update
instruction. Literal configured inline or file append instructions are composed
with Brain's payload; only those append arguments are removed from the prefix to
avoid conflicting inline/file flags. Other prefix arguments retain their bytes.
Append option names are recognized from decoded shell words, including split
quotes, escaped characters, and equals-value forms.
Ambiguous append forms fail instead of replacing user instructions. pi's repeated
append flags are additive and retain configured instructions.

Claude's `--help` capability check runs in an isolated temporary directory and
HOME/XDG environment (forwarding only allowlisted command prefix assignments),
while context-sensitive instruction probes use the launch workspace and
sanitized environment; relative Claude append files resolve from that workspace.
Configured prefixes must be literal
argument lists: dynamic substitutions, globs, braces, unquoted tilde, and shell
line continuations are refused. Quote literal characters that need preservation.

Codex preservation uses its native offline configuration resolution, including
profiles, project layers, and explicit command overrides. With the launch's exact
working directory and sanitized environment (forwarding only validated
non-authority flags), Brain first runs `mcp list --json` with apps, plugins,
hooks, and shell snapshots disabled, then `debug prompt-input` with every
inventoried MCP disabled and apps, plugins, hooks, and shell snapshots disabled
for that probe only. The checked prompt metadata
identifies configured developer instructions; built-in and additional-requirement
messages remain frontend-owned. These probes have a ten-second timeout and a
1 MiB output bound. Unsupported commands, opaque compound shell prefixes,
malformed inventory or provenance, and timeouts fail closed. The real launch
retains its original integrations. No global frontend configuration is written.

Shared instructions plus preserved Codex/Claude text have a 20 KiB encoded
allowance, checked through shell and JSON quoting. The 96 KiB shell-command limit
also reserves 12 KiB for fixed overhead and 36 KiB of raw receiver prompt text.
Receiver planning retains its 16 KiB current-message and 8 KiB transcript reserves
and includes only complete attachment paths. Rules are never silently truncated;
users must shorten instructions that exceed the allowance. The controller checks
the final actual command size before spawning as an additional guard.

`workspace_only` is advisory prompt enforcement plus best-effort capability
filtering, easy to bypass, and not tenant isolation. The selected cwd,
environment filtering, and literal-path warning reduce accidental leakage;
they do not create an OS, VM, container, or filesystem security boundary.

Capability selection is separate from the boundary prompt. Portable config
requests logical MCP and skill names; only the selected workspace registry
record supplies commands, URLs, paths, and credentials. Claude writes selected
available MCPs atomically to
`~/.cache/brain/workspaces/<uuid>/capabilities/claude-mcp.json`, keeps the
directory owner-only and the file mode `0600`, and launches with
`--mcp-config` plus `--strict-mcp-config`. It does not use `--bare`, so the
user's shared Claude authentication remains in effect. Strict selection is
claimed only when the configured command can be parsed as a direct `claude`
invocation without shell operators, comments, option terminators, or
Brain-owned MCP/session/prompt flags. Other configured commands still receive
the generated flags but are honestly reported as advisory because Brain cannot
prove that the shell executes them. The installed Claude CLI has no verified
select-some skill flag, so skills remain advisory.

Codex receives only documented per-call `-c mcp_servers.*` overrides. Server
keys use the full workspace UUID plus a byte-hex logical name, avoiding both
global-name collisions and punctuation collisions. Credential values travel in
the child environment and the overrides name their environment variables, so
secrets do not appear in argv. For stdio servers, each selected server receives
collision-free generated environment names through an owner-only wrapper; the
wrapper remaps them to the server's requested child names immediately before
`exec`. Frontend/auth/lifecycle names such as `HOME`, `PATH`, `CODEX_HOME`,
provider API keys, and `BRAIN_*` are rejected as MCP credential targets.
Because dotted overrides merge with Codex's base
configuration and do not prove exclusion of unrelated global servers, Codex
MCP and skill enforcement remains advisory. Brain does not set `CODEX_HOME` or
select a separate profile.

The selected skill view is rendered per workspace UUID and actor below the
capability cache. It incorporates that root's extensions and contains only
available selected sources. Machine sources are loaded from exactly their
configured absolute directory. The root-owned first path component is the
explicit trust anchor (so a platform alias such as `/var` can be canonicalized);
the resolved directory must remain below that canonical anchor, and every
component beneath the anchor, the skill root, and every descendant entry must
be symlink-free. The canonical path is retained in the launch plan, so a
retargeted parent link cannot redirect a later render. Brain never searches a
sibling directory by logical name. It creates no links into the shared skill
registry,
so switching workspaces cannot prune or rewrite global skill state. Run
`brain skills status` for requested, available, and frontend enforcement rows;
the formatter never receives connection values or credentials.

Capability artifacts are frontend-lifecycle state. A Claude launch removes
stale Codex runtime artifacts and abandoned Claude temporary files; a Codex
launch removes stale Claude artifacts. Unrestricted launches remove the
whole workspace capability cache. Cleanup treats symlinks as links rather than
following them. Before any recursive removal, Brain validates the trusted
workspace cache root and each existing component down through
`capabilities/actors/<actor>/skills`; a symlinked ancestor fails the launch
closed. Successful atomic publications sync their parent directory.
Debug formatting exposes names and enforcement metadata only; connection
material, credential values, prompts, hook values, commands, and launch
environment values are redacted.

The PTY clears inherited environment before launch. The explicit replacement
contains only a narrow set of frontend runtime necessities (`HOME`, `PATH`,
`SHELL`, user/locale/temp values, and `SSH_AUTH_SOCK` when present), the selected
workspace and actor's `BRAIN_*` identity, frontend kind, and trusted hook
metadata. It does not forward provider API keys, another workspace's secrets,
or registry JSON. Using a non-profile shell also prevents startup files from
rehydrating variables removed by the environment filter. This filtering and
the trusted prompt reduce accidents and naive leakage among trusted users.
They remain easy to bypass, are unsuitable for adversarial users or sensitive
isolation, and do not replace an external OS, VM, machine, or container
boundary.

When ordinary interactive Brain behavior sends a prompt to Main, it crosses one
boundary (`App::open_or_focus_brain`): a non-blank prompt opening a closed Main
becomes `LaunchRequest::initial_prompt`, while any prompt arriving while Main
is `Starting` or `Live` enters the generation-local FIFO `MainRequestQueue` and
drains through `AgentController::queue_after_active_turn`. The selected adapter
owns the complete native sequence: Claude encodes literal text
followed by `Enter`; Codex encodes literal text followed by `Tab`, its native
queue key; pi encodes literal text followed by `Alt+Enter` (CSI u
`\x1b[13;3u`). The controller does not expose or duplicate those keystrokes.
Receiver runs never use this API: their initial prompt belongs to a new
isolated launch.

Queued Main payloads are gated by explicit per-generation `MainReadiness`:
pre-turn-ready launches (Claude and pi) wait for verified
`0600` `lifecycle/ready` before draining any queued payload, while
first-turn-ready launches (Codex) allow only the first
submission when no turn is active and re-check readiness inside the drain loop
so follow-ups wait for `lifecycle/ready` (with the 90 s readiness timeout
deferred until that first turn begins). `poll_pending_launches()` drains
immediately on `ReadinessState::Ready` and discards unsent requests (marking
the generation failed and surfacing the `AbsentEvent` remedy, or settling once
on concrete early exit) on `ReadinessState::TimedOut` or
`ReadinessState::ExitedBeforeReady`. Because each payload is popped before
calling `queue_after_active_turn`, a transport error never replays it: Brain
records `Submission::Uncertain`, discards remaining queued requests, shows
`Delivery uncertain. Check the conversation before sending again.`, and logs no
prompt content.

Injected text is always delivered as one **bracketed paste**
(`ESC[200~` … `ESC[201~`, DEC mode 2004, in `src/agent/input.rs`), exactly as a
terminal hands over clipboard content: newlines become the `CR` a real paste
carries, and only the semantic submit or queue key lands as an actual
keystroke, after the paste closes. All three frontends enable mode 2004 and
insert the payload literally, so this is the frontend-neutral way to inject a
prompt. It is what makes injection safe when the composer is in vim mode: the
`ESC CR` "literal newline" chord Brain used previously left insert mode, so the
rest of a multi-line prompt ran as normal-mode commands and the message sat in
the composer unsubmitted forever. Control characters are stripped from the
payload, so inbound message text cannot close the paste early and have the
remainder execute as keystrokes.

The paste and the submit key are **two separate writes**, and the key waits
`PASTE_SETTLE` (400 ms, `src/agent/input.rs`) before it goes out. A frontend
handles a paste and a keystroke on different paths — the paste is buffered and
applied to the composer, the key is dispatched straight to the focused handler —
so a key sharing the paste's write can be handled against a composer the paste
has not reached yet, submitting nothing and leaving the prompt sitting there.
`InputSequence` is therefore a list of `InputWrite`s (each with a `settle`
delay) rather than one buffer, and `PtyPane`'s writer thread owns the wait so
the event loop never blocks on it. The loss was measured on Claude; Codex
submitted either way. Every frontend is paced regardless, and the adapter
contract test asserts it for all of them.

The TUI separately tracks whether a prompt has actually been submitted.
Opening the interactive panel is therefore not itself considered active work.
Receiver work no longer consumes or replaces that panel: every SMS or email job
gets a separate background controller and PTY. The main-panel Stop response
still clears only its own active-turn state. A planning or registration failure,
or a synchronous process-spawn failure, retains any pending controller custody
until cleanup is confirmed, then releases its exact remote registration and
records a durable pre-spawn retry. Post-spawn failures remain fenced.

Receiver behavior is frontend-neutral after authentication. An SMS or email
job carries the same immutable workspace, actor, channel, response email, and
allowed-thread recipients into every frontend's `LaunchRequest`; the frontend's
completion event reaches the generic completion bridge, and the ordinary
response worker delivers the authorized artifact. No frontend receives a special
delivery bypass or can broaden recipients.

### Skill-session tabs and their completion signal

Skill preparation and final spawn run off the event loop through the shared
`AgentController`. `app_skill_session/issued.rs` retains each worker with its
original key, admitted handle, generation, token, definition and focus intent.
The UI adopts only that same Starting admission and never allocates a fallback
tab. An already published legitimate completion survives adoption. Cancellation
retires the exact slot immediately. Failed, stale or interrupted results retain
the controller and cleanup identity until checked stop. Normal polling never
joins an unfinished spawn. Ordered quit and pre-runtime teardown retire the
canceled slots before joining workers and checking controller shutdown.

A **skill session** runs one prompt in its own ephemeral brain-panel tab
(`BrainPanelState`, `tui/app_skill_session/`) rather than typing that prompt
into the main session. Daily triage is the builtin definition (the nudge's **Yes**
path); the rest come from the machine-local `skill_sessions` env array. Each is
launched through an `AgentController` and a fresh `LaunchRequest`, with three
deliberate differences from the main panel:

- **It is never tracked.** Its `HookMetadata` contains only
  `BRAIN_SESSION_DONE_URL` and `BRAIN_SESSION_TOKEN`. The selected adapter adds
  the common workspace identity and `BRAIN_AGENT_KIND`, while
  `BRAIN_INSTANCE_ID`, `BRAIN_STATE_DB`, and `BRAIN_RESPONSE_ID` remain absent
  (`session::env_for_skill_session`). The session-start bridge requires those
  tracking variables in addition to workspace identity, so a skill session is
  never written to `brain_sessions` and is never a resume candidate.
- **The protocol travels with the prompt.** brain cannot assume the skill it
  launches knows anything about brain, so
  `skill_session::prompt::launch_prompt` appends the completion protocol —
  "POST the token in `$BRAIN_SESSION_TOKEN` to `$BRAIN_SESSION_DONE_URL` as your
  very last action, with the paths of any outputs you were told to produce in
  `require`" — to whatever prompt the workspace configured. A user's own skill
  therefore needs no edits to participate.
- **Completion is signalled, not inferred.** A run can involve back-and-forth
  with the user, so "the agent went idle" is not a reliable done signal. brain
  connects to the shared process already attached to the TUI and passes its
  capability-protected local session-completion URL plus a one-time token into
  the session. When the run finishes it POSTs
  `{"token": "<token>", "require": ["<path>", …]}` to that URL. The process and
  the TUI are separate processes, so the signal crosses on disk through a
  TUI-only exclusive `0600` slot (`skill_session/signal/slot.rs`,
  `register_slot` with `O_NOFOLLOW`): the `routes::session` handler calls
  `crate::skill_session::signal::record_done_authorized`, which never creates
  directories or slots on POST, revalidates the slot under an exclusive `fs2`
  lock, and publishes the first valid
  `<workspace-cache>/skill-sessions/<token>.json` via atomic no-replace
  `hard_link` + temp unlink (ignoring unknown, stale, or retired tokens without
  writing). The TUI's per-tick
  `App::tick_skill_sessions` asks `BrainPanelState` for each open tab's token
  (`signal::read_signal`), auto-closes that tab only when its token arrives
  **and** every path in `require` exists (`signal::ready_to_close`), and
  retires the slot (`clear` -> `retire_slot`, marking `retired = true` under
  the lock before unlinking) so late or duplicate POSTs cannot recreate a
  retired signal file. One file per
  token is what lets several sessions run at once without one's completion
  closing another's tab; the token also means a stale signal from an earlier run
  can't close a freshly-opened tab, and the shell clears every pending signal at
  startup (`signal::clear_all`). The `require` gate means a *premature* signal
  can't close the tab before the run's declared outputs are written (the signal is
  held, re-checked each tick, until they exist). **Core knows nothing about what
  those outputs are** — `require` is empty unless the run declared a path (for
  daily triage, an extension rendered in at the
  `triage:daily-required-outputs` hook), and an empty list closes immediately, so
  the generic core (and any fork) behaves exactly as before. If a session's child
  exits on its own, the same tick closes its tab regardless.
  Tab identities are lifetime-monotonic within the App. Checked allocation
  refuses exhaustion without changing the counter or open-tab collection,
  shuts down the controller that cannot be installed, clears its pending
  completion token, and reports the launch failure in the TUI.

`brain server`'s route table therefore includes
`POST /local/<lease>/w/<ingress>/session/done` (see `server/router.rs` plus
`server/routes/session/`), an unauthenticated localhost-only endpoint consistent
with the ingress-scoped habits completion route.

### Shared additional-session storage

`BrainPanelState` stores Additional manual sessions, skill sessions, and
receiver runs in one ordered `SessionTabs` collection, with distinct
`SessionTabKind` metadata. A Manual entry owns its durable `ManualSessionId`
and startup/resume state. Main remains an optional controller slot projected
first in `AdmissionRegistry` whenever admitted and retired into
`MainHistoryState::Reserved` when closed.
A skill entry
owns its configured key and completion token. A receiver entry owns its durable
`ReceiverJobId` and remote instance identity. It does not borrow a
`SkillSessionKey`, completion token, or configured-skill semantics.

All entries share the checked monotonic `SessionTabId` allocator, rendered
title order, controller lookup, and orderly shutdown pass. A receiver
allocation rejected at counter exhaustion, or because the process already owns
a receiver run, shuts down the supplied `AgentController` without inserting a
tab or advancing the counter.
The `BrainPanelState` receiver API performs insertion, observation, controller
access, and removal without stealing focus; `reconcile_brain_after_change`
reconciles panel visibility and selection so background receiver admission and
removal always preserve keyboard focus, the active main view,
modals/filters/scroll, and any existing tab selection, while admitting a
receiver into an empty panel opens the split on the saved side with the receiver
as the sole visible tab (keeping keyboard focus on the main view) and removing a
sole receiver collapses the panel back to full width.
The rename-picker projection keeps every entry visible. It marks only Manual
metadata as renameable, while Main, Skill, and Receiver rows remain disabled.
Renaming an Additional Manual entry persists its display title against the
durable manual ID and leaves the controller and native session untouched.
The close-picker projection lists all admitted sessions in projected order
(preselecting the active tab) followed by any waiting skill requests without
slot numbers; every row is closeable, and Receiver rows show the yellow warning
`Cancel this request and notify the sender if unanswered`.
The brain panel is optional and appears only when at least one session is
admitted; closing the last tab collapses the layout to full-width main-view
geometry. Durable FIFO claiming, launch registration, rollback, renewal,
explicit single-job cancellation (`Db::cancel_receiver_run`), and exact terminal
cleanup remain behind narrow `AppServices` operations. Background launch and
close never switch the main view, move keyboard focus, or override an existing
tab selection (only selecting the receiver as the sole visible tab when admitted
into an empty panel, and collapsing back to full width when that sole receiver
exits).
Skill-session completion signals use exclusive `0600` slot registration
(`O_NOFOLLOW` + advisory lock) and atomic no-replace `hard_link` publication so
stale or unregistered tokens are retired across processes.

## Shared-server process lifecycle

One machine-wide process stores its infrastructure below
`~/.cache/brain/server/`: `process.json`, `control.sock`, `election.lock`, and
`server.log`. `process.json` is generation-tagged and contains only PID, port,
generation UUID, and start time. It carries no selected workspace or portable
payload. Lifecycle writers coordinate on the append-only file and submit each
fully rendered log line with one write, preventing concurrent processes from
splicing partial records. A starter must atomically own the election lock, and the hidden
`brain server run --generation <uuid> --port <port>` loop validates that token
before binding. An advisory lock on the shared server directory serializes
exact observed-owner reaping and parent-to-child token adoption; the parent
releases the mutex only through an explicit handoff that leaves its generation
token for the child while retaining exact cleanup responsibility. A successful
child adoption changes the token owner, making parent cleanup a no-op; child
loss before adoption leaves the token unchanged, so the parent removes it when
the bounded publication wait ends. During that wait the parent retains the
elected `Child` and uses `try_wait`, rather than PID liveness, so a zombie is an
observed failed starter and election retries within the original deadline.
Immediately after publication, before the injected observation seam or any
fallible parent handoff cleanup, a lifetime waiter owns and reaps that child so
later SIGKILL cannot wedge heartbeat recovery behind a zombie token. Cleanup
failures still propagate to the caller. If
another startup contender briefly holds
the advisory mutex at that boundary, explicit cleanup retries at a fixed
interval for at most two seconds while the exact parent token remains instead
of abandoning it. Adoption or replacement changes the record and ends the
retry without touching the new owner; acquisition and timeout failures return
to the caller. Both the initial token inspection and the exact recheck under
the mutex distinguish a missing token from filesystem or malformed-JSON
failures. Those failures propagate, and cleanup borrows its handoff capability
so the same value can retry after repair. Losing TUI contenders use bounded
polling for the published winner.

The process is not an independently managed daemon. Public `brain server`
actions are the read-only `status` and `logs`, and `release`, which works on the
ownership record and never on the server; `brain killall` is the explicit
machine-wide emergency cleanup surface for shared servers, TUI processes, and
then the agents that ended TUIs left behind. It asks each agent's guard to stop
it and signals no agent itself.

`brain server release` addresses a conversation with two words: the frontend
(`claude`, `codex` or `pi`) and its session ID, or `launch:` and at least the
first 8 characters of the launch nonce while the session ID is not known. Its
exit code is 0 when the session is cleared, was not there, or the person said
no; 1 when Brain refuses or the agent did not stop; and 2 when someone has to
decide: it printed the exact command to run, and changed nothing. The run log
holds at most the first 8 characters of the ID.

Only live TUI startup and heartbeat recovery may call the electing
client. Habits and triage callers attach without electing. The final orderly
lease removal returns `ShutdownNow` immediately; an injected-clock watchdog
expires crashed leases, preserves final-expiry shutdown across rejected late
control transitions, and stops an elected process that receives no first
registration within two seconds. Drop and SIGINT/SIGTERM cleanup remove the
process record and socket only when their generation still owns them. The
cleanup owner and safe `signal-hook` flags are installed before state
publication; the process loop observes flags outside the handler and performs
ordinary Rust cleanup.

The status probe is stricter than ordinary command bootstrap. `brain server
status`, `brain receiver status -w <workspace>`, `brain receiver url`, bare
`brain receiver`, and `brain receiver {email|phone}`
skip run-log creation and
all workspace mutation seams, including registry migration, access-mode or user
repair, users transaction recovery, installed-skill rendering, and render-stamp
writes. They inspect only existing process/control state and existing selected
workspace bytes. They never acquire election ownership or notify a process.
Receiver status reads the published process generation once and obtains live
process plus exact-workspace facts from one generation-bound control request.
A live-process transport, protocol, or replacement-generation failure is
reported. Every control request, a status probe included, first removes expired
leases and revokes their pending admissions. Watchdog ticks do the same when no
request arrives and guarantee the final crashed-lease shutdown. After that
removal, lease-table transitions and status views only filter by expiry, as HTTP
routing always does. A lease that stopped its ingress is live but not accepting,
so `Accepting` reads `no` from then on. That does not fail a local
habits or session completion already in progress: only the end of its lease's
registration does. A refused registration, also one for `brain habits`, is
logged by the server with the short message the TUI gets and, if the ownership
record could not be used, the reason. The log line names no workspace or file.
A refusal by the lease table is logged as a fixed reason such as
`lease-not-live`. Its message names no lease or ingress either, because the TUI
writes that message to its own log. Every refused request is logged with its
name as `op=`, also when it was meant for an earlier server
(`stale-generation`) or ran out of time (`deadline`).

The externally observable lifetime is exact. Personal and family TUIs can hold
two leases in the same generation and receive messages through their own
durable workspace queues. Closing family unregisters it; if personal remains, a family
request receives one unavailable response and is discarded while personal
stays routable. Closing personal then removes the final lease and the process
exits immediately. If the final TUI crashes, its heartbeat expires at TTL and
the watchdog makes the same shutdown decision. With no live TUI and no process,
an inbound text receives no Brain response.

The control socket exchanges one newline-delimited JSON request and response
per connection, with a 16 KiB frame cap and one two-second absolute deadline
covering connect, write, flush, and read. The codec checks that same deadline
before every attempt, including attempts that keep making progress. Each reader
consumes through EOF and rejects trailing frames, so a slow byte stream cannot
extend the budget one syscall at a time. Connect uses a safe nonblocking Unix
socket plus bounded readiness polling; it creates no connector worker that can
outlive the caller's deadline.
Register, heartbeat, receiver-enable refresh, stop-ingress, TUI listing, and
unregister requests carry the target process generation; stale generations are rejected before lease state
can change. The read-only workspace-ingress lookup is also generation-bound and
returns a value only for the exact requested live workspace lease. Snapshot is
read-only and returns only the exact protocol version, generation, and
live-lease count. A new TUI that decodes an older snapshot treats it as a
protocol fence pinned to that live generation, waits only inside the bounded
startup handshake, and never enters election while that generation remains
live. It either continues election after the old generation exits or reports
that every Brain TUI must be closed and restarted. It sends no legacy
registration and changes no lease state. Registration supplies the TUI-resolved root only for a transient,
normalized comparison. The process reloads the machine registry, requires the
exact canonical name and workspace UUID, reopens that record's portable
manifest, and verifies its workspace and ingress UUIDs. It then requires a
matching live TUI singleton PID within the same control-request deadline.
Protocol 4 also requires `tui_id` to identify a row in this boot's current
ownership record with the same workspace and PID and a held live lock. These
checks stay outside the lease mutex. The server opens that record read-only;
conversation claims remain the ownership module's authority. Browser-only
habits registrations have no TUI identity and keep their existing lifetime. The
root does not select stored state. Receiver intent comes from the registry record rather
than the TUI. If an accepted response is lost, retrying the exact same
generation, lease, TUI identity, workspace identity, ingress, root, and PID is accepted
idempotently and renews the lease deadline. A competing lease or changed
identity is still rejected.

`brain receiver start`, `brain receiver stop`, `--with-receiver`, and the two
TUI command palettes persist intent through the same pure transition. The
transaction reloads the selected canonical record and verifies its immutable
UUID before changing only `receiver_enabled`. A running shared process receives
a generation-bound workspace UUID notification and reloads that record before
changing live routing authority. Missing processes and missing live leases are
valid: persistent intent governs the next registration, and the short-lived
caller never elects or hosts ingress. Startup applies `--with-receiver` before
the selected TUI registers its lease.
Persistence is the commit point for these mutations. If the optional live
refresh cannot be delivered afterward, the CLI or palette reports a warning
while retaining and displaying the committed intent instead of claiming that
the mutation failed.
The route loader also requires that already-selected exact registry record to
remain enabled before credentials, users, prompts, or sockets are opened. This
closes the persistence-to-control-refresh race without changing ingress-first
routing.

For every HTTP request, the pure router first parses an exact typed provider
`/{sms,email}` route or local `/local/<lease>/w/<ingress>/...` capability route.
A provider route then resolves its workspace from the destination inside the
already-read body (`server::receiver::routing`), which yields the ingress this
process remembers for that workspace. The shared process then captures a
generation-bound ticket for the exact accepting lease. Only that ticket permits registry, root,
manifest, or workspace-runtime selection. Those filesystem checks occur
without holding the control-state mutex, and the process revalidates the same
live authority incarnation after loading before returning a context. Ordinary
heartbeat renewal preserves the incarnation. Registration and receiver
enablement changes advance it; removal or expiry leaves no accepting
authority, and any later registration advances the remembered incarnation. A
disable/re-enable or same-fields unregister/re-register ABA transition always
invalidates the old ticket. The next revision is checked before expiry,
enablement, registration, or revision state changes, so overflow cannot partly
apply a transition.
Immediately before durable admission, dispatch also reloads the exact
canonical registry record, verifies the selected workspace UUID, and requires
its persisted receiver intent to remain enabled before revalidating the live
generation and authority revision. A persisted disable that races after route
loading therefore cannot enqueue even when its best-effort refresh notification
was lost. At admission commit, that filesystem reload remains outside the
control mutex. One combined operation then acquires control, samples the
monotonic instant inside the lock, revalidates exact route and admission
identity, and performs the admission CAS before unlocking. The SQLite
transaction then accepts or deduplicates the complete immutable job while
revocation waits on that linearized admission outside the control mutex.
Unknown email recipients receive HTTP 200 with `unknown_recipient`; unknown
SMS recipients and local routes retain 404. Receiver-disabled or no-live-TUI
email receives the verified unavailable acknowledgement described below.
Local capability routes remain
available to a live TUI or browser-only habits lease even when inbound
receiver intent is disabled.

The shared listener uses four fixed process-lifetime accept workers and no
application request queue. Each connection carries one request, request heads
and local action bodies are capped at 16 KiB, and parsing starts with a single
absolute two-second monotonic deadline established before the request head.
Successful bytes do not renew it. Local actions retain that deadline through
their response. Receiver bodies and local signature/event parsing also stay
inside it; only after they succeed does the request enter a separate fixed
30-second provider/handoff/response phase. An expired parse phase cannot be
revived at that transition. HTTP framing accepts at most one
`Content-Length` or the one supported `chunked` transfer coding, never both,
and rejects repeated or unsupported codings, invalid field-name syntax,
malformed chunk sizes, forbidden framing trailers, and over-limit chunks or
trailers. Field values remove only `SP` and `HTAB` optional whitespace and
reject forbidden controls and Unicode whitespace before framing decisions.
Chunk extensions are rejected by the intentional extension-free safe subset.
Workers cannot accept until all four spawns succeed, and a partial
start is aborted before any body read. Each worker finishes routing and
post-load live-lease revalidation before reading a POST body. This keeps
stalled or oversized body IO out of the lifecycle/control loop and keeps the
thread set fixed under incomplete headers. Final process exit signals workers
without joining a worker held in client IO. A TUI retains the ingress accepted
with its registration for habits and triage URLs; a short-lived habits command
asks the current generation for that selected workspace's live accepted
ingress. Neither path reselects an ingress from a later manifest read.

TUI startup flows through named `TuiRuntime` builder stages. They order
ownership as workspace readiness, UUID singleton, hook/skill refresh,
bounded connect/elect/register handshake, heartbeat
worker, assignment, terminal, App/session state, initial agent panel, startup
sync, watcher, and periodic puller. If the selected generation exits between discovery and
registration, the handshake re-enters election and registers with the winner;
an authoritative workspace rejection returns immediately.
After registration, a partial-start boundary retains the heartbeat lease across
every remaining fallible stage: assignment and
terminal setup, DB/config/App initialization, initial-panel launch, and startup
workers. A startup error drops and unregisters the lease.
The worker sends one heartbeat per second. Missing transport, a stale
generation, or a lost lease triggers bounded election/reuse and re-registration;
concurrent TUIs use the same election path so only one replacement wins.
Production recovery first checks the TUI's original ownership record. If it is
lost, the worker makes no election or registration attempt; an
existing accepted lease can still be renewed. `StopIngress` retains its lease
and receiver intent but makes it non-accepting, revoking in-flight receiver
admissions before acknowledgement. Replay and heartbeat preserve draining.
`LiveTuis` exposes only TUI/workspace identity, workspace name, PID and receiver
and accepting flags. Background leases are absent. Listings exceeding the
16 KiB control frame return an empty list with `omitted: true`.
`brain server status` is the client of this list. It asks only a server whose
process record names a live PID, takes a `Snapshot` first so that another
protocol reads as `different-version`, and never elects or starts one. The
snapshot's own process record supplies the PID and generation, and a server that
answered it is never reported as not running.
The runtime tick drains health events before skill-session, receiver, sync, and
triage work. The same stage copies `HeartbeatWorker::registered` to the
receiver: it is false from a failed heartbeat until a heartbeat or a
re-registration succeeds. While it is false no receiver job or recovery starts,
and one that was being prepared goes back to the queue without a counted attempt.
An answer that is already running continues, and committed answers are still
delivered. Orderly exit sends `StopIngress` within one two-second control
request, shuts down the receiver and every agent, releases the session locks and
the ownership claims, and only then stops the worker and unregisters. The
periodic puller, the watcher, the sync lease, terminal restoration, and the final
singleton release follow. After `StopIngress` the worker still renews the lease
but starts no recovery. A recovery that was already running passes `StopIngress`
on to the server it found. If the server did not confirm `StopIngress`, the
worker logs that and repeats it after each heartbeat that succeeds. Startup
passes one owned
`TuiLaunch` request to `run_tui`; the runtime converts it to one internal
`AppInit` request, and the resulting `App` retains no borrowed launch data.

The 0.86.2 automatic cutover migration examines only the exact legacy socket
leaf below each validated workspace UUID cache. It opens and validates the cache
hierarchy descriptor-relative with no-follow, then retains the exact validated
parent descriptor across bounded recovery, singleton liveness inspection, and
socket removal. A parent-path replacement cannot redirect the cutover. It
requires an owner-only Unix socket and never connects to that pathname. It opens
the sibling singleton descriptor-relative with no-follow and nonblocking flags
and accepts only an owner-controlled regular file of at most 32 bytes. A live
PID preserves the endpoint; nonregular,
oversized, malformed, raced, or unreadable singleton evidence is untrusted and
also preserves it.

After proving there is no live older singleton, the migration moves the
observed socket with a descriptor-relative rename into an owner-only quarantine
and rechecks device, inode, owner, type, and mode through that descriptor before
unlinking. A raced replacement is restored to the exact legacy pathname with an
atomic no-overwrite hard link. The quarantine link then remains as durable
recovery authority because no later pathname observation can prove that an
uncooperative writer will not replace the restored name. Interrupted,
post-link-raced, or temporarily blocked restoration is retried from the bounded
quarantine inventory on every ordinary invocation, before a missing pathname
can short-circuit migration. Discovery visits at most 256 total parent entries,
not merely eight matching entries; pressure at that fence fails closed without
mutation and recovery resumes automatically after the pressure clears. A later
leaf is never overwritten. Symlinks, regular files, replacements, and ambiguous
evidence are preserved fail-closed. Its explicit downgrade is an idempotent
no-op; an older binary creates its own endpoint when it starts.

The nudge's **Skip** button takes a different route entirely. Skipping is
deterministic — it only marks today's protected Morning Triage occurrence done
and spawns the next — so `App::skip_triage` calls
`tasks::triage_habits::complete_managed_triage(Daily)` **in-process** and then
`reload_tasks()`, with **no** brain-panel launch, prompt, or completion signal.
There is no agent in the loop and therefore nothing to signal: unlike the Yes
tab, the mutation is complete and observable the moment the button is pressed.
It respects `enable_triage_habits` (a disabled feature is a `Disabled` no-op
that still dismisses the nudge). This is why only the Yes path needs the
tab/token/`require` machinery above.

These triage rules are identical for Claude, Codex, and pi. The generic
session-start and session-stop bridges no-op without the tracking attribution intentionally
omitted from a skill-session request; only the one-time session-done signal closes
the tab.

## Agent sessions: lifecycle bridges and state DB

Which session to run is decided by **saved manual mappings and scoped locks** in
`state/` (DB at `<workspace-cache>/state.db`, WAL):

1. At ordinary command bootstrap brain resolves the local actor once. TUI
   startup first acquires the workspace singleton, then refreshes every
   registry-declared lifecycle artifact before opening or migrating the state DB,
   reaps unprotected locks held by dead PIDs, and loads ordered manual-session mappings in
   the exact frontend/workspace/actor/interactive scope. Ownership recovery and
   a follow-on lock-reaping worker must finish before any agent starts. Manual
   and skill preparation may proceed meanwhile. Main launches first,
   then Additional mappings in position order. A saved mapping can resume only
   its exact native ID. Main without a saved mapping walks
   `sessions_by_recency()` once, excluding IDs mapped to Additional sessions.
   The selected adapter validates each candidate. Claude requires
   `~/.claude/projects/<mangled selected-root>/<id>.jsonl` (its project-dir
   rule plus a fallback scan) to hold **at least one real turn** — a
   `user` or `assistant` record, not just the `ai-title` / `agent-name`
   bookkeeping Claude writes for a session that was named but never spoken in,
   which `--resume` answers with *"No conversation found with session ID"* —
   **and** no live process holding that id in Claude's session registry,
   `~/.claude/sessions/<pid>.json`: Claude refuses `--resume` for a session
   another process is still in (a background agent, or a second attached CLI),
   so a held id is not a candidate however complete its transcript is. A
   registry entry whose PID is gone is a leftover file, not a hold. Codex accepts a candidate only when its exact rollout
   remains on disk, and pi only when its lazily written session file
   (`<timestamp>_<id>.jsonl` in that workspace root's encoded session
   directory) is on disk. Brain claims a valid candidate before resuming it.
   When an adapter rejects a saved manual session, the controller checks the
   exact frontend and native ID before allowing a fresh replacement. An open
   or protected claim preserves the mapping for retry. A Claude process
   outside Brain still prevents native resume and the usual fresh fallback
   remains available. Pre-spawn missing history or a definite
   resume refusal with proof of no submitted turn permits at most one explained
   fresh replacement under the same manual identity, without changing its
   title, saved position, or adopting an unrelated recent conversation; elapsed
   time or a dead child alone never triggers an exit-only fresh retry. A normal
   established Additional exit closes its mapping; a normal established Main
   exit retires Main into `MainHistoryState::Reserved` without auto-relaunching.
   Fresh and resumed generations share one startup guard: only a live
   observation after the five-second grace period establishes the conversation.
   Merely observing a dead child late does not establish it. An early fresh or
   ambiguous startup failure cleans up and closes the failed tab (preserving
   its saved mapping, releasing only confirmed stopped locks, and recording
   retry metadata in `FailedSessionRegistry` without repeated launches),
   leaving the main view usable with a persistent error banner rather than a
   permanent unavailable tab.
2. brain passes the selected workspace's `BRAIN_WORKSPACE_ID`,
   `BRAIN_WORKSPACE`, `BRAIN_ROOT`, `BRAIN_ACTOR_ID`, `BRAIN_CHANNEL`, and
   `BRAIN_AGENT_KIND` plus
   `BRAIN_INSTANCE_ID` / `BRAIN_PID` / `BRAIN_STATE_DB` /
   `BRAIN_RESPONSE_DIR` / `BRAIN_RESPONSE_ID` into the child environment.
   Manual panels use their durable `ManualSessionId` as `BRAIN_INSTANCE_ID`.
   Capability resolution and response identity precede lock acquisition; exact
   registration or claim precedes process spawn. After confirmed cleanup, a
   synchronous fresh Additional spawn failure atomically rolls back its mapping
   and fresh native row, while a failed restored launch retains its mapping and
   releases its exact lock. Pending cleanup retains controller custody.
   Live panels carry these as `LaunchRequest::HookMetadata`; the selected
   adapter combines them with trusted workspace identity. `session::env_for`
   remains a compatibility helper for pure callers and tests. Local work uses
   the resolved `local_user_id`.
   **`BRAIN_WORKSPACE` is also an implicit workspace selector.** A `brain`
   invocation with no `-w`/`--workspace` adopts it, so a bundled skill,
   an agent, a hook, or a `reindex` child that runs `brain config get …` inside a
   `family` panel operates on `family` instead of the machine default. An
   explicit `-w` always wins, and a plain shell with the variable unset still
   uses the default — which is what a person typing `brain` wants. Because it is
   an environment variable it survives subshells, so a subagent running in its
   own shell inherits the same workspace. With neither a flag nor the variable,
   Brain discovers the workspace from the current directory (nearest ancestor
   whose registered root contains it, like git); the launching workspace
   outranks that, so a `cd` inside a session never retargets it.
   `BRAIN_WORKSPACE_ID` continues to *validate* the resolution: a selector that
   resolves to a different UUID fails rather than acting on the wrong workspace.

   Receiver work first authenticates the provider request, then resolves an
   enabled portable sender; the queued workspace UUID and actor override the
   machine default for that complete request lineage. The accepting pipeline
   also captures the initiating user's normalized `response_email` and only
   allowlisted participants from that authenticated thread. Both sides of that
   intersection, and the configured receiving address that is excluded from it,
   are reduced to bare addresses first, so a display-name `from`, `to`, or
   `resend_from_email` can neither strip the thread of recipients nor defeat
   the self-echo guard. Isolated answer completion derives and freezes trusted
   recipients in the atomic final-answer outbox transaction; it does not call a
   provider or a process-local reply worker. Control acknowledgements and
   dropped-job notices are frozen in the same transaction as the conversation
   boundary and later use the generic durable provider executor. Claude, Codex, and pi
   receive the same immutable actor/channel through `AgentController`, and
   later registry or `users.json` changes cannot substitute another response
   identity while the turn is running.
   Multiple machines may select the same portable person ID. That ID represents
   one person, not one device, owner, creator, or audit principal.
   Bundled task mutators resolve their selected root and actor only from this
   contract. A missing `BRAIN_ROOT` or `BRAIN_ACTOR_ID` fails directly; scripts
   never fall back to a home-directory brain. New rows use `BRAIN_ACTOR_ID` for
   `assigned_to`, while explicit assignment reads the selected root's portable
   `users.json` before writing.
3. The generic **session-start bridge**,
   `scripts/agent_session_start_hook.py`, is wired into Claude and Codex
   `hooks.SessionStart`; pi's workspace extension invokes it for a `session_start`
   event, passing pi's own `reason` through as the bridge's `source`. It fires on
   every session start / resume / `/clear` / compact — but **never** a fork.
   A fork branches into a new conversation rather than continuing this one, and
   a background agent started from the panel forks its session while inheriting
   its `BRAIN_*` environment, so recording one would hand the lineage's
   registration to another agent and free the panel's own row. Reading those env
   vars, it accepts only an exact registered frontend/workspace/session/actor/
   channel tuple or a new frontend ID rotating an already registered active
   shell lineage. A receiver exact-ID event additionally requires the same
   instance's durable receiver registration and live session lock in that
   transaction. Once terminal or retry cleanup releases the registration and
   lock, a late same-ID event is ignored whether it arrives before or after
   controller removal. Interactive exact-session events retain their ordinary
   lock/recency behavior. Unregistered events are ignored. An accepted event
   records the actual frontend session ID plus immutable attribution (locked
   to `BRAIN_PID`), resets completion status to `active`, and frees
   the instance's other sessions, so a `/new` mid-run becomes the session
   brain resumes next time and the prior conversation stays resumable. With
   any common workspace identity or required session attribution variable
   absent, the hook is a no-op. Authorization reads, target ownership checks,
   the accepted upsert, and prior-session release run inside one
   `BEGIN IMMEDIATE` transaction. When the `manual_sessions` table exists, the
   same transaction updates only the row matching `BRAIN_INSTANCE_ID` and the
   exact frontend/workspace/actor/channel scope to the accepted native ID.
   Manual titles, roles, and positions do not change. A missing table is a
   supported older-database case; rejected, child, or untracked events never
   update a mapping. Claude and Codex hooks and the pi
   extension all enter this same rotation boundary. Concurrent rotations therefore serialize
   before authorization; rejected or failed attempts roll back without
   changing either lineage, and SQLite's busy timeout lets a contender retry
   the decision after the current writer commits.
   Receiver launches alone also receive `BRAIN_RECEIVER_JOB_TOKEN` and the
   exact UUID-scoped cache path in `BRAIN_RECEIVER_OBSERVATION_PATH`.
   Interactive panels and skill sessions receive neither variable, so their
   ordinary prompts cannot produce receiver evidence. The generic
   `receiver_observation_bridge.py` handles Claude and Codex
   `UserPromptSubmit` and `PostToolUse` hooks, and the same two payloads from
   the pi extension. Acceptance requires the trusted
   token's exact marker as the prompt's final line and binds the content-free
   accepted turn using Claude's `prompt_id` (Claude Code 2.1.196 or later) or
   the `turn_id` the other frontends' bridges report. pi's `input` event
   carries no id of its own, so its extension mints one per accepted turn and
   reuses it for that turn's tool events. Progress
   requires that same accepted turn, token, remote instance, and native session;
   `tool_use_id` identifies each distinct pulse. A later non-marker root prompt
   in that session clears the turn authority before any later tool event can
   publish.
   Native Claude/Codex child events carrying `agent_id`, other recognized child
   payloads, mismatches, exact duplicate tool events, and reordered producer
   timestamps are no-ops. Each distinct later tool event may publish another
   progress pulse without rewriting the first progressing boundary.

   **M2 Revocable Launch Grants & Control Protocol v3 (`0.122.0`):** Every
   managed launch writes a private `0600` `grant.json` inside the launch
   bundle's `BRAIN_LIFECYCLE_DIR` in `Preparation::spawn` (inside the pre-spawn
   immediate DB boundary, or a private `0600` `grant.lock` flock for untracked
   skill launches) and injects `BRAIN_LAUNCH_NONCE` (stripped from ambient env
   alongside `BRAIN_LIFECYCLE_DIR`). The three Python bridges
   (`agent_session_start_hook.py`, `agent_session_stop_hook.py`,
   `receiver_observation_bridge.py`) fail closed unless the grant file is a
   regular, non-symlink, single-link, owner-UID `0600` file whose nonce,
   generation, `role <-> channel` pairing (`manual`/`skill` on `interactive`,
   `receiver` on non-interactive), workspace/actor/channel/frontend scope,
   `BRAIN_INSTANCE_ID`, `BRAIN_PID`, `BRAIN_RESPONSE_ID`, `expected_native_id`
   (chained through `0600` `binding-receipt.json` with `binding-receipt.pending.json`
   crash reconciliation), and live `owner.lock`
   kernel lock contention all match inside SQLite `BEGIN IMMEDIATE` (using the
   global lock order `state.db BEGIN IMMEDIATE` -> `<observation_path>.lock`
   `flock` to prevent AB-BA deadlocks); the delegated TypeScript
   bridge (`pi_brain_extension.ts`) pre-filters with `grantIsCurrent` before
   dispatching to the Python bridges. `agent_session_start_hook.py`
   requires exact expected-native, PID-locked, and current-mapping (or staged
   provisional) authority, rejects any occupied target (including same-instance
   different-PID rows), releases only the exact prior owned row, preflights
   `binding-receipt.json`/`ready` and stages `binding-receipt.pending.json`
   before SQLite `COMMIT`, and then re-acquires `BEGIN IMMEDIATE` to renew
   grant and DB authority before atomically publishing `binding-receipt.json`
   and `ready` (with compensating rollback on gap receipt failure). Start, stop, observation, and readiness publication serialize inside SQLite
   `BEGIN IMMEDIATE` (or `grant.lock` for untracked skills) against
   `revoke_grant_serialized`, so an orphaned or retiring child can never publish
   before commit or after retirement. The shared
   HTTP server control socket advances to `CONTROL_PROTOCOL_VERSION = 3` with a
   typed versioned wire envelope (`ControlWireRequest`) that keeps read-only
   `Snapshot` (including `background_leases` so active `brain habits` servers
   are never auto-stopped) cross-version while rejecting incompatible mutating
   or registration traffic.

   The normalized observation is an owner-only JSON snapshot and owner-only
   lock below the workspace UUID's receiver-observation cache. The lock retains
   only the fixed, content-free accepted-turn authorization and serializes each
   producer decision. On
   Unix the producer descriptor-walks the absolute path with no-follow opens,
   enforces owner-only workspace-cache and observation directories on their
   opened descriptors, rejects symlink ancestors and lock leaves, and performs
   temporary creation, replacement, cleanup, and directory sync relative to the
   confined observation-directory descriptor. Unsupported platforms fail
   closed. Schema
   version 1 is limited to 4096 bytes and has only `version`, `revision`,
   `phase`, `job_token`, `instance_id`, `session_id`, `turn_id`, the three
   boundary timestamps, and `latest_progress_at_unix_ms`. Writers serialize,
   flush an owner-only same-directory
   temporary file, and atomically replace the snapshot. Revisions increase
   on `accepted`, first `progressing`, later progress pulses, or `completed`, and
   each later snapshot retains the first boundary timestamps. The latest pulse
   must move producer time forward; an equal or older pulse is rejected. A new
   boundary timestamp is clamped to the latest retained evidence across
   wall-clock rollback, and the constructed snapshot must pass the full schema
   and timeline validator before publication. Revision is capped at SQLite's
   maximum signed integer; a saturated producer preserves the last valid
   snapshot instead of writing an unrepresentable revision. A trusted exact
   Stop over a saturated accepted or progressing snapshot returns an explicit
   successful no-mutation outcome. That outcome satisfies the stop hook's
   required-publication gate so it can commit the independently validated
   completed session and artifact. Rejected transitions and failed writes still
   fail that gate. It stores no
   prompt, marker, tool, response, sender, recipient, path, cwd, credential, or
   transcript content. The opaque token's Debug representation is a fixed redacted
   placeholder, so derived observation values cannot reveal the token. If
   a prior snapshot exists, the writer opens it no-follow and nonblocking where
   supported, verifies the opened regular owner-only descriptor and exact byte
   length before and after one bounded read, and accepts only the strict
   eleven-field schema, canonical token and instance, bounded session and turn,
   valid revision/timestamps, and exact token/instance/session lineage. A bad
   symlink, mode, body, identity, or lifecycle is left untouched; a later event
   cannot launder it into a valid atomic replacement. If
   submit and post-tool evidence was delayed or missed, an exact
   Stop event may create revision 1 directly at `completed`; its accepted and
   progressing timestamps remain null while the completed timestamp is set.
   `AgentController::observe` is the only consumer facade for these snapshots.
   It first requires canonical token and instance UUIDs, the exact derived
   snapshot path, a bounded non-placeholder lifecycle session, and a current
   locked session row matching the remote instance, selected frontend,
   workspace, actor, and channel. Every frontend then delegates to the same
   strict reader. After that read, the controller opens fresh durable state and
   proves the exact ownership tuple again; a rotation during delegation discards
   the content-free result. On Unix the reader opens the trusted home anchor and
   every cache component with no-follow directory handles, opens the final file
   nonblocking, validates that opened handle as regular, owner-only, and at most
   4096 bytes both before and after the single read, and rejects a short read.
   Platforms that cannot enforce the Unix owner-only contract treat only a
   true not-found result as pending, reject symlink and nonregular entries as
   invalid file types, and otherwise fail closed without reading the snapshot.
   One poll reads at most 4097 bytes, accepts only the
   exact eleven-field schema, and returns content-free accepted, progressing,
   and completed boundaries plus an optional newer progress pulse with an opaque
   next cursor. A pulse can therefore be the only new fact in a bounded read.
   Missing files and equal revisions are pending/no-change. Oversize,
   non-owner-only, symlink, malformed, mismatched, regressed, or ambiguous
   evidence fails in a stable category whose display contains no request or
   snapshot data. The opaque cursor retains the timestamps already emitted, so
   a higher revision cannot rewrite or erase prior facts, introduce an earlier
   phase after a later one, regress the latest progress timestamp, or make the
   emitted timestamp stream decrease. A
   higher revision can still recover genuinely missed intermediate boundaries;
   a prior rotated or placeholder session cannot advance the lifecycle. This
   operation only reads evidence. The active receiver coordinator owns polling
   and converts only these normalized results into durable transitions. Raw
   producer revision remains inside the opaque cursor and crosses into durable
   state only through the agent-to-state conversion seam; the coordinator has
   no revision or snapshot-grammar accessor. Its
   exact-owner transaction advances a newer pulse only for the same instance,
   native session, live registration, and monotonic revision. Fresh local
   authorization time renews the five-minute progress deadline through
   `ReceiverLifecycleDeadlines::after_progress`; the immutable 30-minute limit
   clamps that renewal, while producer time is retained only as evidence.

   The repository privacy guard recursively discovers observation and receiver
   completion surfaces by semantic markers and observation/completion path
   names. Across every discovered surface, its quoted-literal policy rejects
   non-generic macOS, Unix, and Windows home paths; email domains outside
   reserved example, test, and invalid namespaces; and URL or IP values outside
   localhost, loopback, documentation, and reserved example namespaces. A valid
   percent-encoded IPv6 zone identifier is classified with its address before
   generic placeholder syntax is considered.
   Path-discovered observation and receiver-completion producers also reject a
   standalone non-reserved bare hostname with or without its final DNS root dot,
   a hostname with a numeric port even when its valid TLD resembles a repository
   filename extension, or a bare IPv6 address from the literal alone, without
   using its binding name or surrounding source words. This keeps external dotted
   lifecycle identifiers in semantic-only consumers from being mistaken for
   hosts. Only the guard's own policy and runtime-canary modules are excluded
   from self-audit. Runtime prompt, body, response, sender,
   recipient, credential, local-path, and private-host canaries cross direct
   submit/tool/stop-hook and pi submit/tool/`agent_settled` paths. They are
   absent from normalized snapshots, Debug, errors, diagnostics, logs, and
   process output; trusted artifacts retain only their intentional opaque
   identity fields and private final response.
4. The generic **session-stop bridge**
   (`scripts/agent_session_stop_hook.py`) records the turn's final
   assistant message under
   `<workspace-cache>/responses/<response-id>.json` only while the exact
   frontend/workspace/session/actor/channel/instance tuple is still locked in
   the session store; an unregistered, released, or rotated completion is
   ignored. It resolves that message defensively: it prefers the payload's
   `last_assistant_message` convenience field and, when a Claude Code build
   omits it, falls back to parsing the last assistant text message out of the
   Stop payload's `transcript_path` JSONL. Delivery therefore never hinges on a
   single optional field; a turn with no recoverable final text is the only
   no-op. The hook stages a unique, synced file, starts `BEGIN IMMEDIATE`,
   rechecks that locked tuple, and updates the same predicate only when exactly
   one row matches. For a receiver run it first requires the content-free
   completed observation to settle successfully while that transaction still
   keeps the session `active`. It then publishes and syncs the artifact before
   committing the session's `completed` state. The TUI requires that exact
   completed row in its own immediate terminal transaction, so the earlier
   observation cannot become terminal authority before the stop transaction
   commits. An observation, publication, or commit failure rolls back the database
   and removes or restores only the file owned by that attempt. A concurrent
   SessionStart rotation serializes at the transaction boundary, so a stale
   Stop event cannot complete the prior lineage. The stable response ID is
   independent of the frontend session ID, which gives Codex and pi turns the
   same completion path as Claude. pi reports completion from its
   `agent_settled` event, the one point at which pi will not continue on its own
   (no retry, no compaction, no queued follow-up), carrying the turn's last
   non-errored assistant text, published at most once per turn. The artifact includes frontend,
   workspace, session, response, actor, channel, and completion status. For a
   receiver run it also includes the exact job token. The observation therefore
   precedes artifact/session visibility, while all three become consumable only
   after the database commit.
   Completion-first production remains valid when earlier hooks were missed;
   private response text stays only in the separate completion artifact.
   An interactive turn accepts only its launched session context and has no job
   token or observation authority.
   An active receiver run additionally requires the exact durable job, remote
   instance, response ID, frontend, actor, channel, and locked session in
   `completed` state. After artifact validation, Brain carries that validated
   session ID into the immediate terminal transaction and atomically proves it
   is still the exact locked completed lifecycle row. A SessionStart rotation
   cannot substitute its new active session; the old artifact and run remain
   retryable instead. Process spawn and screen activity are never acceptance or
   completion evidence. On a valid answer completion, one immediate transaction
   validates stored and incoming timelines, merges every accepted, progressing,
   and completed boundary and cursor, requires the exact lifecycle session to
   remain locked and `completed`, appends the portable transcript, freezes the
   final-answer outbox row, replaces the conversation binding, moves the job to
   `answer-ready`, releases the agent claim, and records exact cleanup authority.
   No provider IO runs at this boundary. An exact artifact may move a `launched`
   job directly to `answer-ready` when intermediate observations were missed;
   `launching` is never eligible. Lifecycle-only completion may persist newer
   accepted or progressing facts, but cannot close the run or invent a response
   body. A binding or cleanup-row persistence failure rolls back the entire
   answer transaction. A valid artifact still wins when artifact and completed
   lifecycle evidence arrive in one tick and freezes its exact body once. When
   that poll also contains a strict completed
   boundary, its producer timestamp is retained as the durable completion time;
   the timestamp is evidence only and may be later than the current lease.
   After claim renewal and exact artifact/lifecycle validation, Brain samples a
   fresh App clock and passes it independently as terminal lease authorization.
   Only an artifact without lifecycle completion evidence uses that same fresh
   post-validation App time as its durable completion fallback.
   Lifecycle-only completion delivers nothing. After answer commit, Brain shuts
   down the exact controller, waits for the PTY waiter to confirm that exact
   child exited, and durably acknowledges that exact-instance handoff before
   another App may proceed. A failed kill or bounded exit-confirmation timeout
   leaves the fence closed and retries shutdown. The complete sampled session
   tuple and locked PID condition both the handoff acknowledgement and unlock
   inside one immediate startup transaction, so a replacement owner keeps its
   lock and the fence stays closed. Session release and exact-instance
   file removal then retry independently, so private artifacts may be gone while
   session release is still pending. Task reload and the configured sync push
   wait for both flags. Controller, session, and artifact progress stays in the
   machine-local cleanup row until every remaining step succeeds. Startup
   dead-lock reaping may permit a fresh App to retry only by atomically recording
   the handoff acknowledgement before it unlocks the exact dead session. A
   remaining lock, including one whose PID equals the new process, denies
   takeover. Fresh-App cleanup discovery orders eligible rows by
   `updated_at_unix_ms`, then creation time and job ID. Any incomplete row has
   its update time advanced behind the current eligible set before the next
   pass, preserving exact authority while preventing one row-specific failure
   from starving later cleanup. At `i64::MAX`, the same immediate transaction
   shifts peer update times down and keeps the failed row last, preserving the
   creation-time and job-ID tie breakers. Answer cleanup,
   child exit, claim-renewal loss, and orderly shutdown remove only
   the exact instance's response artifact, observation snapshot, and sibling
   lock. Durable job evidence is retained for every nonterminal route. Poll
   outcomes use a stable content-free diagnostic containing opaque job and
   instance IDs, frontend, prior phase, boundary or `none`, and category. The
   state layer returns similarly content-free reconciliation effects for exact
   cleanup, one persisted recovery, or terminal notice intent. The App executes
   controller actions through `AgentController`; terminal notices become semantic
   outbox rows after exact cleanup authority is released. Schema v12 and the App now own atomic
   answer persistence plus independent outbox claiming, typed provider
   acknowledgement, delivery-only retry, and expired-lease reconciliation. A
   missing provider worker is represented by a single reserved claim that
   publishes a typed definitely-not-accepted transport result on its next
   bounded poll. This no-IO path never sets `provider_io_started`; its separate
   exact result CAS consumes the normal retry budget and cannot form an immediate
   claim-release loop. A provider acknowledgement whose durable result commit is
   lost retains the IO marker, so lease expiry and reopen use Resend replay or
   Twilio ambiguity without returning to agent work.
5. Shell shutdown stops every controller, then releases each mapped manual
   session's exact native lock in its immutable scope. Mappings survive for
   ordered restoration. Closing an Additional manual session releases only its
   exact lock and removes its mapping. Closing Main reserves its bound
   conversation until this shell quits.

**Durable receiver conversations are separate from interactive session
selection.** `state::receiver` persists one logical conversation for the exact
workspace/user/channel/channel-key tuple. Its optional frontend/native-session
binding says which adapter may attempt an opaque native resume. A same-frontend
request returns that native ID; a different frontend receives a fresh-session
plan seeded from the Brain-owned markdown transcript. Brain never asks a
frontend to interpret another frontend's native history.
Fresh receiver launches keep their internal placeholder separate from the
native UUID supplied to Claude and pi; Codex chooses its native
identity. All three replace the placeholder through SessionStart. For a resumed
launch, the registered ID is already the exact durable conversation binding,
so equality is a valid resume confirmation for all three frontends.

Receiver jobs use the same UUID-scoped database but a separate leased queue
contract. Acceptance stores the immutable inbound frame before a later ingress
ack can depend on it. Polling claims the oldest ready row without deleting it,
and every renewal, transition, or retry mutation requires the exact live owner.
Expired `launched`, `accepted`, and `processing` leases are evaluated by the
recurring reconciler before restart controls or new claims. They retain their
complete lifecycle and retry evidence until the exact cleanup and recovery
effects are durably fenced. Eligible
pre-acceptance and delivery leases may still be replaced under their existing
phase-specific rules.

BR-13 connects provider ingress to these APIs. The authenticated pipeline
constructs SMS's stable workspace/user/channel identity or an uncertain fresh
Email lineage, then commits or durably deduplicates before provider success.
No TUI in-memory receiver queue remains. Prompt submission, completion, delivery, and durable
queue consumption remain in the live TUI and never move into the shared server.

Claude and Codex register the same generic bridge scripts. Claude stores
root-anchored `SessionStart`, `Stop`, `UserPromptSubmit`, and `PostToolUse`
entries in
`<brain-root>/.claude/settings.json`; Codex stores them in
`<brain-root>/.codex/hooks.json`. Each command resolves a script below that
workspace's `.brain/hooks/` directory. Brain-launched Codex sessions include
scoped `-c projects={...}` and `-c hooks.state={...}` overrides for the exact canonical workspace and four verified Brain lifecycle hook hashes (replacing the former blanket bypass) because Brain generated and byte-verifies the
hook sources. This avoids an interactive trust prompt for the lifecycle bridge;
it also means a user who adds unrelated enabled project hooks should review
those hooks before launching that workspace through Brain.

Every registry-declared static workspace artifact is confined to the selected
workspace before any installation directory is created. Brain resolves leaf
and parent symlink chains, canonicalizes existing ancestors while retaining a
missing tail, and rejects a destination outside the workspace without touching
the referent. A symlink whose final destination remains inside the workspace is
preserved and updated atomically. The standalone repair installer applies the
same confinement before copying a bridge or extension.

The pi extension stays deliberately thin. pi-specific event names and
correlation belong in TypeScript, while observation transitions,
session rotation, tuple authorization, deduplication, atomic response
publication, and receiver delivery remain in Brain's generic Python bridges
and SQLite transaction. This keeps one security and delivery contract for all
frontends instead of reimplementing DB authority inside a frontend extension.

All three frontends can launch non-Python commands. Brain keeps these three
bridges as Python 3 scripts because the shipped standard-library implementation
already provides the JSON, SQLite, locking, and atomic-file behavior needed at
the hook boundary, while a second Rust executable would add build and install
coordination without removing the frontend-specific pi extension. Python 3
is therefore an explicit runtime prerequisite for lifecycle integration, not an
assumption that every agent shell supplies it implicitly. The standalone hook
installer checks it before changing a workspace.

**One hook namespace, one DB per workspace.** Before the merge, `brain` and `tasks`
each ran their own SessionStart hook keyed on separate env-var namespaces
(`BRAIN_*` vs `TASKS_*`) writing separate DBs, so the two shells never adopted
each other's sessions. The merged shell has a single app-level brain panel, so
there is now exactly one generic lifecycle protocol, keyed on `BRAIN_*`, one DB
per workspace UUID (`<workspace-cache>/state.db`, table
`brain_sessions`), and
one namespace. Registry-driven installation deploys the three generic scripts into
`<brain-root>/.brain/hooks/` and registers them in that workspace's
`.claude/settings.json` and `.codex/hooks.json`.

**Hook commands are root-anchored, never working-directory-relative.** The
registered Claude command is
`test -z "${BRAIN_ROOT-}" || python3 "${CLAUDE_PROJECT_DIR:-${BRAIN_ROOT}}/.brain/hooks/<script>.py"`.
Claude runs a hook in the session's *current* working directory, not the
project root, and its Bash tool's `cd` persists for the rest of the session, so
a project-relative command stops resolving the moment an agent changes
directory. `CLAUDE_PROJECT_DIR` is the project root Claude exports for exactly
this purpose. `BRAIN_ROOT` both identifies a session Brain launched and guards
the command, so a direct frontend session short-circuits without starting
Python. The Rust installer and `install_hook.sh` emit the same
command, and reinstallation replaces a stale relative command in place (stale
entries are recognized only by exact canonical or explicitly known legacy
commands). A user command at another path remains untouched even when its
script has the same basename.

Codex reads the selected workspace's `.codex/hooks.json`, so Brain emits
`test -z "${BRAIN_ROOT-}" || python3 "${BRAIN_ROOT}/.brain/hooks/<script>.py"`.
`BRAIN_ROOT` selects the workspace explicitly when Brain launches Codex and
makes every Brain-owned hook a clean no-op when Codex is started directly. No
absolute path is baked into either hook file, because both are read on every
synced machine.

`scripts/install_hook.sh` deploys the generic session-start, session-stop, and
receiver-observation bridges, Claude/Codex workspace hook settings, and
the pi extension from the same lifecycle registry contract. It strips stale
legacy commands by exact value while preserving unrelated settings and
same-basename user commands. Every
ordinary Brain startup does the same automatically for every existing configured
workspace before command dispatch; `brain receiver setup` also refreshes every
registered frontend. Help and version are the only public no-write exceptions.
Registry health checks compare the exact three bridge sources, the pi
extension, and all four Claude/Codex event registrations. Startup reconciliation
therefore replaces a stale observation bridge while preserving unrelated user
hooks and plugin configuration.
The 0.81 startup migration owns this producer layer. Its down operation removes
only the receiver-observation script and submit/post-tool registrations, then
restores the frozen 0.80 OpenCode plugin while leaving session start, stop, and
unrelated user lifecycle configuration intact.
The 0.71 lifecycle migration removes global registrations immediately, but
retains workspace-local forwarding shims for the legacy script paths that an
already-running frontend may have cached in memory. Those shims execute the new
generic workspace hook and are not referenced by current Claude or Codex
configuration.
The 0.91.0 pi migration widens every stored `agent_kind` contract to the
current frontend registry: opening a workspace state database rebuilds a table
whose stored `CHECK` list has drifted, which is why the upgrade is just an open.
Its down operation restores the pre-pi contract of `manual_sessions`,
`receiver_session_registrations`, and `receiver_answer_cleanups`, dropping the
rows only pi could own, so the previous Brain accepts the database it inherits.

### The OpenCode removal

Brain 0.124.0 stopped supporting OpenCode. The automatic migration
(`src/startup_migration/opencode_removal.rs`) cleans up what the earlier
releases left, and nothing it finds stops Brain from starting:

| What was left | What the upgrade does |
| --- | --- |
| `.brain/hooks/opencode_brain_plugin.js`, the older `.opencode/plugins/brain.js`, and Brain's links in `.opencode/skills` | Removes them from every ready workspace, along with folders that end up empty. A file whose contents Brain never shipped, or a symlink, stays where it is and is named once in a warning. Nothing is removed from a workspace whose own directory is a symlink. |
| Saved OpenCode sessions in each `state.db` | Moves the rows to the `retired_frontend_rows` table. A receiver conversation keeps its transcript and loses only its OpenCode session, so its next message starts a new session on the current frontend. |
| `opencode_cmd`, and `default_agent_frontend` set to OpenCode | Removes them from the machine registry after saving them to `<machine config>/migrations/opencode-frontend.json` (mode `0600`), and says which workspace now launches Claude. |

A database that cannot hold OpenCode rows is only read, never opened for
writing. OpenCode's own configuration and history belong to the user and are
never touched.

The names keep a clear answer afterwards. `--open-code` and `-oc` exit with
"Brain 0.124.0 removed OpenCode support" and the flags that still work, and
`brain env set` refuses `opencode_cmd` and an OpenCode `default_agent_frontend`
the same way (`src/agent/retired.rs` holds the shared wording).

`down` puts back the exact 0.123.1 files, the archived rows, and the saved
settings, because that release refuses managed files it does not recognize. It
checks every registered workspace first. When one is unavailable, reached
through a symlink, or has an edited managed file, the downgrade stops before
changing anything and names the file to fix. Work recorded since the upgrade
wins: a conversation already bound to another frontend keeps that binding, and a
setting replaced since stays replaced.

The automatic 0.72.0 migration reconciles receiver schema v6 in every
registered workspace that already has a state DB. It does not create an unused
DB merely because the workspace is registered. Its down operation removes only
the receiver tables/index and returns an existing DB to v5. Freshly attached
workspaces receive the current schema on their first `Db::open`. The automatic
0.75.0 migration adds schema-v7 launch retry origins to existing receiver jobs;
its down operation removes only that column and returns the state DB to v6. No
manual migration command is part of receiver setup.
The automatic 0.84.0 migration advances existing receiver state to schema v10.
It derives finite accepted-work deadlines conservatively from v9 evidence and
the earliest available stored time. Claimed and launching update times may be
claim renewals, while launched evidence may be producer-skewed, so those
mixed-provenance pre-acceptance rows always receive an immediate deadline rather
than new lifecycle authority. Reconciliation restores missing v10 columns and
fails active missing-deadline state closed without extending valid deadlines.
Its down operation returns ordinary rows to v9 unchanged where representable and
terminalizes any nonterminal recovery attempt so an older coordinator cannot
replay it.
The automatic 0.84.8 receiver-cleanup boundary handles the cleanup fence added
after schema v10. Upgrade and same-version reconciliation reconstruct a missing
fence half only when one registration and session row match the durable
conversation's frontend, user, channel, and native session as well as the job's
workspace, conversation, channel, and known cleanup identifier. That complete
tuple keeps recurring cleanup redrive and exact acknowledgement available.
Acknowledgement repeats the same job and conversation attribution proof before
release. Ambiguous or mismatched evidence terminalizes and
clears the invalid fence without releasing an unproved registration or session
lock. Downgrade to 0.84.7 converts cleanup-pending recovery into a terminal
pending-notice row while retaining the exact cleanup tuple, receiver
registration, and native-session lock. Old code therefore cannot claim the
work, and a later upgrade can redrive and acknowledge the original cleanup
safely.
The automatic 0.84.12 boundary advances receiver state to schema v11 by adding
a dedicated unavailable-notice writer owner and expiry. Upgrade and same-version
reconciliation add either missing column and clear a one-sided lease. Downgrade
opens with the shared state-store timeout and pragmas, reserves an immediate
writer before inspecting version or columns, removes only those two columns,
restores schema version 10 in that transaction, and then permits the existing
recovery downgrade chain to continue.
The automatic 0.85.0 boundary advances receiver state to schema v12 by adding
the `receiver_deliveries` outbox. It freezes the acceptance-time outbound sender,
destinations, rendered bodies, email lineage, and content-free provider-attempt
metadata. Credentials remain in the machine-local provider adapter.
Same-version repair rebuilds the earlier v12 check contract before a claim can
enter `delivering`, preserves every row, and terminalizes malformed or
pre-frozen-sender semantic responses together with their matching job.
When a malformed delivery identity collides with the first stable UUIDv5 repair
identity, repair probes a bounded sequence of eight deterministic UUIDv5
identities inside the same immediate transaction. Exhausting that sequence
deletes the corrupt delivery authority and lets the existing missing-semantic
policy terminalize its job, so startup still opens without inventing a random
identity or blocking later FIFO work.
Current schema-v12 repair also adds a nullable `receiver_jobs.response_sender`
without modifying `inbound_json`, preserving same-version reader compatibility.
Authenticated ingress fills it with the canonical receiving identity actually
proved by signature and destination confirmation before acknowledgement;
the automatic 0.86.0 boundary then advances receiver state to schema v13.
Terminal recovery persists an immutable unavailable response before returning
its cleanup effect. A remaining exact cleanup tuple makes that response
`cleanup-gated`; exact cleanup acknowledgement promotes it to `ready` in the
same immediate transaction that clears the fence. Upgrade converts v12 pending
rows by that rule, then rebuilds `receiver_jobs` without the pending bit or two
notice-claim columns. If an interrupted upgrade finds the semantic row already
present, its state and deserialized immutable envelope must exactly equal the
deterministic render; malformed or valid-but-different envelopes abort while the
legacy pending authority remains. Downgrade reserves an immediate writer before mutable
schema inspection, reconstructs v12 pending state for gated rows, retains
representable delivery state without agent replay, and rebuilds the exact v12
contracts atomically.
completion uses only that value. Defensive rendering, serialized-envelope
decoding, and repair require an email sender already equal to its normalized
bare lowercase mailbox, so legacy NULL, display-name, case-variant, or malformed
rows terminalize without rereading environment.
Reconciliation terminalizes interrupted or malformed delivery leases without
replay. Its down
path reserves an immediate writer before schema inspection, verifies the v11
conversation, job, recovery, notice, and registration shape, preserves done for
an acknowledged fallback whose same-job terminal source records
`fallback-planned`, maps other acknowledged rows with nonblank provider
references to done, and maps every other row to a non-replayable failed job.
Repair adds optional columns before
managed indexes, rebuilds stale index signatures, fails closed on duplicate
semantic responses, converts blank acknowledgements to explicit ambiguity,
retains conversation transcripts, and drops the outbox last on downgrade.

Receiver diagnostics have one frontend-neutral durable boundary. A read-only
deferred SQLite snapshot aggregates finite job and delivery state, counts, the
oldest active phase, recovery ordinal and limit, and cleanup-gated responses.
Delivery rows enter that aggregation only through a matching job in the
selected workspace. Unknown job or delivery lifecycle values fail closed at
their typed boundary instead of being mapped to a terminal state.
It does not deserialize any inbound, transcript, answer, completion evidence,
delivery envelope, recipient, sender, provider response, credential, root, or
database path. Bare `brain receiver`, `brain receiver status`, and the TUI
receiver-status action consume the same summary and formatting decisions;
missing peer state remains explicitly unavailable.

A script tells an idle receiver from a busy one with `brain receiver status
--json`: `activity` is `idle` when the owning TUI waits for a message, and
`answering-email` or `answering-sms` while it works on one. `owner` and
`activity` come from the ownership record and its live locks, read only; the
other live fields come from the same single request to the server.

Committed receiver transitions publish typed lifecycle lines to the ordinary
diagnostic logger and the machine-wide server log viewed by `brain server logs`.
The append happens after the corresponding durable commit at ingress, claim,
launch, acceptance or progress, recovery, answer readiness, cleanup promotion,
delivery result, and terminal advancement. Only finite event names, phases,
recovery ordinals, queue or cleanup counts, delivery phases, and stable reason
codes cross that boundary. The event type has no identity, content, or path
field, so all three registered frontends share the same redacted contract.
Combined acceptance-plus-progress observations emit both committed boundaries;
control acknowledgements emit answer readiness; malformed semantic responses
and expired delivery retries emit both delivery-result and terminal-advancement
records. Callers retain those finite facts until commit, and a failed secondary
summary read degrades only the count or recovery enrichment to `unavailable`.
The compiled integration path drives a real committed transition and then reads
the same record through `brain server logs`, covering both the writer and its
user-facing reader.
After draining private cleanup authority, the downgrade also removes the v12
`receiver_jobs.response_sender` column and both v12-only tables while retaining
the exact schema-v11 job rows and column order. It records `user_version = 11`
only after every removal succeeds in the same transaction.
The standalone
`./scripts/install_hook.sh [brain-root]` remains a repair path for users who
change Claude, Codex, or pi integration state manually. Its root
precedence is the explicit argument,
then `BRAIN_ROOT`, with `$HOME/brain` retained only as the manual installer's
single-workspace fallback. The session-stop bridge is required for receiver
jobs: it records the completed assistant response so the TUI can commit a
durable answer without exposing the full thinking trace. Provider delivery
consumes that committed outbox later.

Receiver setup stores provider credentials in the selected workspace's record
in the machine-local brain env store, and the public base URL in that store's
machine-global map, because one machine serves one origin. Enter the public base
URL only, for example `https://brain.example.com`; the Twilio portal receives
`https://brain.example.com/sms` and the Resend portal receives
`https://brain.example.com/email`. Both are the same for every workspace on the
machine: brain routes each inbound message by the number or address it arrived
at, so a workspace is distinguished by its `twilio_from_number` /
`resend_from_email`, never by its URL. Twilio signs the exact SMS URL, so the
receiver rebuilds that one path before verification. Ordinary provider
resolution uses the selected record plus that machine-global origin; Brain does not treat process-level `TWILIO_*`,
`RESEND_*`, or `BRAIN_RECEIVER_PUBLIC_URL` values as runtime overrides. Secret
values are redacted by `brain env list` and `brain env get`.
The same pre-write validator serves guided and headless setup. It accepts only
an HTTPS origin without a path, query, fragment, or embedded credentials,
normalizes the Twilio sender to E.164 and the Resend sender as an email, and
rejects blank selected-channel values with diagnostics that never include the
submitted provider or address value.

Migration preflight also requires complete email settings before publishing users.

The guided setup maps each configured address to an existing portable person
or creates a named person in the selected workspace's `.config/users.json`.
SMS setup collects a phone identity; email setup collects an email identity.
Every configured person also requires an enabled inbound email (user -> brain)
and an outbound email (brain -> user) selected from their enabled inbound list.
Guided setup collects missing settings; headless setup uses `--email`,
`--email-allowed true`, and `--response-email` when these are not already set. Complete headless flags carry the user ID, optional new-user display
name, address, and explicit inbound-allowed state. Provider values and public
base URL are committed to only the exact canonical-name plus workspace-UUID
record. A successful setup or `receiver set` sends an existing-process-only
reload notification for that workspace UUID. It neither elects nor restarts a
shared process, and a failed notification leaves the saved configuration as
the commit point with a warning.

Before setup writes, it snapshots the selected provider values, exact
portable-user bytes, and selected registry-declared lifecycle artifacts,
excluding their
transaction lock pathnames. Provider, user, and hook writes are ordered under
one persistent workspace-local advisory lock that remains held through
rollback. Acquisition checks its fixed monotonic deadline before each lock
attempt and after a successful attempt before ownership can escape, then
reports the exact receiver setup lock that timed out. A failure conditionally restores only values and
files still equal to this attempt's after-image, preserving concurrent success,
peer records, and live lock inodes. Manifest identity and URL validation complete before the
first write, and live reload happens only after the whole transaction succeeds.

Run logging applies a central argv redactor before the timestamped file or
`--verbose` mirror sees a line. Receiver provider fields and portable
phone/email values are replaced for `--flag value`, `--flag=value`, and
`receiver set name=value` forms. Env assignments use `env::is_sensitive`, so
whole `agent_capabilities` documents and nested
`agent_capabilities.mcps.*.credentials.*` values use the same authoritative
policy after the same uppercase/dash canonicalization as `brain env set`. Each run log is created exclusively with mode
`0600` as defense in depth.

Receiver ingress durably admits one bounded serialized `InboundJob` carrying the
workspace UUID, immutable actor and channel, normalized sender, prompt, stable
provider email/attachment IDs, provider ID, and acceptance-time response
metadata. After final persisted-intent, route-revision, lease, and admission
checks, the shared server opens the UUID-scoped state DB with the remaining
handoff duration already installed as SQLite's busy timeout. Schema
reconciliation and the atomic acceptance transaction therefore cannot inherit
the ordinary five-second lock wait. Provider and exact-job deduplication run
before the atomic 64-row `queued` capacity check. Provider success follows only
the commit or an existing durable match.
One private `ReceiverRuntime` owns persisted intent, the sync-freshness gate,
and a `DurableReceiverRun` handle that distinguishes ordinary claims, recovery
claims, active controllers, and cleanup-pending authority. The one
`App::tick_receiver` call is the sole
production consumer. While enabled, it reconciles delivery state and one oldest
agent blocker before controls, advances any exact cleanup or held run, claims a
due recovery before ordinary FIFO work, then reconciles delivery state again.
The second pass never polls or claims provider work, so it cannot duplicate an
exact delivery claim. Disabled intent skips those new effects but the tick still
renews an existing pending claim and manages active completion or cleanup. A
pending ordinary or recovery claim cannot spawn while disabled; a claimed
`/new` may still finish its non-spawning durable control boundary. When ready
and enabled, it claims the oldest durable job by
`(received_at_unix_ms, job_id)`, loads the immutable job and conversation,
plans through the selected `AgentController`, and reauthorizes that exact claim
after each potentially slow capability, validation, registration, spawn, and
allocation boundary. It then registers a unique isolated-run instance and spawns a
new controller and PTY for Claude, Codex, or pi. Fresh and native-resume
prompts are part of that controller's initial launch request; no post-launch
typing or submission is involved. The new receiver tab is inserted in the
background without selecting it or changing view, visibility, or focus. No
receiver path selects, borrows, types into, submits through, or otherwise injects the main panel.
The tab collection rejects and shuts down a second simultaneous receiver
controller before insertion, without moving the user.

The active tick renews only its exact claim. A second arrival stays durable and
unclaimed until the active run closes, then the next tick applies the same FIFO
order. Completion requires the exact owner-only, regular, 256 KiB-bounded
artifact and exact locked remote session. The descriptor-bound reader rejects
symlinks, permissive or non-regular files, truncation or growth, malformed JSON,
blank or oversized answers, any identity mismatch, and in-place rewrites whose
length is unchanged but whose modification or change timestamps differ across
the read.
After validating both, the coordinator reads the injected clock again
immediately before the terminal transaction. Thus validation cannot authorize
completion after the exact lease expires or changes owners;
the immediate answer transaction rechecks that the artifact's validated session
is still that locked row and still `completed`. It atomically appends the
portable transcript, inserts the immutable final-answer outbox row, replaces
the binding, moves the job to `answer-ready`, and clears the agent claim. No
provider adapter or local delivery queue runs before commit. The outbox
envelope freezes the canonical outbound SMS number or email sender already
proved and persisted at authenticated acceptance. Later config changes cannot
retarget a retry, while the provider
account, token, and API-key credentials remain live machine-local inputs. A concurrent
lifecycle rotation leaves the old completion retryable instead of binding the
new active session. The final-answer row also retains immutable private
completion evidence for exact duplicate validation, including the registered,
actual, and completed sessions plus the original answer, envelope, and rendered
turn. Replay never depends on the conversation's later transcript tail or
binding. Lifecycle completion alone may advance nonterminal facts,
but it cannot close the run. Neither process spawn nor screen activity is
completion evidence. Post-commit cleanup first shuts down the controller,
waits for confirmed exit of its exact child, closes only the matching receiver
tab, and durably opens the exact-instance fence. Session release and
exact-instance file removal then progress
independently without changing the active view or focus. A cleanup-only local
runtime registry retains at most eight exact controllers independently of the
one active receiver run. Each cleanup pass retries the oldest controller once and
rotates a failed attempt to the back, so later FIFO jobs can launch and finish
while multiple shutdowns remain pending. At capacity, the next completed
controller stays in its exact background tab and retains its private artifacts.
The machine-local
`receiver_answer_cleanups` row retains the exact registration and artifact
identity plus independent success flags; task reload and any configured sync
launch wait until both flags succeed. Startup
and later ticks can therefore retry cleanup without reclaiming agent work or
blocking the next job. Cleanup or sync failure cannot undo the answer or
relaunch agent work; a crash after sync launch but before row deletion may
repeat the same push. Multiple per-job cleanup rows may coexist for one Brain
instance, so an earlier artifact retry cannot prevent a later answer commit or
re-block FIFO. Pre-spawn store ambiguity is not ownership loss.
On Unix, each artifact removal walks every ancestor through no-follow directory
descriptors, opens the exact regular leaf, and atomically renames that leaf into
a private quarantine below the held parent. Its name combines a UUIDv5 tag of
the raw leaf bytes with a fresh UUIDv4 nonce, so restart can rediscover the
artifact without persisting or exposing the raw leaf. Brain verifies the
directory type and owner without following links, opens it no-follow, verifies
the moved entry against the original descriptor, and sets owner-private mode
`0700`. A restrictive umask can reduce the initial directory to mode `000`; in
that case Brain uses flags-zero `fchmodat` relative to the held parent, opens
the directory no-follow, and revalidates device, inode, type, and owner. This
portable recovery does not require path-based no-follow chmod. Before ordinary
removal, a retry duplicates the held
parent descriptor and scans at most 256 total entries for matching
quarantines. It recovers at most eight sorted matches, opens each directory
no-follow, compares that descriptor with the parent-relative identity and
owner, and applies later mode correction through the verified descriptor. An
additional `pending` or `active` suffix makes the random name a durable phase
record. Brain atomically promotes the held directory through the parent
descriptor after the artifact move and before any artifact unlink, validating
the held inode on both sides. Recovery promotes pending artifacts before
unlink. A pending empty directory can be removed and retried; an active or
legacy empty directory plus original-name reappearance fails closed.
A malformed match, a ninth match, reaching the total-entry fence, or any match
remaining after the recovery rescan fails closed. A final no-follow inode check
immediately before unlink rejects an observable replacement of the quarantine
entry.
A replacement at the original leaf is never unlinked. Any observed identity
mismatch, original-name reappearance before the final success fence (including
after `renameat` reports `ENOENT`), or ambiguous recovery leaves the quarantine
intact, installs a mode-`000` per-leaf retry blocker, and preserves cleanup
authority. An `ENOENT` is idempotent only after a descriptor-relative check
proves that the exact name involved is absent. After artifact unlink, direct
cleanup and recovery make a final
descriptor-relative no-follow observation that the original leaf remains
absent. That observation is the success linearization point. Reappearance or a
lookup error before it leaves the active empty quarantine intact, installs the
blocker, and retains database authority. Within the documented
no-malicious-same-UID boundary, Brain does not claim immunity to a new leaf
created after that final observation or after successful return. Runtime
retries keep their cleanup row, and downgrade aborts with schema v12 intact,
until exact cleanup succeeds.
Once process spawn succeeds, Brain crosses a no-auto-replay boundary before any
later fallible step. The local spawned capability owns the controller plus
exact job, token, claim owner, instance, registered/native session, scope,
frontend, PID, and launch-commit status while it reauthorizes, resolves the
exact launch commit, reserves a tab, and performs the final owner proof. A
commit error is retried against the exact durable observation, so both absent
and already-visible writes are safe. Proven loss or allocation failure
transfers that same capability into shutdown-first cleanup; controller shutdown
failure keeps the registration and native lock fenced for a later tick.
After shutdown, a typed immediate transaction either establishes or redrives
one exact terminal cleanup effect, or reports a changed durable world. It
validates the original job/token/owner plus the complete Resume registration,
scope, frontend, native session, present lifecycle source, and exact locked PID, so
claim expiry is not confused with success. An attached reconciliation effect
always wins over stale local launch-commit memory. Exact acknowledgement is the
only spawned path that releases the registration and native lock. Child exit
uses the same transition, while orderly shutdown persists the exact tuple for
dead-PID restart cleanup without acknowledging it. Store errors and mismatches
retain local authority.
An already active recovery follows this protocol too. A competing reconciler
can win after this App's scan but before renewal or observation persistence.
The losing App asks the state layer to establish or redrive the typed exact
tuple and transfers its still-reachable `AgentController` into
`CleanupPendingReceiverRun`. Repeated shutdown, artifact, acknowledgement, or
store failure keeps the controller and lock together. Neither local tab
absence nor a live PID is restart proof, and no direct session release is
allowed. After exact shutdown and acknowledgement, the next FIFO job is
immediately independent of notice-provider outcome.

For an already active ordinary run, claim loss or a missing or mismatched
polling identity starts a checked interactive stop. Claude, Codex and pi
share the same controller path. A busy ownership record or failed stop
keeps the controller attached and the staged files available for retry.
After shutdown, Brain reads any established cleanup fence for that job.
It checks the token, instance and registered or currently locked native
session before continuing cleanup. An unreadable or mismatched fence
leaves the stopped run available for another check. Only the exact cleanup
acknowledgement releases a fenced registration.

Uncertain post-spawn ordinary launches follow an equivalent fail-closed
contract through `DurableReceiverRun::LaunchCleanupPending`
(`src/tui/receiver/run.rs`, `src/tui/app_brain/receiver/{dispatch,launch_effects,shutdown}.rs`):
`Db::fence_uncertain_ordinary_launch` (`src/state/receiver/store/reconciliation/cancel.rs`)
atomically moves the ordinary job to `state = 'failed'` with `claim_owner =
NULL`, records `recovery_cleanup_instance` / `recovery_cleanup_session_id`
(preferring the live non-fork locked session row for that instance), and inserts
one `CleanupGated` unavailable-notice while refusing if `FinalAnswer` already
committed so neither the 120 s launch expiry nor restart can trigger
`RequeuePreAcceptance` duplicate work. Both `dispatch.rs` and `shutdown.rs`
call `controller.shutdown()` (revoking the launch grant) before retrying
fencing so a post-fence hook rotation cannot race; once shutdown and artifact
removal are confirmed, `Db::terminalize_uncertain_receiver_launch` or exact
cleanup acknowledgement releases the registration and promotes the notice. On
restart after a post-fence / pre-revocation `P -> N` rotation where fenced
placeholder `P` has `locked_pid IS NULL`,
`src/state/receiver/store/reconciliation/cleanup/rotated_stale.rs` inspects all
non-fork rotated `locked_pid` rows for the exact `(workspace_id,
brain_instance_id, agent_kind, actor_id, channel)` tuple and requires at least
one positive PID with every PID dead before `release_exact_cleanup_registration`
unlocks both `P` and `N`; Branch 2 in `cleanup.rs` excludes both `'fork'` rows
and `recovery-native-session-unavailable` so `fresh_conflict` stays isolated.
The state reconciler now atomically converts the complete stale snapshot into a
bounded retry, one ownerless due same-session recovery, or a terminal notice
intent. An accepted-stall effect carries only the opaque job/token plus exact
superseded instance/session identifiers. The store retains that exact cleanup
fence and registration until the App shuts down the native run and acknowledges
the same tuple through the full-snapshot CAS. Before persisting that fence,
accepted-work reconciliation classifies the exact session attribution. The
ordinary bound path writes the authorized lifecycle-native session to the exact
registration in the same transaction that binds the conversation. It requires
the unchanged job/token, conversation, frontend, actor, channel, instance,
registered placeholder, current lock, and observed native session, and cannot
overwrite a different established native binding. If a Fresh fallback instead
retains a real prior conversation binding, the exact ordinary job/token,
placeholder registration, observed locked Fresh session, prior binding, and
null-or-prior registration actual ID authorize only a terminal cleanup fence
for the observed run. They do not authorize replacing the prior binding. Exact
acknowledgement and dead-PID restart proof repeat that same attribution, remove
only the placeholder registration and observed-session lock, and preserve the
prior session. Missing or changed attribution releases nothing and terminalizes
without an observation-derived cleanup tuple. Recovery claiming cannot cross
that fence or an older expired-owner lifecycle row or due ordinary retry. An
ownerless recovery remains reconcilable at its recovery or absolute deadline.
For claimed or launching recovery, deadline reconciliation also recognizes one
narrow pre-observation Resume proof. The job, token, conversation, actor,
channel, frontend, claim instance, registered/native session, present source,
registration actual value, and non-null lifecycle lock must all agree. Only
then is the exact tuple persisted; otherwise the registration and lock remain
untouched. A matching local pre-spawn or spawned capability attaches that
effect and exact-acknowledges it after shutdown.
Every terminalized live run with an exact instance/session pair retains that
tuple, registration, and session lock and keeps returning the terminal cleanup
effect across restart. Exact acknowledgement accepts the matching due or failed
work only when the registration/session pair still matches the exact job,
token, and durable conversation attribution; it then clears the tuple and
releases both lock surfaces atomically. Wrong or misattributed identifiers
change nothing. Read-only redrive does not duplicate the notice bit
or depend on whether the notice bit was already acknowledged.
The App keeps distinct cleanup-pending authority, shuts down a matching local
controller once, and removes only its exact
response and observation artifacts before that acknowledgement. After a restart
with no matching tab, it may perform the same acknowledgement only when the
persisted registration and session lock still match the effect and their exact
recorded PID is dead. The sole unbound-conversation exception is an exact failed
ordinary pre-acceptance lineage whose original registration and session are
still fresh and whose PID is dead; recovery and already-bound lineages retain
the native-conversation proof. A live matching PID prevents cleanup across TUIs.
Ordinary launch-retry recording rejects recovery attempts; a claimed recovery's
planning, registration, spawn, or shutdown failure uses an exact terminal
transition with pending-notice intent. The state layer never invokes an adapter,
inspects native history, launches a controller, or contacts a provider.
Accepted recovery therefore has a separate launch continuation. It constructs
`AgentController` from the conversation's persisted frontend and that
frontend's current configured command, even when the live TUI defaults to a
different frontend. It validates `resume_candidate_exists`, claims the exact
persisted native session for a fresh receiver instance, and launches a bounded
resume-only prompt ending in the original job-token marker. No Fresh or
transcript fallback exists for accepted work; the original prompt, attachments,
sender, recipient, prior answer, and `/new` parsing never enter this planner.
Recovery observation and completion use the ordinary exact lifecycle and
response transactions with the preserved job identity. A child exit without
completion becomes the typed recovery Shutdown terminal transition.
Recovery operations remain isolated in
`tui/state/services/receiver_recovery.rs`; generic session, sync, attachment,
and shell services stay outside that module. The removed schema-v11 notice
lease columns are migration-only compatibility state.

Terminal notices, `/new` and `/restart` acknowledgements, and dropped-job
notices use the schema-v13 outbox. Their source-job transition and immutable
provider envelope commit in one immediate transaction. A legacy BR-16 pending
notice remains behind its exact cleanup fence; same-version repair or the next
enabled delivery reconciliation converts it to one `unavailable-notice` row
after that fence clears. A deterministic render or authorization failure records
the content-free no-destination outcome; any SQLite or storage failure rolls
back the transaction with the pending bit intact for exact retry. Every semantic
response kind then uses the same
delivery claim, provider executor, result policy, retry, and ambiguity rules.
Retry failure paths finish controller, tab, registration, artifact,
and staged-file cleanup before taking the fresh clock observation used by the
exact-owner CAS. Progressed stale states are never rerun as ordinary work; the
enabled tick executes the schema-v10 recovery policy first.
BR-15 owns exact accepted/progress observations, and BR-17 now owns atomic
answer persistence, generic delivery-only retry, durable semantic notices and
controls, frozen-authority fallback, schema reconciliation, and content-free
delivery status and diagnostics. BR-18 makes that absence structural:
syntax-aware mutation guards reject receiver-owned endpoint and inbound-consumer
representations, warm-panel leases, main- or selected-panel takeover,
screen/activity waits, and interactive `AgentController` input or prompt queues.
Generic interactive controller input, bounded provider-result and cleanup
queues, and the server watchdog remain valid.
The shared HTTP listener uses four
blocking workers, a 1 MiB body limit, constant-time HMAC verification, and a
bounded provider-ID coordinator keyed by workspace, channel, and provider ID.
It excludes simultaneous duplicates while the first request is in flight but
does not remember successful durable SMS or Email acceptance; every later
retry rechecks the workspace DB. A signature-verified unavailable Resend ID is
retained as a permanent discard in a separate 1024-key set. If that exact ID is
already in flight, Brain defers the discard, preserves the reservation, and
returns 503 until the pending acceptance resolves. Known unavailable ingress is
resolved before selecting that exact workspace's signing credential, and no
root, user, or prompt is opened for this verification. A later live
replay is rejected before Receiving API access. Persisted disable uses this
same exact-workspace path even when live refresh is blocked or fails. Dispatch retains the original
route ticket, reserves five seconds for
the response, derives one handoff deadline capped at two seconds and at that
response cutoff, then revalidates the exact generation, authority incarnation,
enabled state, and live lease immediately before durable admission. SQLite
configuration and reconciliation use that remaining duration. Dispatch then
refreshes and rebinds the remainder before acceptance lock waiting, and the
deadline is rechecked after commit; continuous progress cannot renew it.
Resend's received-email and attachment-metadata calls each have a ten-second
maximum and a 1 MiB response cap; an oversized stream is stopped after one
proof byte beyond the cap, before JSON parsing. Email prompt extraction prefers
nonblank plain text, then readable HTML, then the fetched subject. This accepts
subject-only messages, including absent, null, whitespace-only, and empty-markup
bodies. The chosen text receives the same UTF-8-safe 16 KiB truncation and notice;
the original subject remains intact for reply threading. Verified unavailable, ignored,
and permanent discarded Resend events return provider success and remain
outside the queue. The one exception is an exact in-flight unavailable
duplicate, which receives 503 until pending acceptance resolves; invalid
signatures remain authentication failures, and
internal 500/502 outcomes remain failures rather than provider success.
Delayed email dispatch refreshes signed attachment access from stable provider
IDs, then the TUI's single bounded staging worker downloads and validates each
local inbox file before its durable launch planner can start an agent. The
event loop polls this worker without waiting, renews the staged job ahead of
later FIFO work, and revalidates fresh ownership and intent after the result.
Email rejection JSON has `ok: false`, `queued: false`, `error_code`, and `error`.
The shared server log records the same stable code and readable message, without
the message body, credentials, or configured recipient list. Routing rejections
never authorize a provider fetch or a job. The optional machine-global
`resend_recipient_domain` filters `to`/`cc` before exact workspace selection;
`*.example.com` matches subdomains only. The server reloads it per request.

| Outcome | HTTP status | Error code |
| --- | --- | --- |
| No registered recipient | 200 | `unknown_recipient` |
| No recipient satisfies the domain policy | 200 | `recipient_domain_not_allowed` |
| Ignored provider event | 200 | `ignored_event` |
| Invalid email input | 200 | `invalid_request` |
| Sender is not allowed | 200 | `sender_not_allowed` |
| Oversized webhook body | 200 | `body_too_large` |
| Deliberately unavailable receiver | 200 | `receiver_unavailable` |
| Invalid signature | 401 | `invalid_signature` |
| Receiving API failure | 502 | `upstream_error` |

Registry/configuration failures, ambiguous routing, unexpected processing
failures, and pending admission retries retain non-success statuses.

The staging worker passes one race-safe cancellation authority through Resend
attachment refresh and every media download. It publishes at most one curl
process group at a time; cancel-before-publication refuses or immediately kills
the child. Receiver-first application teardown kills and reaps the published
group and joins only the now-unblocked staging worker, so no provider child or
private partial file can outlive Brain. Any unread queued result owns and drops
its exact staging directory.
Authenticated SMS media uses the same staging boundary with Twilio credentials
supplied through the provider request configuration. Processing plus final
replies preserve the original subject and message lineage without widening
recipients. Receiving-API
rejection or malformed provider JSON returns 502.
Provider
credentials, message bodies, and signed media URLs are passed to `curl` through
standard input rather than process arguments. Provider output is captured so it
cannot corrupt the TUI. Every receiver-owned response is frozen in the durable
outbox. An enabled App tick claims one with a finite delivery-only
lease and fresh attempt ID. It reserves bounded executor capacity before the
exact IO-start CAS, then parses bounded Resend or Twilio success JSON into a
redacted provider reference. Resend retries use the frozen envelope and stable
delivery-ID idempotency key. Resend HTTP 5xx and
`concurrent_idempotent_requests` use that safe replay path, while a changed
idempotency payload is rejected terminally. Twilio HTTP 5xx and other
post-request uncertainty are terminal because retrying can duplicate an SMS.
Curl exits 5, 6, and 7 are retry-safe for either provider because resolution or
TCP connection failed before a request could be accepted; other nonzero exits
remain ambiguous unless a narrower provider response proves otherwise.
Executor publication is nonblocking; a disconnected start handoff proves the
operation was never sent and rolls back only the exact attempt increment.
Every terminal provider result stores a content-free fallback decision. The
planner receives only the failed provider, attempted recipients, and alternates
frozen in the delivery row. When it selects one, the source CAS and unique short
fallback-notice insert share the same immediate transaction. No result path
consults later user or configuration state, and a fallback-notice result cannot
plan another fallback.

Orderly TUI shutdown handles the receiver before generic controllers. A claimed
staging run is cancelled, reaped, and joined before the clock for its exact
Planning retry is sampled. A successful-spawn run shuts down and removes only
its local receiver tab and exact instance files, drops the owning staged
directory, and preserves its registration and durable state without recording
a Spawn retry. Lost ownership permits the same local removals only. The stage
is idempotent. After an unclean exit, expired `launching`, `launched`,
`accepted`, and `processing` rows remain unchanged until recovery proves the
next action. Answer-ready rows backed by a semantic outbox row no longer
participate in agent reconciliation or block the next ordinary claim; only
delivery recovery owns them. Same-version schema repair terminalizes incomplete
legacy answer-ready or delivering rows before ordinary runtime dispatch.
Expired claims with durable pre-spawn proof safely requeue. Expired Resend IO
claims may replay inside the provider's 24-hour idempotency window, while
expired Twilio IO claims become terminally ambiguous. Stale worker results lose
the exact workspace/job/token/delivery/attempt/owner/live-lease CAS and are
ignored.

An inbound message whose entire body is `/new` or `/restart` (case- and
whitespace-insensitive) is a control command, read in
`server/receiver/control.rs` and applied in
`tui/app_brain/receiver/control.rs` rather than sent to the agent. `/restart`
is applied from durable queued state ahead of every new dispatch gate. It
atomically drops only older unclaimed backlog, keeps an active run and later
arrivals, and rolls only the command's exact logical conversation. `/new` waits
its FIFO turn, then atomically retires its exact conversation, moves later
unclaimed work onto a fresh empty conversation, and finishes without launching
an agent. Neither command enters a PTY or the main panel.
Both freeze one control acknowledgement from the command's acceptance-time
routing authority in the same transaction as the boundary. Each dropped job
likewise freezes its own unavailable notice; no live reply state is consulted.
The idle claim transaction repeats the exact restart check while holding its
SQLite immediate writer reservation. A restart committed before that boundary
blocks the ordinary claim; a restart committed afterward cannot retroactively
replace the already active owner. If intent is disabled while a claimed `/new`
waits on freshness, the command still completes and acknowledges its sender,
but following work stays queued until re-enable.

Channel presentation is selected by `response_policy::policy` from the trusted
`actor::Channel`, never inferred from request text. Authored templates under
`templates/workspace/response/` feed both selected launch instructions and the
all-channel workspace reference. Interactive replies allow Markdown, local file
references and a final changes/additions table. SMS replies allow none of those;
email permits headings and content tables without requiring the interactive
changes/additions table, and excludes local file references. Artifact creation
never widens authorized recipients.

`response_policy::SMS_LIMIT` owns the 480-character budget measured in Unicode characters,
re-exported by `server::reply`. SMS Markdown is stripped before counting, and
truncation preserves UTF-8 character boundaries. Its fallback asks for a shorter
answer or specific detail without promising an unconfirmed email delivery.
These deterministic shaping guarantees do not enforce model-facing path rules
with blanket text deletion.

Every outbound email carries both parts of the Resend payload: `text` is a
readable Markdown-stripped alternative, and `html` is the original markdown
rendered by `server/reply/html.rs` (`pulldown-cmark`) inside brain's styled card. Raw HTML
in the answer is escaped to visible text rather than passed through, and link or
image destinations outside `https:`/`http:`/`mailto:` are dropped — a reply
quotes inbound message text, so both are attacker-influenced. Element styling
rides in a `<style>` block; a client that drops it still renders a correct,
structured document. Both alternatives are frozen together in the existing
`state/receiver/model/delivery/envelope.rs` builder. Acceptance-time recipients,
thread lineage, idempotency and retry decisions keep their existing owners.

## System `open` and the editor

The search view opens files from inside the running TUI, via `open_target`'s
impure spawners; the brain panel never closes. A text file →
`open_in_editor_tab`, which runs `osascript` to open a **new iTerm2 tab**
(`iterm_new_tab_applescript` over `edit_shell_command` = `cd <dir> &&
${VISUAL:-${EDITOR:-nvim}} <file>`); a blob or directory → `open_with_system`
(`open <path>`); a Finder reveal (`Ctrl-Enter`) resolves to the parent dir
(`open_target::finder_target`) and calls `open` on it. Whether a file is text
or a blob is decided by `open_target::is_textlike`. On a non-iTerm2 terminal
the editor path falls back to `open <file>`. Nothing is emitted to stdout; the
shell stays up throughout.

**Editor protection (sync protocol 2).** On a workspace the
v2 engine syncs, the TUI passes `open_in_editor_tab` an
`open_target::EditProtection` (its own binary from `current_exe` and the
workspace name, from `App::edit_protection`), and the tab runs:

```text
cd '<dir>' && '<brain>' -w '<workspace>' sync protect --owner-pid $$ '<file>' 2>/dev/null; exec ${VISUAL:-${EDITOR:-nvim}} '<file>'
```

Every value is single-quoted (`'` becomes `'\''`). The tab's shell records a
lease owned by its own process ID and start time (`ps -o lstart= -p <pid>`),
then `exec` turns it into the editor with the same ID, so the lease ends when
the editor exits; the engine never replaces a leased file (see
[sync-engine.md](sync-engine.md)). A failed `protect` is silent and the
editor opens anyway. A legacy workspace gets the unchanged line above, and
the system opener (blobs, non-iTerm2 terminals) gets no lease.

TUI log viewing does not open Finder. **Show brain logs** renders the run
log in the scrollable Logs view inside the TUI. **Open brain logs as text
file** (and the `o` / `Ctrl-O` keys in the log modals) calls
`open_target::open_text_file` (`open -t <log>`) on the timestamped file
itself, so the system text editor opens the log directly. Finder reveal
(`Ctrl-Enter` on a brain-directory entry) is a separate path and is never
used for log viewing.

## Handoff: the environment-aware clipboard (`src/clipboard.rs`)

Every copy Brain performs (a file or directory path, the recent-logs
excerpt, `brain logs path --copy`, and the `Copy current log path` and
`Search brain logs` modals) goes through `src/clipboard.rs`;
`open_target::copy_to_clipboard` and `copy_text_to_clipboard` are compatible
wrappers that delegate to it without shell interpolation. The backend is
chosen by a pure classifier over the ambient environment:

| Environment | Backend |
| --- | --- |
| Local macOS (no `SSH_CONNECTION` or `SSH_TTY`, no `TMUX`) | `pbcopy` over stdin, exit status checked |
| Local Linux with `WAYLAND_DISPLAY` | `wl-copy` (with `xclip` / `xsel` fallbacks where configured) |
| Local Linux with `DISPLAY` | `xclip` (with `xsel` fallback) |
| SSH session (`SSH_CONNECTION` or `SSH_TTY` set), no tmux | OSC 52 direct (`ESC ] 52 ; c ; <base64> BEL`) written to `/dev/tty` |
| Inside tmux (`TMUX` set) with `allow-passthrough` `on` or `all` | OSC 52 wrapped in a tmux DCS passthrough sequence written to `/dev/tty` |
| Inside tmux with `set-clipboard` `on` or `external` | OSC 52 direct through the tmux clipboard, written to `/dev/tty` |
| Inside tmux with both options explicitly `off`, or `TERM=dumb` over SSH or tmux, or no `/dev/tty` | No copy: the caller reports the reason honestly (including which tmux option to enable) instead of claiming success |
| Inside tmux when options cannot be probed | Attempts DCS passthrough and reports that tmux options could not be verified |

The tmux probe reads `allow-passthrough` and `set-clipboard` with a bounded
`tmux show-options` call before choosing. OSC 52 payloads are limited to
74,000 raw bytes (about 98.7 KiB base64). Log paths always fit; a 256 KiB
recent-logs excerpt over SSH or tmux that exceeds the limit fails with a
message pointing at **Copy current log path** or **Open brain logs as text
file** instead of truncating silently. Results carry the backend label
(`pbcopy`, `OSC 52`, `OSC 52 (tmux passthrough)`, `OSC 52 (tmux clipboard)`)
so the TUI, the modals, and `brain logs path --copy` can state exactly what
happened.

## Run logs, hook logs, and installer logs (`~/.cache/brain/logs/`)

Active run logs live under `~/.cache/brain/logs/` (directory mode `0700`,
files mode `0600`), named
`<YYYY-MM-DD>T<HH-MM-SS>__<role>__<workspace>__p<pid>[__r<part>].log` with
roles `tui`, `server`, `runner`, `cli`, `migration`, `hook`, and `install`.
Logging initializes before startup migrations run and renames atomically
onto the canonical workspace slug after bootstrap, rotates at 10 MiB, and
is retained for 10 days under a 500 MiB total cap by a non-blocking sweep
(see [architecture.md](architecture.md)). `WorkspacePaths::logs_dir` is
reserved and unused.

All four lifecycle hook scripts append content-free diagnostic records to
one daily file in the same directory
(`<YYYY-MM-DD>T00-00-00__hook__<workspace>__daily.log`, directory mode
`0700`, file mode `0600`, append with `flock`, best-effort so a log failure
never fails the hook): `scripts/agent_session_start_hook.py`,
`scripts/agent_session_stop_hook.py`, `scripts/receiver_observation_bridge.py`,
and `scripts/pi_brain_extension.ts`.
Records carry only finite event and reason codes, the frontend name, exit
codes, and exception class names: never message content, prompts,
transcripts, paths, credentials, or receiver job tokens, and never anything
on stdout or stderr. The stop hook records the observation bridge exit code
and reason instead of discarding them.

`install.sh` writes an owner-only installer log in the same directory
(`<YYYY-MM-DD>T<HH-MM-SS>__install__global__p<pid>.log`, created under
`umask 077`) recording version detection, a rejected old compiler, the
upgrade or downgrade branch, build status, migration and refresh exit codes, and the final outcome. The
log is opened only after arguments are known valid and non-help, so
`--help` and invalid invocations create nothing, and every write is
best-effort so logging never fails the install. The shared server keeps its
infrastructure log at `~/.cache/brain/server/server.log` and rotates it
into `~/.cache/brain/logs/` under lock when it exceeds 10 MiB, leaving a
fresh `server.log` behind; the archive then ages out under the same
10-day and 500 MiB retention rule.

## Handoff: `markdown-to-pdf` (the "Create PDF" command)

The "Create PDF" command (palette row / `Ctrl-G` on a `.md` file) converts the
highlighted markdown to a colocated same-name PDF and opens it. It reuses the
user's existing converter rather than reimplementing PDF generation.

`markdown-to-pdf` is a hard prerequisite. Its path is the brain-env variable
`markdown_to_pdf_path` (machine-local, set via `brain env`), auto-discovered on
first run and validated at startup (see [config.md](config.md), `src/env/`, and
the gate in `settings/`); a missing/invalid path fails
fast with a red error. `open_target::create_pdf` spawns that command directly
(`<file.md> --out <file.pdf> --compact`) — invoking the command, not any shell-function
wrapper, since a child process can't call a shell function. The output path is
`open_target::pdf_output_path` (same directory, same stem, `.pdf`).

- **Same-name guarantee.** The converter's non-interactive mode does *not*
  overwrite an existing PDF — it writes a `-vN` variant. To keep the output
  name identical to the source, `create_pdf` removes any pre-existing PDF at
  the target path first, so the converter always writes the exact name.
- **Opening the result.** The conversion runs in place and the PDF is handed
  to `open_target::open_with_system` (`open <pdf>`) — the brain shell stays up.
- **Best-effort.** A converter failure is swallowed (like a failed file-open)
  so a broken toolchain can't tear the shell down.

## The bundled skills shell out to `brain`, and to nothing else

The `todo`, `triage`, `second-brain`, and `contacts` skills used to ship Python
that Brain installed and then shelled back into. They no longer ship any: every
deterministic operation they name is a `brain` subcommand, so the only handoff
left is the obvious one — an agent running the binary that installed it.

That closes the inversion. `brain reindex --tasks` used to require a copy of the
`todo` skill to be installed, and a `python3` to run it, before it could apply
its own rules; now it needs nothing but itself. And because the skills are
instructions an agent follows literally, `tests/bundled_skill_commands.rs`
asserts that every `brain …` command any bundled skill names actually resolves.

Two consequences worth knowing:

- **A workspace selector travels with the command.** These skills run inside a
  Brain-launched session, where `BRAIN_WORKSPACE` is an implicit selector (see
  above), so a command typed by an agent in a `family` panel acts on `family`.
  The scripts got this by reading `BRAIN_ROOT`; the commands get it from the
  same contract, and `-w` overrides both.
- **Nothing needs `python3` anymore** except the page-count check in the agenda
  build, which uses `pypdf` and belongs to the agent, not to Brain.

## Handoff: `osascript` → Finder trash (the "Delete" command)

The "Delete" command (palette row / `Ctrl-D` on any entry) moves the
highlighted file or directory to the **Trash** rather than unlinking it, so a
mistaken delete is recoverable (`Put Back`). It's a **user-style** delete: no
new mechanism, just the same Trash the user empties by hand.

`open_target::move_to_trash` shells out to `osascript` with the line
`open_target::trash_applescript` builds — `tell application "Finder" to delete
POSIX file "<path>"` (the path escaped for the AppleScript literal). Finder's
`delete` handles both files and directories and lands them in the Trash.

- **Confirmed first.** Both entry points route through the red `confirm.rs`
  modal (default **No**); the trash only runs on `Accept`.
- **Refresh after.** The search view re-walks its scope (`App::refresh`) and
  drops the trashed path (`picker::App::drop_path`), so the entry disappears
  from the list.
- **Best-effort.** A failed `osascript` is swallowed (like the PDF path) so a
  denied automation permission can't tear the shell down.

## Handoff: `rclone` daemon + Backblaze B2 (`brain sync`)

`brain sync` moves a workspace through a private Backblaze B2 bucket by
shelling out to `rclone`. This is a handoff, like `markdown-to-pdf`: Brain does
not reimplement the transfer. It runs one `rclone rcd` daemon per workspace
runner and drives it over a private socket. Brain owns everything above the
transfer: the revisions, the ledger, the conflict rules and the store layout.
The design is in [sync-engine.md](sync-engine.md).

Every machine-local location comes from the selected `WorkspacePaths`: the
state directory `<workspace-cache>/sync-v2/`, the ledger, the runner lock, the
staging directory and the daemon's log. No sync handoff reads `HOME` or a
global root lookup.

- **Credentials never touch argv or an rclone config file.** `src/sync/remote.rs`
  (`build_remote`) turns the `sync` block (`b2_bucket`, `b2_path`, `b2_key_id`,
  `b2_app_key`) into `RCLONE_CONFIG_BRAIN_*` environment variables. The runner
  gives them to its daemon's environment and nowhere else. The remote itself is
  `BRAIN:<bucket>[/<path>]`, which carries no secret.
- **`rclone crypt` is optional and password escrow is external.** Crypt is off
  when `sync.crypt_password` is empty. When it is set, `build_remote` adds a
  second env-defined remote, `BRAINCRYPT`, layered over the B2 remote. The
  values must be rclone-obscured (`rclone obscure <passphrase>`). Brain does not
  generate, remember, recover or sync the original passphrases. Losing them
  means the encrypted remote data cannot be decrypted.
- **One daemon per runner.** The runner starts
  `rclone rcd --rc-addr unix://<socket> --rc-no-auth --rc-job-expire-duration 10m --log-file <state_dir>/rcd.log --log-level NOTICE`
  and waits up to 10 s until `core/pid` answers with that child's pid. The socket is
  `<temp dir>/brain-rcd-<16 hex>/rcd.sock`, in a directory created with mode
  0700. A leftover daemon from a crashed runner is asked to quit before a new
  one starts, including one that binds the socket while the new one starts.
  Dropping the daemon sends its child `SIGTERM`, waits up to 3 s, then kills
  it. Code: `crates/brain-sync/src/remote/daemon/`.
- **Transfers are jobs; listings are calls.** Every upload and download is a
  daemon job. Starting it never waits, and the runner polls the job. `list`,
  `stat` and `delete` are direct calls with a 30 s timeout. A stream's log
  grows with history, so it is listed by a job instead, by a catch-up and by
  repair.
- **Brain drives the daemon, and commands never do.** `brain sync` submits
  `Sync` (`--push` submits `Publish`, `--pull` submits `Discover`) and follows
  the request. `brain sync repair` submits `Repair`, which reconciles and then
  checks the remote: each stream's `logs/` through a background listing job
  that shows as a transfer and has no timeout on a long history, then this
  Mac's head and one `objects/<aa>` listing per prefix, with at most one
  direct call per step. It uploads again a
  missing object whose bytes this Mac still has. `brain check` opens the ledger
  read-only and walks the root with `lstat`, with no rclone call. Code:
  `src/sync/v2/command/`.
- **A failed remote check does not fail the pass.** A listing error ends the
  check. Publishing and installs go on, and only the remote check backs off
  (5 s, doubling to 300 s). Requests that asked for the check fail until a later
  one succeeds, then are marked done.

### The store on B2

The store is a prefix inside the configured bucket path, `<b2_path>/<v2_path>`
(`brain-sync-v2` unless `v2_path` is set). Under crypt, the same keys sit
inside the encrypted remote. The legacy root's files sit beside it, in the same
bucket.

| Key | Holds | Written |
| --- | --- | --- |
| `format.json` | `protocol`, the workspace UUID, required features, the creating replica | Once, never overwritten |
| `objects/<first two hex>/<64 hex>` | File content, named by its SHA-256 | Immutably |
| `logs/<stream>/<first>-<last>.<hex>.jsonl` | A segment: one revision per line | Immutably |
| `heads/<stream>.json` | The stream's last sequence and its 64 newest segments | Overwritten, by the stream's owner only |

The Mac that raises the legacy workspace manifest also keeps it, as it was
just before that raise, as `legacy-manifest.json` in the store, overwritten at
every raise, so a downgrade can put its minimum back. The full layout and the
publish order are in [sync-engine.md](sync-engine.md#remote-layout).

### Protocol 1 (legacy)

A workspace pinned with `"protocol": 1` still runs the legacy handoff. It
builds one `rclone bisync` argv in `src/sync/args.rs`, adds `--max-delete` and
`--check-access` as guards, and writes the losing side of a same-file change as
a `(conflict …)` copy. Its code is in `src/sync/run/`. It is retired with the
legacy engine (plan M8). Nothing new is built for it.

## Auto-sync triggers (runner requests)

Automatic sync is a set of requests to the workspace's runner. No trigger
runs a sync on a thread of the shell or of a command, and no trigger waits for
one. The shell reads the runner's status to draw the footer, and the runner
decides when to capture, poll, reconcile, retry and exit.

| Trigger | Request | Where |
| --- | --- | --- |
| A sync-configured shell opens | `Sync` from the startup path, and one `Discover` as the shell opens | `src/command/sync.rs` (`run_startup_sync`), `src/tui/sync_engine/app.rs` |
| The shell holds the runner open | A frontend hold, kept alive by a heartbeat while the shell runs. It starts no runner | `src/sync/v2/frontend.rs`, `client::hold_open` |
| An open shell's workspace is set up or switched to protocol 2 | The frontend hold and one `Discover`, at the next binding check (at most every 500 ms) | `src/tui/sync_engine/source.rs`, `src/tui/sync_engine/follow.rs` |
| Edits under the root | The watcher's changed paths, as hints, captured after `debounce_ms` | `src/sync/v2/watch.rs`, `sync.debounce()` |
| Remote changes | The runner's own poll: every 5 s for 2 minutes after the last activity, 15 s until 15 minutes, 60 s until an hour, then 5 minutes | `crates/brain-sync/src/scheduler.rs` |
| A shell is open | A full reconcile of the root once an hour | `crates/brain-sync/src/scheduler.rs` |
| A receiver message is claimed | One `Discover`, served before the work starts or after 3 s | `src/tui/receiver/runtime/sync.rs` |
| A receiver turn completes | `Publish`, with no paths, which reconciles | `src/tui/sync_engine/receiver.rs` |
| A task command completes | `Publish`, with the two task tables as hints | `src/command/tasks/sync_hint.rs` |
| The runner was not alive while work waited | One `Sync`, at most every 30 s | `src/tui/sync_engine/view.rs`, `src/tui/sync_engine/app.rs` |

A failed pass backs off, 5 s doubling to 300 s, and the requests on it wait for
the next pass. Requests are durable rows in the ledger, so a request made while
a runner is down is served by the next runner that starts.

**A binding change while a shell is open (M7.6 B2).** Leaving an engine
drains it before the next one starts. A receiver message waiting on the
legacy freshness pull when the workspace moves to protocol 2 or is switched
off has that wait dropped and starts on local state at its next tick, with
no error flash; the runner starts once no legacy sync is still running.
While the runner drains after a pin to protocol 1 or a switch-off, a claimed
message also starts at once on local state. An answer finished during a
drain starts no sync; its files go up with the next engine's first sync
(the legacy services' first pull, or the runner's startup reconcile). Every
engine start drops a legacy receiver gate, whatever armed it.

**Starting and coalescing.** `client::submit` writes the request row, then
starts a detached `brain sync __runner` process when no runner is alive. It
starts a new one when the live runner is marked as exiting, and that new
runner waits up to 5 s for the old one to leave the lock. A second runner
that finds the lock held
exits silently. `brain sync --if-idle` submits and returns at once,
which is how the background callers use it.

**Exit.** A runner exits 60 seconds after nothing holds it, nothing is
running, and no work waits. A `Stop` row or a signal ends it sooner. Its
rclone daemon quits with it.

**Protocol 1 (legacy).** A `"protocol": 1` workspace keeps the legacy triggers:
a pull at startup, a pull every five minutes while the shell is open, a push
after `debounce_ms` of watcher activity, a receiver gate that pulls when the
last successful sync is more than two hours old, and a push after each receiver
turn. Those triggers spawn a detached `brain sync --if-idle` and coalesce on
the workspace's lock. They are retired with the legacy engine (plan M8).

## The auto-rebuild

`run.sh` rebuilds `target/release/brain` whenever any `Cargo.toml` or any
`.rs` file under `src/` or `crates/` is newer than the binary, then refreshes
the binary's mtime so a change cargo does not relink for (a workspace crate
`brain` does not depend on) cannot rebuild on every launch, then `exec`s it. This is the only
reason an agent's source edit "takes effect" without a manual
`cargo build` — but you should still build/test explicitly while
developing (see [testing.md](testing.md)).

## Temporary Backblaze downloads

`brain share` reuses the selected workspace's `sync` configuration. It verifies
remote workspace identity under the shared sync lock, then uploads only the
selected file (or generated ZIP) through B2. Existing public buckets and
client-encrypted remotes are refused. B2 authorization and bucket lookup require
curl and the application's `listBuckets` access; rclone performs upload and
S3 signing using the same non-master B2 application key. No credentials are
passed in argv, and generated bearer URLs are not written to diagnostic logs.
A successful link is directly usable without Brain, a receiver, or a web server.

The S3 endpoint is discovered through
[B2 authorization](https://www.backblaze.com/apidocs/b2-authorize-account).
[rclone link](https://rclone.org/commands/rclone_link/) signs one object with an
explicit lifetime from 1 second through 7 days. Brain verifies the returned
SigV4 expiry and reports its absolute UTC deadline. Key expiry/revocation or
object removal can make the link stop working sooner. No lifecycle rules,
bucket permissions, cron jobs, or public-bucket copies are created.

## Task removal adapter protocol

Removal adapters are optional. With no portable integration policy, configured
removal keeps linked issues and launches no adapter. An explicit keep policy also
skips cancellation. Confirmation uses the native removal service, regardless of
whether a human or an agent collected consent.

Removal adapters receive one JSON request on stdin and produce exactly one JSON
response on stdout. Both objects reject unknown fields. Requests contain
`schema_version: 1`, `operation_id`, `action_id`, `workspace_id`, `actor_id`,
`action`, and `issue`. Responses contain `schema_version: 1`, the matching
`operation_id` and `action_id`, `status`, and optional nullable `message`.
The operation and action identities must match exactly.

| Request action | Allowed response statuses |
| --- | --- |
| `preflight` | `ready`, `error` |
| `cancel` | `canceled`, `already_canceled`, `error` |
| `status` | `canceled`, `already_canceled`, `pending`, `error` |

Invalid JSON, another JSON document or diagnostic text on stdout, an unexpected
version/identity/status, and a nonzero process exit are typed adapter failures.
Whitespace around the single JSON document is accepted. Error responses remain
valid protocol responses, so the operation coordinator can interpret their
status. Stderr is diagnostic only. Forwarded secret values are redacted from
both stderr and response messages before either is returned; JSON parse errors
never echo untrusted output. Diagnostics are omitted if redaction or UTF-8
replacement would expand them beyond the byte limit.

The transport uses `Command::new(argv[0]).args(&argv[1..])` with no shell and a
cleared, explicitly allowlisted environment. Request, response, and captured
stderr each have a hard 64 KiB byte limit. Overflow is an explicit error, never
successful parsing of a truncated prefix. Overflow failures omit captured
stderr, including partial secret prefixes.

One deadline covers stdin delivery, execution, and output EOF, even if the
leader exits while a descendant retains a pipe. Nonblocking stdin progresses
alongside process polling. A separate worker drains both nonblocking output
streams and checks the deadline/stop flag between finite reads. Failure signals
the owned process group and attempts nonblocking reaping only within the original
deadline. A cleanup worker is started before the adapter;
if a child remains unreaped (including failed signaling or delayed kernel exit),
ownership transfers to that worker for repeated signal/reap attempts. Invocation
never joins eventual cleanup. Success or spawn failure closes the unused cleanup
channel promptly. Joining the output worker cannot wait on an escaped
descendant's pipe. Descendants that deliberately leave the group are not chased.
Timeout or transport failure does not prove an external mutation did not occur;
the operation coordinator must retain an unknown outcome and reconcile it.

Preview and operation status never invoke this transport. The removal coordinator
preflights every remaining issue before canceling any, persists unknown intent
before each cancel, and records each acknowledged `canceled` or `already_canceled`
outcome before continuing. A decoded `error` response is not success evidence;
transport failures and error responses retain unknown cancel intent. Resume
queries status for unknown actions, retries only confirmed unfinished actions,
and skips acknowledged successes. No task-store owner is retained during any
preflight, status, or cancel invocation. Provider diagnostics are not copied to
operation progress or receipts. Invocation failures return `external_pending`
with `details.operation_id`, `details.action_id`, `details.stage` (`preflight`,
`cancel`, or `status`), and a stable `details.cause`: `configuration`,
`request_too_large`, `response_too_large`, `stderr_too_large`, `spawn`, `io`,
`timeout`, `exit`, `protocol`, or `provider_error`. These codes preserve typed
failure information without copying diagnostic text or changing unknown intent.

Resume's provider-status reconciliation uses the original operation, action,
workspace and actor IDs and only an exactly matching selected integration snapshot. It may establish
old external history after local edits, but a complete snapshot check then
blocks further cancellation and local commit until original consent matches.
Abandon can preserve a reconciled partial history without deleting local rows.


## SMS queue and start receipts

SMS webhook success means durable queue admission, not frontend acceptance.
It reports queued work or the selected workspace's running/required sync. The same
validated acceptance evidence from Claude, Codex, and pi enables a
separate “Started working on your request.” SMS. Spawn alone is insufficient.
A bounded worker sends this progress message without changing job state or
blocking the event loop. Final-answer delivery waits for that attempt to settle.
Progress notices are best-effort: Brain consumes their receipt before provider
publication and does not replay an ambiguous send after a crash. Final answers
retain their existing durable retry policy. Control commands have no start SMS.

A verified final completion also proves receipt when the submit hook was missed;
its pending start notice is attempted before the final answer.


### Agenda skill ownership

The brain panel's Generate agenda action uses the pure `generate_agenda_prompt`
and invokes `/agenda` through the existing AgentController prompt path for every
registered frontend. The skill resolves Markdown with `brain env get
agenda_markdown_dir` and PDF output with `brain config get agenda_dir`, then uses
`brain tasks agenda-pdf --date <date>` for native rendering. Native mutations
remain the sole owner of automatic agenda synchronization and existing-PDF refresh.
Both explicit agenda rendering and automatic refresh pass `--agenda --compact`;
the Create PDF action also passes `--compact`.

Agenda hooks are `agenda:anchors`, `agenda:calendar`, `agenda:cutoff`, and
`agenda:after-build`. The checked compiler projects the corresponding legacy
`todo` hooks without changing user sources, including agenda-only capability views
and exact-current installer replicas. Todo retains short handoffs and legacy
heading/reference anchors; task-only operations do not require agenda references.
Triage completes managed daily/weekly rows by `system_key` through the native
helper, which also syncs existing artifacts. Disabled managed habits remain a
no-op, and generic triage declares no completion artifacts of its own.


### One instruction and capability generation per launch

AgentController preparation captures reconciled AGENTS bytes and checked workspace
extension inputs together, then runs the existing Task8 instruction validation
on those captured bytes. Frontend probes and adapters run after publication locks
are released. Claude, Codex and pi render selected bundled and machine
skills from that same extension snapshot; trusted actor/access/channel policy
is supplied separately. On protocol 1, a pending receive blocks these launch paths, including
receiver recovery and manual/skill sessions. A protocol 2 workspace has no
receive state, so nothing blocks a launch on sync.

On a protocol 1 workspace, portable receive uses the legacy sync lock before managed installation. After
a successful verified pull and task merge, sync calls the shared locked package
coordinator directly. An interrupted receive normally resumes through explicit
`brain sync --pull -w <workspace>` or `brain sync repair -w <workspace>` after
prerequisite migrations. The hidden `sync init` repair alias is preserved. Recovery
performs one pull or resync repair and consumes that invocation; successful repair
also retains its managed-triage reconciliation. A completed package conflict retains evidence
and is not retried as another transport.

Every adapter receives the exact materialized selected catalog in trusted launch
instructions. Available names and relative `SKILL.md` paths identify the authoritative
definitions for those workflows. A nonempty catalog adds a read-only exception for
that exact generated directory and its packaged resources only. It grants no writes,
execution, sibling-cache/original-source access, additional skills, MCPs or recipients.
The catalog is composed and size-checked before probes. pi also receives
the actual immutable directory through its existing native injection. Claude and
Codex retain advisory enforcement; this does not isolate or freeze global native
discovery. Empty selections add no read exception; unrestricted behavior is unchanged.

### Exact installer package compatibility

The current standalone installer supports audited 0.101.0 and 0.105.3 targets,
plus its coordinator's exact current binary. Target digest checks bind preflight,
private execution, package apply and executable replacement. Historical commands
receive only their original `-w NAME skills sync` grammar in an isolated
HOME/XDG/TMP environment, without live integration settings.

Preflight captures no-follow instructions, config, extensions, plugins and local
provenance. The shared checked projection prepares target inputs before the child
runs; live canonical files are unchanged. The actual target skill inventory is
validated against that projection, with compatible instructions and narrow config
changes carried by the same typed package. Current packages always include managed
instructions and a retained extension snapshot. Historical packages lower the
manifest to schema 1 in the same transaction: revision 0 for 0.101.0 and revision 1
for 0.105.3. Both audited targets share the frozen legacy instruction contract.

Missing local package metadata never skips target capability validation. With no
current package receipt, legacy-only and plugin names remain unchanged; canonical
selectors still require an equivalent complete legacy selection. A current package
receipt retains the stricter narrowed-selection check. Only authenticated config
history authorizes removing migration-added names. A portable managed AGENTS frame
without local instruction ownership refuses legacy preflight and apply before
publication. Reconcile it with the current version's `brain skills sync --all-workspaces`
and resolve any reported conflict before retrying. Current reconciliation replaces
the entire document; customization must come from extension sources.

Downgrade applies while the modern executable is still installed. Failure leaves
that executable available to recover the journal. The installer requires every
registered root before receive preparation, and preflight/apply refuse remaining
pending receives under sync-before-install ownership. Coordinator 0.106.20's
separate `prepare` phase reuses the actual receive transfer and package reconciler
in-process under exclusive invocation ownership. It does not spawn an ordinary
Brain child beneath that exclusive guard. Only affected available workspaces
contact the remote; existing local/remote identity, rollout, sync/task/install lock,
CSV merge and package transaction checks remain authoritative. Automatic recovery
attempts one pull and never escalates into resync/check-access repair. Completed
conflicts retain their journal state for user resolution. No target migration or
version stamp runs before preflight. The optional recovery executable argument is
presentation-only, preserving custom install names and bin directories in guidance.
Upgrade still leaves unavailable roots pending. Optional installer `--from-version`
evidence supplies split eligibility before traversal, while a verified current
portable generation takes precedence over that older version claim.

The 0.106.14 finalization protocol keeps migration, typed apply, installed/candidate
digest revalidation, atomic replacement and final verification inside the existing
Rust helper's exclusive machine invocation ownership. Ordinary commands retain
shared ownership for their entire lifetime and validate their compiled version
against the executable on disk after acquisition. Contention refuses immediately.
Help/version bypass this guard without writes. Historical TUI/server evidence is
read conservatively with bounded no-follow access. Close Brain TUIs and wait for
commands to exit before retrying; installation does not terminate them or remove
their evidence. Modern-split 0.106.0-0.106.13 helpers must be upgraded with the
current installer before downgrade. Historical pre-split fallback retains its
historical behavior, including the coordination limit for already-running ordinary
CLI processes that do not implement invocation ownership.

Exported legacy extension blocks retain original canonical files, before-images
and authenticated projection provenance. Old ordinary sync uses those persisted
legacy sources. Re-upgrade reads current live bytes: identical definitions collapse
logically, differing definitions conflict, and old-client edits are never replaced
with stale backups. Retained package candidates must match actual target identity
and migration-owned postimages. Unrelated config fields and unrelated skill entries
are not archive identity. Private replicas never bypass live archive root binding.


Claude append-file loading checks the bounded byte count before UTF-8 decoding.
An oversized Unicode file therefore reports the existing actionable 20 KiB
instruction limit, even if the bounded read ends inside a character; no user rules
are truncated. This uses the same byte-length guard as captured workspace guidance.
The composed encoded/shell budgets and all adapter authority remain unchanged.

Skill receipt and pending-receive inspection streams stable private SQLite images
in bounded memory, including committed WAL, without a database-size ceiling or
live sidecar creation. Ordinary historical schema reconciliation may still open
and checkpoint its live state DB; that separate migration behavior is unchanged.


Workspace instruction reconciliation in 0.106.18 replaces the complete generated
`AGENTS.md`, including legacy prefixes/suffixes and direct edits, before capturing
a launch generation. Shared customizations enter through
`.config/extensions/workspace.md` and workflow customizations through their own
extension hooks. This removes duplicated inline legacy rules from every
frontend's launch payload. The encoded 20 KiB allowance remains unchanged.


A skill-session launch that encounters typed workspace sync contention is deferred
before frontend probing or process spawn. The TUI retries through `AgentController`
after sync ownership clears, preserving the same package checks for Claude, Codex,
and pi. It does not launch against an unverified package or retry arbitrary
frontend failures.

### Session-start diagnostics

All registered frontends preserve an unfinished incoming sync as a typed
`AgentError::WorkspaceSyncInterrupted` through the shared controller preparation
path. Its diagnostic retains the original category, stage and recovery hint.
Manual-session startup logs the full cause before showing a short explanation;
the current workspace selector is added to the recovery commands in that log.
Active sync ownership remains `WorkspaceSyncBusy` and asks the user to wait.
The TUI does not bypass either guard or recover a sync as a side effect of
starting a session.


Native TUI deletion previews may read local inputs while sync owns the task
store. These speculative reads perform no transaction recovery or external
calls. A confirmed pending deletion waits for task-store ownership, rebuilds
its effects from current data, and checks the original affected-data consent
before creating a durable operation or canceling linked issues. Changed consent
restores the task projection and reports cancellation in the status line.
Unrelated CSV edits remain in the newly built plan. CLI saved-plan execution
continues to use complete fingerprint validation.

### M3 optional controller ownership: launch-failure boundaries

The opt-in `BRAIN_TEST_SPAWN_GATE` pauses a successfully recorded `Spawning`
launch before grant publication or transport spawn. It sends `ready` to a Unix
socket and waits for one byte under a five-second connection and IO deadline.
Partial writes and interrupted calls share the original deadline. Brain skips
the gate by default and logs a broken gate before continuing. Unowned or
refused launches never enter it, and the ordinary ownership barrier still runs
afterward. This test-only seam drives the isolated crash/update acceptance cases.

The optional controller lease is revalidated after grant publication and its
waits, immediately before transport spawn. A refused barrier revokes its new
grant and rolls back its own preparation. Never-spawned cleanup keeps exact
retry custody in the shared ownership lifecycle when its record is busy.
The `Spawning` transition captures its full snapshot atomically and transfers
it to the lease before post-commit file checks can refuse the launch. Lost or
damaged records preserve this queue until the original file is usable again;
retries cannot clear a changed launch or write a replacement record.

Ordinary and recovery receiver effects retain already pending owned cleanup
before attempting another shutdown. A later tick confirms cleanup and performs
the existing durable terminalization for Email and SMS. Unowned controllers
still leave the first shutdown attempt to their caller. Ownership error details
remain user-visible, while launch diagnostics and error-banner logs use
content-free labels. Task 7 supplies ownership from `AppContext` to the ordinary
controller factory and the separate recovery controller. Every actual request
names its role and title; fresh receiver placeholder IDs remain unclaimed, while
recovery claims its exact known native ID under the persisted frontend. Claude
and pi fresh interactive launches claim their supplied ID; Codex waits for native
binding. Neutral fixtures may still omit ownership. Grant 2 carries the
record identity for native hook events. Brain 0.125.0 requires compatibility
epoch 5. Brain 0.125.13 advances the control protocol to 4 within that epoch.

Ordinary probe/registration rejection occurs before `AgentController::prepare_launch`.
Those early stops use `shutdown_interactive`, which preserves the transport call
without draining another preparation's abandoned machine claim. Registration
cleanup, claim validation and retry ordering remain unchanged for Claude, Codex
and pi. The shared cleanup helper keeps registration on a failed or pending stop.
This does not change issued receiver launches or ordered quit.

TUI registration validates stored ownership rows and claim storage in the same
immediate transaction that inserts the TUI, before acquiring the server lease.
Unknown-ID preparations validate claim storage too. After grant publication, the
controller independently verifies the original conversation's claim and the
published launch in one read snapshot with claim storage and reference validation.
Missing, malformed, redirected,
or substituted claim evidence refuses transport spawn and revokes the new grant.
The existing exact cleanup queue retains custody while storage is damaged and
can finish when the same original record becomes usable again.

Discarding a canceled or stale `PreparedLaunch` only enqueues its exact ownership
snapshot, so it does not wait for the machine record on the event loop. Maintenance
and later claim workers perform the cleanup; final ordered leave also drains it.
Queued custody wakes maintenance on the next tick, with a one-second delay after
an unsuccessful attempt, instead of waiting for the ordinary 30-second period.
The queue mutex is released before record I/O, and queued authority remains held
until the checked cleanup finishes. Other launches and changed rows remain intact.

For every frontend, title mirroring captures the accepted controller's nonce and
never edits a pending preparation. Main retirement carries that nonce through
failed shutdown/store retries and refused-stop completion into its transient
reservation. Interactive replacement releases only the captured reserved launch
on a worker, with full-row/revision and role/state checks. No transport, grant,
hook, database schema, or protocol contract changes in this partial F49 unit.

For Claude, Codex and pi, explicit manual/Skill close and bulk manual close use
non-waiting machine-record transitions. A busy record retains the original
controller and lease for automatic polling, including contention after confirmed
transport exit. Lost or damaged records keep the existing transport-stop behavior.
Final ordered quit still waits and drains retained controllers before releasing
workspace locks.

The same stops revoke the grant without waiting. `shutdown_interactive` tries
`state.db`'s writer, or a skill's `grant.lock`, once at each of its two
revocations. A held lock returns `Ok(false)` and keeps the bundle, lease and
workspace registration. At the first revocation the agent is left running; at the
second it is already stopped, and a retry does not stop it again. Any other
revocation failure is still returned as an error. Receiver ticks, failed launches
and recoveries use the same call for every frontend, and an ordinary launch is
never fenced while its grant's lock was held busy. `shutdown`, used by quit and
by launch workers, still waits: up to 5 seconds for `state.db`, and with no
timeout for a skill's `grant.lock`, which is a blocking `flock`.

An explicit open that finds Main's attached child already gone can wait
through a busy ownership stop. The controller exposes the retained lease's
nonce even after transport exit and bundle removal. The TUI checks it against
the launch captured before shutdown. After that stop and workspace retirement
succeed, the normal Main launch receives any prompt once as initial launch
data. Claude, Codex and pi use the same path. No input goes to the old child.
If workspace grant revocation fails before a busy machine-record transition,
the controller returns that error with cleanup still pending. Both the initial
open and a later retained-controller drain cancel their Main reopen request;
the original controller, bundle and lease remain available for cleanup retry.

Ordinary Email and SMS launches use `AgentController::issue_spawn` for
Claude, Codex and pi. The worker gets the already prepared launch with its
original prompt, grant checks and cancellation token. The TUI keeps the
committed workspace registration and never registers it again at adoption.
A successful transport still requires fresh durable ownership, the launch
commit and the original empty Starting slot. A panic or an uncertain stop
keeps the controller and exact cleanup authority together. Interactive
rejection uses the non-waiting ownership path. Ordered receiver quit joins
the worker before releasing files, workspace locks or machine ownership.

Recovery uses that same worker with the saved frontend, exact native
session and resume-only prompt. The TUI keeps the existing registration
and PID while the worker runs, then rechecks the recovery owner and commits
the launch through the recovery-specific transaction. Ambiguous commits
retry the exact observation without another spawn. Close after issuance
requests local cleanup even when the transport has yet to start. A committed
answer keeps its independent delivery and controller cleanup.

The same storage validation applies to status, server re-registration, receiver
maintenance, protection checks, recovery, and all ownership mutations. Each read
or write transaction first requires the record's own ID, exactly once, as both
hooks do. It then checks claim keys, values, orphan references, and the exact
claim behind each recorded launch conversation once. Final
stop authorization and clearing revalidate after process probes, which remain
outside SQLite transactions. Damaged storage cannot authorize a new server lease,
guard-stop request, or ownership write.

Additional renames leave a pending preparation's machine row untouched. The
TUI's accepted-launch path reloads the saved name, then synchronizes it only after
`spawn_prepared` succeeds. Active tabs synchronize their machine title immediately.
Cancellation therefore retains the original complete-row cleanup authority without
changing the record's revision or file-identity checks.


### Ownership hook installation and binding

Brain 0.124.0 installs the grant-1 start and stop hooks, the receiver
observation bridge, and the pi extension in `.brain/hooks/`. Brain 0.125.0
installs their grant-2 counterparts for Claude, Codex, and pi. The managed
files are `agent_session_start_hook.py`, `agent_session_stop_hook.py`,
`receiver_observation_bridge.py`, and `pi_brain_extension.ts`. The three
Python files use mode `0755` and the extension uses `0644`.

Startup recognizes earlier shipped bytes and checks every ready workspace
before replacing a file. Local edits to the scripts block replacement.
At startup Brain writes these files, the settings and their lock files, the
older script names in `.claude/brain-hooks/` and `capture/` only below a root
that is a real directory of this user. If a root became a symlink after its
hooks were installed, commands keep working until one of them must be written
there. Brain then names the file and changes no workspace. The skill refresh
that follows refuses a symlinked root on its own when skills are due, as after
every upgrade, with `refresh_failed [prepare_package]`. An old flat `env.json`
that lists no workspaces is the exception to this rule: until Brain converts it,
the hooks go into the legacy brain root without this check.
Both ordinary and installer upgrades reconcile each script's mode and
the rendered `.claude/settings.json` and `.codex/hooks.json` independently.
On macOS, flags and access controls that prevent a required rename or
ownership cleanup block the transition before recovery. This includes
rules inherited by a new temporary file or a missing directory. Brain
checks traversal, file creation, metadata lookup and the access needed to
reopen each output. A file's inherited `delete` grant lets it be renamed
when the parent denies `delete_child`, provided flags allow this and any
original target can be removed. Brain uses the system `/bin/ls` and
`/usr/bin/dsmemberutil` read-only for this check. Failure to inspect a required destination blocks that write.
For an identified guard of an ended TUI, downgrade checks creation,
metadata visibility and removal of a new `.stop` file before recovery.
With ownership rows to clear, Brain also checks for a conflicting SQLite
lock and releases its own transaction before requesting a stop.
An existing valid request needs no creation permission. Only the guard
signals its agent, after Brain rechecks the original launch and record.
Files already at the target bytes and mode can stay immutable. The installer checks
the required private version stamp before running migrations and skips
an exact match. An ordinary command can still run if its stamp write fails. Downgrading past
0.125.0 restores the exact 0.124.0 bytes from
`src/startup_migration/assets/v0_124_0/` before any older migration runs.
A workspace without a managed hook directory is left for the target version
to initialize. A rollback to 0.124.0 leaves OpenCode plugins alone. Earlier
targets also require the OpenCode migration to verify its files and the
destinations of missing managed skill links before ownership recovery.

Every Claude, Codex, and pi start and stop event goes through the same Python
bridges. Private launch grant schema 2 adds `tui_id`, `ownership_db`, and
`ownership_id` from the controller's captured record. A hook opens only that
existing record with `mode=rw`; it pins a no-follow file descriptor and checks
its device/inode, private-file metadata, current path, and database record ID.
The immediate parent must be a real directory owned by the effective user with
mode `0700`; the record must be a single-link regular `0600` file. These checks
run at open and at every record identity recheck, including before each
ownership write and commit, and again after a successful claim. It never creates
or adopts another record. The same checks read the safe per-boot authority note
and require its exact `ownership_id`. Hooks derive the note from the captured
`<home>/.cache/brain/ownership/<boot>.db` path as
`<home>/.config/brain/ownership/<boot>.json`; ambient `HOME` and
`XDG_CONFIG_HOME` cannot substitute another note. The grant remains schema 2
with no new field. Missing, unreadable, malformed, or mismatched notes allow only
the existing exact already-bound receipt fallback, never a new claim, binding,
or cleanup write.

Inside each claim, binding, and failed-attempt cleanup transaction, before any
write, both hooks check the claim keys and index, decode every TUI, launch, and
claim row as Rust does, and reject orphaned rows. A launch that names a
conversation must hold the claim with that exact frontend, native ID, and nonce.
Further claims and a launch without a conversation are ordinary.

For manual and ordinary/recovery receiver starts, the order is:

1. Acquire `state.db`'s immediate transaction and validate the current launch
   grant, exact PID, scope, expected native ID, and saved mapping.
2. Claim the new native ID in the ownership record. A conflict or unavailable
   record writes private `binding-refused.json` with only `launch_nonce`,
   `session_id`, and `reason` (`conflict` or `unavailable`), then rolls back.
3. Stage the pending binding proof with a unique attempt ID, even for a retry
   of the same conversation, then update and commit workspace state. A failed
   workspace commit retains the acquired claim and requests an authenticated stop.
4. Renew the exact original grant, pending attempt, and workspace authority
   before either receipt publication or compensating rollback. Publish the
   receipt and bind the ownership row
   only if its revision still matches the proof. Release the previous claim and
   remove only the exact refusal observed before this attempt. An older Start
   cannot publish over or compensate a newer successful binding.

A hook never waits for the machine ownership record while it holds a lock that
Brain needs to revoke the launch, which is `state.db`'s writer or a skill's
`grant.lock`. This applies to Start and Stop on every frontend:

- **Short tries.** With either lock held, each statement of a try waits about
  25 ms for the record, for reads, the write lock and the commit alike. That is
  elapsed time, which the hook measures itself. SQLite's timeout would count only
  the sleeps it asks for, and macOS stretches those about eightfold for a
  low-priority process, such as one under an SSH login. If the record is busy, the
  hook rolls back and releases the lock for at least 120 ms. SQLite's own busy
  wait polls at most 100 ms apart, so a waiting revocation gets a poll in each gap.
- **Waiting leaves the lock alone.** The hook then looks at the record every
  120 ms or so without either lock: it opens it, asks for an exclusive lock and
  lets go at once. It takes its own lock back for the next try only when the
  record looks free, the grant has changed, or its wait is over. Hooks of several
  tabs that wait together therefore do not keep `state.db` busy in turns.
- **Nothing carries over.** Every try starts from the grant, which must equal the
  one the hook read first, in Start and in Stop. It also rereads the owner lock,
  receipt, exact PID, saved mapping or receiver registration, and target row.
  After a revocation or a new grant generation, the hook writes nothing.
- **Same total wait.** The turn and `state.db` share one wait of up to 5 seconds,
  so a hook that used it all on the turn has only about 120 ms left for
  `state.db`. A skill's `grant.lock` is a blocking `flock` with no timeout. The
  record then gets up to 5 seconds of its own. A record that stays busy ends as
  before: an `unavailable` refusal, or the exact-receipt fallback.
- **Hooks keep their order.** While no lock is held, a later hook of the same
  launch could overtake. Waiting hooks therefore take turns with a `flock` on the
  lifecycle directory itself. Start keeps its turn through both transactions, so a
  Stop cannot claim between them and advance the revision. The turn is best
  effort, limited by the same wait, and authorizes nothing. Rust never takes it,
  so it cannot delay a revocation.
- **A busy binding follows publication.** The conversation is already claimed by
  step 4. If the record is busy there, Start publishes the receipt and readiness,
  commits, and releases the lock. It then retries only the binding, under the lock
  again, while the grant, receipt and registration are still the ones it
  published. If it never gets in, the state is the same as after a crash between
  publication and binding, which the receipt settles.

Each successful claim, including a retry of an already-held ID, advances the
launch revision inside the claim transaction. Receipt schema 1 captures that
revision together with the exact TUI, nonce, frontend, and native ID. A pending
receipt embeds the same proof; start/stop crash recovery copies it unchanged.
It never synthesizes proof from a later ownership read. Old unversioned receipts
can reconcile workspace lineage but cannot authorize ownership cleanup or the
lost-record fallback. Final binding and failed-attempt cleanup compare the
captured revision, so a later event preserves all extra claims.

An operational Start failure closes its workspace connection before rechecking the original grant, live owner lock, and any acquired claim against the same live launch. It retains acquired claims and publishes a content-free `binding-failed` report, including skill grant-lock, readiness, invalidation, and receipt failures. A failed compensation retains the pending proof until a later authorized Start or Stop can settle it. Revoked grants, stopped launches, and superseded attempts publish nothing. Publication rechecks grant and receipt authority under the refusal lock.

For completion, Stop acquires the workspace transaction before ownership
protection. It first checks the current grant, owner lock, exact workspace/frontend/actor/instance/PID,
and committed target row with its manual mapping or receiver registration. Only
then can a pending proof become the active receipt, allowing that committed
conversation to finish even if the ownership record disappeared before receipt
publication. An uncommitted pending binding supplies no such authority.

If opening, configuring, or beginning the workspace transaction fails, Stop
closes any connection before separately protecting the turn's conversation. A missed Start still acquires a
free ID or publishes a conflict for another owner. This path never promotes
pending proof, changes the saved tab, releases a claim, or publishes completion;
it uses the existing exact-receipt fallback if the ownership record is lost or
damaged. No workspace and ownership transactions overlap on this path. It uses
the same short tries, and each one requires the first grant the hook read, even
if an earlier try still had its workspace.

Refusal publication and compare-and-clear share a private `binding-refused.lock`
file. The lock covers only refusal filesystem operations and never acquires a
workspace or ownership lock, so a Stop using the independent fallback cannot
lose its newer refusal to an older Start.

pi forwards a successful settled turn even when its assistant text is empty.
The textless Stop protects ownership without publishing an answer; repeated
settlement events for that turn remain suppressed.

Skill starts use the private grant lock, claim before readiness, then bind
before publishing the receipt, unless the record is busy at the binding. A Skill
Stop protects its turn under the same lock, so a claim cannot follow a
revocation. If `grant.lock` cannot be opened or is not private, that Stop reports
`unavailable` and claims nothing. A rotation invalidates an older receipt before
releasing its claim, so a crash cannot reuse that receipt after record loss.
This intentionally differs from the manual
receipt-before-bind order. A crash in either order leaves the running
conversation claimed; an interrupted manual binding can later be settled using
its original receipt. Ownership commits use SQL `COMMIT`, keeping the first
Python connection `.commit()` as the existing workspace crash-test boundary.

If the record is missing, replaced, damaged, or unavailable, only the same
conversation named by a valid versioned receipt for this exact launch may
continue. Changed claim keys or indexes, unreadable stored values, orphaned rows,
and a recorded conversation without its claim use this same restricted fallback;
binding and failed-attempt cleanup also validate the record inside their
ownership transaction and cannot mutate damaged storage. A new
conversation is refused. Stop events conservatively claim a
previously unseen turn without changing the saved tab or current native ID;
normal workspace and receiver completion authorization still controls answer
publication. A conflicting turn publishes no answer. pi dispatch and delegated
receiver observations also require grant schema 2. Hook helpers are duplicated
because installed hooks are standalone files; a parity test keeps them equal.

### Ownership maintenance receipt reader

The TUI's worker reads `binding-receipt.json` only from its active controller
bundles. It requires a private, single-link regular file of at most 8192 bytes
and the hook's schema-1 proof: exact `tui_id`, `launch_nonce`, `frontend`,
nonempty `session_id`, and positive integer `revision`. The revision is the
claim transaction's value, including for interrupted manual publication before
binding, skill publication after binding, or a skill whose binding found the
record busy and followed publication. `Ownership::maintain` snapshots before
the callback and atomically validates that proof before releasing any previous
claim. Claude, Codex and pi use this same reader and service path.

After successful machine maintenance, the worker reopens the selected
workspace database with the current TUI's ownership handle and reaps eligible
dead locks. Palette clearance and saved manual preparation use the same check.
Preparation runs it after taking the machine claim, before the workspace claim
and before launching the frontend. Worker diagnostics identify the triggering
operation and distinguish opening the workspace database from reaping its locks.

### Refused-switch reports and stopped tabs

The start and stop bridges publish `binding-refused.json` under the launch's private lifecycle directory with `launch_nonce`, `session_id`, and `reason` (`conflict`, `unavailable`, or Start's `binding-failed`). Operational Start reports also carry the previous final receipt revision and the failed attempt's captured claim revision, each nullable when none exists. This is distinct from the versioned binding receipt, which also carries TUI identity, frontend, and the transition revision. The controller validates the refusal's exact launch nonce and a small private regular file. It compares publication identity and uses the hooks' `binding-refused.lock` when forgetting an obsolete report, preserving even a newer report with identical payload.

The TUI checks the machine record on a worker before requesting a stop. Dismissing an operational failure requires a final receipt for the failed attempt or a later binding. The launch must still hold the exact conversation. Before the bind the revision must match. After the bind a higher revision is valid only while the launch names that same conversation. A newer valid binding supersedes an older failed attempt, and receipt changes also fence the final application of a checked stop. It checks both the refusal publication and binding receipt again after slow checks, then fences application by the exact watched launch and admission handle. A stale or malformed report cannot stop another launch. Normal maintenance without a refused switch leaves agents running through record loss or damage. A valid refused switch whose ownership check returns an error stops with an explanation. A judgment worker that disconnects without a result supplies no ownership decision; Brain retries the record check on a later tick, never stopping from the file alone. Polling a judgment does not suppress the launch: suppression begins only after the UI accepts the current publication and exact admission/controller into shutdown custody. Replacing or removing the report, or changing the admission, between poll and application leaves the current refusal eligible for a new record check.

When a refusal finds a proven-stopped leftover or a now-free conversation, the
judgment worker reaps eligible dead workspace locks before rechecking the
refusal publication and binding receipt. If the workspace check fails,
Brain stops the affected launch with a workspace explanation.

Controller shutdown also runs on a worker. The complete tab slot and controller remain in retained custody until shutdown confirms exit and cleanup; receiver claim renewal continues while its controller is stopping. Late shutdown results restore only their exact Closing admission into an empty controller slot; unmatched slots retain cleanup custody without overwriting a replacement. Orderly receiver shutdown first cancels absent-cleanup, answer-delivery, and start-notice workers, then waits for the suspended slot before cleaning launch files. This cancellation still happens when unfinished shutdown defers ordinary cleanup. If shutdown remains unfinished, the slot, durable run, and files stay retained for cleanup retry or restart. Manual tabs keep their previous workspace mapping, skills clear their completion slot after stopping, and receivers return to the existing child-exit path. Claude, Codex, and pi use the same refusal decision and shutdown boundary.

In the live switch tests, Claude 2.1.358 warns before switching into a
conversation another agent has open. pi 1.12.0 switches without a warning.
Brain stops the second agent and keeps its tab's previous mapping. Codex
0.180.0 refuses the switch itself while the other process is writing. It
reports a successful switch only with the next prompt. The Codex case closes
Main's agent while Brain reserves its conversation, then switches the
Additional agent and submits a prompt to exercise Brain's refusal and reopen
the previous conversation.

Brain starts no managed Codex daemon. Codex writes from within the process
group led by the launch guard, whose PID is the one recorded for that launch.
Processes that leave the group are not tracked.

Codex 0.180.0 also asks which directory to use when a saved conversation
last ran in a different workspace. Its default is the session directory.
Choosing **Use current directory** for this resume keeps the agent in the
workspace whose hooks Brain verified. The live test selects that one-time
option and verifies that persistent trust settings stay unchanged.
